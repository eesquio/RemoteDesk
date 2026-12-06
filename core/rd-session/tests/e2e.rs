//! Testes de ponta a ponta: Host e Client reais conversando por QUIC em
//! 127.0.0.1, cada um com sua identidade e banco de dados.

use rd_identity::DeviceIdentity;
use rd_session::{
    Client, ClientSession, Host, HostConfig, HostEvent, PairingCode, Permissions, RejectReason,
    SessionEnd, SessionError,
};
use rd_storage::Database;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;

struct Side {
    identity: Arc<DeviceIdentity>,
    db: Arc<Database>,
}

fn side() -> Side {
    Side {
        identity: Arc::new(DeviceIdentity::generate().unwrap()),
        db: Arc::new(Database::open_in_memory().unwrap()),
    }
}

fn host_config(approval_timeout: Duration) -> HostConfig {
    HostConfig {
        device_name: "PC do Pai".into(),
        bind: "127.0.0.1:0".parse().unwrap(),
        approval_timeout,
        ..HostConfig::default()
    }
}

fn start_host(s: &Side, approval_timeout: Duration) -> (Host, UnboundedReceiver<HostEvent>, SocketAddr) {
    let (host, rx) = Host::start(s.identity.clone(), s.db.clone(), host_config(approval_timeout)).unwrap();
    let addr = host.local_addr().unwrap();
    (host, rx, addr)
}

fn client(s: &Side) -> Client {
    Client::new(s.identity.clone(), s.db.clone(), "Tablet".into())
}

/// Responde automaticamente às aprovações com `answer` (None = não responde).
fn auto_answer(mut rx: UnboundedReceiver<HostEvent>, answer: Option<bool>) -> tokio::task::JoinHandle<Vec<String>> {
    tokio::spawn(async move {
        let mut seen = Vec::new();
        let mut pending = Vec::new();
        while let Some(ev) = rx.recv().await {
            match ev {
                HostEvent::ApprovalRequested(req) => {
                    seen.push("approval".to_string());
                    match answer {
                        Some(true) => req.approve(),
                        Some(false) => req.deny(),
                        None => pending.push(req),
                    }
                }
                HostEvent::DevicePaired(_) => seen.push("paired".into()),
                HostEvent::PairingFailed { .. } => seen.push("pair_failed".into()),
                HostEvent::SessionStarted(_) => seen.push("started".into()),
                HostEvent::SessionEnded { reason, .. } => seen.push(format!("ended:{reason}")),
                HostEvent::ConnectionRejected { reason, .. } => seen.push(format!("rejected:{reason:?}")),
            }
        }
        seen
    })
}

async fn pair(h: &Host, c: &Client, addr: SocketAddr) {
    let code = h.start_pairing();
    c.pair(addr, &code).await.expect("pareamento deve funcionar");
}

async fn connect(c: &Client, host: &Host, addr: SocketAddr) -> Result<ClientSession, SessionError> {
    c.connect(host.fingerprint(), addr, Permissions::ALL, || {}).await
}

#[tokio::test]
async fn pair_then_supervised_connect_and_ping() {
    let hs = side();
    let cs = side();
    let (host, rx, addr) = start_host(&hs, Duration::from_secs(5));
    let events = auto_answer(rx, Some(true));
    let c = client(&cs);

    pair(&host, &c, addr).await;
    // Host registrou o cliente; cliente registrou o Host.
    let devices = hs.db.list_authorized_devices().unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].fingerprint, cs.identity.fingerprint());
    assert!(!devices[0].unattended, "não supervisionado deve vir desativado");
    let known = cs.db.list_known_hosts().unwrap();
    assert_eq!(known.len(), 1);
    assert_eq!(known[0].name, "PC do Pai");
    assert_eq!(known[0].fingerprint, hs.identity.fingerprint());

    let mut waited = false;
    let session = c
        .connect(host.fingerprint(), addr, Permissions::ALL, || waited = true)
        .await
        .unwrap();
    assert!(waited, "conexão supervisionada deve aguardar aprovação");
    assert_eq!(session.granted, Permissions::ALL);
    assert_eq!(host.active_sessions().len(), 1);
    let rtt = session.ping().await.unwrap();
    assert!(rtt < Duration::from_secs(1));

    session.disconnect().await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(host.active_sessions().is_empty());
    host.shutdown().await;
    let seen = events.await.unwrap();
    assert!(seen.contains(&"paired".to_string()));
    assert!(seen.contains(&"approval".to_string()));
    assert!(seen.contains(&"started".to_string()));
    assert!(seen.iter().any(|s| s.starts_with("ended:")));
}

