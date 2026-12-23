//! Native INT8 MLP engine. Bit-exact with TFLite FULLY_CONNECTED (per-channel Q31 requantisation).
use anyhow::{bail, ensure, Result};

#[derive(Clone)]
pub struct Layer {
    pub inn: usize,
    pub out: usize,
    pub zin: i32,
    pub zout: i32,
    pub relu: bool,
    pub mult: Vec<i32>,
    pub shift: Vec<i32>,
    pub bias: Vec<i32>,
    pub w: Vec<i8>,
}

#[derive(Clone)]
pub struct Conv {
    pub h: usize,
    pub w: usize,
    pub cin: usize,
    pub cout: usize,
    pub kh: usize,
    pub kw: usize,
    pub stride: usize,
    pub zin: i32,
    pub zout: i32,
    pub relu: bool,
    pub mult: Vec<i32>,
    pub shift: Vec<i32>,
    pub bias: Vec<i32>,
    pub w8: Vec<i8>,
}

#[derive(Clone)]
pub enum Op {
    Fc(Layer),
    Conv(Conv),
}

#[derive(Clone)]
pub struct Model {
    pub ops: Vec<Op>,
}

fn rd_u32(b: &[u8], o: &mut usize) -> Result<u32> {
    ensure!(*o + 4 <= b.len(), "truncated");
    let v = u32::from_le_bytes(b[*o..*o + 4].try_into().unwrap());
    *o += 4;
    Ok(v)
}

fn rd_i32s(b: &[u8], o: &mut usize, n: usize) -> Result<Vec<i32>> {
    ensure!(*o + 4 * n <= b.len(), "truncated");
    let v = b[*o..*o + 4 * n].chunks_exact(4).map(|c| i32::from_le_bytes(c.try_into().unwrap())).collect();
    *o += 4 * n;
    Ok(v)
}

impl Model {
    pub fn parse(b: &[u8]) -> Result<Model> {
        ensure!(b.len() > 8, "bad magic");
        if &b[..4] == b"R2Q2" {
            return Self::parse_v2(b);
        }
        ensure!(&b[..4] == b"R2Q1", "bad magic");
        let mut o = 4;
        let n = rd_u32(b, &mut o)? as usize;
        let mut layers = Vec::new();
        for _ in 0..n {
            let inn = rd_u32(b, &mut o)? as usize;
            let out = rd_u32(b, &mut o)? as usize;
            let zin = rd_u32(b, &mut o)? as i32;
            let zout = rd_u32(b, &mut o)? as i32;
            let relu = rd_u32(b, &mut o)? != 0;
            let mult = rd_i32s(b, &mut o, out)?;
            let shift = rd_i32s(b, &mut o, out)?;
            let bias = rd_i32s(b, &mut o, out)?;
            ensure!(o + out * inn <= b.len(), "truncated weights");
            let w = b[o..o + out * inn].iter().map(|&x| x as i8).collect();
            o += out * inn;
            layers.push(Layer { inn, out, zin, zout, relu, mult, shift, bias, w });
        }
        ensure!(o == b.len(), "trailing bytes");
        Ok(Model { ops: layers.into_iter().map(Op::Fc).collect() })
    }

    fn parse_v2(b: &[u8]) -> Result<Model> {
        let mut o = 4;
        let n = rd_u32(b, &mut o)? as usize;
        let mut ops = Vec::new();
        for _ in 0..n {
            ensure!(o < b.len(), "truncated");
            let kind = b[o];
            o += 1;
            if kind == 1 {
                let mut d = [0usize; 7];
                for x in d.iter_mut() {
                    *x = rd_u32(b, &mut o)? as usize;
                }
                let (zin, zout, relu) = (rd_u32(b, &mut o)? as i32, rd_u32(b, &mut o)? as i32, rd_u32(b, &mut o)? != 0);
                let cout = d[3];
                let mult = rd_i32s(b, &mut o, cout)?;
                let shift = rd_i32s(b, &mut o, cout)?;
                let bias = rd_i32s(b, &mut o, cout)?;
                let nw = cout * d[4] * d[5] * d[2];
                ensure!(o + nw <= b.len(), "truncated weights");
                let w8 = b[o..o + nw].iter().map(|&x| x as i8).collect();
                o += nw;
                ops.push(Op::Conv(Conv { h: d[0], w: d[1], cin: d[2], cout, kh: d[4], kw: d[5], stride: d[6], zin, zout, relu, mult, shift, bias, w8 }));
            } else if kind == 2 {
                let inn = rd_u32(b, &mut o)? as usize;
                let out = rd_u32(b, &mut o)? as usize;
                let (zin, zout, relu) = (rd_u32(b, &mut o)? as i32, rd_u32(b, &mut o)? as i32, rd_u32(b, &mut o)? != 0);
                let mult = rd_i32s(b, &mut o, out)?;
                let shift = rd_i32s(b, &mut o, out)?;
                let bias = rd_i32s(b, &mut o, out)?;
                ensure!(o + out * inn <= b.len(), "truncated weights");
                let w = b[o..o + out * inn].iter().map(|&x| x as i8).collect();
                o += out * inn;
                ops.push(Op::Fc(Layer { inn, out, zin, zout, relu, mult, shift, bias, w }));
            } else {
                bail!("unknown op kind {kind}");
            }
        }
        ensure!(o == b.len(), "trailing bytes");
        Ok(Model { ops })
    }

