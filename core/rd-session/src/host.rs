use crate::services::{HostServices, InputSink, VideoControl};
use crate::{SessionError, DEFAULT_APPROVAL_TIMEOUT, HANDSHAKE_TIMEOUT};
use rand::RngCore;
use rd_auth::pairing::DEFAULT_CODE_TTL;
use rd_auth::{PairingCode, PairingExchange, PairingWindow, RateLimiter, Role};
use rd_identity::{DeviceIdentity, Fingerprint};
use rd_protocol::{
    close_code, read_frame, sanitize_device_name, write_frame, ClientMessage, HostMessage,
    InputEvent, Permissions, Platform, RejectReason, StreamHello, VideoPacket, VideoSettings,
    MAX_CONTROL_FRAME, MAX_INPUT_FRAME, MAX_VIDEO_FRAME, PROTOCOL_VERSION,
};
use rd_storage::{now_unix, AuthorizedDevice, Database};
use rd_transport::{Connection, Endpoint, Incoming, RecvStream, SendStream, VarInt};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::timeout;
use tracing::{debug, info, warn};

/// Configuração do Host.
#[derive(Debug, Clone)]
pub struct HostConfig {
    pub device_name: String,
    pub bind: SocketAddr,
    pub approval_timeout: Duration,
    /// Permissões concedidas a um dispositivo recém-pareado.
    pub default_permissions: Permissions,
    /// Aceitar conexões de endereços públicos (internet). Desativado por
    /// padrão: use rede local ou rede privada (Tailscale).
    pub allow_public_peers: bool,
}

impl Default for HostConfig {
    fn default() -> Self {
        Self {
            device_name: crate::local_device_name(),
            bind: SocketAddr::from(([0, 0, 0, 0], rd_protocol::DEFAULT_PORT)),
            approval_timeout: DEFAULT_APPROVAL_TIMEOUT,
            default_permissions: Permissions::ALL,
            allow_public_peers: false,
        }
    }
}

/// Informações de uma sessão ativa (para indicadores e listas).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    pub id: [u8; 16],
    pub device_fingerprint: Fingerprint,
    pub device_name: String,
    pub platform: Platform,
    pub remote: SocketAddr,
    pub granted: Permissions,
    pub started_at: i64,
    pub unattended: bool,
}

/// Pedido de aprovação exibido ao usuário do Host.
pub struct ApprovalRequest {
    pub device: AuthorizedDevice,
    pub requested: Permissions,
    /// Permissões que serão efetivamente concedidas se aprovado.
    pub granted_if_approved: Permissions,
    pub remote: SocketAddr,
    responder: oneshot::Sender<bool>,
}

impl ApprovalRequest {
    pub fn approve(self) {
        let _ = self.responder.send(true);
    }
    pub fn deny(self) {
        let _ = self.responder.send(false);
    }
}

impl std::fmt::Debug for ApprovalRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApprovalRequest")
            .field("device", &self.device.name)
            .field("requested", &self.requested)
            .field("remote", &self.remote)
            .finish()
    }
}

/// Eventos para a interface do Host.
#[derive(Debug)]
pub enum HostEvent {
    ApprovalRequested(ApprovalRequest),
    DevicePaired(AuthorizedDevice),
    PairingFailed { remote: SocketAddr },
    SessionStarted(SessionInfo),
    SessionEnded { session: SessionInfo, reason: String },
    ConnectionRejected {
        remote: SocketAddr,
        device_name: Option<String>,
        reason: RejectReason,
    },
}

struct ActiveSession {
    info: SessionInfo,
    conn: Connection,
}

