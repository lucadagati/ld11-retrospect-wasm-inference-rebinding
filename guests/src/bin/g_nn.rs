//! Wasm function that offloads inference through the WASI-NN ABI (legacy witx layout).
use r2_guests::{checksum, in_len, input_for, model_name};
use std::cell::RefCell;

#[repr(C)]
struct Tensor {
    dims_ptr: *const u32,
    dims_len: u32,
    ty: u32,
    data_ptr: *const u8,
    data_len: u32,
}

#[link(wasm_import_module = "wasi_ephemeral_nn")]
extern "C" {
    #[link_name = "load"]
    fn nn_load(builder: *const [u32; 2], builder_len: u32, encoding: u32, target: u32, graph: *mut u32) -> u32;
    #[link_name = "init_execution_context"]
    fn nn_init(graph: u32, ctx: *mut u32) -> u32;
    #[link_name = "set_input"]
    fn nn_set_input(ctx: u32, index: u32, t: *const Tensor) -> u32;
    #[link_name = "compute"]
    fn nn_compute(ctx: u32) -> u32;
    #[link_name = "get_output"]
    fn nn_get_output(ctx: u32, index: u32, out: *mut u8, max: u32, written: *mut u32) -> u32;
}

thread_local! { static CTX: RefCell<Option<u32>> = RefCell::new(None); }

fn ctx() -> Result<u32, u32> {
    if let Some(c) = CTX.with(|c| *c.borrow()) {
        return Ok(c);
    }
    let name = model_name();
    let b = [name.as_ptr() as u32, name.len() as u32];
    let (mut g, mut c) = (0u32, 0u32);
    unsafe {
        let r = nn_load(&b, 1, 4 /* tensorflowlite */, 0, &mut g);
        if r != 0 { return Err(r); }
        let r = nn_init(g, &mut c);
        if r != 0 { return Err(r); }
    }
    CTX.with(|x| *x.borrow_mut() = Some(c));
    Ok(c)
}

fn run(req: u32) -> Result<Vec<i8>, u32> {
    let c = ctx()?;
    let x = input_for(req);
    let dims = [1u32, in_len() as u32];
    let t = Tensor { dims_ptr: dims.as_ptr(), dims_len: 2, ty: 2, data_ptr: x.as_ptr() as *const u8, data_len: x.len() as u32 };
    let mut out = [0u8; 64];
    let mut w = 0u32;
    unsafe {
        let r = nn_set_input(c, 0, &t);
        if r != 0 { return Err(r); }
        let r = nn_compute(c);
        if r != 0 { return Err(r); }
        let r = nn_get_output(c, 0, out.as_mut_ptr(), 64, &mut w);
        if r != 0 { return Err(r); }
    }
    Ok(out[..w as usize].iter().map(|&b| b as i8).collect())
}

/// Per-request entry point: returns a checksum of the output (0 means error).
#[no_mangle]
pub extern "C" fn handle(req: u32) -> u32 {
    match run(req) { Ok(y) => checksum(&y) | 1, Err(_) => 0 }
}

/// Health check used by the atomic deployment protocol.
#[no_mangle]
pub extern "C" fn health() -> u32 {
    (0..4).all(|i| run(i).is_ok()) as u32
}

fn main() {}
