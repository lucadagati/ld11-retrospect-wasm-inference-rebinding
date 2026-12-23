//! Wasmtime embedding with a WASI-NN (legacy witx ABI) host module whose backend is rebindable at runtime.
use crate::nn::Backend;
use wasmtime::{bail, format_err, Result};
use std::sync::{Arc, RwLock};
use std::time::Instant;
use wasmtime::{Caller, Config, Engine, Instance, InstancePre, Linker, Memory, Module, OptLevel, Store, TypedFunc};
use wasmtime_wasi::p1::{self, WasiP1Ctx};
use wasmtime_wasi::WasiCtxBuilder;

/// Shared, atomically swappable backend binding for an application.
pub struct BindingCell(RwLock<Arc<dyn Backend>>);
impl BindingCell {
    pub fn new(b: Arc<dyn Backend>) -> Arc<Self> {
        Arc::new(BindingCell(RwLock::new(b)))
    }
    pub fn get(&self) -> Arc<dyn Backend> {
        self.0.read().unwrap().clone()
    }
    pub fn set(&self, b: Arc<dyn Backend>) {
        *self.0.write().unwrap() = b;
    }
}

#[derive(Default, Clone, Copy)]
pub struct Timing {
    pub nn_ns: u64,
    pub service_us: u64,
    pub calls: u32,
}

struct Ctx {
    wasi: WasiP1Ctx,
    binding: Arc<BindingCell>,
    graphs: Vec<String>,
    execs: Vec<(usize, Vec<i8>, Vec<i8>)>,
    timing: Timing,
}

pub struct Runtime {
    engine: Engine,
}

pub struct App {
    pre: InstancePre<Ctx>,
    binding: Arc<BindingCell>,
    env: Vec<(String, String)>,
    models_dir: Option<std::path::PathBuf>,
}

pub struct Session {
    store: Store<Ctx>,
    _inst: Instance,
    handle: TypedFunc<u32, u32>,
    health: TypedFunc<(), u32>,
}

impl Runtime {
    pub fn new() -> Result<Runtime> {
        let mut c = Config::new();
        c.cranelift_opt_level(match std::env::var("R2_OPT").as_deref() { Ok("none") => OptLevel::None, Ok("size") => OptLevel::SpeedAndSize, _ => OptLevel::Speed });
        if std::env::var("R2_NO_BULK").is_ok() { c.wasm_bulk_memory(false); }
        if std::env::var("R2_NO_SIGNEXT").is_ok() { c.wasm_simd(false); }
        Ok(Runtime { engine: Engine::new(&c)? })
    }

    pub fn load(&self, wasm: &[u8], binding: Arc<BindingCell>, env: Vec<(String, String)>, models_dir: Option<std::path::PathBuf>) -> Result<App> {
        let module = Module::new(&self.engine, wasm)?;
        let mut linker: Linker<Ctx> = Linker::new(&self.engine);
        p1::add_to_linker_sync(&mut linker, |c: &mut Ctx| &mut c.wasi)?;
        add_nn(&mut linker)?;
        let pre = linker.instantiate_pre(&module)?;
        Ok(App { pre, binding, env, models_dir })
    }
}

fn mem(c: &mut Caller<'_, Ctx>) -> Result<Memory> {
    c.get_export("memory").and_then(|e| e.into_memory()).ok_or_else(|| format_err!("no memory export"))
}
fn rd(m: &Memory, c: &Caller<'_, Ctx>, p: u32, n: u32) -> Result<Vec<u8>> {
    let d = m.data(c);
    let (p, n) = (p as usize, n as usize);
    d.get(p..p + n).map(|s| s.to_vec()).ok_or_else(|| format_err!("oob read"))
}
fn wr(m: &Memory, c: &mut Caller<'_, Ctx>, p: u32, b: &[u8]) -> Result<()> {
    let d = m.data_mut(&mut *c);
    let p = p as usize;
    d.get_mut(p..p + b.len()).ok_or_else(|| format_err!("oob write"))?.copy_from_slice(b);
    Ok(())
}
fn rd_u32(m: &Memory, c: &Caller<'_, Ctx>, p: u32) -> Result<u32> {
    Ok(u32::from_le_bytes(rd(m, c, p, 4)?.try_into().unwrap()))
}