struct Inner {
    identity: Arc<DeviceIdentity>,
    db: Arc<Database>,
    config: HostConfig,
    endpoint: Endpoint,
    pairing: Mutex<Option<PairingWindow>>,
    limiter: Mutex<RateLimiter>,
    sessions: Mutex<HashMap<[u8; 16], ActiveSession>>,
    events: mpsc::UnboundedSender<HostEvent>,
    services: Option<Arc<dyn HostServices>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Inner {
    fn emit(&self, e: HostEvent) {
        let _ = self.events.send(e);
    }

    fn log(&self, kind: &str, fp: Option<&Fingerprint>, detail: &str) {
        if let Err(e) = self.db.log_event(kind, fp, detail) {
            warn!("falha ao registrar evento: {e}");
        }
    }

    /// Remove a sessão e notifica, se ainda estiver registrada.
    fn end_session(&self, id: &[u8; 16], code: u32, reason: &str) -> bool {
        let removed = lock(&self.sessions).remove(id);
        match removed {
            Some(s) => {
                s.conn.close(VarInt::from_u32(code), reason.as_bytes());
                self.log("sessao_encerrada", Some(&s.info.device_fingerprint), reason);
                self.emit(HostEvent::SessionEnded {
                    session: s.info,
                    reason: reason.to_string(),
                });
                true
            }
            None => false,
        }
    }
}

/// Host do RemoteDesk: escuta conexões e aplica autorização.
pub struct Host {
    inner: Arc<Inner>,
    accept_task: JoinHandle<()>,
}

impl Host {
    /// Inicia o Host sem compartilhamento de tela (apenas sessões de controle).
    /// Deve ser chamado dentro de um runtime Tokio.
    pub fn start(
        identity: Arc<DeviceIdentity>,
        db: Arc<Database>,
        config: HostConfig,
    ) -> Result<(Host, mpsc::UnboundedReceiver<HostEvent>), SessionError> {
        Self::start_with_services(identity, db, config, None)
    }

    /// Inicia o Host com serviços de plataforma (tela, vídeo e entrada).
    pub fn start_with_services(
        identity: Arc<DeviceIdentity>,
        db: Arc<Database>,
        config: HostConfig,
        services: Option<Arc<dyn HostServices>>,
    ) -> Result<(Host, mpsc::UnboundedReceiver<HostEvent>), SessionError> {
        let endpoint = rd_transport::server_endpoint(&identity, config.bind)?;
        let (tx, rx) = mpsc::unbounded_channel();
        let inner = Arc::new(Inner {
            identity,
            db,
            config,
            endpoint,
            pairing: Mutex::new(None),
            limiter: Mutex::new(RateLimiter::default()),
            sessions: Mutex::new(HashMap::new()),
            events: tx,
            services,
        });
        let accept_task = tokio::spawn(accept_loop(inner.clone()));
        info!(addr = ?inner.endpoint.local_addr().ok(), "Host iniciado");
        inner.log("host_iniciado", None, "");
        Ok((Host { inner, accept_task }, rx))
    }

    pub fn local_addr(&self) -> Result<SocketAddr, SessionError> {
        Ok(self
            .inner
            .endpoint
            .local_addr()
            .map_err(rd_transport::TransportError::Io)?)
    }

    pub fn fingerprint(&self) -> Fingerprint {
        self.inner.identity.fingerprint()
    }

    /// Abre uma janela de pareamento com novo código (substitui a anterior).
    pub fn start_pairing(&self) -> PairingCode {
        self.start_pairing_with_ttl(DEFAULT_CODE_TTL)
    }

    pub fn start_pairing_with_ttl(&self, ttl: Duration) -> PairingCode {
        let window = PairingWindow::open(ttl);
        let code = window.code().clone();
        *lock(&self.inner.pairing) = Some(window);
        self.inner.log("pareamento_aberto", None, "");
        code
    }

    pub fn cancel_pairing(&self) {
        *lock(&self.inner.pairing) = None;
    }

    /// Tempo restante da janela de pareamento, se ativa.
    pub fn pairing_expires_in(&self) -> Option<Duration> {
        lock(&self.inner.pairing)
            .as_ref()
            .filter(|w| w.is_usable())
            .map(|w| w.expires_in())
    }

    /// Revoga um dispositivo e encerra imediatamente suas sessões.
    pub fn revoke_device(&self, fp: &Fingerprint) -> Result<bool, SessionError> {
        let removed = self.inner.db.revoke_device(fp)?;
        let ids: Vec<[u8; 16]> = lock(&self.inner.sessions)
            .iter()
            .filter(|(_, s)| s.info.device_fingerprint == *fp)
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            self.inner.end_session(&id, close_code::REVOKED, "Acesso revogado");
        }
        if removed {
            self.inner.log("dispositivo_revogado", Some(fp), "");
        }
        Ok(removed)
    }

