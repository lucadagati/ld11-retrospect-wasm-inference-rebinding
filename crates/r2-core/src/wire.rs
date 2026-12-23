//! Length-prefixed CBOR frames.
use anyhow::{bail, Result};
use serde::{de::DeserializeOwned, Serialize};
use std::io::{Read, Write};

pub const MAX_FRAME: usize = 256 << 20;

pub fn write_frame<W: Write, T: Serialize>(w: &mut W, v: &T) -> Result<()> {
    let mut b = Vec::new();
    ciborium::into_writer(v, &mut b)?;
    w.write_all(&(b.len() as u32).to_le_bytes())?;
    w.write_all(&b)?;
    w.flush()?;
    Ok(())
}

pub fn read_frame<R: Read, T: DeserializeOwned>(r: &mut R) -> Result<T> {
    let mut l = [0u8; 4];
    r.read_exact(&mut l)?;
    let n = u32::from_le_bytes(l) as usize;
    if n > MAX_FRAME {
        bail!("frame too large");
    }
    let mut b = vec![0u8; n];
    r.read_exact(&mut b)?;
    Ok(ciborium::from_reader(&b[..])?)
}
