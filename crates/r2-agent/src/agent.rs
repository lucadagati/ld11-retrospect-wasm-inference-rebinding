//! Agent daemon: enrolment, signed atomic deployment with rollback protection, remote NN service, load runs.
use crate::nn::*;
use crate::remote::{dial, rpc, PeerBackend};
use crate::runner::{self, Job, Live};
use crate::wasmhost::*;
use anyhow::{anyhow, bail, ensure, Context, Result};
use hmac::{Hmac, Mac};
use r2_core::ident::{sha256, Identity};
use r2_core::proto::*;

use r2_core::tls::{client_config, pinset, server_config, PinSet};
use r2_core::wire::{read_frame, write_frame};
use rustls::{ServerConnection, StreamOwned};
use sha2::Sha256;
use std::collections::HashMap;
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct Bundle {
    pub ctl_pub: String,
    pub ctl_cert_sha: String,
    pub token: String,
}

pub struct AppRt {
    pub manifest: Manifest,
    pub signed: Signed,
    pub binding: Arc<BindingCell>,
    pub binding_seq: Mutex<u64>,
    pub binding_desc: Mutex<String>,
    pub wasm: Option<Arc<App>>,
    pub live: Arc<Live>,
    pub job: Mutex<Option<Job>>,
}

pub struct Agent {
    pub dir: PathBuf,
    pub ident: Identity,
    pub bundle: Bundle,
    pub ctl_pub: Vec<u8>,
    pub rt: Arc<Runtime>,
    pub library: Arc<ModelDir>,
    pub workers: HashMap<String, Arc<WorkerBackend>>,
    pub board: String,
    pub apps: RwLock<HashMap<String, Arc<AppRt>>>,
    pub peers: RwLock<Vec<Peer>>,
    pub peer_seq: Mutex<u64>,
    pub allowed: PinSet,
    /// certificate pins of device-tier clients (E8), from the signed peer list: they may only send `Req::Call`
    pub devices: RwLock<std::collections::HashSet<[u8; 32]>>,
    pub self_sha: String,
    pub deploy_lock: Mutex<()>,
    pub impair: Arc<RwLock<Impair>>,
    /// false on fog hosts that serve only their workers (e.g. the FPGA host): the built-in kernel is neither advertised nor served
    pub native: bool,
}

fn rd_first(p: &str) -> String {
    std::fs::read_to_string(p).map(|s| s.trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string()).unwrap_or_default()
}

pub fn caps(a: &Agent) -> Caps {
    let mut backends = if a.native { vec!["r2q".to_string()] } else { vec![] };
    let mut w: Vec<_> = a.workers.keys().cloned().collect();
    w.sort();
    backends.extend(w);
    let mem_mb = rd_first("/proc/meminfo").split_whitespace().nth(1).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0) / 1024;
    Caps {
        isa: std::env::consts::ARCH.into(),
        kernel: rd_first("/proc/sys/kernel/osrelease"),
        hostname: rd_first("/proc/sys/kernel/hostname"),
        board: a.board.clone(),
        mem_mb,
        cores: std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(1),
        backends,
        version: env!("CARGO_PKG_VERSION").into(),
    }
}

