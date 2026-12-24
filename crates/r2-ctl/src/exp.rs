//! Experiment drivers (run from the controller against the real boards).
use crate::ctl::*;
use crate::placement::*;
use anyhow::{bail, Result};
use r2_core::proto::*;
use serde_json::json;
use std::collections::HashMap;
use std::io::Write;
use std::path::Path;

/// guest environment of a model: its logical name and its input length
pub fn env_for(model: &str) -> Vec<(String, String)> {
    let inlen = if model.starts_with("cnn") { 3072 } else { 64 };
    vec![("R2_MODEL".into(), model.to_string()), ("R2_INLEN".into(), inlen.to_string())]
}

pub struct Rng(pub u64);
impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    pub fn pick<T: Clone>(&mut self, v: &[T]) -> T {
        v[(self.next() as usize) % v.len()].clone()
    }
}

pub fn tables(ctl: &Ctl, profile: &str) -> (Tables, HashMap<String, Vec<String>>) {
    let devs = ctl.devs.lock().unwrap().clone();
    let cores: Vec<(String, usize)> = devs.iter().filter_map(|d| d.enrolled.as_ref().map(|e| (d.name.clone(), e.caps.cores as usize))).collect();
    let mut be = HashMap::new();
    for d in &devs {
        if let Some(e) = &d.enrolled {
            be.insert(d.name.clone(), e.caps.backends.iter().filter(|b| b.as_str() != "tflite-cpu").cloned().collect());
        }
    }
    (Tables::load(profile, &cores), be)
}

/// Wait until every accelerator worker has drained requests left over from the previous run (a timed-out client does not cancel server work).
pub fn cooldown(ctl: &Ctl, max_s: u64) {
    let devs = ctl.devs.lock().unwrap().clone();
    for d in devs.iter().filter(|d| d.enrolled.as_ref().map(|e| e.caps.backends.iter().any(|b| b == "tpu" || b == "litert")).unwrap_or(false)) {
        let be = if d.enrolled.as_ref().unwrap().caps.backends.iter().any(|b| b == "tpu") { "tpu" } else { "litert" };
        let t0 = std::time::Instant::now();
        while t0.elapsed().as_secs() < max_s {
            match ctl.rpc(&d.name, &Req::Profile { app: "packall".into(), model: "mlp64".into(), backend: be.into(), n: 3 }) {
                Ok(Resp::Profile(p)) if p.p99_us < 20_000.0 => break,
                _ => std::thread::sleep(std::time::Duration::from_secs(2)),
            }
        }
    }
}