    pub fn active_sessions(&self) -> Vec<SessionInfo> {
        lock(&self.inner.sessions).values().map(|s| s.info.clone()).collect()
    }

    /// Encerra uma sessão a partir do computador acessado.
    pub fn disconnect_session(&self, id: &[u8; 16]) -> bool {
        self.inner
            .end_session(id, close_code::NORMAL, "Encerrada neste computador")
    }

    /// Encerra todas as sessões e para de aceitar conexões.
    pub async fn shutdown(self) {
        let ids: Vec<[u8; 16]> = lock(&self.inner.sessions).keys().copied().collect();
        for id in ids {
            self.inner
                .end_session(&id, close_code::HOST_SHUTDOWN, "Acesso remoto desativado");
        }
        self.inner
            .endpoint
            .close(VarInt::from_u32(close_code::HOST_SHUTDOWN), b"shutdown");
        self.accept_task.abort();
        let _ = timeout(Duration::from_secs(2), self.inner.endpoint.wait_idle()).await;
        self.inner.log("host_parado", None, "");
    }
}

async fn accept_loop(inner: Arc<Inner>) {
    while let Some(incoming) = inner.endpoint.accept().await {
        let remote = incoming.remote_address();
        if !inner.config.allow_public_peers && !rd_protocol::is_private_address(remote.ip()) {
            debug!(%remote, "conexão recusada: endereço público");
            inner.log(
                "conexao_publica_recusada",
                None,
                &format!("{} não é um endereço de rede local/privada", remote.ip()),
            );
            incoming.refuse();
            continue;
        }
        if lock(&inner.limiter).is_blocked(remote.ip()) {
            debug!(%remote, "conexão recusada: IP temporariamente bloqueado");
            incoming.refuse();
            continue;
        }
        let inner = inner.clone();
        tokio::spawn(async move {
            if let Err(e) = handle_incoming(inner, incoming).await {
                debug!(%remote, "conexão encerrada: {e}");
            }
        });
    }
}

struct Ctx {
    inner: Arc<Inner>,
    conn: Connection,
    send: SendStream,
    recv: RecvStream,
    remote: SocketAddr,
    client_fp: Fingerprint,
}

impl Ctx {
    async fn send(&mut self, msg: &HostMessage) -> Result<(), SessionError> {
        write_frame(&mut self.send, msg, MAX_CONTROL_FRAME).await?;
        Ok(())
    }

    async fn recv(&mut self) -> Result<ClientMessage, SessionError> {
        Ok(timeout(HANDSHAKE_TIMEOUT, read_frame(&mut self.recv, MAX_CONTROL_FRAME)).await??)
    }

    /// Envia a recusa e dá ao cliente a chance de lê-la antes de fechar.
    async fn reject(mut self, reason: RejectReason, name: Option<String>) -> Result<(), SessionError> {
        self.inner.emit(HostEvent::ConnectionRejected {
            remote: self.remote,
            device_name: name,
            reason,
        });
        let _ = self.send(&HostMessage::Rejected { reason }).await;
        let _ = self.send.finish();
        let _ = timeout(Duration::from_secs(3), self.conn.closed()).await;
        self.conn
            .close(VarInt::from_u32(close_code::REJECTED), b"rejected");
        Err(SessionError::Rejected(reason))
    }

    fn fail_attempt(&self) {
        let blocked = lock(&self.inner.limiter).record_failure(self.remote.ip());
        if blocked {
            warn!(remote = %self.remote, "IP bloqueado temporariamente por tentativas inválidas");
            self.inner.log(
                "ip_bloqueado",
                None,
                &format!("{} bloqueado por excesso de tentativas", self.remote.ip()),
            );
        }
    }
}

