use crate::{SessionError, HANDSHAKE_TIMEOUT};
use rd_auth::{PairingCode, PairingExchange, Role};
use rd_identity::{DeviceIdentity, Fingerprint};
use rd_protocol::{
    close_code, read_frame, sanitize_device_name, write_frame, ClientMessage, Hello, HostMessage,
    InputEvent, Permissions, Platform, StreamHello, VideoPacket, VideoSettings, MAX_CONTROL_FRAME,
    MAX_INPUT_FRAME, MAX_VIDEO_FRAME, PROTOCOL_VERSION,
};
use rd_storage::{Database, KnownHost};
use rd_transport::{Connection, ConnectionError, Endpoint, HostTrust, RecvStream, SendStream, VarInt};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot, Mutex};
use tokio::time::timeout;

/// Tempo máximo esperando a aprovação no computador remoto.
const APPROVAL_WAIT: Duration = Duration::from_secs(90);

/// Lado cliente: pareia e abre sessões.
pub struct Client {
    identity: Arc<DeviceIdentity>,
    db: Arc<Database>,
    device_name: String,
}

struct Opened {
    endpoint: Endpoint,
    conn: Connection,
    send: SendStream,
    recv: RecvStream,
    host_fp: Fingerprint,
    host_name: String,
    host_platform: Platform,
}

impl Opened {
    async fn send(&mut self, m: &ClientMessage) -> Result<(), SessionError> {
        write_frame(&mut self.send, m, MAX_CONTROL_FRAME).await?;
        Ok(())
    }

    async fn recv(&mut self, wait: Duration) -> Result<HostMessage, SessionError> {
        Ok(timeout(wait, read_frame(&mut self.recv, MAX_CONTROL_FRAME)).await??)
    }

    async fn close(self) {
        self.conn
            .close(VarInt::from_u32(close_code::NORMAL), b"bye");
        let _ = timeout(Duration::from_secs(2), self.endpoint.wait_idle()).await;
    }
}

impl Client {
    pub fn new(identity: Arc<DeviceIdentity>, db: Arc<Database>, device_name: String) -> Self {
        Self {
            identity,
            db,
            device_name,
        }
    }

    async fn open(&self, addr: SocketAddr, trust: HostTrust) -> Result<Opened, SessionError> {
        let endpoint = rd_transport::client_endpoint(addr)?;
        let conn = timeout(
            HANDSHAKE_TIMEOUT,
            rd_transport::connect(&endpoint, &self.identity, addr, trust),
        )
        .await??;
        let host_fp = rd_transport::peer_fingerprint(&conn)?;
        let (send, recv) = conn.open_bi().await?;
        let mut o = Opened {
            endpoint,
            conn,
            send,
            recv,
            host_fp,
            host_name: String::new(),
            host_platform: Platform::Windows,
        };
        o.send(&ClientMessage::Hello(Hello {
            protocol_version: PROTOCOL_VERSION,
            device_name: self.device_name.clone(),
            platform: Platform::current(),
        }))
        .await?;
        match o.recv(HANDSHAKE_TIMEOUT).await? {
            HostMessage::HelloAck {
                protocol_version,
                device_name,
                platform,
            } => {
                if protocol_version != PROTOCOL_VERSION {
                    o.close().await;
                    return Err(SessionError::Rejected(rd_protocol::RejectReason::UnsupportedVersion));
                }
                o.host_name = sanitize_device_name(&device_name);
                o.host_platform = platform;
                Ok(o)
            }
            HostMessage::Rejected { reason } => {
                o.close().await;
                Err(SessionError::Rejected(reason))
            }
            _ => {
                o.close().await;
                Err(SessionError::Protocol("esperava HelloAck"))
            }
        }
    }