fn add_nn(l: &mut Linker<Ctx>) -> Result<()> {
    const M: &str = "wasi_ephemeral_nn";
    // load(builder: list<list<u8>>, encoding, target) -> graph. The builder carries the logical model name.
    l.func_wrap(M, "load", |mut c: Caller<'_, Ctx>, bp: u32, bl: u32, _enc: u32, _tgt: u32, out: u32| -> Result<u32> {
        let m = mem(&mut c)?;
        if bl != 1 {
            return Ok(1);
        }
        let (p, n) = (rd_u32(&m, &c, bp)?, rd_u32(&m, &c, bp + 4)?);
        let name = String::from_utf8(rd(&m, &c, p, n)?).map_err(|e| format_err!("{e}"))?;
        c.data_mut().graphs.push(name);
        let id = (c.data().graphs.len() - 1) as u32;
        wr(&m, &mut c, out, &id.to_le_bytes())?;
        Ok(0)
    })?;
    l.func_wrap(M, "init_execution_context", |mut c: Caller<'_, Ctx>, g: u32, out: u32| -> Result<u32> {
        let m = mem(&mut c)?;
        if g as usize >= c.data().graphs.len() {
            return Ok(1);
        }
        c.data_mut().execs.push((g as usize, vec![], vec![]));
        let id = (c.data().execs.len() - 1) as u32;
        wr(&m, &mut c, out, &id.to_le_bytes())?;
        Ok(0)
    })?;
    l.func_wrap(M, "set_input", |mut c: Caller<'_, Ctx>, ctx: u32, _idx: u32, t: u32| -> Result<u32> {
        let m = mem(&mut c)?;
        // tensor { dims_ptr, dims_len, type, data_ptr, data_len }
        let (dp, dl) = (rd_u32(&m, &c, t + 12)?, rd_u32(&m, &c, t + 16)?);
        let data = rd(&m, &c, dp, dl)?;
        match c.data_mut().execs.get_mut(ctx as usize) {
            Some(e) => e.1 = data.into_iter().map(|b| b as i8).collect(),
            None => return Ok(1),
        }
        Ok(0)
    })?;
    l.func_wrap(M, "compute", |mut c: Caller<'_, Ctx>, ctx: u32| -> Result<u32> {
        let d = c.data_mut();
        let Some((g, x, _)) = d.execs.get(ctx as usize).cloned() else { return Ok(1) };
        let name = d.graphs[g].clone();
        let be = d.binding.get();
        let t = Instant::now();
        let r = be.infer(&name, &x);
        let el = t.elapsed().as_nanos() as u64;
        match r {
            Ok(o) => {
                d.timing.nn_ns += el;
                d.timing.service_us += o.service_us;
                d.timing.calls += 1;
                d.execs[ctx as usize].2 = o.out;
                Ok(0)
            }
            Err(_) => Ok(2),
        }
    })?;
    l.func_wrap(M, "get_output", |mut c: Caller<'_, Ctx>, ctx: u32, _idx: u32, out: u32, max: u32, wp: u32| -> Result<u32> {
        let m = mem(&mut c)?;
        let o: Vec<u8> = match c.data().execs.get(ctx as usize) {
            Some(e) => e.2.iter().map(|&v| v as u8).collect(),
            None => return Ok(1),
        };
        if o.len() as u32 > max {
            return Ok(3);
        }
        wr(&m, &mut c, out, &o)?;
        wr(&m, &mut c, wp, &(o.len() as u32).to_le_bytes())?;
        Ok(0)
    })?;
    Ok(())
}

impl App {
    pub fn session(&self, engine_store: &Runtime) -> Result<Session> {
        let _ = engine_store;
        let mut b = WasiCtxBuilder::new();
        for (k, v) in &self.env {
            b.env(k, v);
        }
        if let Some(d) = &self.models_dir {
            b.preopened_dir(d, "/models", wasmtime_wasi::FsPerms::ReadOnly)?;
        }
        let ctx = Ctx { wasi: b.build_p1(), binding: self.binding.clone(), graphs: vec![], execs: vec![], timing: Timing::default() };
        let mut store = Store::new(self.pre.module().engine(), ctx);
        let inst = self.pre.instantiate(&mut store)?;
        let handle = inst.get_typed_func::<u32, u32>(&mut store, "handle")?;
        let health = inst.get_typed_func::<(), u32>(&mut store, "health")?;
        Ok(Session { store, _inst: inst, handle, health })
    }
}

impl Session {
    /// Run one request; returns (checksum, timing of the nn calls, wall ns of the whole call)
    pub fn handle(&mut self, req: u32) -> Result<(u32, Timing, u64)> {
        self.store.data_mut().timing = Timing::default();
        let t = Instant::now();
        let r = self.handle.call(&mut self.store, req)?;
        let wall = t.elapsed().as_nanos() as u64;
        Ok((r, self.store.data().timing, wall))
    }
    pub fn health(&mut self) -> Result<bool> {
        Ok(self.health.call(&mut self.store, ())? == 1)
    }
}

pub fn _unused() -> Result<()> {
    bail!("unused")
}
