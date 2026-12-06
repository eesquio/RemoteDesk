//! Lado cliente ("Meus Computadores"): descoberta, cadastro (pareamento),
//! conexão e visualizador.

use crate::api::app::{state, KnownHostView};
use crate::api::host::runtime;
use crate::frb_generated::StreamSink;
use anyhow::{anyhow, Result};
use rd_identity::Fingerprint;
use rd_protocol::{HostMessage, InputEvent, MonitorInfo, MouseButton, Permissions, VideoSettings};
use rd_session::{Client, ClientSession, PairingCode, SessionError};
use rd_viewer::FrameSlot;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use tokio::sync::mpsc;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ---------------------------------------------------------------------------
// Descoberta na rede local
// ---------------------------------------------------------------------------

fn browser() -> Option<&'static rd_discovery::Browser> {
    static B: OnceLock<Option<rd_discovery::Browser>> = OnceLock::new();
    B.get_or_init(|| match rd_discovery::Browser::start() {
        Ok(b) => Some(b),
        Err(e) => {
            tracing::warn!("descoberta na rede local indisponível: {e}");
            None
        }
    })
    .as_ref()
}

fn discovered() -> Vec<rd_discovery::DiscoveredHost> {
    browser().map(|b| b.hosts()).unwrap_or_default()
}

pub(crate) fn is_online(fp: &Fingerprint) -> bool {
    let hex = fp.to_hex();
    discovered().iter().any(|d| d.fingerprint_hex == hex)
}

/// Computador com o RemoteDesk ativo encontrado na rede local.
#[derive(Debug, Clone)]
pub struct DiscoveredHostView {
    pub name: String,
    pub id: String,
    pub address: String,
    /// Já cadastrado neste dispositivo.
    pub known: bool,
    /// Versão de protocolo compatível com este aplicativo.
    pub compatible: bool,
    /// É este próprio computador.
    pub is_self: bool,
}

/// Computadores encontrados na rede local (a descoberta não dá acesso).
pub fn discovered_hosts() -> Result<Vec<DiscoveredHostView>> {
    let s = state()?;
    let my_hex = s.identity.fingerprint().to_hex();
    let known: Vec<String> = s
        .db
        .list_known_hosts()?
        .iter()
        .map(|h| h.fingerprint.to_hex())
        .collect();
    Ok(discovered()
        .into_iter()
        .map(|d| DiscoveredHostView {
            known: known.contains(&d.fingerprint_hex),
            is_self: d.fingerprint_hex == my_hex,
            compatible: d.protocol_version == rd_protocol::PROTOCOL_VERSION,
            name: d.name,
            id: d.short_id,
            address: d.addresses.first().map(|a| a.to_string()).unwrap_or_default(),
        })
        .collect())
}

/// Inicia a busca na rede local (chamado ao abrir o app).
pub fn start_discovery() -> Result<()> {
    let _ = browser();
    Ok(())
}

// ---------------------------------------------------------------------------
// Cadastro de computadores
// ---------------------------------------------------------------------------

fn client() -> Result<Client> {
    let s = state()?;
    Ok(Client::new(s.identity.clone(), s.db.clone(), s.device_name.clone()))
}

fn friendly(e: SessionError) -> anyhow::Error {
    match e {
        SessionError::Rejected(r) => anyhow!("{}", r.message()),
        SessionError::Timeout => anyhow!("O computador não respondeu. Confira o endereço, se o acesso remoto está ativado nele e se o Firewall permite o RemoteDesk."),
        SessionError::Transport(rd_transport::TransportError::HostIdentityMismatch) => anyhow!(
            "A identidade do computador nesse endereço não confere com a cadastrada. Por segurança a conexão foi interrompida."
        ),
        SessionError::Transport(_) | SessionError::Connection(_) => anyhow!("Não foi possível conectar. Confira o endereço e se o acesso remoto está ativado no outro computador."),
        other => anyhow!("{other}"),
    }
}

/// Cadastra um computador usando o endereço e o código exibidos nele.
pub fn client_pair(address: String, code: String) -> Result<KnownHostView> {
    let code = PairingCode::parse(&code).ok_or_else(|| anyhow!("O código deve ter 8 dígitos."))?;
    let c = client()?;
    let host = runtime().block_on(async {
        let addr = rd_session::resolve_address(&address).await.map_err(|_| anyhow!("Endereço inválido."))?;
        c.pair(addr, &code).await.map_err(friendly)
    })?;
    Ok(KnownHostView {
        id: host.fingerprint.short_id(),
        name: host.name,
        platform: host.platform.label().to_string(),
        addresses: host.addresses,
        last_connected_at: host.last_connected_at,
        online: is_online(&host.fingerprint),
    })
}

