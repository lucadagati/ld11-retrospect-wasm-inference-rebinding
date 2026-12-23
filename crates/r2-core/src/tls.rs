//! mTLS 1.3 with raw certificate pinning (SHA-256 of the DER certificate). Validity periods are ignored.
use crate::ident::{sha256, Identity};
use anyhow::{anyhow, Result};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerifier, ServerCertVerified};
use rustls::crypto::{ring as rp, verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{ClientConfig, DigitallySignedStruct, DistinguishedName, Error, ServerConfig, SignatureScheme};
use std::collections::HashSet;
use std::sync::{Arc, Mutex, RwLock};

pub type PinSet = Arc<RwLock<HashSet<[u8; 32]>>>;

pub fn pinset(items: &[[u8; 32]]) -> PinSet {
    Arc::new(RwLock::new(items.iter().cloned().collect()))
}

fn provider() -> Arc<CryptoProvider> {
    Arc::new(rp::default_provider())
}

#[derive(Debug)]
struct Pin {
    pins: PinSet,
    /// trust-on-first-use capture (enrolment only): accept any and remember what we saw
    capture: Option<Arc<Mutex<Option<[u8; 32]>>>>,
    prov: Arc<CryptoProvider>,
}

impl Pin {
    fn check(&self, c: &CertificateDer<'_>) -> bool {
        let h = sha256(c.as_ref());
        if let Some(cap) = &self.capture {
            *cap.lock().unwrap() = Some(h);
            return true;
        }
        self.pins.read().unwrap().contains(&h)
    }
}

impl ServerCertVerifier for Pin {
    fn verify_server_cert(&self, e: &CertificateDer<'_>, _i: &[CertificateDer<'_>], _n: &ServerName<'_>, _o: &[u8], _t: UnixTime) -> Result<ServerCertVerified, Error> {
        if self.check(e) { Ok(ServerCertVerified::assertion()) } else { Err(Error::General("unpinned server certificate".into())) }
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(m, c, d, &self.prov.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(m, c, d, &self.prov.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.prov.signature_verification_algorithms.supported_schemes()
    }
}

impl ClientCertVerifier for Pin {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    fn verify_client_cert(&self, e: &CertificateDer<'_>, _i: &[CertificateDer<'_>], _t: UnixTime) -> Result<ClientCertVerified, Error> {
        if self.check(e) { Ok(ClientCertVerified::assertion()) } else { Err(Error::General("unpinned client certificate".into())) }
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(m, c, d, &self.prov.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(m, c, d, &self.prov.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.prov.signature_verification_algorithms.supported_schemes()
    }
}

fn key_of(id: &Identity) -> PrivateKeyDer<'static> {
    PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(id.pkcs8.clone()))
}

pub fn server_config(id: &Identity, allowed_clients: PinSet) -> Result<Arc<ServerConfig>> {
    let prov = provider();
    let v = Arc::new(Pin { pins: allowed_clients, capture: None, prov: prov.clone() });
    let c = ServerConfig::builder_with_provider(prov)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(v)
        .with_single_cert(vec![CertificateDer::from(id.cert_der.clone())], key_of(id))
        .map_err(|e| anyhow!("{e}"))?;
    Ok(Arc::new(c))
}

/// `capture`: Some(slot) = accept any server certificate and store its hash (first contact / enrolment only).
pub fn client_config(id: &Identity, server_pins: PinSet, capture: Option<Arc<Mutex<Option<[u8; 32]>>>>) -> Result<Arc<ClientConfig>> {
    let prov = provider();
    let v = Arc::new(Pin { pins: server_pins, capture, prov: prov.clone() });
    let c = ClientConfig::builder_with_provider(prov)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(v)
        .with_client_auth_cert(vec![CertificateDer::from(id.cert_der.clone())], key_of(id))
        .map_err(|e| anyhow!("{e}"))?;
    Ok(Arc::new(c))
}
