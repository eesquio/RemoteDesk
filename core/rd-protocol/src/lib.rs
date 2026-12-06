//! Protocolo de aplicação do RemoteDesk.
//!
//! Todas as mensagens trafegam dentro de uma conexão QUIC já autenticada por
//! TLS 1.3 mútuo (ver `rd-transport`). Este crate define apenas o formato das
//! mensagens e o enquadramento (prefixo de tamanho + `postcard`).

mod framing;
mod messages;

pub use framing::{read_frame, write_frame, FrameError};
pub use messages::*;

/// Versão do protocolo de aplicação. Incrementar em mudanças incompatíveis.
pub const PROTOCOL_VERSION: u16 = 3;

/// Identificador ALPN negociado no TLS. Conexões com outro ALPN são recusadas.
pub const ALPN: &[u8] = b"remotedesk/1";

/// Porta UDP padrão do Host.
pub const DEFAULT_PORT: u16 = 47820;

/// Tamanho máximo de uma mensagem do canal de controle.
pub const MAX_CONTROL_FRAME: usize = 64 * 1024;

/// Tamanho máximo de um quadro de vídeo codificado.
pub const MAX_VIDEO_FRAME: usize = 16 * 1024 * 1024;

/// Tamanho máximo de um evento de entrada.
pub const MAX_INPUT_FRAME: usize = 8 * 1024;

/// Tamanho máximo do nome de dispositivo aceito (em caracteres).
pub const MAX_DEVICE_NAME_CHARS: usize = 64;

/// Códigos de encerramento de conexão (QUIC application close codes).
pub mod close_code {
    pub const NORMAL: u32 = 0;
    pub const REVOKED: u32 = 1;
    pub const REPLACED: u32 = 2;
    pub const HOST_SHUTDOWN: u32 = 3;
    pub const PROTOCOL_ERROR: u32 = 4;
    pub const REJECTED: u32 = 5;
}

/// Endereço de rede local/privada: o Host só aceita conexões destes.
///
/// IPv4: loopback, 10/8, 172.16/12, 192.168/16, link-local 169.254/16 e
/// 100.64/10 (faixa compartilhada usada pelo Tailscale).
/// IPv6: loopback, ULA fc00::/7 (inclui Tailscale fd7a:...), link-local fe80::/10.
/// Endereços públicos (internet) são recusados: o RemoteDesk não deve ficar
/// exposto à internet, mesmo com autenticação.
pub fn is_private_address(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || (o[0] == 100 && (o[1] & 0b1100_0000) == 64)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_private_address(IpAddr::V4(v4));
            }
            let s = v6.segments();
            v6.is_loopback() || (s[0] & 0xfe00) == 0xfc00 || (s[0] & 0xffc0) == 0xfe80
        }
    }
}

/// Normaliza um nome de dispositivo recebido da rede: remove caracteres de
/// controle, espaços extras e limita o tamanho.
pub fn sanitize_device_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_DEVICE_NAME_CHARS)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "Dispositivo sem nome".to_string()
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_address_classification() {
        let p = |s: &str| is_private_address(s.parse().unwrap());
        for ok in [
            "127.0.0.1", "10.1.2.3", "172.16.0.1", "172.31.255.255", "192.168.0.200",
            "169.254.1.1", "100.64.0.1", "100.127.255.254", "::1", "fd7a:115c:a1e0::1",
            "fe80::1", "::ffff:192.168.0.10",
        ] {
            assert!(p(ok), "{ok} deveria ser privado");
        }
        for bad in [
            "203.0.113.10", "8.8.8.8", "172.32.0.1", "100.128.0.1", "100.63.255.255",
            "2001:4860:4860::8888", "::ffff:8.8.8.8",
        ] {
            assert!(!p(bad), "{bad} deveria ser público");
        }
    }

    #[test]
    fn sanitize_removes_control_chars_and_limits_size() {
        assert_eq!(sanitize_device_name("  PC\u{0007} do Pai \n"), "PC do Pai");
        assert_eq!(sanitize_device_name("   "), "Dispositivo sem nome");
        let long = "a".repeat(200);
        assert_eq!(sanitize_device_name(&long).chars().count(), MAX_DEVICE_NAME_CHARS);
    }
}