fn find_known(id: &str) -> Result<rd_storage::KnownHost> {
    state()?
        .db
        .list_known_hosts()?
        .into_iter()
        .find(|h| h.fingerprint.short_id() == id)
        .ok_or_else(|| anyhow!("Computador não encontrado."))
}

/// Remove um computador da lista deste dispositivo.
pub fn remove_known_host(id: String) -> Result<bool> {
    let h = find_known(&id)?;
    Ok(state()?.db.remove_known_host(&h.fingerprint)?)
}

// ---------------------------------------------------------------------------
// Visualizador
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewerEventKind {
    /// Aguardando aprovação no computador remoto.
    Waiting,
    Connected,
    Failed,
    Monitors,
    VideoStarted,
    VideoStopped,
    Notice,
    Ended,
}

#[derive(Debug, Clone)]
pub struct MonitorView {
    pub id: u32,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

/// Evento do visualizador. Os campos usados dependem de `kind`.
#[derive(Debug, Clone)]
pub struct ViewerEvent {
    pub kind: ViewerEventKind,
    pub message: String,
    pub host_name: String,
    pub can_view: bool,
    pub can_control: bool,
    pub monitors: Vec<MonitorView>,
    pub monitor_id: u32,
    pub width: u32,
    pub height: u32,
    pub encoder: String,
}

impl ViewerEvent {
    fn new(kind: ViewerEventKind) -> Self {
        Self {
            kind,
            message: String::new(),
            host_name: String::new(),
            can_view: false,
            can_control: false,
            monitors: Vec::new(),
            monitor_id: 0,
            width: 0,
            height: 0,
            encoder: String::new(),
        }
    }
    fn msg(kind: ViewerEventKind, m: impl Into<String>) -> Self {
        Self {
            message: m.into(),
            ..Self::new(kind)
        }
    }
}

#[derive(Debug, Clone)]
pub struct ViewerStats {
    pub fps: f32,
    pub kbps: f32,
    pub width: u32,
    pub height: u32,
    pub decode_ms: f32,
    pub encoder: String,
    pub cursor_visible: bool,
    pub cursor_x: i32,
    pub cursor_y: i32,
}

pub(crate) struct ViewerHandle {
    host_id: String,
    pub(crate) slot: Arc<FrameSlot>,
    sink: Mutex<Option<StreamSink<ViewerEvent>>>,
    session: Mutex<Option<Arc<ClientSession>>>,
    input_tx: Mutex<Option<mpsc::UnboundedSender<InputEvent>>>,
    #[cfg(windows)]
    decoder: Mutex<Option<rd_viewer::DecoderThread>>,
    current_monitor: Mutex<Option<u32>>,
    encoder: Mutex<String>,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

impl ViewerHandle {
    fn emit(&self, ev: ViewerEvent) {
        if let Some(s) = lock(&self.sink).as_ref() {
            let _ = s.add(ev);
        }
    }