async fn handle_incoming(inner: Arc<Inner>, incoming: Incoming) -> Result<(), SessionError> {
    let remote = incoming.remote_address();
    let conn = timeout(HANDSHAKE_TIMEOUT, incoming).await??;
    let client_fp = rd_transport::peer_fingerprint(&conn)?;
    let (send, recv) = timeout(HANDSHAKE_TIMEOUT, conn.accept_bi()).await??;
    let mut ctx = Ctx {
        inner,
        conn,
        send,
        recv,
        remote,
        client_fp,
    };

    let hello = match ctx.recv().await? {
        ClientMessage::Hello(h) => h,
        _ => return ctx.reject(RejectReason::ProtocolError, None).await,
    };
    let name = sanitize_device_name(&hello.device_name);
    if hello.protocol_version != PROTOCOL_VERSION {
        return ctx.reject(RejectReason::UnsupportedVersion, Some(name)).await;
    }
    ctx.send(&HostMessage::HelloAck {
        protocol_version: PROTOCOL_VERSION,
        device_name: ctx.inner.config.device_name.clone(),
        platform: Platform::current(),
    })
    .await?;

    match ctx.recv().await? {
        ClientMessage::PairStart { spake_msg } => {
            handle_pairing(ctx, name, hello.platform, spake_msg).await
        }
        ClientMessage::ConnectRequest { requested } => handle_connect(ctx, name, requested).await,
        _ => ctx.reject(RejectReason::ProtocolError, Some(name)).await,
    }
}

async fn handle_pairing(
    mut ctx: Ctx,
    name: String,
    platform: Platform,
    spake_msg: Vec<u8>,
) -> Result<(), SessionError> {
    let code = lock(&ctx.inner.pairing).as_mut().and_then(|w| w.take_attempt());
    let Some(code) = code else {
        ctx.fail_attempt();
        return ctx.reject(RejectReason::PairingNotActive, Some(name)).await;
    };
    let host_fp = ctx.inner.identity.fingerprint();
    let (exchange, host_msg) = PairingExchange::start(Role::Host, &code, &ctx.client_fp, &host_fp);
    let keys = match exchange.finish(&spake_msg) {
        Ok(k) => k,
        Err(_) => {
            ctx.fail_attempt();
            return ctx.reject(RejectReason::PairingFailed, Some(name)).await;
        }
    };
    ctx.send(&HostMessage::PairChallenge { spake_msg: host_msg }).await?;

    let mac = match ctx.recv().await? {
        ClientMessage::PairConfirm { mac } => mac,
        _ => return ctx.reject(RejectReason::ProtocolError, Some(name)).await,
    };
    if keys.verify_peer(&mac).is_err() {
        ctx.fail_attempt();
        ctx.inner
            .log("pareamento_falhou", Some(&ctx.client_fp), &format!("{} ({})", name, ctx.remote));
        ctx.inner.emit(HostEvent::PairingFailed { remote: ctx.remote });
        return ctx.reject(RejectReason::PairingFailed, Some(name)).await;
    }

    // Sucesso: a janela é fechada (um código pareia um único dispositivo).
    *lock(&ctx.inner.pairing) = None;
    lock(&ctx.inner.limiter).record_success(ctx.remote.ip());
    let device = AuthorizedDevice {
        fingerprint: ctx.client_fp,
        name: name.clone(),
        platform,
        permissions: ctx.inner.config.default_permissions,
        unattended: false,
        paired_at: now_unix(),
        last_connected_at: None,
    };
    ctx.inner.db.upsert_authorized_device(&device)?;
    ctx.inner
        .log("dispositivo_pareado", Some(&ctx.client_fp), &format!("{} ({})", name, ctx.remote));
    info!(device = %name, "dispositivo pareado");
    ctx.inner.emit(HostEvent::DevicePaired(device));

    ctx.send(&HostMessage::PairResult {
        mac: keys.my_confirmation(),
    })
    .await?;
    let _ = ctx.send.finish();
    let _ = timeout(Duration::from_secs(3), ctx.conn.closed()).await;
    Ok(())
}

enum Approval {
    Approved,
    Denied,
    TimedOut,
    ClientGone,
}

