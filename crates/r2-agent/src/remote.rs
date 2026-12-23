//! Remote NN backend: forwards inference to a peer agent over pinned mTLS 1.3 (persistent connections).
use crate::nn::{Backend, InferOut};
use anyhow::{anyhow, bail, Result};
use r2_core::proto::{Impair, Req, Resp};
use r2_core::wire::{read_frame, write_frame};
use rustls::{ClientConfig, ClientConnection, StreamOwned};
use std::net::TcpStream;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

pub type Conn = StreamOwned<ClientConnection, TcpStream>;

pub fn dial(addr: &str, cfg: Arc<ClientConfig>, timeout: Duration) -> Result<Conn> {
    use std::net::ToSocketAddrs;
    let sa = addr.to_socket_addrs()?.next().ok_or_else(|| anyhow!("resolve {addr}"))?;
    let tcp = TcpStream::connect_timeout(&sa, timeout)?;
    tcp.set_nodelay(true)?;
    tcp.set_read_timeout(Some(timeout))?;
    tcp.set_write_timeout(Some(timeout))?;
    let name = rustls::pki_types::ServerName::try_from("r2").unwrap();
    let c = ClientConnection::new(cfg, name)?;
    let mut s = StreamOwned::new(c, tcp);
    // force the handshake now so that pin failures surface here
    use std::io::Write;
    s.flush()?;
    while s.conn.is_handshaking() {
        s.conn.complete_io(&mut s.sock)?;
    }
    Ok(s)
}

pub fn rpc(c: &mut Conn, r: &Req) -> Result<Resp> {
    write_frame(c, r)?;
    read_frame(c)
}

pub struct PeerBackend {
    pub addr: String,
    pub cfg: Arc<ClientConfig>,
    pub app: String,
    pub backend: String,
    pub timeout: Duration,
    pool: Vec<Mutex<Option<Conn>>>,
    pub impair: Arc<RwLock<Impair>>,
}

impl PeerBackend {
    pub fn new(addr: &str, cfg: Arc<ClientConfig>, app: &str, backend: &str, timeout: Duration, impair: Arc<RwLock<Impair>>) -> Self {
        PeerBackend { addr: addr.into(), cfg, app: app.into(), backend: backend.into(), timeout, pool: (0..4).map(|_| Mutex::new(None)).collect(), impair }
    }
}

impl Backend for PeerBackend {
    fn infer(&self, model: &str, x: &[i8]) -> Result<InferOut> {
        {
            let im = self.impair.read().unwrap().clone();
            if im.delay_ms > 0.0 || im.loss_pct > 0.0 {
                let r = |s: u64| ((s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407)) >> 33) as f64 / (1u64 << 31) as f64;
                let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as u64;
                let mut d = im.delay_ms + (r(t) * 2.0 - 1.0) * im.jitter_ms;
                if r(t ^ 0xABCDEF) * 100.0 < im.loss_pct {
                    d += im.stall_ms;
                }
                if d > 0.0 {
                    std::thread::sleep(Duration::from_secs_f64(d / 1e3));
                }
            }
        }
        let req = Req::NnInfer { app: self.app.clone(), model: model.into(), backend: self.backend.clone(), input: x.iter().map(|&v| v as u8).collect() };
        let mut guard = None;
        for m in &self.pool {
            if let Ok(g) = m.try_lock() {
                guard = Some(g);
                break;
            }
        }
        let mut g = match guard {
            Some(g) => g,
            None => self.pool[0].lock().unwrap(),
        };
        for attempt in 0..2 {
            if g.is_none() {
                *g = Some(dial(&self.addr, self.cfg.clone(), self.timeout)?);
            }
            match rpc(g.as_mut().unwrap(), &req) {
                Ok(Resp::NnOut { output, service_us }) => {
                    return Ok(InferOut { out: output.into_iter().map(|b| b as i8).collect(), service_us })
                }
                Ok(Resp::Err(e)) => bail!("peer: {e}"),
                Ok(_) => bail!("unexpected reply"),
                Err(e) => {
                    *g = None;
                    if attempt == 1 {
                        return Err(e);
                    }
                }
            }
        }
        unreachable!()
    }
}
