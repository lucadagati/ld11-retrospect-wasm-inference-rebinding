use r2_core::r2q::{Conv, Layer, Model, Op};

// 0.5 in Q31: out = round(acc * 0.5)
const HALF: i32 = 1 << 30;

#[test]
fn dense_layer_matches_hand_computation() {
    let l = Layer { inn: 2, out: 1, zin: 0, zout: 0, relu: false, mult: vec![HALF], shift: vec![0], bias: vec![0], w: vec![1, 2] };
    let m = Model { ops: vec![Op::Fc(l)] };
    assert_eq!(m.infer(&[4, 6]).unwrap(), vec![8]); // (4 + 12) * 0.5
}

#[test]
fn relu_clamps_at_the_output_zero_point() {
    let l = Layer { inn: 1, out: 1, zin: 0, zout: 0, relu: true, mult: vec![HALF], shift: vec![0], bias: vec![0], w: vec![1] };
    let m = Model { ops: vec![Op::Fc(l)] };
    assert_eq!(m.infer(&[-20]).unwrap(), vec![0]);
}

#[test]
fn one_by_one_convolution_scales_every_pixel() {
    let c = Conv { h: 2, w: 2, cin: 1, cout: 1, kh: 1, kw: 1, stride: 1, zin: 0, zout: 0, relu: false, mult: vec![HALF], shift: vec![0], bias: vec![0], w8: vec![2] };
    let m = Model { ops: vec![Op::Conv(c)] };
    assert_eq!(m.infer(&[1, 2, 3, 4]).unwrap(), vec![1, 2, 3, 4]); // weight 2 times 0.5
}

#[test]
fn wrong_input_length_is_rejected() {
    let l = Layer { inn: 2, out: 1, zin: 0, zout: 0, relu: false, mult: vec![HALF], shift: vec![0], bias: vec![0], w: vec![1, 2] };
    assert!(Model { ops: vec![Op::Fc(l)] }.infer(&[1, 2, 3]).is_err());
}