#[tokio::test]
async fn wrong_code_is_rejected_and_code_burns_after_limit() {
    let hs = side();
    let cs = side();
    let (host, rx, addr) = start_host(&hs, Duration::from_secs(5));
    let _events = auto_answer(rx, Some(true));
    let c = client(&cs);
    let real = host.start_pairing();
    // Gera um código garantidamente diferente.
    let wrong = loop {
        let w = PairingCode::generate();
        if w != real {
            break w;
        }
    };
    for _ in 0..4 {
        let r = c.pair(addr, &wrong).await;
        assert!(
            matches!(r, Err(SessionError::Rejected(RejectReason::PairingFailed))),
            "{r:?}"
        );
    }
    // 5ª tentativa: o IP é bloqueado (5 falhas) e/ou o código esgota.
    let _ = c.pair(addr, &wrong).await;
    // Mesmo com o código certo, não pareia mais.
    let r = c.pair(addr, &real).await;
    assert!(r.is_err(), "código deveria estar invalidado/IP bloqueado: {r:?}");
    assert!(hs.db.list_authorized_devices().unwrap().is_empty());
    assert!(cs.db.list_known_hosts().unwrap().is_empty());
    host.shutdown().await;
}

#[tokio::test]
async fn pairing_without_open_window_is_rejected() {
    let hs = side();
    let cs = side();
    let (host, rx, addr) = start_host(&hs, Duration::from_secs(5));
    let _events = auto_answer(rx, Some(true));
    let c = client(&cs);
    let r = c.pair(addr, &PairingCode::generate()).await;
    assert!(matches!(r, Err(SessionError::Rejected(RejectReason::PairingNotActive))), "{r:?}");
    host.shutdown().await;
}

#[tokio::test]
async fn expired_code_is_rejected() {
    let hs = side();
    let cs = side();
    let (host, rx, addr) = start_host(&hs, Duration::from_secs(5));
    let _events = auto_answer(rx, Some(true));
    let code = host.start_pairing_with_ttl(Duration::from_millis(1));
    tokio::time::sleep(Duration::from_millis(20)).await;
    let r = client(&cs).pair(addr, &code).await;
    assert!(matches!(r, Err(SessionError::Rejected(RejectReason::PairingNotActive))), "{r:?}");
    host.shutdown().await;
}

#[tokio::test]
async fn code_pairs_only_one_device() {
    let hs = side();
    let (host, rx, addr) = start_host(&hs, Duration::from_secs(5));
    let _events = auto_answer(rx, Some(true));
    let code = host.start_pairing();
    client(&side()).pair(addr, &code).await.unwrap();
    let r = client(&side()).pair(addr, &code).await;
    assert!(matches!(r, Err(SessionError::Rejected(RejectReason::PairingNotActive))), "{r:?}");
    host.shutdown().await;
}

#[tokio::test]
async fn unknown_device_is_blocked() {
    let hs = side();
    let cs = side();
    let (host, rx, addr) = start_host(&hs, Duration::from_secs(5));
    let _events = auto_answer(rx, Some(true));
    let r = connect(&client(&cs), &host, addr).await;
    assert!(matches!(r, Err(SessionError::Rejected(RejectReason::UnknownDevice))), "{r:?}");
    assert!(host.active_sessions().is_empty());
    host.shutdown().await;
}

#[tokio::test]
async fn user_denial_and_timeout() {
    let hs = side();
    let cs = side();
    // Recusa.
    let (host, rx, addr) = start_host(&hs, Duration::from_secs(5));
    let _events = auto_answer(rx, Some(false));
    let c = client(&cs);
    pair(&host, &c, addr).await;
    let r = connect(&c, &host, addr).await;
    assert!(matches!(r, Err(SessionError::Rejected(RejectReason::DeniedByUser))), "{r:?}");
    host.shutdown().await;

    // Sem resposta: expira.
    let (host, rx, addr) = start_host(&hs, Duration::from_millis(300));
    let _events = auto_answer(rx, None);
    let r = connect(&c, &host, addr).await;
    assert!(matches!(r, Err(SessionError::Rejected(RejectReason::ApprovalTimeout))), "{r:?}");
    host.shutdown().await;
}

#[tokio::test]
async fn unattended_skips_approval_only_when_enabled() {
    let hs = side();
    let cs = side();
    // Nenhuma aprovação será dada: só conecta se for não supervisionado.
    let (host, rx, addr) = start_host(&hs, Duration::from_millis(300));
    let _events = auto_answer(rx, None);
    let c = client(&cs);
    pair(&host, &c, addr).await;

    let r = connect(&c, &host, addr).await;
    assert!(matches!(r, Err(SessionError::Rejected(RejectReason::ApprovalTimeout))));

    hs.db.set_device_unattended(&cs.identity.fingerprint(), true).unwrap();
    let mut waited = false;
    let s = c
        .connect(host.fingerprint(), addr, Permissions::ALL, || waited = true)
        .await
        .unwrap();
    assert!(!waited);
    assert!(host.active_sessions()[0].unattended);
    s.disconnect().await;
    host.shutdown().await;
}

