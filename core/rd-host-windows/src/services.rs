use crate::pipeline::{run_pipeline, PipelineOptions};
use rd_input::InputInjector;
use rd_protocol::{InputEvent, MonitorInfo, VideoSettings};
use rd_session::services::{FrameSender, HostServices, InputSink, VideoControl, VideoStreamInfo};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Serviços reais do Host no Windows.
#[derive(Debug, Clone)]
pub struct WindowsHostServices {
    options: PipelineOptions,
}

impl Default for WindowsHostServices {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowsHostServices {
    pub fn new() -> Self {
        rd_capture::ensure_dpi_awareness();
        Self {
            options: PipelineOptions::default(),
        }
    }

    /// Força o codificador por software (diagnóstico/compatibilidade).
    pub fn software_only(mut self) -> Self {
        self.options.allow_hardware = false;
        self
    }

    /// Codifica todo intervalo mesmo sem mudança na tela (medição de
    /// desempenho no pior caso). Não usar em sessões normais.
    pub fn benchmark_mode(mut self) -> Self {
        self.options.always_encode = true;
        self
    }
}

impl HostServices for WindowsHostServices {
    fn monitors(&self) -> Result<Vec<MonitorInfo>, String> {
        rd_capture::list_monitors().map_err(|e| e.to_string())
    }

    fn start_video(
        &self,
        monitor_id: u32,
        settings: VideoSettings,
        frames: FrameSender,
        control: Arc<VideoControl>,
    ) -> Result<VideoStreamInfo, String> {
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let options = self.options.clone();
        std::thread::Builder::new()
            .name(format!("rd-video-{monitor_id}"))
            .spawn(move || run_pipeline(monitor_id, settings, frames, control, ready_tx, options))
            .map_err(|e| format!("Não foi possível iniciar a transmissão: {e}"))?;
        ready_rx
            .recv_timeout(Duration::from_secs(15))
            .map_err(|_| "A preparação da captura demorou demais.".to_string())?
    }

    fn input_sink(&self) -> Box<dyn InputSink> {
        Box::new(WindowsInputSink {
            injector: InputInjector::new(),
            monitors: Vec::new(),
            loaded_at: None,
        })
    }
}

/// Executa eventos com a lista de monitores atualizada periodicamente.
struct WindowsInputSink {
    injector: InputInjector,
    monitors: Vec<MonitorInfo>,
    loaded_at: Option<Instant>,
}

impl WindowsInputSink {
    fn refresh(&mut self) {
        if let Ok(list) = rd_capture::list_monitors() {
            self.monitors = list;
            self.loaded_at = Some(Instant::now());
        }
    }
}

impl InputSink for WindowsInputSink {
    fn inject(&mut self, event: &InputEvent) -> Result<(), String> {
        if matches!(event, InputEvent::MouseMove { .. })
            && self.loaded_at.is_none_or(|t| t.elapsed() > Duration::from_secs(3))
        {
            self.refresh();
        }
        match self.injector.inject(event, &self.monitors) {
            Err(rd_input::InputError::UnknownMonitor(_)) => {
                // Configuração de monitores pode ter mudado: tenta de novo.
                self.refresh();
                self.injector.inject(event, &self.monitors).map_err(|e| e.to_string())
            }
            r => r.map_err(|e| e.to_string()),
        }
    }

    fn release_all(&mut self) {
        self.injector.release_all();
    }
}
