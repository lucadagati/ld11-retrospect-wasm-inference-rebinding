//! NN backends: native INT8 engine and accelerator workers (python, over loopback TCP).
use anyhow::{anyhow, bail, ensure, Result};
use r2_core::r2q::Model;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

pub struct InferOut {
    pub out: Vec<i8>,
    /// time spent inside the engine proper (accelerator invoke, or CPU kernel), microseconds
    pub service_us: u64,
}

pub trait Backend: Send + Sync {
    fn infer(&self, model: &str, x: &[i8]) -> Result<InferOut>;
}

/// Flat directory of model files: {name}.r2q, {name}.tflite, {name}_edgetpu.tflite
pub struct ModelDir {
    pub dir: PathBuf,
    cache: RwLock<HashMap<String, Arc<Model>>>,
}

impl ModelDir {
    pub fn new(dir: &Path) -> Self {
        ModelDir { dir: dir.to_path_buf(), cache: RwLock::new(HashMap::new()) }
    }
    pub fn r2q(&self, name: &str) -> Result<Arc<Model>> {
        if let Some(m) = self.cache.read().unwrap().get(name) {
            return Ok(m.clone());
        }
        ensure!(name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'), "bad model name");
        let b = std::fs::read(self.dir.join(format!("{name}.r2q")))
            .map_err(|e| anyhow!("model {name}: {e}"))?;
        let m = Arc::new(Model::parse(&b)?);
        self.cache.write().unwrap().insert(name.to_string(), m.clone());
        Ok(m)
    }
    pub fn invalidate(&self) {
        self.cache.write().unwrap().clear();
    }
}

pub struct CpuBackend {
    pub models: Arc<ModelDir>,
}

impl Backend for CpuBackend {
    fn infer(&self, model: &str, x: &[i8]) -> Result<InferOut> {
        let m = self.models.r2q(model)?;
        let t = Instant::now();
        let out = m.infer(x)?;
        Ok(InferOut { out, service_us: t.elapsed().as_micros() as u64 })
    }
}

/// Client for tools/worker.py (Edge TPU via pycoral, or TFLite/LiteRT CPU).
pub struct WorkerBackend {
    addr: String,
    conn: Mutex<Option<TcpStream>>,
}

impl WorkerBackend {
    pub fn new(addr: &str) -> Self {
        WorkerBackend { addr: addr.to_string(), conn: Mutex::new(None) }
    }
    fn call(&self, s: &mut TcpStream, model: &str, x: &[i8]) -> Result<InferOut> {
        let nb = model.as_bytes();
        let mut req = Vec::with_capacity(1 + nb.len() + x.len());
        req.push(nb.len() as u8);
        req.extend_from_slice(nb);
        req.extend(x.iter().map(|&v| v as u8));
        s.write_all(&(req.len() as u32).to_le_bytes())?;
        s.write_all(&req)?;
        let mut l = [0u8; 4];
        s.read_exact(&mut l)?;
        let n = u32::from_le_bytes(l) as usize;
        ensure!(n >= 9 && n < (1 << 24), "bad worker reply");
        let mut r = vec![0u8; n];
        s.read_exact(&mut r)?;
        if r[0] != 0 {
            bail!("worker error: {}", String::from_utf8_lossy(&r[9..]));
        }
        let service_us = u64::from_le_bytes(r[1..9].try_into().unwrap());
        Ok(InferOut { out: r[9..].iter().map(|&b| b as i8).collect(), service_us })
    }
}

impl Backend for WorkerBackend {
    fn infer(&self, model: &str, x: &[i8]) -> Result<InferOut> {
        let mut g = self.conn.lock().unwrap();
        for attempt in 0..2 {
            if g.is_none() {
                let s = TcpStream::connect(&self.addr)?;
                s.set_nodelay(true)?;
                s.set_read_timeout(Some(std::time::Duration::from_secs(30)))?;
                s.set_write_timeout(Some(std::time::Duration::from_secs(30)))?;
                *g = Some(s);
            }
            match self.call(g.as_mut().unwrap(), model, x) {
                Ok(o) => return Ok(o),
                Err(e) => {
                    *g = None;
                    if attempt == 1 {
                        return Err(e);
                    }
                }
            }
        }
        unreachable!()
    }
}
