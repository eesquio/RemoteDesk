use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Impressão digital SHA-256 do certificado do dispositivo.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Fingerprint(pub [u8; 32]);

impl Fingerprint {
    pub fn of_certificate(cert_der: &[u8]) -> Self {
        Fingerprint(Sha256::digest(cert_der).into())
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn from_slice(b: &[u8]) -> Option<Self> {
        <[u8; 32]>::try_from(b).ok().map(Fingerprint)
    }

    /// Hexadecimal completo (64 caracteres).
    pub fn to_hex(&self) -> String {
        data_encoding::HEXLOWER.encode(&self.0)
    }

    pub fn from_hex(s: &str) -> Option<Self> {
        let bytes = data_encoding::HEXLOWER_PERMISSIVE.decode(s.trim().as_bytes()).ok()?;
        Self::from_slice(&bytes)
    }

    /// ID curto para exibição: 16 caracteres base32 em grupos de 4
    /// (80 bits do SHA-256). Ex.: `K7QD-2MXA-P4RT-9ZLE`.
    pub fn short_id(&self) -> String {
        let enc = data_encoding::BASE32_NOPAD.encode(&self.0[..10]);
        enc.as_bytes()
            .chunks(4)
            .map(|c| std::str::from_utf8(c).unwrap_or_default())
            .collect::<Vec<_>>()
            .join("-")
    }

    /// Verdadeiro se `prefix` (ID curto, com ou sem hífens, ou hex) identifica
    /// esta impressão digital.
    pub fn matches_id(&self, prefix: &str) -> bool {
        let p: String = prefix
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_uppercase();
        if p.len() < 8 {
            return false;
        }
        let short = self.short_id().replace('-', "");
        short.starts_with(&p) || self.to_hex().to_ascii_uppercase().starts_with(&p)
    }
}

impl std::fmt::Debug for Fingerprint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Fingerprint({})", self.short_id())
    }
}

impl std::fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.short_id())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_id_format() {
        let fp = Fingerprint::of_certificate(b"abc");
        let id = fp.short_id();
        assert_eq!(id.len(), 19);
        assert_eq!(id.matches('-').count(), 3);
        assert!(fp.matches_id(&id));
        assert!(fp.matches_id(&id.replace('-', "").to_lowercase()));
        assert!(!fp.matches_id("AB"));
    }

    #[test]
    fn hex_roundtrip() {
        let fp = Fingerprint::of_certificate(b"xyz");
        assert_eq!(Fingerprint::from_hex(&fp.to_hex()), Some(fp));
        assert_eq!(Fingerprint::from_hex("zz"), None);
    }
}