    pub fn in_len(&self) -> usize {
        match &self.ops[0] {
            Op::Fc(l) => l.inn,
            Op::Conv(c) => c.h * c.w * c.cin,
        }
    }
    pub fn out_len(&self) -> usize {
        match self.ops.last().unwrap() {
            Op::Fc(l) => l.out,
            Op::Conv(c) => c.h.div_ceil(c.stride) * c.w.div_ceil(c.stride) * c.cout,
        }
    }

    pub fn infer(&self, x: &[i8]) -> Result<Vec<i8>> {
        if x.len() != self.in_len() {
            bail!("input len {} != {}", x.len(), self.in_len());
        }
        let mut a: Vec<i8> = x.to_vec();
        for op in &self.ops {
            a = match op {
                Op::Fc(l) => l.forward(&a),
                Op::Conv(c) => c.forward(&a),
            };
        }
        Ok(a)
    }
}

#[inline]
fn srdhm(a: i32, b: i32) -> i32 {
    // SaturatingRoundingDoublingHighMul
    if a == i32::MIN && b == i32::MIN {
        return i32::MAX;
    }
    let ab = a as i64 * b as i64;
    let nudge: i64 = if ab >= 0 { 1 << 30 } else { 1 - (1 << 30) };
    ((ab + nudge) / (1i64 << 31)) as i32
}

#[inline]
fn rdivpot(x: i32, exp: i32) -> i32 {
    // RoundingDivideByPOT
    if exp == 0 {
        return x;
    }
    let mask = (1i32 << exp) - 1;
    let rem = x & mask;
    let thr = (mask >> 1) + ((x < 0) as i32);
    (x >> exp) + ((rem > thr) as i32)
}

#[inline]
fn mbqm(x: i32, m: i32, shift: i32) -> i32 {
    let left = shift.max(0);
    let right = (-shift).max(0);
    rdivpot(srdhm(x.wrapping_shl(left as u32), m), right)
}

impl Layer {
    pub fn forward(&self, x: &[i8]) -> Vec<i8> {
        let lo = if self.relu { self.zout } else { -128 };
        let mut y = vec![0i8; self.out];
        for o in 0..self.out {
            let row = &self.w[o * self.inn..(o + 1) * self.inn];
            let mut acc: i32 = self.bias[o];
            for (wi, xi) in row.iter().zip(x.iter()) {
                acc += (*wi as i32) * (*xi as i32 - self.zin);
            }
            let v = mbqm(acc, self.mult[o], self.shift[o]) + self.zout;
            y[o] = v.clamp(lo, 127) as i8;
        }
        y
    }
}

impl Conv {
    /// NHWC input, SAME padding (TFLite convention: pad_before = total / 2), per-channel Q31 requantisation, fused ReLU.
    pub fn forward(&self, x: &[i8]) -> Vec<i8> {
        let (oh, ow) = (self.h.div_ceil(self.stride), self.w.div_ceil(self.stride));
        let pad_h = ((oh - 1) * self.stride + self.kh).saturating_sub(self.h) / 2;
        let pad_w = ((ow - 1) * self.stride + self.kw).saturating_sub(self.w) / 2;
        let lo = if self.relu { self.zout } else { -128 };
        let mut y = vec![0i8; oh * ow * self.cout];
        let kk = self.kh * self.kw * self.cin;
        for oy in 0..oh {
            for ox in 0..ow {
                for co in 0..self.cout {
                    let wrow = &self.w8[co * kk..(co + 1) * kk];
                    let mut acc: i32 = self.bias[co];
                    for ky in 0..self.kh {
                        let iy = (oy * self.stride + ky) as isize - pad_h as isize;
                        if iy < 0 || iy >= self.h as isize {
                            continue;
                        }
                        for kx in 0..self.kw {
                            let ix = (ox * self.stride + kx) as isize - pad_w as isize;
                            if ix < 0 || ix >= self.w as isize {
                                continue;
                            }
                            let xi = (iy as usize * self.w + ix as usize) * self.cin;
                            let wi = (ky * self.kw + kx) * self.cin;
                            for c in 0..self.cin {
                                acc += (wrow[wi + c] as i32) * (x[xi + c] as i32 - self.zin);
                            }
                        }
                    }
                    let v = mbqm(acc, self.mult[co], self.shift[co]) + self.zout;
                    y[(oy * ow + ox) * self.cout + co] = v.clamp(lo, 127) as i8;
                }
            }
        }
        y
    }
}
