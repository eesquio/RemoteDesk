//! Host ("Meu Computador") exposto à interface: ativar/desativar o acesso
//! remoto, pareamento, aprovações e sessões ativas.

use crate::api::app::state;
use crate::frb_generated::StreamSink;
use anyhow::{anyhow, Result};
use rd_identity::Fingerprint;
use rd_session::{ApprovalRequest, Host, HostConfig, HostEvent, SessionInfo};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

const SETTING_HOST_ENABLED: &str = "host.enabled";
const SETTING_HOST_PORT: &str = "host.port";

/// Sessão ativa, para o indicador e a lista.
#[derive(Debug, Clone)]
pub struct SessionView {
    pub session_id: String,
    pub device_name: String,
    pub device_id: String,
    pub platform: String,
    pub remote: String,
    pub permissions: Vec<String>,
    pub can_control: bool,
    pub unattended: bool,
    pub started_at: i64,
}

/// Estado do Host para a tela "Meu Computador".
#[derive(Debug, Clone)]
pub struct HostStatus {
    pub running: bool,
    /// Preferência salva: ativar o acesso remoto ao abrir o aplicativo.
    pub enabled_setting: bool,
    pub port: u16,
    /// Endereços IPv4 locais (rede doméstica, Tailscale etc.).
    pub addresses: Vec<String>,
    pub sessions: Vec<SessionView>,
    pub pairing_active: bool,
    pub screen_sharing: bool,
}

/// Código de pareamento exibido ao usuário.
#[derive(Debug, Clone)]
pub struct PairingInfo {
    pub code: String,
    pub expires_in_secs: u32,
    pub addresses: Vec<String>,
}

/// Tipo de evento enviado à interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostUiEventKind {
    ApprovalRequested,
    DevicePaired,
    PairingFailed,
    SessionStarted,
    SessionEnded,
    ConnectionRejected,
}

/// Evento enviado à interface. Os campos usados dependem de `kind`.
#[derive(Debug, Clone)]
pub struct HostUiEvent {
    pub kind: HostUiEventKind,
    /// Pedidos de aprovação: identificador para responder.
    pub request_id: u64,
    pub device_name: String,
    pub device_id: String,
    pub platform: String,
    pub remote: String,
    pub permissions: Vec<String>,
    pub timeout_secs: u32,
    /// Motivo (sessão encerrada / conexão recusada).
    pub reason: String,
    pub session: Option<SessionView>,
}

impl HostUiEvent {
    fn new(kind: HostUiEventKind) -> Self {
        Self {
            kind,
            request_id: 0,
            device_name: String::new(),
            device_id: String::new(),
            platform: String::new(),
            remote: String::new(),
            permissions: Vec::new(),
            timeout_secs: 0,
            reason: String::new(),
            session: None,
        }
    }
}

struct HostRuntime {
    host: Host,
    port: u16,
    // Anúncio na rede local (enquanto o acesso remoto estiver ativo).
    _advertiser: Option<rd_discovery::Advertiser>,
}

pub(crate) fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("remotedesk-net")
            .enable_all()
            .build()
            .expect("runtime de rede")
    })
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn host_slot() -> &'static Mutex<Option<HostRuntime>> {
    static H: OnceLock<Mutex<Option<HostRuntime>>> = OnceLock::new();
    H.get_or_init(|| Mutex::new(None))
}

fn sink_slot() -> &'static Mutex<Option<StreamSink<HostUiEvent>>> {
    static S: OnceLock<Mutex<Option<StreamSink<HostUiEvent>>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(None))
}

fn approvals() -> &'static Mutex<HashMap<u64, ApprovalRequest>> {
    static A: OnceLock<Mutex<HashMap<u64, ApprovalRequest>>> = OnceLock::new();
    A.get_or_init(|| Mutex::new(HashMap::new()))
}

static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);

fn emit(ev: HostUiEvent) {
    if let Some(sink) = lock(sink_slot()).as_ref() {
        let _ = sink.add(ev);
    }
}