impl Agent {
    pub fn new(dir: &Path, bundle: Bundle, workers: Vec<(String, String)>, board: &str, native: bool) -> Result<Arc<Agent>> {
        std::fs::create_dir_all(dir.join("blobs"))?;
        std::fs::create_dir_all(dir.join("library"))?;
        std::fs::create_dir_all(dir.join("apps"))?;
        let ident = Identity::load_or_create(&dir.join("ident"), "r2-agent")?;
        let ctl_pub = hex::decode(&bundle.ctl_pub)?;
        let ctl_sha: [u8; 32] = hex::decode(&bundle.ctl_cert_sha)?.try_into().map_err(|_| anyhow!("pin len"))?;
        let exe = std::fs::read(std::env::current_exe()?)?;
        let self_sha = hex::encode(sha256(&exe));
        let a = Arc::new(Agent {
            dir: dir.to_path_buf(),
            ident,
            bundle,
            ctl_pub,
            rt: Arc::new(Runtime::new().map_err(|e| anyhow!("{e}"))?),
            library: Arc::new(ModelDir::new(&dir.join("library"))),
            workers: workers.into_iter().map(|(k, v)| (k, Arc::new(WorkerBackend::new(&v)))).collect(),
            board: board.into(),
            apps: RwLock::new(HashMap::new()),
            peers: RwLock::new(vec![]),
            peer_seq: Mutex::new(0),
            allowed: pinset(&[ctl_sha]),
            devices: RwLock::new(Default::default()),
            self_sha,
            deploy_lock: Mutex::new(()),
            impair: Arc::new(RwLock::new(Impair::default())),
            native,
        });
        a.recover()?;
        if let Ok(b) = std::fs::read(a.dir.join("peers.cbor")) {
            if let Ok(sg) = ciborium_from::<Signed>(&b) {
                let _ = a.apply_peers(&sg);
            }
        }
        Ok(a)
    }

    fn blob_path(&self, sha: &str) -> PathBuf {
        self.dir.join("blobs").join(sha)
    }

    fn read_blob(&self, sha: &str) -> Result<Vec<u8>> {
        ensure!(sha.len() == 64 && sha.chars().all(|c| c.is_ascii_hexdigit()), "bad sha");
        let b = std::fs::read(self.blob_path(sha)).map_err(|_| anyhow!("missing blob {sha}"))?;
        ensure!(hex::encode(sha256(&b)) == sha, "blob corrupt {sha}");
        Ok(b)
    }

    // ---------------- backends ----------------
    fn make_backend(&self, app: &str, b: &Binding) -> Result<Arc<dyn Backend>> {
        match b {
            Binding::Local { backend } => self.local_backend(backend),
            Binding::Remote { peer, backend } => {
                let p = self.peers.read().unwrap().iter().find(|p| &p.id == peer).cloned().ok_or_else(|| anyhow!("unknown peer {peer}"))?;
                let cfg = client_config(&self.ident, pinset(&[p.cert_sha]), None)?;
                Ok(Arc::new(PeerBackend::new(&p.addr, cfg, app, backend, Duration::from_millis(1000), self.impair.clone())))
            }
        }
    }

    fn local_backend(&self, kind: &str) -> Result<Arc<dyn Backend>> {
        if kind == "r2q" {
            anyhow::ensure!(self.native, "backend r2q disabled on this node (--no-native)");
            return Ok(Arc::new(CpuBackend { models: self.library.clone() }));
        }
        let w = self.workers.get(kind).ok_or_else(|| anyhow!("backend {kind} not available here"))?;
        Ok(w.clone() as Arc<dyn Backend>)
    }

    // ---------------- deployment ----------------
    fn app_dir(&self, app: &str) -> PathBuf {
        self.dir.join("apps").join(app)
    }

    /// Build the runtime object of an app from a staged directory (used by deploy and by crash recovery).
    fn load_stage(&self, stage: &Path) -> Result<Arc<AppRt>> {
        let signed: Signed = ciborium_from(&std::fs::read(stage.join("manifest.cbor"))?)?;
        let m: Manifest = signed.open("manifest", &self.ctl_pub)?;
        self.install_models(&m)?;
        let binding = BindingCell::new(self.make_backend(&m.app, &m.binding).or_else(|_| self.local_backend("r2q"))?);
        let wasm = match &m.wasm {
            Some(sha) => {
                let bytes = self.read_blob(sha)?;
                let app = self.rt.load(&bytes, binding.clone(), m.env.clone(), Some(self.dir.join("library"))).map_err(|e| anyhow!("{e}"))?;
                Some(Arc::new(app))
            }
            None => None,
        };
        let desc = format!("{:?}", m.binding);
        Ok(Arc::new(AppRt { manifest: m, signed, binding, binding_seq: Mutex::new(0), binding_desc: Mutex::new(desc), wasm, live: Live::new(), job: Mutex::new(None) }))
    }