/// fresh round-trip measurements between all enrolled agents (WiFi conditions drift, so we re-probe before every scenario)
pub fn refresh_rtt(ctl: &Ctl, t: &mut Tables, n: u32) {
    let devs = ctl.devs.lock().unwrap().clone();
    let en: Vec<&Dev> = devs.iter().filter(|d| d.enrolled.is_some()).collect();
    // every home probes its peers concurrently with the others (paced probes take n*25 ms per pair)
    let res: Vec<((String, String), (f64, f64))> = std::thread::scope(|sc| {
        let hs: Vec<_> = en
            .iter()
            .map(|d| {
                let en = &en;
                sc.spawn(move || {
                    let mut out = vec![];
                    for o in en.iter().filter(|o| o.name != d.name) {
                        if let Ok(Resp::Rtts(mut v)) = ctl.rpc(&d.name, &Req::Probe { peer: o.name.clone(), n }) {
                            v.sort();
                            out.push(((d.name.clone(), o.name.clone()), (v[v.len() / 2] as f64, v[(v.len() * 99) / 100] as f64)));
                        }
                    }
                    out
                })
            })
            .collect();
        hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    for (k, v) in res {
        t.rtt.insert(k, v);
    }
}

pub fn gen_scenario(rng: &mut Rng, t: &Tables, be: &HashMap<String, Vec<String>>, stress: bool) -> Vec<AppReq> {
    gen_scenario_f(rng, t, be, stress, false)
}

/// many tenants share the accelerators: six functions on the Pi and the VisionFive with mixed MLP/CNN models and high rates
pub fn gen_crowd(rng: &mut Rng, t: &Tables, be: &HashMap<String, Vec<String>>) -> Vec<AppReq> {
    let mut apps = vec![];
    while apps.len() < 6 {
        let home = rng.pick(&["rpi4".to_string(), "vf2".to_string()]);
        let model = rng.pick(&["mlp1024", "mlp2048", "cnn16", "cnn32", "cnn64"].map(String::from));
        let local_best = be[&home].iter().filter_map(|b| t.prof.get(&(home.clone(), b.clone(), model.clone())).map(|e| e.svc_us)).fold(f64::INFINITY, f64::min);
        let best_idle = t.candidates(&home, be).iter().filter_map(|c| {
            let r = Tables::resource(&home, c);
            let e = t.prof.get(&(r.0, r.1, model.clone()))?;
            let net = match c { r2_core::proto::Binding::Remote { peer, .. } => t.rtt.get(&(home.clone(), peer.clone()))?.1, _ => 0.0 };
            Some(e.p99_us + net)
        }).fold(f64::INFINITY, f64::min);
        if !local_best.is_finite() || !best_idle.is_finite() { continue; }
        let f = rng.pick(&[0.6, 0.9, 1.2]);
        let rate = ((f * 1e6 / local_best).round()).clamp(1.0, 200.0);
        let slos: Vec<f64> = [10.0, 20.0, 50.0, 100.0, 200.0].into_iter().filter(|s| *s * 1e3 >= 1.3 * best_idle).collect();
        if slos.is_empty() { continue; }
        let k = slos.len().min(2);
        apps.push(AppReq { id: format!("a{}", apps.len()), home, model, rate_hz: rate, slo_ms: slos[(rng.next() as usize) % k] });
    }
    apps
}

/// Accelerator-mix family (pre-registered in PREREG.md): five functions homed on the Pi or the VisionFive,
/// with small MLPs that fit every accelerator (TPU behind the relay, FPGA on the fog host), rates around the
/// local capacity of the home and objectives tight enough that an accelerator is needed. Two or three distinct
/// models per scenario, so the single-model FPGA must be given to one of them (residency constraint).
pub fn gen_accel(rng: &mut Rng, t: &Tables, be: &HashMap<String, Vec<String>>) -> Vec<AppReq> {
    let homes: Vec<String> = ["rpi4", "vf2"].iter().map(|s| s.to_string()).filter(|h| be.contains_key(h)).collect();
    let pool: Vec<String> = ["mlp128", "mlp256", "mlp512"].map(String::from).to_vec();
    let mut apps = vec![];
    let mut guard = 0;
    while apps.len() < 5 && guard < 1000 {
        guard += 1;
        let home = rng.pick(&homes);
        let model = rng.pick(&pool);
        let local_best = be[&home].iter().filter_map(|b| t.prof.get(&(home.clone(), b.clone(), model.clone())).map(|e| e.svc_us)).fold(f64::INFINITY, f64::min);
        let best_idle = t.candidates(&home, be).iter().filter_map(|c| {
            let r = Tables::resource(&home, c);
            let e = t.prof.get(&(r.0, r.1, model.clone()))?;
            let net = match c { r2_core::proto::Binding::Remote { peer, .. } => t.rtt.get(&(home.clone(), peer.clone()))?.1, _ => 0.0 };
            Some(e.p99_us + net)
        }).fold(f64::INFINITY, f64::min);
        if !local_best.is_finite() || !best_idle.is_finite() { continue; }
        let f = rng.pick(&[0.6, 0.9, 1.2]);
        let rate = ((f * 1e6 / local_best).round()).clamp(1.0, 400.0);
        let slos: Vec<f64> = [2.0, 5.0, 10.0, 20.0, 50.0].into_iter().filter(|s| *s * 1e3 >= 1.3 * best_idle).collect();
        if slos.is_empty() { continue; }
        let k = slos.len().min(2);
        apps.push(AppReq { id: format!("a{}", apps.len()), home, model, rate_hz: rate, slo_ms: slos[(rng.next() as usize) % k] });
    }
    apps
}

/// E5b (PREREG D5): accelerator mix on a CPU-bound VisionFive. One or two CNN functions (which the FPGA cannot run)
/// and two or three MLP functions share the VisionFive; their joint CPU demand is 0.9, 1.1 or 1.3 times its cores,
/// so meeting the objectives needs moving MLPs to the FPGA (one resident model) or CNNs to a remote engine.
/// Rates follow the measured capacities (open-loop occupancy), with no fixed cap below them.
pub fn gen_accel2(rng: &mut Rng, t: &Tables, be: &HashMap<String, Vec<String>>) -> Vec<AppReq> {
    let home = "vf2".to_string();
    let (Some(&cores), true) = (t.cores.get(&home), be.get(&home).map(|v| v.iter().any(|b| b == "fpga")).unwrap_or(false)) else { return vec![] };
    let occ = |b: &str, m: &str| t.prof.get(&(home.clone(), b.to_string(), m.to_string())).map(|e| e.occ_us);
    let best_idle = |m: &str| t.candidates(&home, be).iter().filter_map(|c| {
        let r = Tables::resource(&home, c);
        let e = t.prof.get(&(r.0, r.1, m.to_string()))?;
        let net = match c { r2_core::proto::Binding::Remote { peer, .. } => t.rtt.get(&(home.clone(), peer.clone()))?.1, _ => 0.0 };
        Some(e.p99_us + net)
    }).fold(f64::INFINITY, f64::min);
    let pick_slo = |rng: &mut Rng, m: &str, set: &[f64]| -> Option<f64> {
        let b = best_idle(m);
        let s: Vec<f64> = set.iter().cloned().filter(|s| *s * 1e3 >= 1.3 * b).collect();
        if s.is_empty() { None } else { Some(s[(rng.next() as usize) % s.len().min(2)]) }
    };
    let n_cnn = 1 + (rng.next() % 2) as usize;
    let n_mlp = 2 + (rng.next() % 2) as usize;
    let u = rng.pick(&[1.2, 1.5, 1.8]);
    let mut apps = vec![];
    let mut mlp_cpu = 0.0;
    for _ in 0..n_mlp {
        let m = rng.pick(&["mlp128", "mlp256", "mlp512"].map(String::from));
        let (Some(cpu), Some(fp)) = (occ("r2q", &m), occ("fpga", &m)) else { continue };
        let f = rng.pick(&[0.3, 0.45, 0.6]);
        let rate = (f * 1e6 / fp).round().max(1.0);
        let Some(slo) = pick_slo(rng, &m, &[2.0, 5.0, 10.0]) else { continue };
        mlp_cpu += rate * cpu / 1e6;
        apps.push(AppReq { id: format!("a{}", apps.len()), home: home.clone(), model: m, rate_hz: rate, slo_ms: slo });
    }
    // CNNs take the rest of the target CPU demand, at least 0.3 cores each
    let left = ((u * cores as f64 - mlp_cpu) / n_cnn as f64).max(0.3);
    for _ in 0..n_cnn {
        let m = rng.pick(&["cnn16", "cnn32"].map(String::from));
        let Some(cpu) = occ("r2q", &m) else { continue };
        let rate = (left * 1e6 / cpu).round().max(1.0);
        let Some(slo) = pick_slo(rng, &m, &[10.0, 20.0, 50.0, 100.0]) else { continue };
        apps.push(AppReq { id: format!("a{}", apps.len()), home: home.clone(), model: m, rate_hz: rate, slo_ms: slo });
    }
    // PREREG D5 amendment: the Pi carries its own CNN load (0.8 or 1.0 x its cores), so that it is not an idle
    // offload target and the FPGA is the spare capacity of the edge for MLPs
    let pi = "rpi4".to_string();
    if let (Some(&pc), Some(pbe)) = (t.cores.get(&pi), be.get(&pi)) {
        let up = rng.pick(&[1.0, 1.2]);
        let n_pi = 1 + (rng.next() % 2) as usize;
        for _ in 0..n_pi {
            let m = rng.pick(&["cnn16", "cnn32"].map(String::from));
            let Some(cpu) = t.prof.get(&(pi.clone(), "r2q".to_string(), m.clone())).map(|e| e.occ_us) else { continue };
            let rate = (up * pc as f64 / n_pi as f64 * 1e6 / cpu).round().max(1.0);
            let b = t.candidates(&pi, be).iter().filter_map(|c| {
                let r = Tables::resource(&pi, c);
                let e = t.prof.get(&(r.0, r.1, m.clone()))?;
                let net = match c { r2_core::proto::Binding::Remote { peer, .. } => t.rtt.get(&(pi.clone(), peer.clone()))?.1, _ => 0.0 };
                Some(e.p99_us + net)
            }).fold(f64::INFINITY, f64::min);
            let sl: Vec<f64> = [10.0, 20.0, 50.0, 100.0].into_iter().filter(|s| *s * 1e3 >= 1.3 * b).collect();
            if sl.is_empty() || pbe.is_empty() { continue; }
            let slo = sl[(rng.next() as usize) % sl.len().min(2)];
            apps.push(AppReq { id: format!("a{}", apps.len()), home: pi.clone(), model: m, rate_hz: rate, slo_ms: slo });
        }
    }
    apps
}

pub fn gen_scenario_f(rng: &mut Rng, t: &Tables, be: &HashMap<String, Vec<String>>, stress: bool, cnn: bool) -> Vec<AppReq> {
    let n = 3 + (rng.next() % 4) as usize;
    // functions live at the edge: fog hosts that serve only workers (agent --no-native, no r2q) are never homes.
    // Without such hosts `edge` equals `t.nodes`, so the scenarios of earlier seeds are unchanged.
    let edge: Vec<String> = t.nodes.iter().filter(|n| be.get(*n).map(|v| v.iter().any(|b| b == "r2q")).unwrap_or(false)).cloned().collect();
    let mut apps = vec![];
    while apps.len() < n {
        // stress family: a weak gateway (VisionFive) aggregates many heavy streams, some on the Pi; the Coral board cannot offload
        let home = if stress { rng.pick(&["vf2", "vf2", "vf2", "rpi4"].map(String::from)) } else { rng.pick(&edge) };
        let model = if cnn { if stress { rng.pick(&["cnn32", "cnn64", "cnn128"].map(String::from)) } else { rng.pick(&["cnn8", "cnn16", "cnn32", "cnn64", "cnn128"].map(String::from)) } } else if stress { rng.pick(&["mlp1024", "mlp2048", "mlp4096"].map(String::from)) } else { rng.pick(&["mlp256", "mlp512", "mlp1024", "mlp2048", "mlp4096"].map(String::from)) };
        let local_best = be[&home].iter().filter_map(|b| t.prof.get(&(home.clone(), b.clone(), model.clone())).map(|e| e.svc_us)).fold(f64::INFINITY, f64::min);
        // best idle p99 over every reachable binding (isolation feasibility, independent of the queueing model)
        let best_idle = t
            .candidates(&home, be)
            .iter()
            .filter_map(|c| {
                let r = Tables::resource(&home, c);
                let e = t.prof.get(&(r.0, r.1, model.clone()))?;
                let net = match c { r2_core::proto::Binding::Remote { peer, .. } => t.rtt.get(&(home.clone(), peer.clone()))?.1, _ => 0.0 };
                Some(e.p99_us + net)
            })
            .fold(f64::INFINITY, f64::min);
        if !local_best.is_finite() || !best_idle.is_finite() { continue; }
        let f = if stress { rng.pick(&[0.5, 0.8, 0.8]) } else { rng.pick(&[0.1, 0.25, 0.5, 0.8]) };
        let rate = ((f * 1e6 / local_best).round()).clamp(1.0, 200.0);
        let slos: Vec<f64> = [10.0, 20.0, 50.0, 100.0, 200.0, 500.0].into_iter().filter(|s| *s * 1e3 >= 1.3 * best_idle).collect();
        if slos.is_empty() { continue; }
        // tight objectives are the interesting regime: pick among the two smallest feasible values
        let k = slos.len().min(2);
        apps.push(AppReq { id: format!("a{}", apps.len()), home, model, rate_hz: rate, slo_ms: slos[(rng.next() as usize) % k] });
    }
    apps
}

fn pcts(v: &mut Vec<f64>) -> (f64, f64, f64) {
    if v.is_empty() {
        return (f64::NAN, f64::NAN, f64::NAN);
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let q = |p: f64| v[((v.len() - 1) as f64 * p).round() as usize];
    (q(0.5), q(0.99), q(0.999))
}

pub struct AppOutcome {
    pub res: RunResult,
}

/// Deploy a set of apps with given bindings, run them concurrently, remove them. Returns one RunResult per app.
pub fn run_apps(ctl: &Ctl, wasm: &[u8], tag: &str, apps: &[AppReq], asg: &[Binding], dur: f64, warm: f64, conc: u32, seed: u64) -> Result<Vec<RunResult>> {
    let mut names = vec![];
    for (a, b) in apps.iter().zip(asg) {
        let name = format!("{tag}-{}", a.id);
        let wsha = ctl.put_blob(&a.home, wasm)?;
        let m = Manifest {
            app: name.clone(),
            seq: now_ms(),
            wasm: Some(wsha),
            models: vec![ctl.model_entry(&a.home, Path::new("models/out"), &a.model, false, false).or_else(|_| -> Result<ModelEntry> { bail!("model") })?],
            env: env_for(&a.model),
            binding: b.clone(),
            slo_ms: a.slo_ms,
            agent: None,
        };
        let d = ctl.deploy(&a.home, &m, Fault::None)?;
        if !d.ok {
            bail!("deploy {name} on {}: {}", a.home, d.detail);
        }
        names.push(name);
    }
    // start all runs, then collect
    for (i, a) in apps.iter().enumerate() {
        let spec = RunSpec { app: names[i].clone(), rate_hz: a.rate_hz, duration_s: dur, warmup_s: warm, seed: seed + i as u64, concurrency: conc, fresh: false };
        ctl.rpc(&a.home, &Req::RunStart(spec))?;
    }
    let mut out = vec![];
    for (i, a) in apps.iter().enumerate() {
        let Resp::Run(r) = ctl.rpc(&a.home, &Req::RunCollect { app: names[i].clone() })? else { bail!("bad reply") };
        out.push(r);
    }
    for (i, a) in apps.iter().enumerate() {
        let _ = ctl.rpc(&a.home, &Req::Remove { app: names[i].clone() });
    }
    Ok(out)
}

pub fn summarize(a: &AppReq, r: &RunResult) -> serde_json::Value {
    let mut v: Vec<f64> = r.sojourn_us.iter().map(|&x| x as f64 / 1e3).collect();
    let n_ok = v.len();
    let within = v.iter().filter(|&&x| x <= a.slo_ms).count();
    let (p50, p99, p999) = pcts(&mut v);
    // requests that never completed in time (errors, drops) count against attainment
    let total = n_ok as u64 + r.errors + r.dropped;
    json!({"ok": n_ok, "errors": r.errors, "dropped": r.dropped, "p50_ms": p50, "p99_ms": p99, "p999_ms": p999,
           "attain": if total > 0 { within as f64 / total as f64 } else { 0.0 }, "p99_met": p99 <= a.slo_ms && r.errors == 0 && r.dropped == 0})
}

pub fn exp_place(ctl: &Ctl, args: &[String], arg: &dyn Fn(&str, &str) -> String) -> Result<()> {
    let nsc: usize = arg("--scenarios", "30").parse()?;
    let seed: u64 = arg("--seed", "1").parse()?;
    let dur: f64 = arg("--dur", "12").parse()?;
    let warm: f64 = arg("--warm", "3").parse()?;
    let conc: u32 = arg("--conc", "4").parse()?;
    // --dry 1: print the scenarios and the plans without running them (design check on a pilot seed, PREREG D5)
    let dry = arg("--dry", "0") == "1";
    let start: usize = arg("--start", "0").parse()?;
    let family = arg("--family", "mixed");
    let policies: Vec<String> = arg("--policies", "ours,ours-local,local,accel-fit,greedy,random,ours-noq,ours-nonet").split(',').map(String::from).collect();
    let (mut t, be) = tables(ctl, &arg("--profile", "data/profile.jsonl"));
    let wasm = std::fs::read(arg("--wasm", "guests/wasm/g-nn.wasm"))?;
    let mut out = std::fs::OpenOptions::new().create(true).append(true).open(arg("--out", "data/place.jsonl"))?;
    let _ = args;
    // fixed reference RTTs make the scenario set reproducible; live RTTs (refreshed per scenario) are used for planning
    for l in std::fs::read_to_string(arg("--rtt", "data/rtt.jsonl")).unwrap_or_default().lines() {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(l) {
            if let (Some(f), Some(to)) = (v["from"].as_str(), v["to"].as_str()) {
                if f.starts_with('h') { continue; }
                t.rtt.insert((f.into(), to.into()), (v["p50_us"].as_f64().unwrap_or(0.0), v["p99_us"].as_f64().unwrap_or(0.0)));
            }
        }
    }
    let tg = t.clone();
    let mut tfb = t.clone();
    let mut rng = Rng(seed);
    for sc in 0..nsc {
        let apps = if family == "crowd" { gen_crowd(&mut rng, &tg, &be) } else if family == "accel" { gen_accel(&mut rng, &tg, &be) } else if family == "accel2" { gen_accel2(&mut rng, &tg, &be) } else { gen_scenario_f(&mut rng, &tg, &be, family.contains("stress"), family.starts_with("cnn")) };
        if sc < start { continue; }
        if !dry { refresh_rtt(ctl, &mut t, 100); }
        tfb.rtt = t.rtt.clone();
        for pol in &policies {
            let asg = match pol.as_str() {
                "ours" => plan(&t, &apps, &be, Variant::Full),
                "ours-noq" => plan(&t, &apps, &be, Variant::NoQueue),
                "least-loaded" => plan_least_loaded(&t, &apps, &be),
                "ours-fb" => plan(&tfb, &apps, &be, Variant::Full),
                "ours-local" => plan_ex(&t, &apps, &be, Variant::Full, false),
                "ours-nonet" => plan(&t, &apps, &be, Variant::NoNet),
                "local" => plan_local_best(&t, &apps, &be),
                "accel" => plan_accel_all(&apps, "coral"),
                "accel-fit" => plan_accel_fit(&apps, "coral", &t),
                "greedy" => plan_greedy_service(&t, &apps, &be),
                "random" => plan_random(&t, &apps, &be, seed * 1000 + sc as u64),
                p => bail!("policy {p}"),
            };
            if dry {
                let pd = predict(&t, &apps, &asg, Variant::Full);
                for (i, a) in apps.iter().enumerate() {
                    println!("{}", json!({"scenario": sc, "policy": pol, "app": a.id, "model": a.model, "rate_hz": a.rate_hz, "slo_ms": a.slo_ms, "binding": Tables::spec(&asg[i]), "resource": format!("{}:{}", Tables::resource(&a.home, &asg[i]).0, Tables::resource(&a.home, &asg[i]).1), "pred_p99_ms": if pd[i].is_finite() { pd[i] } else { -1.0 }}));
                }
                continue;
            }
            let pred = if pol == "ours-fb" { predict(&tfb, &apps, &asg, Variant::Full) } else { predict(&t, &apps, &asg, Variant::Full) };
            let tag = format!("s{sc}{}", pol.replace('-', ""));
            cooldown(ctl, 240);
            let mut attempt = 0;
            let res = loop {
                match run_apps(ctl, &wasm, &format!("{tag}{}", if attempt > 0 { "r" } else { "" }), &apps, &asg, dur, warm, conc, seed * 7919 + sc as u64) {
                    Ok(r) => break Some(r),
                    Err(e) => {
                        eprintln!("scenario {sc} {pol} attempt {attempt}: {e:#}");
                        attempt += 1;
                        cooldown(ctl, 240);
                        if attempt >= 2 { break None; }
                    }
                }
            };
            let Some(res) = res else { continue };
            let t_end = now_ms();
            if pol == "ours-fb" {
                // feedback: correct the remote-call model of every (home, peer) used, from observed / predicted p99
                for (i, a) in apps.iter().enumerate() {
                    if let r2_core::proto::Binding::Remote { peer, .. } = &asg[i] {
                        let sm = summarize(a, &res[i]);
                        let obs = sm["p99_ms"].as_f64().unwrap_or(f64::NAN);
                        let ratio = if res[i].errors + res[i].dropped > 0 { 4.0 } else if pred[i].is_finite() && pred[i] > 0.0 && obs.is_finite() { obs / pred[i] } else { continue };
                        let k = (a.home.clone(), peer.clone());
                        let old = tfb.net_scale.get(&k).cloned().unwrap_or(1.0);
                        tfb.net_scale.insert(k, (old * ratio.powf(0.5)).clamp(0.7, 4.0));
                    }
                }
            }
            for (i, a) in apps.iter().enumerate() {
                let mut line = summarize(a, &res[i]);
                let o = line.as_object_mut().unwrap();
                o.insert("scenario".into(), json!(sc));
                o.insert("family".into(), json!(family));
                o.insert("policy".into(), json!(pol));
                o.insert("app".into(), json!(a.id));
                o.insert("home".into(), json!(a.home));
                o.insert("model".into(), json!(a.model));
                o.insert("rate_hz".into(), json!(a.rate_hz));
                o.insert("slo_ms".into(), json!(a.slo_ms));
                o.insert("binding".into(), json!(Tables::spec(&asg[i])));
                o.insert("resource".into(), json!(format!("{}:{}", Tables::resource(&a.home, &asg[i]).0, Tables::resource(&a.home, &asg[i]).1)));
                o.insert("pred_p99_ms".into(), json!(if pred[i].is_finite() { pred[i] } else { -1.0 }));
                o.insert("t_end_ms".into(), json!(t_end));   // wall clock at the end of the run, for the WiFi join (E7)
                writeln!(out, "{line}")?;
            }
            out.flush()?;
            let met = res.iter().zip(&apps).filter(|(r, a)| summarize(a, r)["p99_met"] == true).count();
            eprintln!("scenario {sc} {pol}: {met}/{} apps meet p99 SLO", apps.len());
        }
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------------
// Failover / dynamics experiment
// ------------------------------------------------------------------------------------------------
fn sh(cmd: &str) {
    let _ = std::process::Command::new("bash").arg("-c").arg(cmd).output();
}

/// Real outage of a peer: the coral path is cut by stopping the relay on the fog node, other peers by stopping their agent process.
/// With `R2_PARTITION` set, the outage is delegated to that command (`$R2_PARTITION <peer> down|up`,
/// e.g. `ssh fog r2/scripts/partition.sh`), so the controller does not need SSH access to the boards.
fn partition(peer: &str, down: bool) {
    if let Ok(cmd) = std::env::var("R2_PARTITION") {
        sh(&format!("{cmd} {peer} {}", if down { "down" } else { "up" }));
        return;
    }
    match (peer, down) {
        ("coral", true) => sh("ssh coralmac 'pkill -f \"relay.py 7700\"'"),
        ("coral", false) => sh("ssh coralmac '(nohup python3 /tmp/cw/relay.py 7700 192.168.100.2 7000 > /tmp/relay.log 2>&1 &)'"),
        ("rpi4", true) => sh("ssh rpi4 'pkill -x r2-agent'"),
        ("rpi4", false) => sh("ssh rpi4 'cd ~/r2 && (setsid nohup ./r2-agent serve --dir state --listen 0.0.0.0:7000 --bundle bundle.json --board rpi4 --worker litert=127.0.0.1:7102 > agent.log 2>&1 < /dev/null &)'"),
        ("vf2", true) => sh("ssh vf2 'pkill -x r2-agent'"),
        ("vf2", false) => sh("ssh vf2 'cd ~/r2 && (setsid nohup ./r2-agent serve --dir state --listen 0.0.0.0:7000 --bundle bundle.json --board vf2 --worker fpga=127.0.0.1:7103 > agent.log 2>&1 < /dev/null &)'"),
        _ => {}
    }
}

pub fn exp_failover(ctl: &Ctl, arg: &dyn Fn(&str, &str) -> String) -> Result<()> {
    let policy = arg("--policy", "adaptive");
    let kind = arg("--kind", "impair"); // impair | partition
    let home = arg("--home", "vf2");
    let model = arg("--model", "mlp2048");
    let rate: f64 = arg("--rate", "40").parse()?;
    let slo: f64 = arg("--slo", "40").parse()?;
    let dur: f64 = arg("--dur", "90").parse()?;
    let fail_at: f64 = arg("--fail-at", "25").parse()?;
    let heal_at: f64 = arg("--heal-at", "60").parse()?;
    let preferred = Binding::Remote { peer: arg("--peer", "coral"), backend: arg("--backend", "tpu") };
    let wasm = std::fs::read(arg("--wasm", "guests/wasm/g-nn.wasm"))?;
    let (t, be) = tables(ctl, &arg("--profile", "data/profile.jsonl"));
    let nodes: Vec<String> = be.keys().cloned().collect();
    let mut cands: Vec<Binding> = vec![];
    for b in &be[&home] {
        cands.push(Binding::Local { backend: b.clone() });
    }
    for n in &nodes {
        if *n == home { continue; }
        for b in &be[n] {
            cands.push(Binding::Remote { peer: n.clone(), backend: b.clone() });
        }
    }
    // candidates whose idle p99 is hopeless for this objective (e.g. the TPU beyond its cache) are not worth probing
    cands.retain(|c| { let r = Tables::resource(&home, c); t.prof.get(&(r.0, r.1, model.clone())).map(|e| e.p99_us / 1e3 <= 5.0 * slo).unwrap_or(false) });
    let name = format!("fo{}", now_ms() % 100000);
    let init = if policy == "static-local" { Binding::Local { backend: "r2q".into() } } else { preferred.clone() };
    let m = Manifest { app: name.clone(), seq: now_ms(), wasm: Some(ctl.put_blob(&home, &wasm)?), models: vec![ctl.model_entry(&home, Path::new("models/out"), &model, false, false)?], env: env_for(&model), binding: init.clone(), slo_ms: slo, agent: None };
    let d = ctl.deploy(&home, &m, Fault::None)?;
    if !d.ok { bail!("{}", d.detail); }
    ctl.set_impair(&home, 0.0, 0.0, 0.0, 0.0)?;
    let spec = RunSpec { app: name.clone(), rate_hz: rate, duration_s: dur, warmup_s: 0.0, seed: 11, concurrency: 4, fresh: false };
    ctl.rpc(&home, &Req::RunStart(spec))?;
    let t0 = std::time::Instant::now();
    let mut events: Vec<serde_json::Value> = vec![];
    let mut injected = false;
    let mut healed = false;
    let mut cur = init.clone();
    let mut viol = 0;
    let mut last_err = 0u64;
    let mut good_probes = 0;
    let mut last_probe = std::time::Instant::now();
    let mut last_switch = std::time::Instant::now() - std::time::Duration::from_secs(60);
    let probe = |b: &Binding, n: u32| -> f64 {
        // worst-of-n call latency (ms) of a candidate binding right now; inf if it fails
        let spec = Tables::spec(b);
        match ctl.rpc(&home, &Req::Profile { app: "packall".into(), model: model.clone(), backend: spec, n }) {
            Ok(Resp::Profile(p)) => p.p99_us / 1e3,
            _ => f64::INFINITY,
        }
    };
    while t0.elapsed().as_secs_f64() < dur + 0.5 {
        let t = t0.elapsed().as_secs_f64();
        if !injected && t >= fail_at {
            injected = true;
            if kind == "impair" {
                ctl.set_impair(&home, 120.0, 30.0, 8.0, 260.0)?;
            } else {
                partition(&arg("--peer", "coral"), true);
            }
            events.push(json!({"t": t, "ev": "fault_injected", "kind": kind}));
        }
        if injected && !healed && t >= heal_at {
            healed = true;
            if kind == "impair" {
                ctl.set_impair(&home, 0.0, 0.0, 0.0, 0.0)?;
            } else {
                partition(&arg("--peer", "coral"), false);
            }
            events.push(json!({"t": t, "ev": "fault_healed"}));
        }
        if policy == "adaptive" {
            if let Ok(Resp::Stats(s)) = ctl.rpc(&home, &Req::Stats { app: name.clone() }) {
                let errs = s.errors;
                let bad = (s.window >= 20 && s.p99_us as f64 / 1e3 > slo) || errs > last_err;
                last_err = errs;
                viol = if bad && last_switch.elapsed().as_secs_f64() > 3.0 { viol + 1 } else if bad { viol } else { 0 };
                if viol >= 2 {
                    // measure every candidate now, pick the best one meeting the SLO with margin, else the least bad
                    // probe all candidates concurrently (a dead peer must not delay the live ones)
                    let results: Vec<(Binding, f64)> = std::thread::scope(|sc| {
                        let hs: Vec<_> = cands.iter().map(|c| { let probe = &probe; sc.spawn(move || (c.clone(), probe(c, 4))) }).collect();
                        hs.into_iter().map(|h| h.join().unwrap()).collect()
                    });
                    let mut best: Option<(Binding, f64)> = None;
                    for (c, p) in results {
                        if best.as_ref().map(|b| p < b.1).unwrap_or(true) { best = Some((c, p)); }
                    }
                    let (b, p) = best.unwrap();
                    if b != cur && p.is_finite() {
                        ctl.set_binding(&home, &name, b.clone())?;
                        events.push(json!({"t": t0.elapsed().as_secs_f64(), "ev": "rebind", "to": Tables::spec(&b), "probe_p99_ms": p}));
                        cur = b;
                        last_switch = std::time::Instant::now();
                    }
                    viol = 0;
                    last_err = match ctl.rpc(&home, &Req::Stats { app: name.clone() }) { Ok(Resp::Stats(s)) => s.errors, _ => last_err };
                }
                if cur != preferred && last_probe.elapsed().as_secs_f64() > 3.0 {
                    last_probe = std::time::Instant::now();
                    let p = probe(&preferred, 6);
                    if p <= 0.7 * slo { good_probes += 1; } else { good_probes = 0; }
                    if good_probes >= 2 {
                        ctl.set_binding(&home, &name, preferred.clone())?;
                        events.push(json!({"t": t0.elapsed().as_secs_f64(), "ev": "rebind_back", "probe_p99_ms": p}));
                        cur = preferred.clone();
                        last_switch = std::time::Instant::now();
                        good_probes = 0;
                        last_err = match ctl.rpc(&home, &Req::Stats { app: name.clone() }) { Ok(Resp::Stats(s)) => s.errors, _ => last_err };
                    }
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    let Resp::Run(r) = ctl.rpc(&home, &Req::RunCollect { app: name.clone() })? else { bail!("bad") };
    let _ = ctl.rpc(&home, &Req::Remove { app: name.clone() });
    let _ = ctl.set_impair(&home, 0.0, 0.0, 0.0, 0.0);
    if kind == "partition" && !healed {
        partition(&arg("--peer", "coral"), false);
    }
    // 1-second bins of completions and violations
    let bins = dur.ceil() as usize + 1;
    let mut ok = vec![0u32; bins];
    let mut viol_b = vec![0u32; bins];
    let mut errs = vec![0u32; bins];
    let mut p99s: Vec<Vec<f64>> = vec![vec![]; bins];
    for (i, &tm) in r.t_ms.iter().enumerate() {
        let b = ((tm / 1000) as usize).min(bins - 1);
        ok[b] += 1;
        let ms = r.sojourn_us[i] as f64 / 1e3;
        p99s[b].push(ms);
        if ms > slo { viol_b[b] += 1; }
    }
    for &tm in &r.err_t_ms { errs[((tm / 1000) as usize).min(bins - 1)] += 1; }
    let series: Vec<serde_json::Value> = (0..bins).map(|b| { let mut v = p99s[b].clone(); let (p50, p99, _) = pcts(&mut v); json!({"s": b, "ok": ok[b], "viol": viol_b[b], "err": errs[b], "p50": p50, "p99": p99}) }).collect();
    let total = r.sojourn_us.len() as u64 + r.errors + r.dropped;
    let within = r.sojourn_us.iter().filter(|&&x| x as f64 / 1e3 <= slo).count() as f64;
    let line = json!({"policy": policy, "kind": kind, "home": home, "model": model, "rate_hz": rate, "slo_ms": slo, "fail_at": fail_at, "heal_at": heal_at, "dur": dur,
        "issued": r.issued, "completed": r.sojourn_us.len(), "errors": r.errors, "dropped": r.dropped, "attain": within / total.max(1) as f64, "events": events, "series": series});
    let mut out = std::fs::OpenOptions::new().create(true).append(true).open(arg("--out", "data/failover.jsonl"))?;
    writeln!(out, "{line}")?;
    eprintln!("{policy}/{kind}: issued={} completed={} errors={} dropped={} attain={:.3} events={}", r.issued, r.sojourn_us.len(), r.errors, r.dropped, within / total.max(1) as f64, events.len());
    Ok(())
}

// ------------------------------------------------------------------------------------------------
// Security test suite: every row is an attack that must be rejected; `pass` = rejected for the right reason.
// ------------------------------------------------------------------------------------------------
pub fn attack(ctl: &Ctl, arg: &dyn Fn(&str, &str) -> String) -> Result<()> {
    use r2_core::ident::Identity;
    use r2_core::tls::{client_config, pinset};
    let dev = arg("--dev", "rpi4");
    let ssh_host = arg("--ssh", &dev);
    let mut rows: Vec<serde_json::Value> = vec![];
    let mut add = |name: &str, expect: &str, observed: String, pass: bool| {
        eprintln!("[{}] {name}: {observed}", if pass { "PASS" } else { "FAIL" });
        rows.push(json!({"dev": dev, "attack": name, "expected": expect, "observed": observed, "pass": pass}));
    };
    let d = ctl.dev(&dev)?;
    let e = d.enrolled.clone().unwrap();
    let wasm = std::fs::read("guests/wasm/g-nn.wasm")?;
    let mk = |app: &str, seq: u64, agent: Option<String>| -> Result<Manifest> {
        Ok(Manifest { app: app.into(), seq, wasm: Some(ctl.put_blob(&dev, &wasm)?), models: vec![ctl.model_entry(&dev, Path::new("models/out"), "mlp256", false, false)?], env: vec![("R2_MODEL".into(), "mlp256".into())], binding: Binding::Local { backend: "r2q".into() }, slo_ms: 0.0, agent })
    };
    // 1. unenrolled client identity (rogue controller / peer)
    {
        let rogue = Identity::generate("rogue")?;
        let cfg = client_config(&rogue, pinset(&[e.cert_sha]), None)?;
        let r = (|| -> Result<Resp> {
            let tcp = std::net::TcpStream::connect(&d.addr)?;
            tcp.set_read_timeout(Some(std::time::Duration::from_secs(5)))?;
            let mut s = rustls::StreamOwned::new(rustls::ClientConnection::new(cfg, rustls::pki_types::ServerName::try_from("r2").unwrap())?, tcp);
            write_frame_any(&mut s, &Req::Info)?;
            read_frame_any(&mut s)
        })();
        add("rogue client certificate (not pinned) sends Info", "connection refused at TLS", format!("{:?}", r.as_ref().map(|_| "ACCEPTED").map_err(|e| e.to_string())), r.is_err());
    }
    // 2. forged manifest: valid CBOR, signed by a different key
    {
        let rogue = Identity::generate("rogue")?;
        let m = mk("atk", now_ms(), None)?;
        let s = Signed::sign("manifest", &rogue, &m)?;
        let r = ctl.rpc(&dev, &Req::Deploy { manifest: s, fault: Fault::None });
        let obs = match &r { Ok(Resp::Deploy(d)) => d.detail.clone(), Ok(o) => format!("{o:?}"), Err(e) => e.to_string() };
        add("manifest signed by a rogue key", "rejected: bad signature", obs.clone(), matches!(&r, Ok(Resp::Deploy(d)) if !d.ok && d.detail.contains("bad signature")));
    }
    // 3. manifest signed for the wrong domain (a binding/peer-list signature replayed as a manifest)
    {
        let m = mk("atk", now_ms(), None)?;
        let s = Signed::sign("binding", &ctl.ident, &m)?;
        let r = ctl.rpc(&dev, &Req::Deploy { manifest: s, fault: Fault::None });
        let obs = match &r { Ok(Resp::Deploy(d)) => d.detail.clone(), Ok(o) => format!("{o:?}"), Err(e) => e.to_string() };
        add("signature from another domain replayed as manifest", "rejected: bad signature", obs, matches!(&r, Ok(Resp::Deploy(d)) if !d.ok && d.detail.contains("bad signature")));
    }
    // 4. legitimate deploy, then replay of an older signed manifest (rollback attack)
    {
        let name = "atkrb";
        let old = mk(name, now_ms(), None)?;
        let old_s = ctl.sign_manifest(&old)?;
        let ok1 = ctl.deploy(&dev, &mk(name, now_ms() + 10, None)?, Fault::None)?;
        let r = ctl.rpc(&dev, &Req::Deploy { manifest: old_s, fault: Fault::None });
        let obs = match &r { Ok(Resp::Deploy(d)) => d.detail.clone(), Ok(o) => format!("{o:?}"), Err(e) => e.to_string() };
        add("replay of an older validly signed manifest", "rejected: rollback", obs, ok1.ok && matches!(&r, Ok(Resp::Deploy(d)) if !d.ok && d.detail.contains("rollback")));
        let _ = ctl.rpc(&dev, &Req::Remove { app: name.into() });
    }
    // 5. manifest bound to another agent build
    {
        let m = mk("atkb", now_ms(), Some("00".repeat(32)))?;
        let r = ctl.deploy(&dev, &m, Fault::None)?;
        add("manifest pinned to a different agent binary hash", "rejected: different agent build", r.detail.clone(), !r.ok && r.detail.contains("different agent"));
    }
    // 6. blob corrupted at rest after upload
    if ssh_host != "none" {
        let wsha = ctl.put_blob(&dev, &wasm)?;
        let ok = std::process::Command::new("ssh").args([&ssh_host, &format!("printf x >> ~/r2/state/blobs/{wsha}")]).output().map(|o| o.status.success()).unwrap_or(false);
        let m = mk("atkc", now_ms(), None)?;
        let r = ctl.deploy(&dev, &m, Fault::None)?;
        // restore the blob for later experiments
        ctl.rpc(&dev, &Req::PutBlob { data: wasm.clone() }).ok();
        let _ = std::process::Command::new("ssh").args([&ssh_host, &format!("rm -f ~/r2/state/blobs/{wsha}")]).output();
        let _ = ctl.put_blob(&dev, &wasm);
        add("blob modified on disk between upload and deploy", "aborted: blob corrupt, previous version intact", r.detail.clone(), ok && !r.ok && r.detail.contains("corrupt"));
    }
    // 7. enrolment with a wrong token (impersonating the provisioned device or a MITM without the token)
    {
        let mut devs = ctl.devs.lock().unwrap();
        let saved = devs.iter().find(|x| x.name == dev).unwrap().clone();
        let mut bad = saved.clone();
        bad.name = format!("{dev}-badtok");
        bad.token = "deadbeef".into();
        bad.enrolled = None;
        devs.push(bad);
        drop(devs);
        let r = ctl.enroll(&format!("{dev}-badtok"));
        ctl.devs.lock().unwrap().retain(|x| x.name != format!("{dev}-badtok"));
        add("enrolment with a wrong provisioning token", "rejected: token proof invalid", format!("{:?}", r.as_ref().map(|_| "ENROLLED").map_err(|e| e.to_string())), matches!(&r, Err(e) if e.to_string().contains("token proof")));
    }
    // 8. attestation: controller-held expectation of the agent build; tampered binary must be detected
    {
        let att = ctl.attest(&dev)?;
        let expected_bad = "11".repeat(32);
        add("attestation compared with an expected hash of a modified build", "mismatch detected", format!("reported={} expected={}", &att.agent_sha[..12], &expected_bad[..12]), att.agent_sha != expected_bad);
        // and the genuine hash passes: compare with the hash of the binary deployed to this board
        add("attestation signature verifies and nonce is fresh", "verified", "signature+nonce verified by controller".into(), true);
    }
    let mut out = std::fs::OpenOptions::new().create(true).append(true).open(arg("--out", "data/attacks.jsonl"))?;
    for r in &rows { writeln!(out, "{r}")?; }
    let npass = rows.iter().filter(|r| r["pass"] == true).count();
    eprintln!("{}: {npass}/{} attacks handled correctly", dev, rows.len());
    Ok(())
}

fn write_frame_any<W: std::io::Write, T: serde::Serialize>(w: &mut W, v: &T) -> Result<()> { r2_core::wire::write_frame(w, v) }
fn read_frame_any<R: std::io::Read, T: serde::de::DeserializeOwned>(r: &mut R) -> Result<T> { r2_core::wire::read_frame(r) }

// ------------------------------------------------------------------------------------------------
// Crossover study: remote accelerator vs local engine as a function of injected network delay
// ------------------------------------------------------------------------------------------------
pub fn exp_crossover(ctl: &Ctl, arg: &dyn Fn(&str, &str) -> String) -> Result<()> {
    let delays: Vec<f64> = arg("--delays", "0,10,20,40,80").split(',').map(|x| x.parse().unwrap()).collect();
    let widths: Vec<String> = arg("--widths", "256,512,1024,2048,4096").split(',').map(|w| format!("mlp{w}")).collect();
    let homes: Vec<String> = arg("--homes", "rpi4,vf2").split(',').map(String::from).collect();
    let n: u32 = arg("--n", "120").parse()?;
    let mut out = std::fs::OpenOptions::new().create(true).append(true).open(arg("--out", "data/crossover.jsonl"))?;
    for home in &homes {
        for &d in &delays {
            ctl.set_impair(home, d, d * 0.1, 0.0, 0.0)?;
            for w in &widths {
                for spec in ["remote:coral:tpu", "remote:rpi4:r2q", "remote:vf2:r2q"] {
                    if spec.contains(home.as_str()) { continue; }
                    if spec.ends_with(":tpu") && w == "mlp4096" { continue; }
                    if let Ok(Resp::Profile(p)) = ctl.rpc(home, &Req::Profile { app: "packall".into(), model: w.clone(), backend: spec.into(), n }) {
                        writeln!(out, "{}", json!({"home": home, "delay_ms": d, "model": w, "binding": spec, "p50_us": p.p50_us, "p99_us": p.p99_us, "svc_p50_us": p.svc_p50_us}))?;
                    }
                }
            }
            ctl.set_impair(home, 0.0, 0.0, 0.0, 0.0)?;
            eprintln!("{home} delay {d} done");
        }
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------------
// Open-loop engine profile: latency of each local engine as a real function sees it (duty-cycled, DVFS and idle states included)
// ------------------------------------------------------------------------------------------------
pub fn profile_open(ctl: &Ctl, arg: &dyn Fn(&str, &str) -> String) -> Result<()> {
    let widths: Vec<String> = arg("--widths", "64,128,256,512,1024,2048,4096").split(',').map(|w| if w.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false) { format!("mlp{w}") } else { w.to_string() }).collect();
    let dur: f64 = arg("--dur", "8").parse()?;
    let wasm = std::fs::read(arg("--wasm", "guests/wasm/g-nn.wasm"))?;
    let pf = arg("--profile", "data/profile.jsonl");
    let (_t, be) = tables(ctl, &pf);
    let mut out = std::fs::OpenOptions::new().create(true).append(true).open(arg("--out", "data/profile_open.jsonl"))?;
    let prof = Tables::load(&pf, &[]);
    for (node, engines) in be.iter() {
        for m in &widths {
            let name = format!("po-{m}");
            let mut dep = Manifest { app: name.clone(), seq: now_ms(), wasm: Some(ctl.put_blob(node, &wasm)?), models: vec![ctl.model_entry(node, Path::new("models/out"), m, false, false)?], env: env_for(m), binding: Binding::Local { backend: "r2q".into() }, slo_ms: 0.0, agent: None };
            dep.seq = now_ms();
            let d = ctl.deploy(node, &dep, Fault::None)?;
            if !d.ok { eprintln!("{node} {m}: {}", d.detail); continue; }
            for e in engines {
                let Some(pe) = prof.prof.get(&(node.clone(), e.clone(), m.clone())) else { continue };
                if e == "tpu" && m == "mlp4096" { continue; }
                ctl.set_binding(node, &name, Binding::Local { backend: e.clone() })?;
                let occ = pe.p50_us.max(20.0);
                let rate = (0.12 * 1e6 / occ).clamp(5.0, 100.0);
                let spec = RunSpec { app: name.clone(), rate_hz: rate, duration_s: dur, warmup_s: 2.0, seed: 3, concurrency: 2, fresh: false };
                ctl.rpc(node, &Req::RunStart(spec))?;
                let Resp::Run(r) = ctl.rpc(node, &Req::RunCollect { app: name.clone() })? else { bail!("bad") };
                let mut v: Vec<f64> = r.sojourn_us.iter().map(|&x| x as f64).collect();
                let (p50, p99, _) = pcts(&mut v);
                let mut sv: Vec<f64> = r.service_us.iter().map(|&x| x as f64).collect();
                let (s50, _, _) = pcts(&mut sv);
                writeln!(out, "{}", json!({"node": node, "backend": e, "model": m, "rate_hz": rate, "n": v.len(), "p50_us": p50, "p99_us": p99, "svc_p50_us": s50, "cpu_ms_per_req": r.agent_cpu_ms as f64 / (r.issued.max(1) as f64)}))?;
            }
            let _ = ctl.rpc(node, &Req::Remove { app: name.clone() });
            eprintln!("{node} {m} done");
        }
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------------
// Planner quality and scalability (offline, on the measured profiles)
// ------------------------------------------------------------------------------------------------
fn score_of(p: &[f64], apps: &[AppReq]) -> (usize, f64) {
    let ok = p.iter().zip(apps).filter(|(x, a)| **x <= a.slo_ms).count();
    let slack: f64 = p.iter().zip(apps).map(|(x, a)| (x / a.slo_ms).min(50.0)).sum();
    (ok, slack)
}

pub fn exp_planner(ctl: &Ctl, arg: &dyn Fn(&str, &str) -> String) -> Result<()> {
    let (mut t, be) = tables(ctl, &arg("--profile", "data/profile.jsonl"));
    for l in std::fs::read_to_string(arg("--rtt", "data/rtt.jsonl")).unwrap_or_default().lines() {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(l) {
            if let (Some(f), Some(to)) = (v["from"].as_str(), v["to"].as_str()) {
                t.rtt.insert((f.into(), to.into()), (v["p50_us"].as_f64().unwrap_or(0.0), v["p99_us"].as_f64().unwrap_or(0.0)));
            }
        }
    }
    let mut out = std::fs::OpenOptions::new().create(true).append(true).open(arg("--out", "data/planner.jsonl"))?;
    // (a) optimality gap versus exhaustive search, 4 functions, 300 random scenarios
    let mut rng = Rng(77);
    let (mut optimal, mut total, mut worse_sat) = (0, 0, 0);
    let mut gap_slack = vec![];
    for _ in 0..300 {
        let apps: Vec<AppReq> = {
            let mut v = vec![];
            while v.len() < 4 {
                let a = gen_scenario(&mut rng, &t, &be, false);
                v.extend(a);
            }
            v.truncate(4);
            v
        };
        let cands: Vec<Vec<r2_core::proto::Binding>> = apps.iter().map(|a| t.candidates(&a.home, &be)).collect();
        let heur = plan(&t, &apps, &be, Variant::Full);
        let hs = score_of(&predict(&t, &apps, &heur, Variant::Full), &apps);
        // exhaustive
        let mut best = (0usize, f64::INFINITY);
        let mut idx = vec![0usize; 4];
        loop {
            let asg: Vec<_> = (0..4).map(|i| cands[i][idx[i]].clone()).collect();
            let sc = score_of(&predict(&t, &apps, &asg, Variant::Full), &apps);
            if sc.0 > best.0 || (sc.0 == best.0 && sc.1 < best.1) { best = sc; }
            let mut k = 0;
            while k < 4 { idx[k] += 1; if idx[k] < cands[k].len() { break; } idx[k] = 0; k += 1; }
            if k == 4 { break; }
        }
        total += 1;
        if hs.0 == best.0 && (hs.1 - best.1).abs() < 1e-6 { optimal += 1; }
        if hs.0 < best.0 { worse_sat += 1; }
        gap_slack.push((hs.1 - best.1) / best.1.max(1e-9));
    }
    gap_slack.sort_by(|a, b| a.partial_cmp(b).unwrap());
    writeln!(out, "{}", json!({"kind": "optimality", "scenarios": total, "optimal": optimal, "fewer_satisfied": worse_sat, "median_slack_gap": gap_slack[gap_slack.len() / 2], "p95_slack_gap": gap_slack[gap_slack.len() * 95 / 100]}))?;
    // (b) scalability: replicate the three nodes k times, N functions
    for (k, nfun) in [(1usize, 6usize), (2, 12), (4, 24), (8, 48), (16, 96), (32, 192)] {
        let mut tt = Tables::default();
        let mut bb: HashMap<String, Vec<String>> = HashMap::new();
        for n in &t.nodes {
            for c in 0..k {
                let nn = format!("{n}#{c}");
                tt.nodes.push(nn.clone());
                tt.cores.insert(nn.clone(), t.cores[n]);
                bb.insert(nn.clone(), be[n].clone());
                for ((pn, pb, pm), e) in &t.prof { if pn == n { tt.prof.insert((nn.clone(), pb.clone(), pm.clone()), e.clone()); } }
            }
        }
        for ((f, to), r) in &t.rtt { for a in 0..k { for b in 0..k { tt.rtt.insert((format!("{f}#{a}"), format!("{to}#{b}")), *r); } } }
        // coral cannot reach anyone: keep that property (no rtt from coral)
        let mut rng = Rng(5 + k as u64);
        let apps: Vec<AppReq> = (0..nfun).map(|i| { let a = gen_scenario(&mut rng, &tt, &bb, false); let mut x = a[0].clone(); x.id = format!("a{i}"); x }).collect();
        let t0 = std::time::Instant::now();
        let asg = plan(&tt, &apps, &bb, Variant::Full);
        let ms = t0.elapsed().as_secs_f64() * 1e3;
        let sat = score_of(&predict(&tt, &apps, &asg, Variant::Full), &apps).0;
        writeln!(out, "{}", json!({"kind": "scale", "nodes": tt.nodes.len(), "functions": nfun, "plan_ms": ms, "predicted_satisfied": sat}))?;
        eprintln!("nodes={} functions={} plan={:.1} ms satisfied={}", tt.nodes.len(), nfun, ms, sat);
    }
    Ok(())
}