    /// Pareia com o Host em `addr` usando o código exibido nele.
    /// Em caso de sucesso o Host fica salvo como computador conhecido.
    pub async fn pair(&self, addr: SocketAddr, code: &PairingCode) -> Result<KnownHost, SessionError> {
        let mut o = self.open(addr, HostTrust::PairingOnly).await?;
        let my_fp = self.identity.fingerprint();
        let (exchange, msg) = PairingExchange::start(Role::Client, code, &my_fp, &o.host_fp);
        o.send(&ClientMessage::PairStart { spake_msg: msg }).await?;

        let host_msg = match o.recv(HANDSHAKE_TIMEOUT).await? {
            HostMessage::PairChallenge { spake_msg } => spake_msg,
            HostMessage::Rejected { reason } => {
                o.close().await;
                return Err(SessionError::Rejected(reason));
            }
            _ => {
                o.close().await;
                return Err(SessionError::Protocol("esperava PairChallenge"));
            }
        };
        let keys = match exchange.finish(&host_msg) {
            Ok(k) => k,
            Err(_) => {
                o.close().await;
                return Err(SessionError::PairingFailed);
            }
        };
        o.send(&ClientMessage::PairConfirm {
            mac: keys.my_confirmation(),
        })
        .await?;

        let result = match o.recv(HANDSHAKE_TIMEOUT).await {
            Ok(HostMessage::PairResult { mac }) => keys
                .verify_peer(&mac)
                .map_err(|_| SessionError::PairingFailed),
            Ok(HostMessage::Rejected { reason }) => Err(SessionError::Rejected(reason)),
            Ok(_) => Err(SessionError::Protocol("esperava PairResult")),
            Err(e) => Err(e),
        };
        let host_fp = o.host_fp;
        let host_name = o.host_name.clone();
        let host_platform = o.host_platform;
        o.close().await;
        result?;

        self.db
            .upsert_known_host(&host_fp, &host_name, host_platform, Some(&addr.to_string()))?;
        self.db
            .log_event("pareado_com_host", Some(&host_fp), &format!("{host_name} ({addr})"))?;
        self.db
            .get_known_host(&host_fp)?
            .ok_or(SessionError::Protocol("computador não foi salvo"))
    }

    /// Abre uma sessão com um Host já pareado. `on_waiting` é chamado se o
    /// Host pedir aprovação manual ao usuário.
    pub async fn connect(
        &self,
        host_fp: Fingerprint,
        addr: SocketAddr,
        requested: Permissions,
        on_waiting: impl FnOnce() + Send,
    ) -> Result<ClientSession, SessionError> {
        let mut o = self.open(addr, HostTrust::Pinned(host_fp)).await?;
        o.send(&ClientMessage::ConnectRequest { requested }).await?;

        let mut on_waiting = Some(on_waiting);
        let deadline = Instant::now() + APPROVAL_WAIT;
        let (session_id, granted) = loop {
            let wait = deadline.saturating_duration_since(Instant::now());
            match o.recv(wait).await {
                Ok(HostMessage::Pending) => {
                    if let Some(f) = on_waiting.take() {
                        f();
                    }
                }
                Ok(HostMessage::Accepted { session_id, granted }) => break (session_id, granted),
                Ok(HostMessage::Rejected { reason }) => {
                    o.close().await;
                    return Err(SessionError::Rejected(reason));
                }
                Ok(_) => {
                    o.close().await;
                    return Err(SessionError::Protocol("resposta inesperada ao pedido de conexão"));
                }
                Err(e) => {
                    o.close().await;
                    return Err(e);
                }
            }
        };

        self.db.record_host_address(&host_fp, &addr.to_string())?;
        self.db.touch_host_connected(&host_fp)?;

        let (tx, rx) = mpsc::channel(64);
        let Opened {
            endpoint,
            conn,
            send,
            mut recv,
            host_name,
            ..
        } = o;
        // Roteador do canal de controle: respostas de ping vão para quem
        // perguntou; o resto vira evento da sessão.
        let pongs: PongMap = Arc::new(std::sync::Mutex::new(HashMap::new()));
        let pongs_reader = pongs.clone();
        tokio::spawn(async move {
            while let Ok(msg) = read_frame::<_, HostMessage>(&mut recv, MAX_CONTROL_FRAME).await {
                if let HostMessage::Pong { seq } = msg {
                    let waiter = pongs_reader.lock().unwrap_or_else(|e| e.into_inner()).remove(&seq);
                    if let Some(w) = waiter {
                        let _ = w.send(());
                    }
                    continue;
                }
                if tx.send(msg).await.is_err() {
                    break;
                }
            }
        });

        Ok(ClientSession {
            endpoint,
            conn,
            send: Mutex::new(send),
            incoming: Mutex::new(rx),
            input: Mutex::new(None),
            pongs,
            session_id,
            granted,
            host_fingerprint: host_fp,
            host_name,
            seq: AtomicU64::new(0),
        })
    }
}

