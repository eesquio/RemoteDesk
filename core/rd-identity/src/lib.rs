//! Identidade persistente do dispositivo.
//!
//! Cada instalação gera um par de chaves Ed25519 e um certificado X.509
//! autoassinado. O certificado é apresentado no TLS mútuo; a impressão
//! digital (SHA-256 do certificado) é a identidade do dispositivo e não
//! depende de nome, IP ou rede.
//!
//! A chave privada nunca é gravada em texto puro: ela é protegida por um
//! [`SecretProtector`] (DPAPI no Windows; Android Keystore no Android).

mod fingerprint;
mod protector;

pub use fingerprint::Fingerprint;
pub use protector::SecretProtector;
#[cfg(windows)]
pub use protector::DpapiProtector;

use serde::{Deserialize, Serialize};
use std::path::Path;
use zeroize::Zeroizing;

#[derive(Debug, thiserror::Error)]
pub enum IdentityError {
    #[error("falha ao gerar certificado: {0}")]
    Generate(#[from] rcgen::Error),
    #[error("erro de E/S no arquivo de identidade: {0}")]
    Io(#[from] std::io::Error),
    #[error("arquivo de identidade corrompido ou de versão desconhecida")]
    Corrupt,
    #[error("falha na proteção da chave privada: {0}")]
    Protection(String),
}

const IDENTITY_FILE_VERSION: u8 = 1;

#[derive(Serialize, Deserialize)]
struct IdentityFile {
    version: u8,
    cert_der: Vec<u8>,
    protected_key: Vec<u8>,
}

/// Identidade do dispositivo local (certificado + chave privada).
pub struct DeviceIdentity {
    cert_der: Vec<u8>,
    key_der: Zeroizing<Vec<u8>>,
    fingerprint: Fingerprint,
}

impl std::fmt::Debug for DeviceIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Nunca imprime a chave privada.
        f.debug_struct("DeviceIdentity")
            .field("fingerprint", &self.fingerprint)
            .finish_non_exhaustive()
    }
}

impl DeviceIdentity {
    /// Gera uma nova identidade em memória.
    pub fn generate() -> Result<Self, IdentityError> {
        let key_pair = rcgen::KeyPair::generate_for(&rcgen::PKCS_ED25519)?;
        let mut params = rcgen::CertificateParams::new(vec!["remotedesk".to_string()])?;
        let mut dn = rcgen::DistinguishedName::new();
        dn.push(rcgen::DnType::CommonName, "RemoteDesk Device");
        params.distinguished_name = dn;
        let cert = params.self_signed(&key_pair)?;
        let cert_der = cert.der().to_vec();
        let key_der = Zeroizing::new(key_pair.serialize_der());
        Ok(Self::from_parts(cert_der, key_der))
    }

    fn from_parts(cert_der: Vec<u8>, key_der: Zeroizing<Vec<u8>>) -> Self {
        let fingerprint = Fingerprint::of_certificate(&cert_der);
        Self {
            cert_der,
            key_der,
            fingerprint,
        }
    }

    /// Carrega a identidade de `path`; se não existir, gera e salva uma nova.
    pub fn load_or_create(
        path: &Path,
        protector: &dyn SecretProtector,
    ) -> Result<Self, IdentityError> {
        if path.exists() {
            Self::load(path, protector)
        } else {
            let id = Self::generate()?;
            id.save(path, protector)?;
            Ok(id)
        }
    }

    pub fn load(path: &Path, protector: &dyn SecretProtector) -> Result<Self, IdentityError> {
        let bytes = std::fs::read(path)?;
        let file: IdentityFile = postcard::from_bytes(&bytes).map_err(|_| IdentityError::Corrupt)?;
        if file.version != IDENTITY_FILE_VERSION || file.cert_der.is_empty() {
            return Err(IdentityError::Corrupt);
        }
        let key_der = protector.unprotect(&file.protected_key)?;
        // Valida que a chave é utilizável antes de aceitar o arquivo.
        rcgen::KeyPair::try_from(key_der.as_slice()).map_err(|_| IdentityError::Corrupt)?;
        Ok(Self::from_parts(file.cert_der, key_der))
    }

    /// Salva de forma atômica (arquivo temporário + renomear).
    pub fn save(&self, path: &Path, protector: &dyn SecretProtector) -> Result<(), IdentityError> {
        let protected_key = protector.protect(&self.key_der)?;
        let file = IdentityFile {
            version: IDENTITY_FILE_VERSION,
            cert_der: self.cert_der.clone(),
            protected_key,
        };
        let bytes = postcard::to_stdvec(&file).map_err(|_| IdentityError::Corrupt)?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, &bytes)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn fingerprint(&self) -> Fingerprint {
        self.fingerprint
    }

    pub fn certificate_der(&self) -> &[u8] {
        &self.cert_der
    }

    /// Chave privada PKCS#8 (DER). Uso restrito à camada de transporte.
    pub fn private_key_pkcs8_der(&self) -> &[u8] {
        &self.key_der
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Protetor reversível usado SOMENTE em testes para validar o formato
    /// do arquivo independentemente do sistema operacional.
    struct XorTestProtector;
    impl SecretProtector for XorTestProtector {
        fn protect(&self, plain: &[u8]) -> Result<Vec<u8>, IdentityError> {
            Ok(plain.iter().map(|b| b ^ 0x5a).collect())
        }
        fn unprotect(&self, blob: &[u8]) -> Result<Zeroizing<Vec<u8>>, IdentityError> {
            Ok(Zeroizing::new(blob.iter().map(|b| b ^ 0x5a).collect()))
        }
    }

    #[test]
    fn generate_produces_distinct_identities() {
        let a = DeviceIdentity::generate().unwrap();
        let b = DeviceIdentity::generate().unwrap();
        assert_ne!(a.fingerprint(), b.fingerprint());
    }

    #[test]
    fn identity_persists_across_loads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("device.rdid");
        let first = DeviceIdentity::load_or_create(&path, &XorTestProtector).unwrap();
        let second = DeviceIdentity::load_or_create(&path, &XorTestProtector).unwrap();
        assert_eq!(first.fingerprint(), second.fingerprint());
        assert_eq!(first.private_key_pkcs8_der(), second.private_key_pkcs8_der());
    }

    #[test]
    fn private_key_is_not_stored_in_plain_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("device.rdid");
        let id = DeviceIdentity::load_or_create(&path, &XorTestProtector).unwrap();
        let raw = std::fs::read(&path).unwrap();
        let key = id.private_key_pkcs8_der();
        assert!(!raw.windows(key.len()).any(|w| w == key));
    }

    #[test]
    fn corrupt_file_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("device.rdid");
        std::fs::write(&path, b"lixo").unwrap();
        assert!(matches!(
            DeviceIdentity::load(&path, &XorTestProtector),
            Err(IdentityError::Corrupt)
        ));
    }

    #[test]
    fn debug_does_not_leak_key() {
        let id = DeviceIdentity::generate().unwrap();
        let s = format!("{id:?}");
        assert!(!s.contains("key_der"));
    }
}