#[tokio::test]
async fn permissions_are_enforced_by_host() {
    let hs = side();
    let cs = side();
    let (host, rx, addr) = start_host(&hs, Duration::from_secs(5));
    let _events = auto_answer(rx, Some(true));
    let c = client(&cs);
    pair(&host, &c, addr).await;
    let view_only = Permissions {
        view_screen: true,
        ..Permissions::NONE
    };
    hs.db
        .set_device_permissions(&cs.identity.fingerprint(), view_only)
        .unwrap();

    // Pede tudo, recebe só visualização.
    let s = connect(&c, &host, addr).await.unwrap();
    assert_eq!(s.granted, view_only);
    s.disconnect().await;

    // Pede apenas arquivos, que não estão autorizados: recusado.
    let files_only = Permissions {
        send_files: true,
        ..Permissions::NONE
    };
    let r = c.connect(host.fingerprint(), addr, files_only, || {}).await;
    assert!(matches!(r, Err(SessionError::Rejected(RejectReason::NoPermission))), "{r:?}");
    host.shutdown().await;
}

#[tokio::test]
async fn revoke_closes_active_session_and_blocks_reconnect() {
    let hs = side();
    let cs = side();
    let (host, rx, addr) = start_host(&hs, Duration::from_secs(5));
    let _events = auto_answer(rx, Some(true));
    let c = client(&cs);
    pair(&host, &c, addr).await;
    let s = connect(&c, &host, addr).await.unwrap();

    assert!(host.revoke_device(&cs.identity.fingerprint()).unwrap());
    let end = tokio::time::timeout(Duration::from_secs(3), s.closed()).await.unwrap();
    assert_eq!(end, SessionEnd::Revoked);
    assert!(host.active_sessions().is_empty());

    let r = connect(&c, &host, addr).await;
    assert!(matches!(r, Err(SessionError::Rejected(RejectReason::UnknownDevice))), "{r:?}");
    host.shutdown().await;
}

#[tokio::test]
async fn revocation_by_other_process_ends_session_on_next_check() {
    let hs = side();
    let cs = side();
    let (host, rx, addr) = start_host(&hs, Duration::from_secs(5));
    let _events = auto_answer(rx, Some(true));
    let c = client(&cs);
    pair(&host, &c, addr).await;
    let s = connect(&c, &host, addr).await.unwrap();
    // Revoga direto no banco, sem passar pelo objeto Host.
    hs.db.revoke_device(&cs.identity.fingerprint()).unwrap();
    let _ = s.ping().await;
    let end = tokio::time::timeout(Duration::from_secs(3), s.closed()).await.unwrap();
    assert_eq!(end, SessionEnd::Revoked);
    host.shutdown().await;
}

#[tokio::test]
async fn reconnect_replaces_previous_session() {
    let hs = side();
    let cs = side();
    let (host, rx, addr) = start_host(&hs, Duration::from_secs(5));
    let _events = auto_answer(rx, Some(true));
    let c = client(&cs);
    pair(&host, &c, addr).await;
    let first = connect(&c, &host, addr).await.unwrap();
    let second = connect(&c, &host, addr).await.unwrap();
    let end = tokio::time::timeout(Duration::from_secs(3), first.closed()).await.unwrap();
    assert_eq!(end, SessionEnd::Replaced);
    assert_eq!(host.active_sessions().len(), 1);
    assert!(second.ping().await.is_ok());
    second.disconnect().await;
    host.shutdown().await;
}

#[tokio::test]
async fn impostor_host_is_detected() {
    // Cliente pareado com o Host A; um Host B (outra identidade) responde no
    // endereço: a conexão deve falhar por identidade divergente.
    let hs_a = side();
    let hs_b = side();
    let cs = side();
    let (host_a, rx_a, addr_a) = start_host(&hs_a, Duration::from_secs(5));
    let _ea = auto_answer(rx_a, Some(true));
    let c = client(&cs);
    pair(&host_a, &c, addr_a).await;
    let a_fp = host_a.fingerprint();
    host_a.shutdown().await;

    let (host_b, rx_b, addr_b) = start_host(&hs_b, Duration::from_secs(5));
    let _eb = auto_answer(rx_b, Some(true));
    let r = c.connect(a_fp, addr_b, Permissions::ALL, || {}).await;
    assert!(
        matches!(
            r,
            Err(SessionError::Transport(rd_transport::TransportError::HostIdentityMismatch))
        ),
        "{r:?}"
    );
    host_b.shutdown().await;
}

#[tokio::test]
async fn host_shutdown_is_reported_to_client() {
    let hs = side();
    let cs = side();
    let (host, rx, addr) = start_host(&hs, Duration::from_secs(5));
    let _events = auto_answer(rx, Some(true));
    let c = client(&cs);
    pair(&host, &c, addr).await;
    let s = connect(&c, &host, addr).await.unwrap();
    host.shutdown().await;
    let end = tokio::time::timeout(Duration::from_secs(3), s.closed()).await.unwrap();
    assert_eq!(end, SessionEnd::HostShutdown);
}
