//! RETROSPECT-X operator: level-triggered reconciliation of Application custom resources onto the enrolled boards.
use anyhow::{anyhow, Result};
use kube::api::{Api, Patch, PatchParams};
use kube::{Client, CustomResource, CustomResourceExt, ResourceExt};
use r2_core::proto::*;
use r2_ctl::ctl::*;
use r2_ctl::exp::tables;
use r2_ctl::placement::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(CustomResource, Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[kube(group = "retrospect.prosodiac.io", version = "v1alpha1", kind = "Application", namespaced, status = "AppStatus", shortname = "rapp")]
#[serde(rename_all = "camelCase")]
pub struct AppSpec {
    /// logical model name (mlp256 ... mlp4096)
    pub model: String,
    pub rate_hz: f64,
    /// p99 latency objective in milliseconds
    pub slo_ms: f64,
    /// device whose sensors feed the function (where the Wasm module runs)
    pub home: String,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AppStatus {
    pub phase: String,
    pub binding: String,
    pub predicted_p99_ms: f64,
    pub observed_p99_ms: f64,
    pub message: String,
}

#[derive(CustomResource, Deserialize, Serialize, Clone, Debug, JsonSchema)]
#[kube(group = "retrospect.prosodiac.io", version = "v1alpha1", kind = "Device", namespaced, status = "DeviceStatus", shortname = "rdev")]
pub struct DeviceSpec {
    pub address: String,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DeviceStatus {
    pub id: String,
    pub isa: String,
    pub board: String,
    pub backends: Vec<String>,
    pub cores: u32,
    pub mem_mb: u64,
    pub attested: bool,
}

fn arg(a: &[String], k: &str, d: &str) -> String {
    a.iter().position(|x| x == k).and_then(|i| a.get(i + 1)).cloned().unwrap_or_else(|| d.to_string())
}

#[tokio::main]
async fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().collect();
    if a.get(1).map(|s| s.as_str()) == Some("crd") {
        println!("{}", serde_json::to_string_pretty(&Application::crd())?);
        println!("---");
        println!("{}", serde_json::to_string_pretty(&Device::crd())?);
        return Ok(());
    }
    let ns = arg(&a, "--namespace", "default");
    let ctl = std::sync::Arc::new(Ctl::open(&PathBuf::from(arg(&a, "--state", ".run/ctl")))?);
    let wasm = std::fs::read(arg(&a, "--wasm", "guests/wasm/g-nn.wasm"))?;
    let profile = arg(&a, "--profile", "data/profile.jsonl");
    let period: u64 = arg(&a, "--period", "3").parse()?;
    let client = Client::try_default().await?;
    let apps: Api<Application> = Api::namespaced(client.clone(), &ns);
    let devs: Api<Device> = Api::namespaced(client.clone(), &ns);
    let pp = PatchParams::apply("r2-operator").force();
    let (mut t, be) = tables(&ctl, &profile);
    let mut last_rtt = std::time::Instant::now() - Duration::from_secs(3600);
    let mut deployed: HashMap<String, (String, Binding)> = HashMap::new(); // CR name -> (home, binding)
    eprintln!("operator up: namespace={ns}, nodes={:?}", t.nodes);
    loop {
        // Device resources mirror the enrolled inventory
        let inv = ctl.devs.lock().unwrap().clone();
        for d in &inv {
            let Some(e) = &d.enrolled else { continue };
            let dev = Device::new(&d.name, DeviceSpec { address: d.addr.clone() });
            let _ = devs.patch(&d.name, &pp, &Patch::Apply(&serde_json::json!({"apiVersion": "retrospect.prosodiac.io/v1alpha1", "kind": "Device", "metadata": {"name": d.name}, "spec": dev.spec}))).await;
            let att = ctl.attest(&d.name).is_ok();
            let st = DeviceStatus { id: e.id.clone(), isa: e.caps.isa.clone(), board: e.caps.board.clone(), backends: e.caps.backends.clone(), cores: e.caps.cores, mem_mb: e.caps.mem_mb, attested: att };
            if let Err(e) = devs.patch_status(&d.name, &PatchParams::default(), &Patch::Merge(&serde_json::json!({"status": st}))).await { eprintln!("device status {}: {e}", d.name); }
        }
        if last_rtt.elapsed() > Duration::from_secs(30) {
            r2_ctl::exp::refresh_rtt(&ctl, &mut t, 40);
            last_rtt = std::time::Instant::now();
        }
        let list = apps.list(&Default::default()).await?;
        let reqs: Vec<(String, AppReq)> = list
            .items
            .iter()
            .filter(|c| t.nodes.contains(&c.spec.home))
            .map(|c| (c.name_any(), AppReq { id: c.name_any(), home: c.spec.home.clone(), model: c.spec.model.clone(), rate_hz: c.spec.rate_hz, slo_ms: c.spec.slo_ms }))
            .collect();
        let areqs: Vec<AppReq> = reqs.iter().map(|r| r.1.clone()).collect();
        let mut asg = if areqs.is_empty() { vec![] } else { plan(&t, &areqs, &be, Variant::Full) };
        // hysteresis: keep the deployed bindings unless the new plan is clearly better under the current profiles
        if !asg.is_empty() && reqs.iter().all(|r| deployed.contains_key(&r.0)) {
            let cur: Vec<Binding> = reqs.iter().map(|r| deployed[&r.0].1.clone()).collect();
            let (oc, on) = (objective(&predict(&t, &areqs, &cur, Variant::Full), &areqs), objective(&predict(&t, &areqs, &asg, Variant::Full), &areqs));
            if !(on.0 > oc.0 || (on.0 == oc.0 && on.1 < 0.9 * oc.1)) {
                asg = cur;
            }
        }
        let pred = if areqs.is_empty() { vec![] } else { predict(&t, &areqs, &asg, Variant::Full) };
        for (i, (name, rq)) in reqs.iter().enumerate() {
            let want = asg[i].clone();
            let res: Result<()> = (|| {
                match deployed.get(name) {
                    Some((_, b)) if *b == want => {}
                    Some(_) => ctl.set_binding(&rq.home, name, want.clone())?,
                    None => {
                        let m = Manifest {
                            app: name.clone(),
                            seq: now_ms(),
                            wasm: Some(ctl.put_blob(&rq.home, &wasm)?),
                            models: vec![ctl.model_entry(&rq.home, Path::new("models/out"), &rq.model, false, false)?],
                            env: r2_ctl::exp::env_for(&rq.model),
                            binding: want.clone(),
                            slo_ms: rq.slo_ms,
                            agent: None,
                        };
                        let d = ctl.deploy(&rq.home, &m, Fault::None)?;
                        if !d.ok {
                            return Err(anyhow!(d.detail));
                        }
                        // the function receives requests at its declared rate (stands in for the sensor)
                        ctl.rpc(&rq.home, &Req::RunStart(RunSpec { app: name.clone(), rate_hz: rq.rate_hz, duration_s: 3600.0, warmup_s: 0.0, seed: 1, concurrency: 4, fresh: false }))?;
                    }
                }
                Ok(())
            })();
            let (phase, msg) = match &res {
                Ok(_) => {
                    deployed.insert(name.clone(), (rq.home.clone(), want.clone()));
                    ("Deployed", String::new())
                }
                Err(e) => ("Failed", format!("{e:#}")),
            };
            let live = match ctl.rpc(&rq.home, &Req::Stats { app: name.clone() }) {
                Ok(Resp::Stats(s)) => s.p99_us as f64 / 1e3,
                _ => 0.0,
            };
            let st = AppStatus { phase: phase.into(), binding: Tables::spec(&want), predicted_p99_ms: if pred[i].is_finite() { pred[i] } else { -1.0 }, observed_p99_ms: live, message: msg };
            if let Err(e) = apps.patch_status(name, &PatchParams::default(), &Patch::Merge(&serde_json::json!({"status": st}))).await { eprintln!("app status {name}: {e}"); }
        }
        // garbage-collect functions whose resource was deleted
        let alive: Vec<String> = reqs.iter().map(|r| r.0.clone()).collect();
        let gone: Vec<String> = deployed.keys().filter(|k| !alive.contains(k)).cloned().collect();
        for g in gone {
            if let Some((home, _)) = deployed.remove(&g) {
                let _ = ctl.rpc(&home, &Req::Remove { app: g });
            }
        }
        tokio::time::sleep(Duration::from_secs(period)).await;
    }
}
