use anyhow::{anyhow, bail, Result};
use r2_core::proto::*;
use r2_ctl::ctl::*;
use std::path::PathBuf;

fn arg(a: &[String], k: &str, d: &str) -> String {
    a.iter().position(|x| x == k).and_then(|i| a.get(i + 1)).cloned().unwrap_or_else(|| d.to_string())
}

fn parse_binding(s: &str) -> Result<Binding> {
    let p: Vec<&str> = s.split(':').collect();
    match p.as_slice() {
        ["local", b] => Ok(Binding::Local { backend: b.to_string() }),
        ["remote", peer, b] => Ok(Binding::Remote { peer: peer.to_string(), backend: b.to_string() }),
        _ => bail!("binding syntax: local:BACKEND | remote:PEER:BACKEND"),
    }
}

fn main() -> Result<()> {
    let mut a: Vec<String> = std::env::args().collect();
    let dir = PathBuf::from(arg(&a, "--state", "ctl-state"));
    if let Some(i) = a.iter().position(|x| x == "--state") {
        a.drain(i..i + 2);
    }
    let cmd = a.get(1).map(|s| s.as_str()).unwrap_or("");
    let ctl = Ctl::open(&dir)?;
    match cmd {
        "add" => {
            // add NAME ADDR [--peer-addr A] -> prints the agent bundle.json (token generated)
            let (name, addr) = (a.get(2).ok_or_else(|| anyhow!("name"))?.clone(), a.get(3).ok_or_else(|| anyhow!("addr"))?.clone());
            let token: String = (0..16).map(|_| format!("{:02x}", rand::random::<u8>())).collect();
            let pa = arg(&a, "--peer-addr", "");
            ctl.devs.lock().unwrap().retain(|d| d.name != name);
            ctl.devs.lock().unwrap().push(Dev { name: name.clone(), addr, peer_addr: if pa.is_empty() { None } else { Some(pa) }, token: token.clone(), enrolled: None });
            ctl.save()?;
            let out = dir.join(format!("bundle-{name}.json"));
            std::fs::write(&out, serde_json::to_vec_pretty(&ctl.bundle_for(&token))?)?;
            println!("{}", out.display());
        }
        "enroll" => {
            for n in &a[2..] {
                let e = ctl.enroll(n)?;
                println!("{n}: enrolled id={} isa={} board={} backends={:?}", e.id, e.caps.isa, e.caps.board, e.caps.backends);
            }
            ctl.push_peers()?;
        }
        "info" => {
            for n in &a[2..] {
                println!("{n}: {:?}", ctl.rpc(n, &Req::Info)?);
            }
        }
        "attest" => {
            // attest DEV [--expect SHA256HEX]: compare the attested agent hash with the expected build
            let exp = arg(&a, "--expect", "");
            let n = &a[2];
            let att = ctl.attest(n)?;
            if exp.is_empty() {
                println!("{n}: agent={} kernel={} apps={}", att.agent_sha, att.kernel, att.apps.len());
            } else {
                println!("{n}: agent={} expected={} -> {}", &att.agent_sha[..16], &exp[..16], if att.agent_sha == exp { "MATCH" } else { "MISMATCH (tampered or wrong build)" });
            }
        }
        "deploy" => {
            let dev = a[2].clone();
            let binding = parse_binding(&arg(&a, "--binding", "local:r2q"))?;
            let mdir = PathBuf::from(arg(&a, "--models-dir", "models/out"));
            let names: Vec<String> = arg(&a, "--models", "mlp256").split(',').filter(|s| !s.is_empty()).map(String::from).collect();
            let tfl = a.iter().any(|x| x == "--tflite");
            let tpu = a.iter().any(|x| x == "--tpu");
            let mut models = vec![];
            for n in &names {
                models.push(ctl.model_entry(&dev, &mdir, n, tfl, tpu)?);
            }
            let wasm = arg(&a, "--wasm", "");
            let wasm = if wasm.is_empty() { None } else { Some(ctl.put_blob(&dev, &std::fs::read(&wasm)?)?) };
            let env = r2_ctl::exp::env_for(&names[0]);
            let m = Manifest { app: arg(&a, "--app", "app"), seq: arg(&a, "--seq", &now_ms().to_string()).parse()?, wasm, models, env, binding, slo_ms: arg(&a, "--slo", "0").parse()?, agent: None };
            let fault = match arg(&a, "--fault", "none").as_str() {
                "failhealth" => Fault::FailHealth,
                "crash-before" => Fault::CrashBeforeCommit,
                "crash-after" => Fault::CrashAfterCommit,
                _ => Fault::None,
            };
            println!("{:?}", ctl.deploy(&dev, &m, fault)?);
        }
        "bind" => {
            ctl.set_binding(&a[2], &arg(&a, "--app", "app"), parse_binding(&arg(&a, "--binding", "local:r2q"))?)?;
            println!("ok");
        }
        "profile" => {
            let r = ctl.rpc(&a[2], &Req::Profile { app: arg(&a, "--app", "app"), model: arg(&a, "--model", "mlp256"), backend: arg(&a, "--backend", "r2q"), n: arg(&a, "--n", "300").parse()? })?;
            println!("{r:?}");
        }
        "run" => {
            let spec = RunSpec { app: arg(&a, "--app", "app"), rate_hz: arg(&a, "--rate", "100").parse()?, duration_s: arg(&a, "--dur", "10").parse()?, warmup_s: arg(&a, "--warm", "2").parse()?, seed: arg(&a, "--seed", "1").parse()?, concurrency: arg(&a, "--conc", "1").parse()?, fresh: a.iter().any(|x| x == "--fresh") };
            ctl.rpc(&a[2], &Req::RunStart(spec.clone()))?;
            let Resp::Run(r) = ctl.rpc(&a[2], &Req::RunCollect { app: spec.app.clone() })? else { bail!("bad reply") };
            let mut v: Vec<f64> = r.sojourn_us.iter().map(|&x| x as f64).collect();
            v.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let q = |p: f64| if v.is_empty() { f64::NAN } else { v[((v.len() - 1) as f64 * p).round() as usize] };
            println!("issued={} ok={} err={} dropped={} p50={:.0}us p99={:.0}us p999={:.0}us", r.issued, v.len(), r.errors, r.dropped, q(0.5), q(0.99), q(0.999));
        }
        "profile-all" => {
            // profile-all --out data/profile.jsonl [--widths 64,128,...] [--n 300]
            let widths: Vec<String> = arg(&a, "--widths", "64,128,256,512,1024,2048,4096").split(',').map(|w| if w.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false) { format!("mlp{w}") } else { w.to_string() }).collect();
            let pack: Vec<String> = arg(&a, "--pack", "64,128,256,512,1024,2048,4096,cnn8,cnn16,cnn32,cnn64,cnn128").split(',').map(|w| if w.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false) { format!("mlp{w}") } else { w.to_string() }).collect();
            let n: u32 = arg(&a, "--n", "300").parse()?;
            let mdir = PathBuf::from(arg(&a, "--models-dir", "models/out"));
            let devs: Vec<Dev> = ctl.devs.lock().unwrap().iter().filter(|d| d.enrolled.is_some()).cloned().collect();
            let mut out = std::fs::OpenOptions::new().create(true).append(true).open(arg(&a, "--out", "data/profile.jsonl"))?;
            use std::io::Write;
            for d in &devs {
                let be = &d.enrolled.as_ref().unwrap().caps.backends;
                let mut models = vec![];
                for w in &pack {
                    models.push(ctl.model_entry(&d.name, &mdir, w, be.iter().any(|b| b == "litert"), be.iter().any(|b| b == "tpu"))?);
                }
                let m = Manifest { app: "packall".into(), seq: now_ms(), wasm: None, models, env: vec![], binding: Binding::Local { backend: "r2q".into() }, slo_ms: 0.0, agent: None };
                let r = ctl.deploy(&d.name, &m, Fault::None)?;
                eprintln!("{} packall: {}", d.name, r.detail);
            }
            for d in &devs {
                let e = d.enrolled.as_ref().unwrap();
                // local backends + every ordered remote pair
                let mut targets: Vec<String> = e.caps.backends.iter().filter(|b| b.as_str() != "tflite-cpu").cloned().collect();
                for o in &devs {
                    if o.name == d.name { continue; }
                    for b in o.enrolled.as_ref().unwrap().caps.backends.iter().filter(|b| b.as_str() != "tflite-cpu") {
                        targets.push(format!("remote:{}:{}", o.name, b));
                    }
                }
                for t in targets {
                    for w in &widths {
                        let r = ctl.rpc(&d.name, &Req::Profile { app: "packall".into(), model: w.clone(), backend: t.clone(), n });
                        match r {
                            Ok(Resp::Profile(p)) => {
                                let line = serde_json::json!({"node": d.name, "isa": e.caps.isa, "backend": t, "model": w, "n": p.n, "svc_p50_us": p.svc_p50_us, "mean_us": p.mean_us, "p50_us": p.p50_us, "p99_us": p.p99_us, "max_diff": p.max_diff_vs_r2q, "mismatch_frac": p.mismatch_frac});
                                writeln!(out, "{line}")?;
                                eprintln!("{line}");
                            }
                            Ok(_) => {}
                            Err(e) => eprintln!("{} {} {}: {e}", d.name, t, w),
                        }
                    }
                }
            }
        }
        "exp-place" => {
            let a2 = a.clone();
            r2_ctl::exp::exp_place(&ctl, &a, &move |k, d| arg(&a2, k, d))?;
        }
        "exp-failover" => {
            let a2 = a.clone();
            r2_ctl::exp::exp_failover(&ctl, &move |k, d| arg(&a2, k, d))?;
        }
        "attack" => {
            let a2 = a.clone();
            r2_ctl::exp::attack(&ctl, &move |k, d| arg(&a2, k, d))?;
        }
        "exp-crossover" => {
            let a2 = a.clone();
            r2_ctl::exp::exp_crossover(&ctl, &move |k, d| arg(&a2, k, d))?;
        }
        "profile-open" => {
            let a2 = a.clone();
            r2_ctl::exp::profile_open(&ctl, &move |k, d| arg(&a2, k, d))?;
        }
        "exp-planner" => {
            let a2 = a.clone();
            r2_ctl::exp::exp_planner(&ctl, &move |k, d| arg(&a2, k, d))?;
        }
        "rtt" => {
            let devs: Vec<Dev> = ctl.devs.lock().unwrap().iter().filter(|d| d.enrolled.is_some()).cloned().collect();
            let mut out = std::fs::OpenOptions::new().create(true).append(true).open(arg(&a, "--out", "data/rtt.jsonl"))?;
            use std::io::Write;
            for d in &devs {
                for o in &devs {
                    if o.name == d.name { continue; }
                    if let Ok(Resp::Rtts(mut v)) = ctl.rpc(&d.name, &Req::Probe { peer: o.name.clone(), n: arg(&a, "--n", "300").parse()? }) {
                        v.sort();
                        let line = serde_json::json!({"from": d.name, "to": o.name, "p50_us": v[v.len()/2], "p99_us": v[(v.len()*99)/100], "min_us": v[0]});
                        writeln!(out, "{line}")?;
                        eprintln!("{line}");
                    }
                }
            }
        }
        _ => bail!("usage: r2-ctl add|enroll|info|attest|deploy|bind|profile|run|profile-all|rtt"),
    }
    Ok(())
}