async fn handle_connect(
    mut ctx: Ctx,
    name: String,
    requested: Permissions,
) -> Result<(), SessionError> {
    let Some(device) = ctx.inner.db.get_authorized_device(&ctx.client_fp)? else {
        ctx.fail_attempt();
        ctx.inner.log(
            "acesso_negado",
            Some(&ctx.client_fp),
            &format!("dispositivo não autorizado: {} ({})", name, ctx.remote),
        );
        return ctx.reject(RejectReason::UnknownDevice, Some(name)).await;
    };

    let granted = requested.intersect(device.permissions);
    if granted.is_empty() {
        return ctx.reject(RejectReason::NoPermission, Some(device.name)).await;
    }

    if !device.unattended {
        ctx.send(&HostMessage::Pending).await?;
        let (tx, rx) = oneshot::channel();
        ctx.inner.emit(HostEvent::ApprovalRequested(ApprovalRequest {
            device: device.clone(),
            requested,
            granted_if_approved: granted,
            remote: ctx.remote,
            responder: tx,
        }));
        let approval = tokio::select! {
            r = timeout(ctx.inner.config.approval_timeout, rx) => match r {
                Ok(Ok(true)) => Approval::Approved,
                Ok(Ok(false)) | Ok(Err(_)) => Approval::Denied,
                Err(_) => Approval::TimedOut,
            },
            _ = ctx.conn.closed() => Approval::ClientGone,
        };
        match approval {
            Approval::Approved => {}
            Approval::Denied => {
                ctx.inner.log("acesso_recusado", Some(&ctx.client_fp), &device.name);
                return ctx.reject(RejectReason::DeniedByUser, Some(device.name)).await;
            }
            Approval::TimedOut => {
                ctx.inner.log("acesso_expirado", Some(&ctx.client_fp), &device.name);
                return ctx.reject(RejectReason::ApprovalTimeout, Some(device.name)).await;
            }
            Approval::ClientGone => return Ok(()),
        }
        // O dispositivo pode ter sido revogado enquanto aguardava.
        if ctx.inner.db.get_authorized_device(&ctx.client_fp)?.is_none() {
            return ctx.reject(RejectReason::UnknownDevice, Some(device.name)).await;
        }
    }

    lock(&ctx.inner.limiter).record_success(ctx.remote.ip());

    // Evita sessões duplicadas do mesmo dispositivo (ex.: reconexão).
    let previous: Vec<[u8; 16]> = lock(&ctx.inner.sessions)
        .iter()
        .filter(|(_, s)| s.info.device_fingerprint == ctx.client_fp)
        .map(|(id, _)| *id)
        .collect();
    for id in previous {
        ctx.inner
            .end_session(&id, close_code::REPLACED, "Substituída por nova conexão");
    }

    let mut id = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut id);
    let info = SessionInfo {
        id,
        device_fingerprint: ctx.client_fp,
        device_name: device.name.clone(),
        platform: device.platform,
        remote: ctx.remote,
        granted,
        started_at: now_unix(),
        unattended: device.unattended,
    };
    lock(&ctx.inner.sessions).insert(
        id,
        ActiveSession {
            info: info.clone(),
            conn: ctx.conn.clone(),
        },
    );
    ctx.inner.db.touch_device_connected(&ctx.client_fp)?;
    ctx.inner.log(
        "sessao_iniciada",
        Some(&ctx.client_fp),
        &format!("{} ({}) — {}", device.name, ctx.remote, granted.describe().join(", ")),
    );
    info!(device = %device.name, "sessão iniciada");
    ctx.inner.emit(HostEvent::SessionStarted(info));

    ctx.send(&HostMessage::Accepted {
        session_id: id,
        granted,
    })
    .await?;

    let inner = ctx.inner.clone();
    let (code, end_reason) = run_session(ctx, granted).await;
    inner.end_session(&id, code, end_reason);
    Ok(())
}

