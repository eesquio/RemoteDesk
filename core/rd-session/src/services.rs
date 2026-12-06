//! Serviços de plataforma usados pelo Host durante uma sessão.
//!
//! A camada de sessão não conhece Windows/DXGI/Media Foundation: ela recebe
//! uma implementação de [`HostServices`] (no Windows, `rd-host-windows`).
//! Isso também permite testar todo o fluxo com serviços simulados.

use rd_protocol::{InputEvent, MonitorInfo, VideoSettings};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc;

/// Quadro de vídeo codificado produzido pelo Host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedVideoFrame {
    pub pts_us: u64,
    pub keyframe: bool,
    pub cursor: Option<(i32, i32)>,
    pub data: Vec<u8>,
}

/// Informações de uma transmissão iniciada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoStreamInfo {
    pub width: u32,
    pub height: u32,
    pub encoder: String,
}

/// Sinais da sessão para o pipeline de vídeo (thread dedicada).
#[derive(Debug, Default)]
pub struct VideoControl {
    stop: AtomicBool,
    keyframe: AtomicBool,
}

impl VideoControl {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
    pub fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }
    pub fn request_keyframe(&self) {
        self.keyframe.store(true, Ordering::SeqCst);
    }
    /// Retorna e limpa o pedido de quadro-chave.
    pub fn take_keyframe_request(&self) -> bool {
        self.keyframe.swap(false, Ordering::SeqCst)
    }
}

/// Canal de saída do pipeline: quadros ou erro final (mensagem em pt-BR).
pub type FrameSender = mpsc::Sender<Result<EncodedVideoFrame, String>>;

/// Executa eventos de entrada de UMA sessão.
pub trait InputSink: Send {
    fn inject(&mut self, event: &InputEvent) -> Result<(), String>;
    /// Solta teclas e botões pressionados (fim de sessão).
    fn release_all(&mut self);
}

pub trait HostServices: Send + Sync + 'static {
    /// Monitores atuais do computador.
    fn monitors(&self) -> Result<Vec<MonitorInfo>, String>;

    /// Inicia a captura/codificação de um monitor em segundo plano.
    /// Bloqueia apenas durante a preparação (captura + codificador) e
    /// retorna as dimensões e o codificador escolhido. O pipeline deve parar
    /// quando `control.is_stopped()` ou quando `frames` for fechado.
    fn start_video(
        &self,
        monitor_id: u32,
        settings: VideoSettings,
        frames: FrameSender,
        control: Arc<VideoControl>,
    ) -> Result<VideoStreamInfo, String>;

    /// Cria o executor de entrada para uma nova sessão.
    fn input_sink(&self) -> Box<dyn InputSink>;
}
