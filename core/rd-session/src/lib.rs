//! Sessões do RemoteDesk.
//!
//! - [`Host`]: recebe conexões, conduz pareamentos, verifica autorização e
//!   permissões, pede aprovação ao usuário e mantém as sessões ativas.
//! - [`Client`]: pareia com um Host e abre sessões autenticadas.
//!
//! Todas as decisões de autorização são tomadas no Host.

mod client;
mod error;
mod host;
pub mod services;

pub use client::{Client, ClientSession, SessionEnd, VideoReceiver};
pub use error::SessionError;
pub use host::{ApprovalRequest, Host, HostConfig, HostEvent, SessionInfo};

pub use rd_auth::PairingCode;
pub use rd_protocol::{
    HostMessage, InputEvent, MonitorInfo, MouseButton, Permissions, Platform, RejectReason,
    VideoPacket, VideoSettings,
};

use std::time::Duration;

/// Tempo máximo para concluir handshake e mensagens iniciais.
pub(crate) const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// Tempo padrão para o usuário do Host responder a uma solicitação.
pub const DEFAULT_APPROVAL_TIMEOUT: Duration = Duration::from_secs(30);

/// Resolve um endereço digitado pelo usuário: `IP`, `IP:porta`, `[IPv6]:porta`,
/// `nome` ou `nome:porta`. Sem porta, usa a porta padrão.
pub async fn resolve_address(input: &str) -> Result<std::net::SocketAddr, SessionError> {
    use std::net::{IpAddr, SocketAddr};
    let s = input.trim();
    if s.is_empty() {
        return Err(SessionError::Protocol("endereço vazio"));
    }
    if let Ok(a) = s.parse::<SocketAddr>() {
        return Ok(a);
    }
    if let Ok(ip) = s.parse::<IpAddr>() {
        return Ok(SocketAddr::new(ip, rd_protocol::DEFAULT_PORT));
    }
    let with_port = if s.contains(':') {
        s.to_string()
    } else {
        format!("{s}:{}", rd_protocol::DEFAULT_PORT)
    };
    let mut addrs = tokio::net::lookup_host(with_port)
        .await
        .map_err(|_| SessionError::Protocol("não foi possível resolver o endereço"))?;
    // Prefere IPv4 (o Host escuta em IPv4 nesta versão).
    let all: Vec<SocketAddr> = addrs.by_ref().collect();
    all.iter()
        .find(|a| a.is_ipv4())
        .or_else(|| all.first())
        .copied()
        .ok_or(SessionError::Protocol("endereço não encontrado"))
}

/// Nome do computador local (Windows: `COMPUTERNAME`).
pub fn local_device_name() -> String {
    std::env::var("COMPUTERNAME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Meu dispositivo".to_string())
}
