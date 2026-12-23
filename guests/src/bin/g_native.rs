//! Same function, but the MLP is computed inside the Wasm sandbox (no host offload).
use r2_core::r2q::Model;
use r2_guests::{checksum, input_for, model_name};
use std::cell::RefCell;

thread_local! { static M: RefCell<Option<Model>> = RefCell::new(None); }

fn run(req: u32) -> Option<Vec<i8>> {
    M.with(|m| {
        let mut m = m.borrow_mut();
        if m.is_none() {
            let b = std::fs::read(format!("/models/{}.r2q", model_name())).ok()?;
            *m = Some(Model::parse(&b).ok()?);
        }
        m.as_ref().unwrap().infer(&input_for(req)).ok()
    })
}

#[no_mangle]
pub extern "C" fn handle(req: u32) -> u32 {
    match run(req) { Some(y) => checksum(&y) | 1, None => 0 }
}

#[no_mangle]
pub extern "C" fn health() -> u32 {
    (0..4).all(|i| run(i).is_some()) as u32
}

fn main() {}
