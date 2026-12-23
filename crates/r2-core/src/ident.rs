//! Device/controller identity: Ed25519 key pair + self-signed certificate used only as a key container for TLS.
//! Trust is by public-key pinning, never by validity period (the Coral's clock is stuck in 2019).
use anyhow::{anyhow, Result};
use ring::signature::{Ed25519KeyPair, KeyPair, UnparsedPublicKey, ED25519};
use sha2::{Digest, Sha256};
use std::path::Path;

pub struct Identity {
    pub pkcs8: Vec<u8>,
    pub cert_der: Vec<u8>,
    kp: Ed25519KeyPair,
}

pub fn sha256(b: &[u8]) -> [u8; 32] {
    Sha256::digest(b).into()
}

impl Identity {
    pub fn generate(name: &str) -> Result<Identity> {
        let kp = rcgen::KeyPair::generate_for(&rcgen::PKCS_ED25519)?;
        let mut p = rcgen::CertificateParams::new(vec![name.to_string()])?;
        p.not_before = rcgen::date_time_ymd(2000, 1, 1);
        p.not_after = rcgen::date_time_ymd(4000, 1, 1);
        let cert = p.self_signed(&kp)?;
        Self::from_parts(kp.serialize_der(), cert.der().to_vec())
    }

    fn from_parts(pkcs8: Vec<u8>, cert_der: Vec<u8>) -> Result<Identity> {
        let kp = Ed25519KeyPair::from_pkcs8(&pkcs8).map_err(|e| anyhow!("pkcs8: {e}"))?;
        Ok(Identity { pkcs8, cert_der, kp })
    }

    pub fn load_or_create(dir: &Path, name: &str) -> Result<Identity> {
        std::fs::create_dir_all(dir)?;
        let (kp, cp) = (dir.join("key.pk8"), dir.join("cert.der"));
        if kp.exists() && cp.exists() {
            return Self::from_parts(std::fs::read(kp)?, std::fs::read(cp)?);
        }
        let id = Self::generate(name)?;
        std::fs::write(&kp, &id.pkcs8)?;
        std::fs::write(&cp, &id.cert_der)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&kp, std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(id)
    }

    pub fn public(&self) -> Vec<u8> {
        self.kp.public_key().as_ref().to_vec()
    }
    pub fn cert_sha(&self) -> [u8; 32] {
        sha256(&self.cert_der)
    }
    pub fn id(&self) -> String {
        hex::encode(&sha256(&self.public())[..8])
    }
    pub fn sign(&self, msg: &[u8]) -> Vec<u8> {
        self.kp.sign(msg).as_ref().to_vec()
    }
}

pub fn verify(public: &[u8], msg: &[u8], sig: &[u8]) -> bool {
    UnparsedPublicKey::new(&ED25519, public).verify(msg, sig).is_ok()
}