/// Sessão ativa: canal de controle, vídeo e entrada.
/// Retorna o código e o motivo do término.
async fn run_session(ctx: Ctx, granted: Permissions) -> (u32, &'static str) {
    let Ctx {
        inner,
        conn,
        mut send,
        mut recv,
        client_fp,
        ..
    } = ctx;
    let services = inner.services.clone();

    // Leitor dedicado do canal de controle (ler dentro de `select!` não é
    // seguro contra cancelamento).
    let (msg_tx, mut msg_rx) = mpsc::channel::<Result<ClientMessage, ()>>(16);
    let reader = tokio::spawn(async move {
        loop {
            let r = read_frame::<_, ClientMessage>(&mut recv, MAX_CONTROL_FRAME).await;
            let end = r.is_err();
            if msg_tx.send(r.map_err(|_| ())).await.is_err() || end {
                break;
            }
        }
    });

    let (notice_tx, mut notice_rx) = mpsc::unbounded_channel::<HostMessage>();
    let sink: Option<SharedSink> = services.as_ref().map(|s| Arc::new(Mutex::new(s.input_sink())));
    let input_task = tokio::spawn(input_acceptor(conn.clone(), granted, sink.clone(), notice_tx.clone()));
    let mut videos: HashMap<u32, Arc<VideoControl>> = HashMap::new();

    let result = loop {
        tokio::select! {
            msg = msg_rx.recv() => {
                let Some(Ok(msg)) = msg else { break (close_code::NORMAL, "Conexão perdida") };
                let reply = match msg {
                    ClientMessage::Ping { seq } => {
                        // Reverifica a autorização: cobre revogação feita por
                        // outro processo (ex.: ferramenta de linha de comando).
                        match inner.db.get_authorized_device(&client_fp) {
                            Ok(Some(_)) => Some(HostMessage::Pong { seq }),
                            Ok(None) => break (close_code::REVOKED, "Acesso revogado"),
                            Err(_) => break (close_code::PROTOCOL_ERROR, "Erro ao verificar autorização"),
                        }
                    }
                    ClientMessage::ListMonitors => Some(if !granted.view_screen {
                        notice(NO_VIEW_PERMISSION)
                    } else {
                        match &services {
                            Some(s) => match s.monitors() {
                                Ok(monitors) => HostMessage::Monitors { monitors },
                                Err(e) => notice(&format!("Não foi possível listar os monitores: {e}")),
                            },
                            None => notice(NO_SCREEN_SHARING),
                        }
                    }),
                    ClientMessage::StartVideo { monitor_id, settings } => {
                        if !granted.view_screen {
                            Some(notice(NO_VIEW_PERMISSION))
                        } else if let Some(s) = &services {
                            if let Some(old) = videos.remove(&monitor_id) {
                                old.stop();
                            }
                            let control = Arc::new(VideoControl::default());
                            videos.insert(monitor_id, control.clone());
                            tokio::spawn(video_task(
                                conn.clone(),
                                s.clone(),
                                monitor_id,
                                settings.clamped(),
                                control,
                                notice_tx.clone(),
                            ));
                            None
                        } else {
                            Some(notice(NO_SCREEN_SHARING))
                        }
                    }
                    ClientMessage::StopVideo { monitor_id } => {
                        if let Some(c) = videos.remove(&monitor_id) {
                            c.stop();
                        }
                        None
                    }
                    ClientMessage::RequestKeyframe { monitor_id } => {
                        if let Some(c) = videos.get(&monitor_id) {
                            c.request_keyframe();
                        }
                        None
                    }
                    ClientMessage::Bye => break (close_code::NORMAL, "Encerrada pelo dispositivo remoto"),
                    _ => break (close_code::PROTOCOL_ERROR, "Erro de protocolo"),
                };
                if let Some(m) = reply {
                    if write_frame(&mut send, &m, MAX_CONTROL_FRAME).await.is_err() {
                        break (close_code::NORMAL, "Conexão perdida");
                    }
                }
            }
            Some(m) = notice_rx.recv() => {
                if write_frame(&mut send, &m, MAX_CONTROL_FRAME).await.is_err() {
                    break (close_code::NORMAL, "Conexão perdida");
                }
            }
        }
    };

    reader.abort();
    input_task.abort();
    for c in videos.values() {
        c.stop();
    }
    if let Some(sink) = sink {
        lock(&sink).release_all();
    }
    result
}