    fn send_input(&self, ev: InputEvent) {
        if let Some(tx) = lock(&self.input_tx).as_ref() {
            let _ = tx.send(ev);
        }
    }
}

fn viewers() -> &'static Mutex<HashMap<u64, Arc<ViewerHandle>>> {
    static V: OnceLock<Mutex<HashMap<u64, Arc<ViewerHandle>>>> = OnceLock::new();
    V.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn viewer(id: u64) -> Option<Arc<ViewerHandle>> {
    lock(viewers()).get(&id).cloned()
}

fn viewer_or_err(id: u64) -> Result<Arc<ViewerHandle>> {
    viewer(id).ok_or_else(|| anyhow!("Sessão não encontrada."))
}

static NEXT_VIEWER: AtomicU64 = AtomicU64::new(1);

/// Prepara um visualizador para o computador `host_id` (ainda sem conectar).
pub fn viewer_open(host_id: String) -> Result<u64> {
    find_known(&host_id)?;
    let id = NEXT_VIEWER.fetch_add(1, Ordering::Relaxed);
    let h = Arc::new(ViewerHandle {
        host_id,
        slot: Arc::new(FrameSlot::new()),
        sink: Mutex::new(None),
        session: Mutex::new(None),
        input_tx: Mutex::new(None),
        #[cfg(windows)]
        decoder: Mutex::new(None),
        current_monitor: Mutex::new(None),
        encoder: Mutex::new(String::new()),
        tasks: Mutex::new(Vec::new()),
    });
    lock(viewers()).insert(id, h);
    Ok(id)
}

/// Eventos do visualizador (assinar antes de `viewer_connect`).
pub fn viewer_events(viewer_id: u64, sink: StreamSink<ViewerEvent>) -> Result<()> {
    *lock(&viewer_or_err(viewer_id)?.sink) = Some(sink);
    Ok(())
}

/// Endereços a tentar: o encontrado agora na rede local primeiro (o IP pode
/// ter mudado), depois os conhecidos, do mais recente ao mais antigo.
fn candidate_addresses(host: &rd_storage::KnownHost) -> Vec<String> {
    let hex = host.fingerprint.to_hex();
    let mut v: Vec<String> = discovered()
        .into_iter()
        .filter(|d| d.fingerprint_hex == hex)
        .flat_map(|d| d.addresses.into_iter().map(|a| a.to_string()))
        .collect();
    for a in &host.addresses {
        if !v.contains(a) {
            v.push(a.clone());
        }
    }
    v
}

/// Conecta (aguarda a aprovação no computador remoto, se necessária).
pub fn viewer_connect(viewer_id: u64) -> Result<()> {
    let h = viewer_or_err(viewer_id)?;
    let host = find_known(&h.host_id)?;
    let c = client()?;
    let addresses = candidate_addresses(&host);
    if addresses.is_empty() {
        let msg = "Nenhum endereço conhecido para este computador.";
        h.emit(ViewerEvent::msg(ViewerEventKind::Failed, msg));
        return Err(anyhow!(msg));
    }

    let h2 = h.clone();
    let result = runtime().block_on(async move {
        let mut last_err = None;
        for a in addresses {
            let Ok(addr) = rd_session::resolve_address(&a).await else { continue };
            let hw = h2.clone();
            match c
                .connect(host.fingerprint, addr, Permissions::ALL, move || {
                    hw.emit(ViewerEvent::new(ViewerEventKind::Waiting));
                })
                .await
            {
                Ok(s) => return Ok((s, addr)),
                // Recusas são definitivas; falhas de rede tentam o próximo endereço.
                Err(e @ SessionError::Rejected(_)) => return Err(e),
                Err(e @ SessionError::Transport(rd_transport::TransportError::HostIdentityMismatch)) => {
                    return Err(e)
                }
                Err(e) => last_err = Some(e),
            }
        }
        Err(last_err.unwrap_or(SessionError::Timeout))
    });

    let (session, _addr): (ClientSession, SocketAddr) = match result {
        Ok(v) => v,
        Err(e) => {
            let e = friendly(e);
            h.emit(ViewerEvent::msg(ViewerEventKind::Failed, e.to_string()));
            return Err(e);
        }
    };
    let session = Arc::new(session);
    *lock(&h.session) = Some(session.clone());

    let mut ev = ViewerEvent::new(ViewerEventKind::Connected);
    ev.host_name = session.host_name.clone();
    ev.can_view = session.granted.view_screen;
    ev.can_control = session.granted.control_input;
    h.emit(ev);

    start_session_tasks(&h, session);
    Ok(())
}

fn start_session_tasks(h: &Arc<ViewerHandle>, session: Arc<ClientSession>) {
    let rt = runtime();

    // Decodificador (Windows): pede quadro-chave ao Host em caso de erro.
    #[cfg(windows)]
    {
        let (sess, hh) = (session.clone(), Arc::downgrade(h));
        let dec = rd_viewer::DecoderThread::spawn(h.slot.clone(), move || {
            let monitor = hh.upgrade().and_then(|v| *lock(&v.current_monitor));
            if let Some(m) = monitor {
                let s = sess.clone();
                runtime().spawn(async move {
                    let _ = s.request_keyframe(m).await;
                });
            }
        });
        *lock(&h.decoder) = Some(dec);
    }

    // Entrada: fila ordenada; movimentos consecutivos são agrupados.
    let (tx, mut rx) = mpsc::unbounded_channel::<InputEvent>();
    *lock(&h.input_tx) = Some(tx);
    let s_in = session.clone();
    let input_task = rt.spawn(async move {
        while let Some(first) = rx.recv().await {
            let mut batch = vec![first];
            while let Ok(e) = rx.try_recv() {
                batch.push(e);
            }
            for (i, e) in batch.iter().enumerate() {
                let next_is_move = matches!(batch.get(i + 1), Some(InputEvent::MouseMove { .. }));
                if matches!(e, InputEvent::MouseMove { .. }) && next_is_move {
                    continue;
                }
                if s_in.send_input(e).await.is_err() {
                    return;
                }
            }
        }
    });

    // Eventos do Host.
    let (s_ev, h_ev) = (session.clone(), h.clone());
    let events_task = rt.spawn(async move {
        while let Some(m) = s_ev.next_event().await {
            match m {
                HostMessage::Monitors { monitors } => {
                    let first = monitors.iter().find(|m| m.primary).or(monitors.first()).map(|m| m.id);
                    let mut ev = ViewerEvent::new(ViewerEventKind::Monitors);
                    ev.monitors = monitors.iter().map(monitor_view).collect();
                    h_ev.emit(ev);
                    // Primeira lista: abre o monitor principal.
                    let current = *lock(&h_ev.current_monitor);
                    if current.is_none() {
                        if let Some(id) = first {
                            *lock(&h_ev.current_monitor) = Some(id);
                            let _ = s_ev.start_video(id, VideoSettings::BALANCED).await;
                        }
                    }
                }
                HostMessage::VideoStarted {
                    monitor_id,
                    width,
                    height,
                    encoder,
                } => {
                    *lock(&h_ev.encoder) = encoder.clone();
                    let mut ev = ViewerEvent::new(ViewerEventKind::VideoStarted);
                    ev.monitor_id = monitor_id;
                    ev.width = width;
                    ev.height = height;
                    ev.encoder = encoder;
                    h_ev.emit(ev);
                }
                HostMessage::VideoStopped { monitor_id, reason } => {
                    let mut ev = ViewerEvent::msg(ViewerEventKind::VideoStopped, reason);
                    ev.monitor_id = monitor_id;
                    h_ev.emit(ev);
                }
                HostMessage::SessionNotice { message } => {
                    h_ev.emit(ViewerEvent::msg(ViewerEventKind::Notice, message));
                }
                _ => {}
            }
        }
    });

    // Fluxos de vídeo: cada troca de monitor abre um fluxo novo.
    let (s_v, h_v) = (session.clone(), h.clone());
    let video_task = rt.spawn(async move {
        while let Ok(mut rx) = s_v.accept_video().await {
            #[cfg(windows)]
            if let Some(d) = lock(&h_v.decoder).as_ref() {
                d.reset();
            }
            let hv = h_v.clone();
            tokio::spawn(async move {
                while let Ok(Some(p)) = rx.next().await {
                    // Ignora quadros de um monitor que não é mais o atual.
                    if *lock(&hv.current_monitor) != Some(rx.monitor_id) {
                        break;
                    }
                    #[cfg(windows)]
                    if let Some(d) = lock(&hv.decoder).as_ref() {
                        d.push(p);
                    }
                    #[cfg(not(windows))]
                    let _ = p;
                }
            });
        }
    });

    // Fim da sessão.
    let (s_end, h_end) = (session.clone(), h.clone());
    let end_task = rt.spawn(async move {
        let end = s_end.closed().await;
        h_end.emit(ViewerEvent::msg(ViewerEventKind::Ended, end.message()));
    });

    lock(&h.tasks).extend([input_task, events_task, video_task, end_task]);

    // Pede a lista de monitores (o principal abre automaticamente).
    if session.granted.view_screen {
        let s = session.clone();
        rt.spawn(async move {
            let _ = s.request_monitors().await;
        });
    }
}

fn monitor_view(m: &MonitorInfo) -> MonitorView {
    MonitorView {
        id: m.id,
        name: m.name.clone(),
        x: m.x,
        y: m.y,
        width: m.width,
        height: m.height,
        primary: m.primary,
    }
}

/// Troca o monitor exibido.
pub fn viewer_select_monitor(viewer_id: u64, monitor_id: u32) -> Result<()> {
    let h = viewer_or_err(viewer_id)?;
    let session = lock(&h.session).clone().ok_or_else(|| anyhow!("Não conectado."))?;
    let previous = lock(&h.current_monitor).replace(monitor_id);
    if previous == Some(monitor_id) {
        return Ok(());
    }
    runtime().block_on(async {
        if let Some(p) = previous {
            let _ = session.stop_video(p).await;
        }
        session.start_video(monitor_id, VideoSettings::BALANCED).await
    })?;
    Ok(())
}

fn current_monitor(h: &ViewerHandle) -> Option<u32> {
    *lock(&h.current_monitor)
}

/// Posição do mouse normalizada (0–1) no monitor exibido.
#[flutter_rust_bridge::frb(sync)]
pub fn viewer_mouse_move(viewer_id: u64, x: f64, y: f64) {
    if let Some(h) = viewer(viewer_id) {
        if let Some(m) = current_monitor(&h) {
            h.send_input(InputEvent::MouseMove {
                monitor_id: m,
                x: x as f32,
                y: y as f32,
            });
        }
    }
}

/// Botão: 0 esquerdo, 1 direito, 2 meio, 3 voltar, 4 avançar.
#[flutter_rust_bridge::frb(sync)]
pub fn viewer_mouse_button(viewer_id: u64, button: u8, down: bool) {
    let button = match button {
        0 => MouseButton::Left,
        1 => MouseButton::Right,
        2 => MouseButton::Middle,
        3 => MouseButton::Back,
        4 => MouseButton::Forward,
        _ => return,
    };
    if let Some(h) = viewer(viewer_id) {
        h.send_input(InputEvent::MouseButton { button, down });
    }
}

/// Rolagem em unidades do Windows (120 = um "dente" da roda).
#[flutter_rust_bridge::frb(sync)]
pub fn viewer_mouse_wheel(viewer_id: u64, delta_x: i32, delta_y: i32) {
    if let Some(h) = viewer(viewer_id) {
        h.send_input(InputEvent::MouseWheel {
            delta_x: delta_x.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
            delta_y: delta_y.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
        });
    }
}

/// Tecla pela posição física (código USB HID do Flutter).
#[flutter_rust_bridge::frb(sync)]
pub fn viewer_key(viewer_id: u64, usage: u32, down: bool) {
    if let Some(h) = viewer(viewer_id) {
        h.send_input(InputEvent::KeyHid { usage, down });
    }
}

/// Tecla por código virtual do Windows (atalhos da barra de ferramentas).
#[flutter_rust_bridge::frb(sync)]
pub fn viewer_vk(viewer_id: u64, vk: u16, down: bool) {
    if let Some(h) = viewer(viewer_id) {
        h.send_input(InputEvent::Key { vk, down });
    }
}

#[flutter_rust_bridge::frb(sync)]
pub fn viewer_text(viewer_id: u64, text: String) {
    if let Some(h) = viewer(viewer_id) {
        h.send_input(InputEvent::Text { text });
    }
}

/// Solta teclas/botões (ex.: a janela perdeu o foco).
#[flutter_rust_bridge::frb(sync)]
pub fn viewer_release_all(viewer_id: u64) {
    if let Some(h) = viewer(viewer_id) {
        h.send_input(InputEvent::ReleaseAll);
    }
}

#[flutter_rust_bridge::frb(sync)]
pub fn viewer_stats(viewer_id: u64) -> ViewerStats {
    let mut st = ViewerStats {
        fps: 0.0,
        kbps: 0.0,
        width: 0,
        height: 0,
        decode_ms: 0.0,
        encoder: String::new(),
        cursor_visible: false,
        cursor_x: 0,
        cursor_y: 0,
    };
    if let Some(h) = viewer(viewer_id) {
        st.encoder = lock(&h.encoder).clone();
        #[cfg(windows)]
        if let Some(d) = lock(&h.decoder).as_ref() {
            let s = d.stats();
            st.fps = s.fps;
            st.kbps = s.kbps;
            st.width = s.width;
            st.height = s.height;
            st.decode_ms = s.decode_ms;
            if let Some((x, y)) = d.cursor() {
                st.cursor_visible = true;
                st.cursor_x = x;
                st.cursor_y = y;
            }
        }
    }
    st
}

/// Encerra a sessão e libera o visualizador.
pub fn viewer_disconnect(viewer_id: u64) -> Result<()> {
    let Some(h) = lock(viewers()).remove(&viewer_id) else { return Ok(()) };
    h.slot.set_notify(None);
    *lock(&h.input_tx) = None;
    let session = lock(&h.session).take();
    for t in lock(&h.tasks).drain(..) {
        t.abort();
    }
    if let Some(s) = session {
        // Solta teclas no Host antes de sair.
        runtime().block_on(async move {
            let _ = s.send_input(&InputEvent::ReleaseAll).await;
            s.close().await;
        });
    }
    #[cfg(windows)]
    {
        lock(&h.decoder).take();
    }
    *lock(&h.sink) = None;
    Ok(())
}

/// Tela cheia da janela do aplicativo (Windows).
pub fn set_window_fullscreen(enable: bool) -> Result<()> {
    crate::window::set_fullscreen(enable);
    Ok(())
}
