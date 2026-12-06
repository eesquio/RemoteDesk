//! Transporte do RemoteDesk: QUIC (quinn) + TLS 1.3 (rustls, provedor `ring`).
//!
//! Regras de segurança aplicadas aqui:
//! - Somente TLS 1.3 e ALPN `remotedesk/1`.
//! - Autenticação MÚTUA obrigatória: o Host exige certificado do cliente;
//!   conexões anônimas são recusadas no handshake.
//! - Os certificados são autoassinados por dispositivo. A confiança não vem
//!   de uma autoridade certificadora, e sim da impressão digital:
//!   * o cliente fixa (pin) a impressão digital do Host salva no pareamento;
//!   * o Host identifica o cliente pela impressão digital e consulta a lista
//!     de dispositivos autorizados (camada `rd-session`).
//! - A posse da chave privada é sempre comprovada pela assinatura do
//!   handshake TLS 1.3 (verificada com os algoritmos do provedor).

mod verifier;

use rd_identity::{DeviceIdentity, Fingerprint};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub use quinn::{Connection, ConnectionError, Endpoint, Incoming, RecvStream, SendStream, VarInt};

/// Nome de servidor usado no TLS (não é verificado; a identidade é a impressão digital).
const SERVER_NAME: &str = "remotedesk";
const KEEP_ALIVE: Duration = Duration::from_secs(4);
const IDLE_TIMEOUT_MS: u32 = 15_000;

