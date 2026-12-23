use r2_core::r2q::Model;
use std::path::PathBuf;

#[test]
fn bit_exact_against_tflite_vectors() {
    let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../models/out");
    let mut checked = 0;
    for w in [64, 128, 256, 512, 1024, 2048, 4096] {
        let _ = w;
    }
    for name in ["mlp64", "mlp128", "mlp256", "mlp512", "mlp1024", "mlp2048", "mlp4096", "cnn8", "cnn16", "cnn32", "cnn64", "cnn128"] {
        let w = name;
        let vp = d.join(format!("{w}.vec.json"));
        if !vp.exists() { continue; }
        let m = Model::parse(&std::fs::read(d.join(format!("{w}.r2q"))).unwrap()).unwrap();
        let v: Vec<serde_json::Value> = serde_json::from_slice(&std::fs::read(vp).unwrap()).unwrap();
        for t in v {
            let x: Vec<i8> = t["x"].as_array().unwrap().iter().map(|e| e.as_i64().unwrap() as i8).collect();
            let y: Vec<i8> = t["y"].as_array().unwrap().iter().map(|e| e.as_i64().unwrap() as i8).collect();
            assert_eq!(m.infer(&x).unwrap(), y, "width {w}");
            checked += 1;
        }
    }
    if d.exists() {
        assert!(checked >= 3);
    }
}
