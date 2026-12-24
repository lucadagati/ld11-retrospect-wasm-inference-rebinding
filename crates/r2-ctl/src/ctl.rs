//! Controller core: inventory, enrolment, signed manifests, peer distribution, RPC.
use anyhow::{anyhow, bail, ensure, Result};
use hmac::{Hmac, Mac};
use r2_core::ident::{sha256, verify, Identity};
use r2_core::proto::*;
use r2_core::tls::{client_config, pinset};
use r2_core::wire::{read_frame, write_frame};
use rustls::{ClientConnection, StreamOwned};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub type Conn = StreamOwned<ClientConnection, TcpStream>;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Dev {
    pub name: String,
    /// address the controller dials
    pub addr: String,
    /// address other agents dial (differs when a relay is in the path)
    pub peer_addr: Option<String>,
    pub token: String,
    pub enrolled: Option<Enrolled>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Enrolled {
    pub id: String,
    pub public: Vec<u8>,
    pub cert_sha: [u8; 32],
    pub caps: Caps,
}

pub struct Ctl {
    pub dir: PathBuf,
    pub ident: Identity,
    pub devs: Mutex<Vec<Dev>>,
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64
}

impl Ctl {
    pub fn open(dir: &Path) -> Result<Ctl> {
        let ident = Identity::load_or_create(&dir.join("ident"), "r2-ctl")?;
        let devs = match std::fs::read(dir.join("inventory.json")) {
            Ok(b) => serde_json::from_slice(&b)?,
            Err(_) => vec![],
        };
        Ok(Ctl { dir: dir.to_path_buf(), ident, devs: Mutex::new(devs) })
    }

    pub fn save(&self) -> Result<()> {
        std::fs::write(self.dir.join("inventory.json"), serde_json::to_vec_pretty(&*self.devs.lock().unwrap())?)?;
        Ok(())
    }

    pub fn bundle_for(&self, token: &str) -> serde_json::Value {
        serde_json::json!({"ctl_pub": hex::encode(self.ident.public()), "ctl_cert_sha": hex::encode(self.ident.cert_sha()), "token": token})
    }

    pub fn dev(&self, name: &str) -> Result<Dev> {
        self.devs.lock().unwrap().iter().find(|d| d.name == name).cloned().ok_or_else(|| anyhow!("unknown device {name}"))
    }

    fn dial(&self, addr: &str, cfg: Arc<rustls::ClientConfig>, to: Duration) -> Result<Conn> {
        let sa = addr.to_socket_addrs()?.next().ok_or_else(|| anyhow!("resolve {addr}"))?;
        let tcp = TcpStream::connect_timeout(&sa, to)?;
        tcp.set_nodelay(true)?;
        tcp.set_read_timeout(Some(Duration::from_secs(900)))?;
        let mut s = StreamOwned::new(ClientConnection::new(cfg, rustls::pki_types::ServerName::try_from("r2").unwrap())?, tcp);
        while s.conn.is_handshaking() {
            s.conn.complete_io(&mut s.sock)?;
        }
        Ok(s)
    }

    /// Connect to an agent with another identity (E8: a device-tier client's), pinning the agent's certificate.
    pub fn connect_as(&self, name: &str, ident: &Identity) -> Result<Conn> {
        let d = self.dev(name)?;
        let e = d.enrolled.as_ref().ok_or_else(|| anyhow!("{name} not enrolled"))?;
        let cfg = client_config(ident, pinset(&[e.cert_sha]), None)?;
        self.dial(&d.addr, cfg, Duration::from_secs(10))
    }

    pub fn connect(&self, name: &str) -> Result<Conn> {
        let d = self.dev(name)?;
        let e = d.enrolled.as_ref().ok_or_else(|| anyhow!("{name} not enrolled"))?;
        let cfg = client_config(&self.ident, pinset(&[e.cert_sha]), None)?;
        // The VPN path to a board on WiFi can stall for a few seconds (relayed Tailscale path): retry the
        // connection, which is safe because nothing has been sent yet. A failure after connecting is not retried.
        let mut last = None;
        for attempt in 0..4 {
            match self.dial(&d.addr, cfg.clone(), Duration::from_secs(10)) {
                Ok(c) => return Ok(c),
                Err(err) => {
                    last = Some(err);
                    std::thread::sleep(Duration::from_secs(1 << attempt));
                }
            }
        }
        Err(last.unwrap())
    }

    pub fn rpc(&self, name: &str, r: &Req) -> Result<Resp> {
        let mut c = self.connect(name)?;
        write_frame(&mut c, r)?;
        let resp: Resp = read_frame(&mut c)?;
        if let Resp::Err(e) = &resp {
            bail!("{name}: {e}");
        }
        Ok(resp)
    }

    pub fn enroll(&self, name: &str) -> Result<Enrolled> {
        let d = self.dev(name)?;
        let seen = Arc::new(Mutex::new(None));
        let cfg = client_config(&self.ident, pinset(&[]), Some(seen.clone()))?;
        let mut c = self.dial(&d.addr, cfg, Duration::from_secs(5))?;
        let nonce: Vec<u8> = (0..32).map(|_| rand::random::<u8>()).collect();
        write_frame(&mut c, &Req::Hello { nonce: nonce.clone() })?;
        let r: Resp = read_frame(&mut c)?;
        let Resp::Enroll { public, caps, token_mac, sig } = r else { bail!("unexpected reply {r:?}") };
        let cert_sha = seen.lock().unwrap().ok_or_else(|| anyhow!("no cert seen"))?;
        let mut mac = Hmac::<Sha256>::new_from_slice(d.token.as_bytes())?;
        mac.update(&nonce);
        mac.update(&public);
        mac.update(&cert_sha);
        mac.verify_slice(&token_mac).map_err(|_| anyhow!("enrolment token proof invalid (wrong token or MITM)"))?;
        let mut cbor = Vec::new();
        write_frame(&mut cbor, &caps)?;
        let mut m = b"enroll\0".to_vec();
        m.extend_from_slice(&nonce);
        m.extend_from_slice(&sha256(&cbor));
        ensure!(verify(&public, &m, &sig), "enrolment signature invalid");
        let e = Enrolled { id: hex::encode(&sha256(&public)[..8]), public, cert_sha, caps };
        for x in self.devs.lock().unwrap().iter_mut() {
            if x.name == name {
                x.enrolled = Some(e.clone());
            }
        }
        self.save()?;
        Ok(e)
    }

    /// Distribute the signed peer list (everyone knows everyone's id, address and pinned certificate).
    pub fn push_peers(&self) -> Result<()> {
        let devs = self.devs.lock().unwrap().clone();
        let peers: Vec<Peer> = devs
            .iter()
            .filter_map(|d| d.enrolled.as_ref().map(|e| Peer { id: d.name.clone(), addr: d.peer_addr.clone().unwrap_or(d.addr.clone()), cert_sha: e.cert_sha, device: false }))
            .chain(self.devices().into_iter().map(|(id, cert_sha)| Peer { id, addr: String::new(), cert_sha, device: true }))
            .collect();
        let pl = PeerList { seq: now_ms(), peers };
        let s = Signed::sign("peers", &self.ident, &pl)?;
        for d in devs.iter().filter(|d| d.enrolled.is_some()) {
            self.rpc(&d.name, &Req::SetPeers(s.clone()))?;
        }
        Ok(())
    }

    /// Device-tier clients (E8): `<state>/devices/<name>/cert.der`, created by `r2-ctl device-new <name>`.
    pub fn devices(&self) -> Vec<(String, [u8; 32])> {
        let mut v = vec![];
        if let Ok(rd) = std::fs::read_dir(self.dir.join("devices")) {
            for e in rd.flatten() {
                if let Ok(c) = std::fs::read(e.path().join("cert.der")) {
                    v.push((e.file_name().to_string_lossy().to_string(), sha256(&c)));
                }
            }
        }
        v.sort();
        v
    }

    pub fn put_blob(&self, dev: &str, data: &[u8]) -> Result<String> {
        let sha = hex::encode(sha256(data));
        if let Resp::Bool(true) = self.rpc(dev, &Req::HaveBlob { sha: sha.clone() })? {
            return Ok(sha);
        }
        self.rpc(dev, &Req::PutBlob { data: data.to_vec() })?;
        Ok(sha)
    }

    pub fn model_entry(&self, dev: &str, dir: &Path, name: &str, with_tflite: bool, with_tpu: bool) -> Result<ModelEntry> {
        let rd = |p: String| std::fs::read(dir.join(p));
        Ok(ModelEntry {
            name: name.into(),
            r2q: self.put_blob(dev, &rd(format!("{name}.r2q"))?)?,
            tflite: if with_tflite { Some(self.put_blob(dev, &rd(format!("{name}.tflite"))?)?) } else { None },
            edgetpu: if with_tpu { Some(self.put_blob(dev, &rd(format!("{name}_edgetpu.tflite"))?)?) } else { None },
        })
    }

    pub fn sign_manifest(&self, m: &Manifest) -> Result<Signed> {
        Signed::sign("manifest", &self.ident, m)
    }

    pub fn deploy(&self, dev: &str, m: &Manifest, fault: Fault) -> Result<DeployResult> {
        let s = self.sign_manifest(m)?;
        match self.rpc(dev, &Req::Deploy { manifest: s, fault })? {
            Resp::Deploy(d) => Ok(d),
            r => bail!("unexpected {r:?}"),
        }
    }

    pub fn set_binding(&self, dev: &str, app: &str, b: Binding) -> Result<()> {
        let s = Signed::sign("binding", &self.ident, &BindingCmd { app: app.into(), seq: now_ms(), binding: b })?;
        self.rpc(dev, &Req::SetBinding(s))?;
        Ok(())
    }

    /// With `R2_NETEM` set, the impairment is applied in the kernel of the board with tc netem
    /// (`$R2_NETEM <dev> <delay_ms> <jitter_ms> <loss_pct>`, all zero = clear, e.g. `ssh fog r2/scripts/impair_real.sh`)
    /// and the agent-side emulation is kept off; `stall_ms` has no meaning there (TCP retransmits for real).
    pub fn set_impair(&self, dev: &str, delay_ms: f64, jitter_ms: f64, loss_pct: f64, stall_ms: f64) -> Result<()> {
        if let Ok(cmd) = std::env::var("R2_NETEM") {
            let st = std::process::Command::new("bash").arg("-c").arg(format!("{cmd} {dev} {delay_ms} {jitter_ms} {loss_pct}")).status()?;
            anyhow::ensure!(st.success(), "R2_NETEM failed for {dev}");
            let s = Signed::sign("impair", &self.ident, &Impair { seq: now_ms(), ..Default::default() })?;
            self.rpc(dev, &Req::SetImpair(s))?;
            return Ok(());
        }
        let s = Signed::sign("impair", &self.ident, &Impair { seq: now_ms(), delay_ms, jitter_ms, loss_pct, stall_ms })?;
        self.rpc(dev, &Req::SetImpair(s))?;
        Ok(())
    }

    pub fn attest(&self, dev: &str) -> Result<Attestation> {
        let d = self.dev(dev)?;
        let e = d.enrolled.ok_or_else(|| anyhow!("not enrolled"))?;
        let nonce: Vec<u8> = (0..32).map(|_| rand::random::<u8>()).collect();
        let Resp::Attest { att, sig } = self.rpc(dev, &Req::Attest { nonce: nonce.clone() })? else { bail!("bad reply") };
        ensure!(att.nonce == nonce, "stale attestation");
        let mut cb = Vec::new();
        write_frame(&mut cb, &att)?;
        let mut m = b"attest\0".to_vec();
        m.extend_from_slice(&cb);
        ensure!(verify(&e.public, &m, &sig), "attestation signature invalid");
        Ok(att)
    }
}