#[derive(Debug, thiserror::Error)]
pub enum TransportError {
    #[error("configuração TLS inválida: {0}")]
    Tls(#[from] rustls::Error),
    #[error("falha ao abrir porta de rede: {0}")]
    Io(#[from] std::io::Error),
    #[error("falha ao conectar: {0}")]
    Connect(#[from] quinn::ConnectError),
    #[error("conexão falhou: {0}")]
    Connection(#[from] quinn::ConnectionError),
    #[error("a identidade do computador remoto não confere com a cadastrada")]
    HostIdentityMismatch,
    #[error("o dispositivo remoto não apresentou certificado")]
    MissingPeerCertificate,
    #[error("configuração QUIC inválida: {0}")]
    Quic(String),
}

/// Como o cliente deve confiar no Host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostTrust {
    /// Aceita somente o Host com esta impressão digital (conexões normais).
    Pinned(Fingerprint),
    /// Aceita qualquer certificado válido. Usado APENAS no pareamento, em que
    /// a identidade é confirmada pelo SPAKE2 vinculado às impressões digitais.
    PairingOnly,
}

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn cert_and_key(identity: &DeviceIdentity) -> (Vec<CertificateDer<'static>>, PrivateKeyDer<'static>) {
    let cert = CertificateDer::from(identity.certificate_der().to_vec());
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(identity.private_key_pkcs8_der().to_vec()));
    (vec![cert], key)
}

fn transport_config() -> Arc<quinn::TransportConfig> {
    let mut t = quinn::TransportConfig::default();
    t.keep_alive_interval(Some(KEEP_ALIVE));
    t.max_idle_timeout(Some(VarInt::from_u32(IDLE_TIMEOUT_MS).into()));
    Arc::new(t)
}

/// Cria o endpoint do Host, escutando em `bind`.
pub fn server_endpoint(identity: &DeviceIdentity, bind: SocketAddr) -> Result<Endpoint, TransportError> {
    let provider = provider();
    let (certs, key) = cert_and_key(identity);
    let mut tls = rustls::ServerConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(Arc::new(verifier::AnyDeviceClientVerifier::new(provider)))
        .with_single_cert(certs, key)?;
    tls.alpn_protocols = vec![rd_protocol::ALPN.to_vec()];
    let quic = quinn::crypto::rustls::QuicServerConfig::try_from(tls)
        .map_err(|e| TransportError::Quic(e.to_string()))?;
    let mut server = quinn::ServerConfig::with_crypto(Arc::new(quic));
    server.transport_config(transport_config());
    Ok(Endpoint::server(server, bind)?)
}

/// Cria um endpoint de cliente adequado à família de endereço do destino.
pub fn client_endpoint(target: SocketAddr) -> Result<Endpoint, TransportError> {
    let bind: SocketAddr = if target.is_ipv6() {
        "[::]:0".parse().expect("endereço fixo válido")
    } else {
        "0.0.0.0:0".parse().expect("endereço fixo válido")
    };
    Ok(Endpoint::client(bind)?)
}

/// Conecta ao Host apresentando a identidade local.
pub async fn connect(
    endpoint: &Endpoint,
    identity: &DeviceIdentity,
    addr: SocketAddr,
    trust: HostTrust,
) -> Result<Connection, TransportError> {
    let provider = provider();
    let mismatch = Arc::new(AtomicBool::new(false));
    let verifier = verifier::HostVerifier::new(provider.clone(), trust, mismatch.clone());
    let (certs, key) = cert_and_key(identity);
    let mut tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_client_auth_cert(certs, key)?;
    tls.alpn_protocols = vec![rd_protocol::ALPN.to_vec()];
    let quic = quinn::crypto::rustls::QuicClientConfig::try_from(tls)
        .map_err(|e| TransportError::Quic(e.to_string()))?;
    let mut cfg = quinn::ClientConfig::new(Arc::new(quic));
    cfg.transport_config(transport_config());

    match endpoint.connect_with(cfg, addr, SERVER_NAME)?.await {
        Ok(conn) => Ok(conn),
        Err(_) if mismatch.load(Ordering::SeqCst) => Err(TransportError::HostIdentityMismatch),
        Err(e) => Err(e.into()),
    }
}

/// Impressão digital do certificado apresentado pelo outro lado.
pub fn peer_fingerprint(conn: &Connection) -> Result<Fingerprint, TransportError> {
    let identity = conn
        .peer_identity()
        .ok_or(TransportError::MissingPeerCertificate)?;
    let certs = identity
        .downcast::<Vec<CertificateDer<'static>>>()
        .map_err(|_| TransportError::MissingPeerCertificate)?;
    let first = certs.first().ok_or(TransportError::MissingPeerCertificate)?;
    Ok(Fingerprint::of_certificate(first.as_ref()))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn server() -> (DeviceIdentity, Endpoint, SocketAddr) {
        let id = DeviceIdentity::generate().unwrap();
        let ep = server_endpoint(&id, "127.0.0.1:0".parse().unwrap()).unwrap();
        let addr = ep.local_addr().unwrap();
        (id, ep, addr)
    }

    #[tokio::test]
    async fn mutual_tls_exposes_both_fingerprints() {
        let (host_id, host_ep, addr) = server().await;
        let client_id = DeviceIdentity::generate().unwrap();
        let expected_client = client_id.fingerprint();

        let accept = tokio::spawn(async move {
            let conn = host_ep.accept().await.unwrap().await.unwrap();
            peer_fingerprint(&conn).unwrap()
        });

        let ep = client_endpoint(addr).unwrap();
        let conn = connect(&ep, &client_id, addr, HostTrust::Pinned(host_id.fingerprint()))
            .await
            .unwrap();
        assert_eq!(peer_fingerprint(&conn).unwrap(), host_id.fingerprint());
        assert_eq!(accept.await.unwrap(), expected_client);
    }

    #[tokio::test]
    async fn pinned_mismatch_is_detected() {
        let (_host_id, host_ep, addr) = server().await;
        tokio::spawn(async move {
            if let Some(inc) = host_ep.accept().await {
                let _ = inc.await;
            }
        });
        let client_id = DeviceIdentity::generate().unwrap();
        let ep = client_endpoint(addr).unwrap();
        let other = DeviceIdentity::generate().unwrap().fingerprint();
        let r = connect(&ep, &client_id, addr, HostTrust::Pinned(other)).await;
        assert!(matches!(r, Err(TransportError::HostIdentityMismatch)), "{r:?}");
    }

    #[tokio::test]
    async fn client_without_certificate_is_refused() {
        let (_host_id, host_ep, addr) = server().await;
        let server_task = tokio::spawn(async move {
            match host_ep.accept().await {
                Some(inc) => inc.await.is_ok(),
                None => false,
            }
        });

        // Cliente anônimo: não apresenta certificado.
        let provider = provider();
        let verifier = verifier::HostVerifier::new(
            provider.clone(),
            HostTrust::PairingOnly,
            Arc::new(AtomicBool::new(false)),
        );
        let mut tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(verifier))
            .with_no_client_auth();
        tls.alpn_protocols = vec![rd_protocol::ALPN.to_vec()];
        let quic = quinn::crypto::rustls::QuicClientConfig::try_from(tls).unwrap();
        let cfg = quinn::ClientConfig::new(Arc::new(quic));
        let ep = client_endpoint(addr).unwrap();
        let result = async {
            let conn = ep.connect_with(cfg, addr, SERVER_NAME).unwrap().await?;
            // Em TLS 1.3 o cliente pode concluir antes de o servidor validar;
            // a recusa aparece ao usar a conexão.
            let (mut s, _r) = conn.open_bi().await?;
            s.write_all(b"x").await.map_err(|_| quinn::ConnectionError::LocallyClosed)?;
            conn.closed().await;
            Ok::<_, quinn::ConnectionError>(())
        }
        .await;
        let _ = result;
        assert!(!server_task.await.unwrap(), "o Host não pode aceitar cliente anônimo");
    }

    #[tokio::test]
    async fn wrong_alpn_is_refused() {
        let (host_id, host_ep, addr) = server().await;
        tokio::spawn(async move {
            if let Some(inc) = host_ep.accept().await {
                let _ = inc.await;
            }
        });
        let client_id = DeviceIdentity::generate().unwrap();
        let provider = provider();
        let verifier = verifier::HostVerifier::new(
            provider.clone(),
            HostTrust::Pinned(host_id.fingerprint()),
            Arc::new(AtomicBool::new(false)),
        );
        let (certs, key) = cert_and_key(&client_id);
        let mut tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(verifier))
            .with_client_auth_cert(certs, key)
            .unwrap();
        tls.alpn_protocols = vec![b"outro/1".to_vec()];
        let quic = quinn::crypto::rustls::QuicClientConfig::try_from(tls).unwrap();
        let cfg = quinn::ClientConfig::new(Arc::new(quic));
        let ep = client_endpoint(addr).unwrap();
        assert!(ep.connect_with(cfg, addr, SERVER_NAME).unwrap().await.is_err());
    }
}
