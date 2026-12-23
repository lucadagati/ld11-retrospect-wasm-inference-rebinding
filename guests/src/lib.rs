//! Shared helpers for guest workloads: deterministic request inputs.
pub fn in_len() -> usize {
    std::env::var("R2_INLEN").ok().and_then(|v| v.parse().ok()).unwrap_or(64)
}

pub fn input_for(req: u32) -> Vec<i8> {
    let mut s = req.wrapping_mul(2654435761).wrapping_add(12345);
    let mut x = vec![0i8; in_len()];
    for v in x.iter_mut() {
        s = s.wrapping_mul(1664525).wrapping_add(1013904223);
        *v = (s >> 24) as i8;
    }
    x
}

pub fn checksum(y: &[i8]) -> u32 {
    let mut h: u32 = 2166136261;
    for &b in y {
        h = (h ^ (b as u8 as u32)).wrapping_mul(16777619);
    }
    h
}

pub fn model_name() -> String {
    std::env::var("R2_MODEL").unwrap_or_else(|_| "mlp256".to_string())
}
