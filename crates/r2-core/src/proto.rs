//! Control/data-plane messages.
use crate::ident::{verify, Identity};
use anyhow::{bail, Result};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

/// A payload signed by the controller. `domain` separates manifest / binding / peer-list signatures.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Signed {
    pub body: Vec<u8>,
    pub sig: Vec<u8>,
}

fn msg(domain: &str, body: &[u8]) -> Vec<u8> {
    let mut m = domain.as_bytes().to_vec();
    m.push(0);
    m.extend_from_slice(body);
    m
}

impl Signed {
    pub fn sign<T: Serialize>(domain: &str, id: &Identity, v: &T) -> Result<Signed> {
        let mut body = Vec::new();
        ciborium::into_writer(v, &mut body)?;
        let sig = id.sign(&msg(domain, &body));
        Ok(Signed { body, sig })
    }
    pub fn open<T: DeserializeOwned>(&self, domain: &str, ctl_pub: &[u8]) -> Result<T> {
        if !verify(ctl_pub, &msg(domain, &self.body), &self.sig) {
            bail!("bad signature ({domain})");
        }
        Ok(ciborium::from_reader(&self.body[..])?)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Caps {
    pub isa: String,
    pub kernel: String,
    pub hostname: String,
    pub board: String,
    pub mem_mb: u64,
    pub cores: u32,
    pub backends: Vec<String>,
    pub version: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum Binding {
    Local { backend: String },
    Remote { peer: String, backend: String },
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ModelEntry {
    pub name: String,
    pub r2q: String,
    pub tflite: Option<String>,
    pub edgetpu: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Manifest {
    pub app: String,
    /// monotonically increasing per app: anti-rollback
    pub seq: u64,
    /// None = model pack only (an accelerator host that serves remote inference for this app)
    pub wasm: Option<String>,
    pub models: Vec<ModelEntry>,
    pub env: Vec<(String, String)>,
    pub binding: Binding,
    pub slo_ms: f64,
    /// SHA-256 (hex) of the agent binary this manifest was issued for; None = any
    pub agent: Option<String>,
}

/// Application-layer impairment applied by an agent to its outgoing remote-inference calls (WAN emulation, controller-signed).
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Impair {
    pub seq: u64,
    pub delay_ms: f64,
    pub jitter_ms: f64,
    /// probability that a call stalls for `stall_ms` (models a TCP retransmission timeout after packet loss)
    pub loss_pct: f64,
    pub stall_ms: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct BindingCmd {
    pub app: String,
    pub seq: u64,
    pub binding: Binding,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Peer {
    pub id: String,
    pub addr: String,
    pub cert_sha: [u8; 32],
    /// device-tier client (E8): may only send `Req::Call`; never a remote engine
    #[serde(default)]
    pub device: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PeerList {
    pub seq: u64,
    pub peers: Vec<Peer>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub enum Fault {
    None,
    /// refuse health check (guest reports failure)
    FailHealth,
    /// abort the whole agent process after the commit marker is written but before the atomic rename
    CrashBeforeCommit,
    /// abort right after the atomic rename
    CrashAfterCommit,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct RunSpec {
    pub app: String,
    pub rate_hz: f64,
    pub duration_s: f64,
    pub warmup_s: f64,
    pub seed: u64,
    pub concurrency: u32,
    /// instantiate a fresh Wasm instance per request
    pub fresh: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct RunResult {
    pub issued: u64,
    pub errors: u64,
    pub dropped: u64,
    /// per completed request (after warm-up): sojourn time (arrival -> completion), time inside nn calls, backend service time (us)
    pub sojourn_us: Vec<u32>,
    pub nn_us: Vec<u32>,
    pub service_us: Vec<u32>,
    /// request-completion timestamps relative to run start, ms (for time-series analysis)
    pub t_ms: Vec<u32>,
    pub err_t_ms: Vec<u32>,
    pub checksum_xor: u64,
    /// CPU time (user+sys) consumed by the whole agent process during the run, ms, and its peak RSS at the end (kB)
    pub agent_cpu_ms: u64,
    pub agent_rss_kb: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct LiveStats {
    pub completed: u64,
    pub errors: u64,
    pub p50_us: u32,
    pub p99_us: u32,
    pub window: u32,
    pub binding: Option<String>,
    pub seq: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct ProfileResult {
    pub n: u32,
    pub svc_p50_us: f64,
    pub mean_us: f64,
    pub p50_us: f64,
    pub p99_us: f64,
    pub max_diff_vs_r2q: i32,
    pub mismatch_frac: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Attestation {
    pub nonce: Vec<u8>,
    pub agent_sha: String,
    pub kernel: String,
    pub board: String,
    pub apps: Vec<(String, u64, String)>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct DeployResult {
    pub ok: bool,
    pub committed_seq: u64,
    pub detail: String,
    pub stage_ms: f64,
    pub health_ms: f64,
    pub commit_ms: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub enum Req {
    /// controller -> agent, first contact: challenge for enrolment
    Hello { nonce: Vec<u8> },
    PutBlob { data: Vec<u8> },
    HaveBlob { sha: String },
    SetPeers(Signed),
    Deploy { manifest: Signed, fault: Fault },
    SetBinding(Signed),
    SetImpair(Signed),
    Profile { app: String, model: String, backend: String, n: u32 },
    RunStart(RunSpec),
    RunCollect { app: String },
    Stats { app: String },
    Probe { peer: String, n: u32 },
    Attest { nonce: Vec<u8> },
    Info,
    Remove { app: String },
    /// agent -> agent: remote inference
    NnInfer { app: String, model: String, backend: String, input: Vec<u8> },
    /// device-tier invocation (E8): run the deployed function `app` once on request index `req`, with its current binding
    Call { app: String, req: u32 },
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub enum Resp {
    Enroll { public: Vec<u8>, caps: Caps, token_mac: Vec<u8>, sig: Vec<u8> },
    Ok,
    Err(String),
    Bool(bool),
    Deploy(DeployResult),
    Profile(ProfileResult),
    Run(RunResult),
    Stats(LiveStats),
    Rtts(Vec<u32>),
    Attest { att: Attestation, sig: Vec<u8> },
    Info { id: String, caps: Caps, apps: Vec<(String, u64)> },
    NnOut { output: Vec<u8>, service_us: u64 },
    /// result of `Req::Call`: guest checksum, time in the agent (instance call) and in the inference engine
    CallOut { checksum: u32, service_us: u64, nn_us: u64 },
}