/// Motivo do término de uma sessão, visto pelo cliente.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEnd {
    Revoked,
    Replaced,
    HostShutdown,
    ClosedByHost,
    ClosedLocally,
    ConnectionLost(String),
}

impl SessionEnd {
    pub fn message(&self) -> String {
        match self {
            SessionEnd::Revoked => "O acesso deste dispositivo foi revogado.".into(),
            SessionEnd::Replaced => "A sessão foi substituída por uma nova conexão.".into(),
            SessionEnd::HostShutdown => "O acesso remoto foi desativado no computador.".into(),
            SessionEnd::ClosedByHost => "A sessão foi encerrada no computador remoto.".into(),
            SessionEnd::ClosedLocally => "Sessão encerrada.".into(),
            SessionEnd::ConnectionLost(e) => format!("Conexão perdida: {e}"),
        }
    }

    fn from_error(e: ConnectionError) -> Self {
        match e {
            ConnectionError::ApplicationClosed(ac) => match ac.error_code.into_inner() {
                c if c == close_code::REVOKED as u64 => SessionEnd::Revoked,
                c if c == close_code::REPLACED as u64 => SessionEnd::Replaced,
                c if c == close_code::HOST_SHUTDOWN as u64 => SessionEnd::HostShutdown,
                _ => SessionEnd::ClosedByHost,
            },
            ConnectionError::LocallyClosed => SessionEnd::ClosedLocally,
            other => SessionEnd::ConnectionLost(other.to_string()),
        }
    }
}

type PongMap = Arc<std::sync::Mutex<HashMap<u64, oneshot::Sender<()>>>>;

/// Sessão autenticada e autorizada com um Host.
pub struct ClientSession {
    endpoint: Endpoint,
    conn: Connection,
    send: Mutex<SendStream>,
    incoming: Mutex<mpsc::Receiver<HostMessage>>,
    input: Mutex<Option<SendStream>>,
    pongs: PongMap,
    pub session_id: [u8; 16],
    pub granted: Permissions,
    pub host_fingerprint: Fingerprint,
    pub host_name: String,
    seq: AtomicU64,
}

impl std::fmt::Debug for ClientSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientSession")
            .field("host_name", &self.host_name)
            .field("host_fingerprint", &self.host_fingerprint)
            .field("granted", &self.granted)
            .finish_non_exhaustive()
    }
}

impl ClientSession {
    /// Mede o tempo de ida e volta pelo canal de controle.
    pub async fn ping(&self) -> Result<Duration, SessionError> {
        let seq = self.seq.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pongs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(seq, tx);
        let start = Instant::now();
        let result = async {
            self.send_control(&ClientMessage::Ping { seq }).await?;
            timeout(Duration::from_secs(5), rx)
                .await?
                .map_err(|_| SessionError::Protocol("canal de controle encerrado"))
        }
        .await;
        if result.is_err() {
            self.pongs.lock().unwrap_or_else(|e| e.into_inner()).remove(&seq);
        }
        result?;
        Ok(start.elapsed())
    }

    async fn send_control(&self, msg: &ClientMessage) -> Result<(), SessionError> {
        let mut s = self.send.lock().await;
        write_frame(&mut *s, msg, MAX_CONTROL_FRAME).await?;
        Ok(())
    }

