use anyhow::{anyhow, Result};
use r2_agent::agent::{Agent, Bundle};
use r2_agent::nn::*;
use r2_agent::wasmhost::*;
use std::path::PathBuf;
use std::sync::Arc;

fn arg(a: &[String], k: &str, d: &str) -> String {
    a.iter().position(|x| x == k).and_then(|i| a.get(i + 1)).cloned().unwrap_or_else(|| d.to_string())
}
fn args(a: &[String], k: &str) -> Vec<String> {
    a.iter().enumerate().filter(|(_, x)| *x == k).filter_map(|(i, _)| a.get(i + 1).cloned()).collect()
}
fn pct(v: &mut Vec<f64>, p: f64) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[((v.len() as f64 - 1.0) * p).round() as usize]
}

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let ee = |e: wasmtime::Error| anyhow!("{e}");
    match a.get(1).map(|s| s.as_str()) {
        Some("serve") => {
            // r2-agent serve --dir D --listen ADDR --bundle F --board NAME [--worker kind=addr]... [--no-native]
            let bundle: Bundle = serde_json::from_slice(&std::fs::read(arg(&a, "--bundle", "bundle.json"))?)?;
            let workers: Vec<(String, String)> = args(&a, "--worker").iter().filter_map(|w| w.split_once('=').map(|(k, v)| (k.to_string(), v.to_string()))).collect();
            let ag = Agent::new(&PathBuf::from(arg(&a, "--dir", "r2-state")), bundle, workers, &arg(&a, "--board", "unknown"), !a.iter().any(|x| x == "--no-native"))?;
            ag.serve(&arg(&a, "--listen", "0.0.0.0:7000"))
        }
        Some("identity") => {
            let id = r2_core::ident::Identity::load_or_create(&PathBuf::from(arg(&a, "--dir", "r2-state")).join("ident"), "r2-agent")?;
            println!("{} {}", id.id(), hex::encode(id.cert_sha()));
            Ok(())
        }
        Some("bench-local") => {
            let models = PathBuf::from(arg(&a, "--models", "models"));
            let name = arg(&a, "--model", "mlp256");
            let n: usize = arg(&a, "--n", "2000").parse()?;
            let be: Arc<dyn Backend> = match arg(&a, "--backend", "r2q").as_str() {
                "r2q" => Arc::new(CpuBackend { models: Arc::new(ModelDir::new(&models)) }),
                s if s.starts_with("worker:") => Arc::new(WorkerBackend::new(&s[7..])),
                s => anyhow::bail!("backend {s}"),
            };
            let rt = Runtime::new().map_err(ee)?;
            let wasm = std::fs::read(arg(&a, "--wasm", "g-nn.wasm"))?;
            let app = rt.load(&wasm, BindingCell::new(be), vec![("R2_MODEL".into(), name.clone())], Some(models.clone())).map_err(ee)?;
            let mut s = app.session(&rt).map_err(ee)?;
            anyhow::ensure!(s.health().map_err(ee)?, "health failed");
            for i in 0..200 { s.handle(i).map_err(ee)?; }
            let (mut wall, mut nn, mut svc) = (vec![], vec![], vec![]);
            let mut sum = 0u64;
            for i in 0..n as u32 {
                let (c, t, w) = s.handle(i).map_err(ee)?;
                anyhow::ensure!(c != 0, "error result");
                sum = sum.wrapping_add(c as u64);
                wall.push(w as f64 / 1e3);
                nn.push(t.nn_ns as f64 / 1e3);
                svc.push(t.service_us as f64);
            }
            println!(
                "{{\"model\":\"{}\",\"n\":{},\"wall_us_p50\":{:.1},\"wall_us_p99\":{:.1},\"nn_us_p50\":{:.1},\"svc_us_p50\":{:.1},\"check\":{}}}",
                name, n, pct(&mut wall, 0.5), pct(&mut wall, 0.99), pct(&mut nn, 0.5), pct(&mut svc, 0.5), sum
            );
            Ok(())
        }
        _ => anyhow::bail!("usage: r2-agent serve|identity|bench-local ..."),
    }
}
