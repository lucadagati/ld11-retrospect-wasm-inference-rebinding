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
        "peers" => {
            // re-sign and push the peer list (agents + device-tier clients) to every enrolled agent
            ctl.push_peers()?;
            println!("peer list pushed ({} devices)", ctl.devices().len());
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
        "device-new" => {
            // device-new <name>: Ed25519 identity of a device-tier client (E8) in <state>/devices/<name>/{key.pk8,cert.der};
            // run `peers` afterwards so that the agents pin it (devices may only send Call)
            let name = a.get(2).ok_or_else(|| anyhow::anyhow!("device-new <name>"))?;
            let id = r2_core::ident::Identity::load_or_create(&ctl.dir.join("devices").join(name), name)?;
            println!("{name} cert_sha={}", hex::encode(r2_core::ident::sha256(&id.cert_der)));
        }
        "device-call" => {
            // device-call <node> --device <name> --app <app> [--n 200] [--rate 10] [--out f.jsonl]: the controller host acts
            // as the device (same identity and requests as the ESP32 firmware); also checks that the device cannot deploy
            let node = a.get(2).ok_or_else(|| anyhow::anyhow!("device-call <node>"))?.clone();
            let dname = arg(&a, "--device", "esp32");
            let id = r2_core::ident::Identity::load_or_create(&ctl.dir.join("devices").join(&dname), &dname)?;
            let app = arg(&a, "--app", "e8-mlp64");
            let n: u32 = arg(&a, "--n", "200").parse()?;
            let rate: f64 = arg(&a, "--rate", "10").parse()?;
            let t0 = std::time::Instant::now();
            let mut c = ctl.connect_as(&node, &id)?;
            let handshake_us = t0.elapsed().as_micros();
            r2_core::wire::write_frame(&mut c, &Req::Info)?;
            let denied: Resp = r2_core::wire::read_frame(&mut c)?;
            // a device replaying a binding command validly signed by the controller, and asking to remove the app:
            // both must be refused by role, before any signature check (the app keeps its binding)
            let replay = r2_core::proto::Signed::sign("binding", &ctl.ident, &BindingCmd { app: app.clone(), seq: now_ms(), binding: Binding::Local { backend: "r2q".into() } })?;
            r2_core::wire::write_frame(&mut c, &Req::SetBinding(replay))?;
            let d_bind: Resp = r2_core::wire::read_frame(&mut c)?;
            r2_core::wire::write_frame(&mut c, &Req::Remove { app: app.clone() })?;
            let d_rm: Resp = r2_core::wire::read_frame(&mut c)?;
            eprintln!("device {dname} -> {node}: handshake {handshake_us} us; as device: Info -> {denied:?}; signed SetBinding -> {d_bind:?}; Remove -> {d_rm:?}");
            let mut out: Box<dyn std::io::Write> = match a.iter().position(|x| x == "--out") {
                Some(i) => Box::new(std::fs::OpenOptions::new().create(true).append(true).open(&a[i + 1])?),
                None => Box::new(std::io::stdout()),
            };
            for i in 0..n {
                let ts = std::time::Instant::now();
                r2_core::wire::write_frame(&mut c, &Req::Call { app: app.clone(), req: i })?;
                let r: Resp = r2_core::wire::read_frame(&mut c)?;
                let e2e = ts.elapsed().as_micros() as u64;
                match r {
                    Resp::CallOut { checksum, service_us, nn_us } => writeln!(out, "{}", serde_json::json!({"client": "host", "device": dname, "node": node, "app": app, "i": i, "e2e_us": e2e, "service_us": service_us, "nn_us": nn_us, "checksum": checksum}))?,
                    other => bail!("call {i}: {other:?}"),
                }
                let gap = std::time::Duration::from_secs_f64(1.0 / rate);
                if let Some(s) = gap.checked_sub(ts.elapsed()) { std::thread::sleep(s); }
            }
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