fn hex(id: &[u8; 16]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

fn session_view(s: &SessionInfo) -> SessionView {
    SessionView {
        session_id: hex(&s.id),
        device_name: s.device_name.clone(),
        device_id: s.device_fingerprint.short_id(),
        platform: s.platform.label().to_string(),
        remote: s.remote.to_string(),
        permissions: s.granted.describe().into_iter().map(String::from).collect(),
        can_control: s.granted.control_input,
        unattended: s.unattended,
        started_at: s.started_at,
    }
}

/// Endereços IPv4 privados úteis para conexão (rede local e Tailscale;
/// exclui loopback, link-local e endereços públicos).
fn local_addresses(port: u16) -> Vec<String> {
    let mut v: Vec<String> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.is_loopback())
        .filter_map(|i| match i.ip() {
            // Só endereços de rede local/privada (o Host recusa os públicos).
            std::net::IpAddr::V4(ip)
                if !ip.is_link_local() && rd_protocol::is_private_address(ip.into()) =>
            {
                Some(format!("{ip}:{port}"))
            }
            _ => None,
        })
        .collect();
    v.sort();
    v.dedup();
    v
}

/// Assina os eventos do Host (chamado uma vez pela interface).
pub fn host_events(sink: StreamSink<HostUiEvent>) -> Result<()> {
    *lock(sink_slot()) = Some(sink);
    Ok(())
}

/// Liga o acesso remoto deste computador.
pub fn host_start() -> Result<HostStatus> {
    let s = state()?;
    if lock(host_slot()).is_none() {
        let port: u16 = s
            .db
            .get_setting(SETTING_HOST_PORT)?
            .and_then(|p| p.parse().ok())
            .unwrap_or(rd_protocol::DEFAULT_PORT);
        let config = HostConfig {
            device_name: s.device_name.clone(),
            bind: std::net::SocketAddr::from(([0, 0, 0, 0], port)),
            ..HostConfig::default()
        };
        #[cfg(windows)]
        let services: Option<Arc<dyn rd_session::services::HostServices>> =
            Some(Arc::new(rd_host_windows::WindowsHostServices::new()));
        #[cfg(not(windows))]
        let services: Option<Arc<dyn rd_session::services::HostServices>> = None;

        let rt = runtime();
        let _guard = rt.enter();
        let (host, mut events) =
            Host::start_with_services(s.identity.clone(), s.db.clone(), config, services)
                .map_err(|e| anyhow!("Não foi possível ativar o acesso remoto (porta {port} em uso?): {e}"))?;
        rt.spawn(async move {
            while let Some(ev) = events.recv().await {
                forward(ev);
            }
        });
        let advertiser = match rd_discovery::Advertiser::start(
            &s.device_name,
            &s.identity.fingerprint().short_id(),
            &s.identity.fingerprint().to_hex(),
            port,
        ) {
            Ok(a) => Some(a),
            Err(e) => {
                // Sem descoberta automática a conexão por endereço continua funcionando.
                tracing::warn!("anúncio na rede local indisponível: {e}");
                None
            }
        };
        *lock(host_slot()) = Some(HostRuntime {
            host,
            port,
            _advertiser: advertiser,
        });
    }
    s.db.set_setting(SETTING_HOST_ENABLED, "true")?;
    host_status()
}

fn forward(ev: HostEvent) {
    use HostUiEventKind as K;
    match ev {
        HostEvent::ApprovalRequested(req) => {
            let id = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
            let ui = HostUiEvent {
                request_id: id,
                device_name: req.device.name.clone(),
                device_id: req.device.fingerprint.short_id(),
                platform: req.device.platform.label().to_string(),
                remote: req.remote.to_string(),
                permissions: req.granted_if_approved.describe().into_iter().map(String::from).collect(),
                timeout_secs: rd_session::DEFAULT_APPROVAL_TIMEOUT.as_secs() as u32,
                ..HostUiEvent::new(K::ApprovalRequested)
            };
            lock(approvals()).insert(id, req);
            crate::attention::request_attention();
            emit(ui);
            // Remove o pedido após o prazo (o Host já terá recusado).
            runtime().spawn(async move {
                tokio::time::sleep(rd_session::DEFAULT_APPROVAL_TIMEOUT + Duration::from_secs(5)).await;
                lock(approvals()).remove(&id);
            });
        }
        HostEvent::DevicePaired(d) => emit(HostUiEvent {
            device_name: d.name,
            device_id: d.fingerprint.short_id(),
            platform: d.platform.label().to_string(),
            ..HostUiEvent::new(K::DevicePaired)
        }),
        HostEvent::PairingFailed { remote } => emit(HostUiEvent {
            remote: remote.to_string(),
            ..HostUiEvent::new(K::PairingFailed)
        }),
        HostEvent::SessionStarted(s) => {
            crate::attention::request_attention();
            let view = session_view(&s);
            emit(HostUiEvent {
                device_name: view.device_name.clone(),
                device_id: view.device_id.clone(),
                remote: view.remote.clone(),
                session: Some(view),
                ..HostUiEvent::new(K::SessionStarted)
            })
        }
        HostEvent::SessionEnded { session, reason } => {
            let view = session_view(&session);
            emit(HostUiEvent {
                device_name: view.device_name.clone(),
                reason,
                session: Some(view),
                ..HostUiEvent::new(K::SessionEnded)
            })
        }
        HostEvent::ConnectionRejected {
            remote,
            device_name,
            reason,
        } => emit(HostUiEvent {
            device_name: device_name.unwrap_or_else(|| "Dispositivo desconhecido".into()),
            remote: remote.to_string(),
            reason: reason.message().to_string(),
            ..HostUiEvent::new(K::ConnectionRejected)
        }),
    }
}