    fn install_models(&self, m: &Manifest) -> Result<()> {
        let lib = self.dir.join("library");
        for e in &m.models {
            ensure!(e.name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'), "bad model name");
            let mut put = |shaopt: &Option<String>, fname: String| -> Result<()> {
                if let Some(sha) = shaopt {
                    let dst = lib.join(&fname);
                    if dst.exists() {
                        let have = hex::encode(sha256(&std::fs::read(&dst)?));
                        ensure!(&have == sha, "model file {fname} exists with a different hash");
                    } else {
                        let b = self.read_blob(sha)?;
                        let tmp = lib.join(format!(".{fname}.tmp"));
                        std::fs::write(&tmp, b)?;
                        std::fs::rename(tmp, dst)?;
                    }
                }
                Ok(())
            };
            put(&Some(e.r2q.clone()), format!("{}.r2q", e.name))?;
            put(&e.tflite, format!("{}.tflite", e.name))?;
            put(&e.edgetpu, format!("{}_edgetpu.tflite", e.name))?;
        }
        Ok(())
    }

    pub fn deploy(&self, signed: &Signed, fault: Fault) -> DeployResult {
        let _g = self.deploy_lock.lock().unwrap();
        let t0 = Instant::now();
        let fail = |d: String| DeployResult { ok: false, committed_seq: 0, detail: d, stage_ms: 0.0, health_ms: 0.0, commit_ms: 0.0 };
        let m: Manifest = match signed.open("manifest", &self.ctl_pub) {
            Ok(m) => m,
            Err(e) => return fail(format!("rejected: {e}")),
        };
        let cur_seq = self.apps.read().unwrap().get(&m.app).map(|a| a.manifest.seq);
        if let Some(c) = cur_seq {
            if m.seq <= c {
                return fail(format!("rejected: rollback/replay (seq {} <= {})", m.seq, c));
            }
        }
        if let Some(a) = &m.agent {
            if a != &self.self_sha {
                return fail("rejected: manifest issued for a different agent build".into());
            }
        }
        if m.app.is_empty() || !m.app.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return fail("rejected: bad app name".into());
        }
        let adir = self.app_dir(&m.app);
        let stage = adir.join(format!("stage-{}", m.seq));
        let _ = std::fs::remove_dir_all(&stage);
        let res = (|| -> Result<(Arc<AppRt>, f64, f64)> {
            std::fs::create_dir_all(&stage)?;
            let mut cb = Vec::new();
            ciborium_into(signed, &mut cb)?;
            std::fs::write(stage.join("manifest.cbor"), cb)?;
            let rt = self.load_stage(&stage).context("stage")?;
            let stage_ms = t0.elapsed().as_secs_f64() * 1e3;
            let th = Instant::now();
            let ok = if fault == Fault::FailHealth {
                false
            } else if let Some(w) = &rt.wasm {
                let mut s = w.session(&self.rt).map_err(|e| anyhow!("{e}"))?;
                s.health().map_err(|e| anyhow!("{e}"))?
            } else {
                // model pack: run every model once on the native engine
                rt.manifest.models.iter().all(|e| self.library.r2q(&e.name).map(|m| m.infer(&vec![0i8; m.in_len()]).is_ok()).unwrap_or(false))
            };
            ensure!(ok, "health check failed");
            Ok((rt, stage_ms, th.elapsed().as_secs_f64() * 1e3))
        })();
        let (rt, stage_ms, health_ms) = match res {
            Ok(x) => x,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&stage);
                return fail(format!("aborted before commit, previous version intact: {e:#}"));
            }
        };
        // ---- commit: keep `previous`, then atomically point `current` at the new stage ----
        let tc = Instant::now();
        let r = (|| -> Result<()> {
            let cur = adir.join("current");
            if cur.exists() {
                std::fs::copy(&cur, adir.join("previous"))?;
            }
            let tmp = adir.join("current.tmp");
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(format!("stage-{}", m.seq).as_bytes())?;
            f.sync_all()?;
            if fault == Fault::CrashBeforeCommit {
                std::process::abort();
            }
            std::fs::rename(&tmp, &cur)?;
            std::fs::File::open(&adir)?.sync_all()?;
            if fault == Fault::CrashAfterCommit {
                std::process::abort();
            }
            Ok(())
        })();
        if let Err(e) = r {
            let _ = std::fs::remove_dir_all(&stage);
            return fail(format!("commit failed: {e}"));
        }
        let seq = m.seq;
        let name = m.app.clone();
        if let Some(old) = self.apps.write().unwrap().insert(name.clone(), rt) {
            if let Some(j) = old.job.lock().unwrap().as_ref() {
                j.stop.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
        self.gc(&name, seq);
        DeployResult { ok: true, committed_seq: seq, detail: "committed".into(), stage_ms, health_ms, commit_ms: tc.elapsed().as_secs_f64() * 1e3 }
    }

    fn gc(&self, app: &str, keep: u64) {
        let adir = self.app_dir(app);
        let prev = std::fs::read_to_string(adir.join("previous")).unwrap_or_default();
        if let Ok(rd) = std::fs::read_dir(&adir) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if n.starts_with("stage-") && n != format!("stage-{keep}") && n != prev {
                    let _ = std::fs::remove_dir_all(e.path());
                }
            }
        }
    }

    /// Startup recovery: load `current` (or `previous` if current is damaged); discard any half-staged state.
    fn recover(&self) -> Result<()> {
        let apps = self.dir.join("apps");
        for e in std::fs::read_dir(&apps)?.flatten() {
            let adir = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            let _ = std::fs::remove_file(adir.join("current.tmp"));
            let mut loaded = None;
            for ptr in ["current", "previous"] {
                if let Ok(s) = std::fs::read_to_string(adir.join(ptr)) {
                    if let Ok(rt) = self.load_stage(&adir.join(s.trim())) {
                        loaded = Some(rt);
                        break;
                    }
                }
            }
            match loaded {
                Some(rt) => {
                    let keep = rt.manifest.seq;
                    self.apps.write().unwrap().insert(name.clone(), rt);
                    self.gc(&name, keep);
                }
                None => {
                    let _ = std::fs::remove_dir_all(&adir);
                }
            }
        }
        Ok(())
    }

    fn apply_peers(&self, s: &Signed) -> Result<()> {
        let pl: PeerList = s.open("peers", &self.ctl_pub)?;
        let mut seq = self.peer_seq.lock().unwrap();
        ensure!(pl.seq > *seq, "stale peer list");
        *seq = pl.seq;
        let mut w = self.allowed.write().unwrap();
        w.clear();
        w.insert(hex::decode(&self.bundle.ctl_cert_sha)?.try_into().map_err(|_| anyhow!("pin"))?);
        for p in &pl.peers {
            w.insert(p.cert_sha);
        }
        *self.devices.write().unwrap() = pl.peers.iter().filter(|p| p.device).map(|p| p.cert_sha).collect();
        *self.peers.write().unwrap() = pl.peers;
        Ok(())
    }

    // ---------------- request handling ----------------
    fn handle(&self, req: Req, peer_is_ctl: bool) -> Resp {
        match self.handle_inner(req, peer_is_ctl) {
            Ok(r) => r,
            Err(e) => Resp::Err(format!("{e:#}")),
        }
    }

    /// E8: one invocation of a deployed function for a device-tier client (or the controller), with a per-connection
    /// cache of guest instances (re-created when the function is redeployed).
    fn call(&self, cache: &mut HashMap<String, (u64, crate::wasmhost::Session)>, app: &str, req: u32) -> Resp {
        let r = (|| -> Result<Resp> {
            let rt = self.apps.read().unwrap().get(app).cloned().ok_or_else(|| anyhow!("no such app"))?;
            let wasm = rt.wasm.clone().ok_or_else(|| anyhow!("app has no function"))?;
            let seq = rt.manifest.seq;
            if cache.get(app).map(|(s, _)| *s != seq).unwrap_or(true) {
                cache.insert(app.to_string(), (seq, wasm.session(&self.rt).map_err(|e| anyhow!("{e}"))?));
            }
            let sess = &mut cache.get_mut(app).unwrap().1;
            let t = Instant::now();
            let (c, tm, _) = sess.handle(req).map_err(|e| anyhow!("{e}"))?;
            Ok(Resp::CallOut { checksum: c, service_us: t.elapsed().as_micros() as u64, nn_us: tm.nn_ns / 1000 })
        })();
        r.unwrap_or_else(|e| Resp::Err(format!("{e:#}")))
    }

    fn handle_inner(&self, req: Req, peer_is_ctl: bool) -> Result<Resp> {
        // NnInfer is the only request peers (non-controller) may send; devices may send only Call (handled in serve)
        if !peer_is_ctl && !matches!(req, Req::NnInfer { .. } | Req::HaveBlob { .. }) {
            bail!("not authorised");
        }
        Ok(match req {
            Req::Hello { nonce } => {
                let caps = caps(self);
                let public = self.ident.public();
                let mut mac = Hmac::<Sha256>::new_from_slice(self.bundle.token.as_bytes())?;
                mac.update(&nonce);
                mac.update(&public);
                mac.update(&self.ident.cert_sha());
                let mut cbor = Vec::new();
                ciborium_into(&caps, &mut cbor)?;
                let mut m = b"enroll\0".to_vec();
                m.extend_from_slice(&nonce);
                m.extend_from_slice(&sha256(&cbor));
                Resp::Enroll { public, caps, token_mac: mac.finalize().into_bytes().to_vec(), sig: self.ident.sign(&m) }
            }
            Req::PutBlob { data } => {
                let sha = hex::encode(sha256(&data));
                let p = self.blob_path(&sha);
                if !p.exists() {
                    let tmp = self.dir.join("blobs").join(format!(".{sha}.tmp"));
                    std::fs::write(&tmp, &data)?;
                    std::fs::rename(tmp, p)?;
                }
                Resp::Ok
            }
            Req::HaveBlob { sha } => Resp::Bool(sha.len() == 64 && self.blob_path(&sha).exists()),
            Req::SetPeers(s) => {
                self.apply_peers(&s)?;
                let mut cb = Vec::new();
                ciborium_into(&s, &mut cb)?;
                let tmp = self.dir.join("peers.cbor.tmp");
                std::fs::write(&tmp, cb)?;
                std::fs::rename(tmp, self.dir.join("peers.cbor"))?;
                Resp::Ok
            }
            Req::SetImpair(s) => {
                let im: Impair = s.open("impair", &self.ctl_pub)?;
                let mut cur = self.impair.write().unwrap();
                ensure!(im.seq > cur.seq, "stale impairment");
                *cur = im;
                Resp::Ok
            }
            Req::Deploy { manifest, fault } => Resp::Deploy(self.deploy(&manifest, fault)),
            Req::SetBinding(s) => {
                let c: BindingCmd = s.open("binding", &self.ctl_pub)?;
                let app = self.apps.read().unwrap().get(&c.app).cloned().ok_or_else(|| anyhow!("no such app"))?;
                let mut seq = app.binding_seq.lock().unwrap();
                ensure!(c.seq > *seq, "stale binding");
                let be = self.make_backend(&c.app, &c.binding)?;
                app.binding.set(be);
                if let Some(j) = app.job.lock().unwrap().as_ref() {
                    j.live.clear();
                }
                *seq = c.seq;
                *app.binding_desc.lock().unwrap() = format!("{:?}", c.binding);
                Resp::Ok
            }
            Req::Profile { app, model, backend, n } => {
                let be: Arc<dyn Backend> = if backend.starts_with("remote:") {
                    // remote:<peer>:<backend>
                    let mut it = backend[7..].splitn(2, ':');
                    let (peer, b) = (it.next().unwrap(), it.next().unwrap_or("r2q"));
                    self.make_backend(&app, &Binding::Remote { peer: peer.into(), backend: b.into() })?
                } else {
                    self.local_backend(&backend)?
                };
                let reference = self.library.r2q(&model)?;
                let mut call = vec![];
                let mut svc = vec![];
                let (mut maxd, mut mism) = (0i32, 0usize);
                let warm = if n < 10 { 2 } else { 20 };
                for i in 0..n + warm {
                    let x: Vec<i8> = (0..reference.in_len()).map(|j| ((i as usize * 31 + j * 17) % 251) as i8).collect();
                    let t = Instant::now();
                    let o = be.infer(&model, &x)?;
                    let dt = t.elapsed().as_nanos() as f64 / 1e3;
                    if i >= warm {
                        call.push(dt);
                        svc.push(o.service_us as f64);
                        let r = reference.infer(&x)?;
                        let d = r.iter().zip(&o.out).map(|(a, b)| (*a as i32 - *b as i32).abs()).max().unwrap_or(0);
                        maxd = maxd.max(d);
                        if d != 0 {
                            mism += 1;
                        }
                    }
                }
                call.sort_by(|a, b| a.partial_cmp(b).unwrap());
                svc.sort_by(|a, b| a.partial_cmp(b).unwrap());
                let q = |v: &Vec<f64>, p: f64| v[((v.len() - 1) as f64 * p).round() as usize];
                Resp::Profile(ProfileResult {
                    n,
                    svc_p50_us: q(&svc, 0.5),
                    mean_us: call.iter().sum::<f64>() / call.len() as f64,
                    p50_us: q(&call, 0.5),
                    p99_us: q(&call, 0.99),
                    max_diff_vs_r2q: maxd,
                    mismatch_frac: mism as f64 / n as f64,
                })
            }
            Req::RunStart(spec) => {
                let app = self.apps.read().unwrap().get(&spec.app).cloned().ok_or_else(|| anyhow!("no such app"))?;
                let wasm = app.wasm.clone().ok_or_else(|| anyhow!("app has no function"))?;
                let mut j = app.job.lock().unwrap();
                ensure!(j.as_ref().map(|x| x.handle.is_none()).unwrap_or(true), "run already active");
                let live = Live::new();
                *j = Some(runner::start(self.rt.clone(), wasm, spec, live)?);
                Resp::Ok
            }
            Req::RunCollect { app } => {
                let app = self.apps.read().unwrap().get(&app).cloned().ok_or_else(|| anyhow!("no such app"))?;
                let h = app.job.lock().unwrap().as_mut().and_then(|j| j.handle.take());
                match h {
                    Some(h) => Resp::Run(h.join().map_err(|_| anyhow!("run thread panicked"))?),
                    None => bail!("no active run"),
                }
            }
            Req::Stats { app } => {
                let app = self.apps.read().unwrap().get(&app).cloned().ok_or_else(|| anyhow!("no such app"))?;
                let mut s = app.job.lock().unwrap().as_ref().map(|j| j.live.snapshot()).unwrap_or_default();
                s.binding = Some(app.binding_desc.lock().unwrap().clone());
                s.seq = app.manifest.seq;
                Resp::Stats(s)
            }
            Req::Probe { peer, n } => {
                let p = self.peers.read().unwrap().iter().find(|p| p.id == peer).cloned().ok_or_else(|| anyhow!("unknown peer"))?;
                let cfg = client_config(&self.ident, pinset(&[p.cert_sha]), None)?;
                let mut c = dial(&p.addr, cfg, Duration::from_millis(800))?;
                let mut rtts = vec![];
                // paced like a real function (25 ms apart) with the same message type, so radio sleep states and send paths are included
                for i in 0..n {
                    if i > 0 {
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    let t = Instant::now();
                    rpc(&mut c, &Req::NnInfer { app: "packall".into(), model: "mlp64".into(), backend: "r2q".into(), input: vec![0u8; 64] })?;
                    rtts.push(t.elapsed().as_micros() as u32);
                }
                Resp::Rtts(rtts)
            }
            Req::Attest { nonce } => {
                let mut apps: Vec<(String, u64, String)> = self
                    .apps
                    .read()
                    .unwrap()
                    .values()
                    .map(|a| (a.manifest.app.clone(), a.manifest.seq, a.manifest.wasm.clone().unwrap_or_default()))
                    .collect();
                apps.sort();
                let att = Attestation { nonce: nonce.clone(), agent_sha: self.self_sha.clone(), kernel: rd_first("/proc/sys/kernel/osrelease"), board: self.board.clone(), apps };
                let mut cb = Vec::new();
                ciborium_into(&att, &mut cb)?;
                let mut m = b"attest\0".to_vec();
                m.extend_from_slice(&cb);
                Resp::Attest { att, sig: self.ident.sign(&m) }
            }
            Req::Info => {
                let mut apps: Vec<(String, u64)> = self.apps.read().unwrap().values().map(|a| (a.manifest.app.clone(), a.manifest.seq)).collect();
                apps.sort();
                Resp::Info { id: self.ident.id(), caps: caps(self), apps }
            }
            Req::Remove { app } => {
                if let Some(old) = self.apps.write().unwrap().remove(&app) {
                    if let Some(j) = old.job.lock().unwrap().as_ref() {
                        j.stop.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                }
                let _ = std::fs::remove_dir_all(self.app_dir(&app));
                Resp::Ok
            }
            Req::Call { .. } => bail!("Call is served per connection"),
            Req::NnInfer { app, model, backend, input } => {
                {
                    let g = self.apps.read().unwrap();
                    ensure!(g.contains_key(&app) || g.contains_key("packall"), "app {app} not deployed on this node");
                }
                let be = self.local_backend(&backend)?;
                let x: Vec<i8> = input.into_iter().map(|b| b as i8).collect();
                let o = be.infer(&model, &x)?;
                Resp::NnOut { output: o.out.into_iter().map(|v| v as u8).collect(), service_us: o.service_us }
            }
        })
    }

    pub fn serve(self: Arc<Self>, listen: &str) -> Result<()> {
        let l = TcpListener::bind(listen)?;
        let cfg = server_config(&self.ident, self.allowed.clone())?;
        let ctl_sha: [u8; 32] = hex::decode(&self.bundle.ctl_cert_sha)?.try_into().map_err(|_| anyhow!("pin"))?;
        eprintln!("r2-agent {} listening on {listen} board={} sha={}", self.ident.id(), self.board, &self.self_sha[..12]);
        for s in l.incoming() {
            let Ok(tcp) = s else { continue };
            let (a, cfg) = (self.clone(), cfg.clone());
            std::thread::spawn(move || {
                let _ = tcp.set_nodelay(true);
                let _ = tcp.set_read_timeout(Some(Duration::from_secs(600)));
                let conn = match ServerConnection::new(cfg) {
                    Ok(c) => c,
                    Err(_) => return,
                };
                let mut st = StreamOwned::new(conn, tcp);
                let mut sessions = HashMap::new();
                loop {
                    let req: Req = match read_frame(&mut st) {
                        Ok(r) => r,
                        Err(_) => return,
                    };
                    let peer = st.conn.peer_certificates().and_then(|c| c.first().map(|c| sha256(c.as_ref())));
                    let is_ctl = peer.map(|p| p == ctl_sha).unwrap_or(false);
                    let is_dev = !is_ctl && peer.map(|p| a.devices.read().unwrap().contains(&p)).unwrap_or(false);
                    let resp = match &req {
                        Req::Call { app, req } if is_ctl || is_dev => a.call(&mut sessions, app, *req),
                        _ if is_dev => Resp::Err("not authorised".into()),
                        _ => a.handle(req, is_ctl),
                    };
                    if write_frame(&mut st, &resp).is_err() {
                        return;
                    }
                }
            });
        }
        Ok(())
    }
}

pub fn ciborium_into<T: serde::Serialize>(v: &T, out: &mut Vec<u8>) -> Result<()> {
    r2_core::wire::write_frame(out, v)?;
    Ok(())
}
pub fn ciborium_from<T: serde::de::DeserializeOwned>(b: &[u8]) -> Result<T> {
    let mut r = b;
    r2_core::wire::read_frame(&mut r)
}

pub fn _tcp(_: TcpStream) {}