const NO_SCREEN_SHARING: &str = "Este computador não está compartilhando a tela.";
const NO_VIEW_PERMISSION: &str = "Esta sessão não tem permissão para visualizar a tela.";

fn notice(message: &str) -> HostMessage {
    HostMessage::SessionNotice {
        message: message.to_string(),
    }
}

type SharedSink = Arc<Mutex<Box<dyn InputSink>>>;

/// Prepara o pipeline de vídeo e envia os quadros por um fluxo unidirecional.
async fn video_task(
    conn: Connection,
    services: Arc<dyn HostServices>,
    monitor_id: u32,
    settings: VideoSettings,
    control: Arc<VideoControl>,
    notices: mpsc::UnboundedSender<HostMessage>,
) {
    let (tx, mut rx) = mpsc::channel(4);
    let ctl = control.clone();
    let started =
        tokio::task::spawn_blocking(move || services.start_video(monitor_id, settings, tx, ctl)).await;
    let info = match started {
        Ok(Ok(info)) => info,
        Ok(Err(reason)) => {
            let _ = notices.send(HostMessage::VideoStopped { monitor_id, reason });
            return;
        }
        Err(_) => {
            let _ = notices.send(HostMessage::VideoStopped {
                monitor_id,
                reason: "Falha interna ao iniciar a captura.".into(),
            });
            return;
        }
    };
    let Ok(mut stream) = conn.open_uni().await else {
        control.stop();
        return;
    };
    let hello = StreamHello::Video {
        monitor_id,
        width: info.width,
        height: info.height,
    };
    if write_frame(&mut stream, &hello, MAX_CONTROL_FRAME).await.is_err() {
        control.stop();
        return;
    }
    let _ = notices.send(HostMessage::VideoStarted {
        monitor_id,
        width: info.width,
        height: info.height,
        encoder: info.encoder,
    });
    let reason = loop {
        match rx.recv().await {
            Some(Ok(f)) => {
                let packet = VideoPacket {
                    pts_us: f.pts_us,
                    keyframe: f.keyframe,
                    cursor: f.cursor,
                    data: f.data,
                };
                if write_frame(&mut stream, &packet, MAX_VIDEO_FRAME).await.is_err() {
                    break "Conexão perdida".to_string();
                }
            }
            Some(Err(e)) => break e,
            None => break "Transmissão encerrada".to_string(),
        }
    };
    control.stop();
    let _ = stream.finish();
    if conn.close_reason().is_none() {
        let _ = notices.send(HostMessage::VideoStopped { monitor_id, reason });
    }
}

/// Aceita fluxos unidirecionais do cliente (entrada de mouse/teclado).
async fn input_acceptor(
    conn: Connection,
    granted: Permissions,
    sink: Option<SharedSink>,
    notices: mpsc::UnboundedSender<HostMessage>,
) {
    while let Ok(mut recv) = conn.accept_uni().await {
        let hello = timeout(
            HANDSHAKE_TIMEOUT,
            read_frame::<_, StreamHello>(&mut recv, MAX_CONTROL_FRAME),
        )
        .await;
        if !matches!(hello, Ok(Ok(StreamHello::Input))) {
            let _ = recv.stop(VarInt::from_u32(0));
            continue;
        }
        let Some(sink) = sink.clone().filter(|_| granted.control_input) else {
            let _ = notices.send(notice("Esta sessão não tem permissão para controlar o computador."));
            let _ = recv.stop(VarInt::from_u32(0));
            continue;
        };
        let notices = notices.clone();
        tokio::spawn(async move {
            let mut warned = false;
            while let Ok(ev) = read_frame::<_, InputEvent>(&mut recv, MAX_INPUT_FRAME).await {
                let r = lock(&sink).inject(&ev);
                if let Err(e) = r {
                    debug!("evento de entrada não executado: {e}");
                    if !warned {
                        warned = true;
                        let _ = notices.send(notice(&e));
                    }
                }
            }
        });
    }
}