    /// Próxima mensagem do Host (monitores, início/fim de vídeo, avisos).
    /// `None` quando o canal de controle termina.
    pub async fn next_event(&self) -> Option<HostMessage> {
        self.incoming.lock().await.recv().await
    }

    /// Pede a lista de monitores (resposta chega em [`Self::next_event`]).
    pub async fn request_monitors(&self) -> Result<(), SessionError> {
        self.send_control(&ClientMessage::ListMonitors).await
    }

    /// Pede a transmissão de um monitor. O vídeo chega por
    /// [`Self::accept_video`]; o resultado, em [`Self::next_event`].
    pub async fn start_video(&self, monitor_id: u32, settings: VideoSettings) -> Result<(), SessionError> {
        self.send_control(&ClientMessage::StartVideo { monitor_id, settings }).await
    }

    pub async fn stop_video(&self, monitor_id: u32) -> Result<(), SessionError> {
        self.send_control(&ClientMessage::StopVideo { monitor_id }).await
    }

    pub async fn request_keyframe(&self, monitor_id: u32) -> Result<(), SessionError> {
        self.send_control(&ClientMessage::RequestKeyframe { monitor_id }).await
    }

    /// Aguarda o próximo fluxo de vídeo aberto pelo Host.
    pub async fn accept_video(&self) -> Result<VideoReceiver, SessionError> {
        let mut recv = self.conn.accept_uni().await?;
        match timeout(HANDSHAKE_TIMEOUT, read_frame::<_, StreamHello>(&mut recv, MAX_CONTROL_FRAME)).await?? {
            StreamHello::Video {
                monitor_id,
                width,
                height,
            } => Ok(VideoReceiver {
                monitor_id,
                width,
                height,
                recv,
            }),
            _ => Err(SessionError::Protocol("fluxo inesperado do Host")),
        }
    }

    /// Envia um evento de mouse/teclado. O Host só executa se a sessão tiver
    /// permissão de controle.
    pub async fn send_input(&self, event: &InputEvent) -> Result<(), SessionError> {
        let mut guard = self.input.lock().await;
        if guard.is_none() {
            let mut s = self.conn.open_uni().await?;
            write_frame(&mut s, &StreamHello::Input, MAX_CONTROL_FRAME).await?;
            *guard = Some(s);
        }
        let s = guard.as_mut().expect("fluxo de entrada aberto");
        write_frame(s, event, MAX_INPUT_FRAME).await?;
        Ok(())
    }

    /// Aguarda o fim da sessão e informa o motivo.
    pub async fn closed(&self) -> SessionEnd {
        SessionEnd::from_error(self.conn.closed().await)
    }

    pub fn is_closed(&self) -> bool {
        self.conn.close_reason().is_some()
    }

    /// Encerra a sessão de forma ordenada.
    pub async fn disconnect(self) {
        self.close().await;
    }

    /// Como [`Self::disconnect`], mas por referência (sessão compartilhada).
    pub async fn close(&self) {
        {
            let mut s = self.send.lock().await;
            let _ = write_frame(&mut *s, &ClientMessage::Bye, MAX_CONTROL_FRAME).await;
            let _ = s.finish();
        }
        // Pequena espera para o Bye chegar antes do fechamento.
        let _ = timeout(Duration::from_millis(300), self.conn.closed()).await;
        self.conn
            .close(VarInt::from_u32(close_code::NORMAL), b"bye");
        let _ = timeout(Duration::from_secs(2), self.endpoint.wait_idle()).await;
    }
}

/// Fluxo de vídeo de um monitor (H.264 Annex B).
pub struct VideoReceiver {
    pub monitor_id: u32,
    pub width: u32,
    pub height: u32,
    recv: RecvStream,
}

impl VideoReceiver {
    /// Próximo quadro; `Ok(None)` quando o Host encerra a transmissão.
    pub async fn next(&mut self) -> Result<Option<VideoPacket>, SessionError> {
        match read_frame::<_, VideoPacket>(&mut self.recv, MAX_VIDEO_FRAME).await {
            Ok(p) => Ok(Some(p)),
            Err(rd_protocol::FrameError::Io(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
}