/// Desliga o acesso remoto (encerra sessões ativas).
pub fn host_stop() -> Result<HostStatus> {
    let taken = lock(host_slot()).take();
    if let Some(h) = taken {
        runtime().block_on(h.host.shutdown());
    }
    // Recusa pedidos pendentes.
    for (_, r) in lock(approvals()).drain() {
        r.deny();
    }
    if let Ok(s) = state() {
        s.db.set_setting(SETTING_HOST_ENABLED, "false")?;
    }
    host_status()
}

pub fn host_status() -> Result<HostStatus> {
    let s = state()?;
    let enabled_setting = s.db.get_setting(SETTING_HOST_ENABLED)?.as_deref() == Some("true");
    let guard = lock(host_slot());
    Ok(match guard.as_ref() {
        Some(h) => HostStatus {
            running: true,
            enabled_setting,
            port: h.port,
            addresses: local_addresses(h.port),
            sessions: h.host.active_sessions().iter().map(session_view).collect(),
            pairing_active: h.host.pairing_expires_in().is_some(),
            screen_sharing: cfg!(windows),
        },
        None => HostStatus {
            running: false,
            enabled_setting,
            port: rd_protocol::DEFAULT_PORT,
            addresses: Vec::new(),
            sessions: Vec::new(),
            pairing_active: false,
            screen_sharing: cfg!(windows),
        },
    })
}

/// Abre uma janela de pareamento (código de uso único, 5 minutos).
pub fn host_start_pairing() -> Result<PairingInfo> {
    let guard = lock(host_slot());
    let h = guard
        .as_ref()
        .ok_or_else(|| anyhow!("Ative o acesso remoto antes de adicionar um dispositivo."))?;
    let code = h.host.start_pairing();
    Ok(PairingInfo {
        code: code.display(),
        expires_in_secs: h.host.pairing_expires_in().map(|d| d.as_secs() as u32).unwrap_or(0),
        addresses: local_addresses(h.port),
    })
}

pub fn host_cancel_pairing() -> Result<()> {
    if let Some(h) = lock(host_slot()).as_ref() {
        h.host.cancel_pairing();
    }
    Ok(())
}

/// Resposta do usuário a uma solicitação de acesso.
pub fn host_respond_approval(request_id: u64, approve: bool) -> Result<bool> {
    let req = lock(approvals()).remove(&request_id);
    Ok(match req {
        Some(r) => {
            if approve {
                r.approve();
            } else {
                r.deny();
            }
            true
        }
        // Já expirou ou foi respondida.
        None => false,
    })
}

/// Encerra uma sessão ativa a partir deste computador.
pub fn host_disconnect_session(session_id: String) -> Result<bool> {
    let guard = lock(host_slot());
    let Some(h) = guard.as_ref() else { return Ok(false) };
    let target = h
        .host
        .active_sessions()
        .into_iter()
        .find(|s| hex(&s.id) == session_id);
    Ok(match target {
        Some(s) => h.host.disconnect_session(&s.id),
        None => false,
    })
}

/// Revoga pelo Host em execução (encerra sessões na hora). Retorna `None` se
/// o Host não estiver ativo.
pub(crate) fn revoke_with_running_host(fp: &Fingerprint) -> Option<Result<bool>> {
    let guard = lock(host_slot());
    guard
        .as_ref()
        .map(|h| h.host.revoke_device(fp).map_err(|e| anyhow!("{e}")))
}

