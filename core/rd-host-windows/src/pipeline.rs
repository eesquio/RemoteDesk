use rd_capture::convert::{bgra_to_nv12, even, nv12_size};
use rd_capture::{CaptureError, CaptureEvent, Capturer};
use rd_codec::{EncoderConfig, H264Encoder};
use rd_protocol::VideoSettings;
use rd_session::services::{EncodedVideoFrame, FrameSender, VideoControl, VideoStreamInfo};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing::{debug, info, warn};

#[derive(Debug, Clone)]
pub(crate) struct PipelineOptions {
    pub allow_hardware: bool,
    pub always_encode: bool,
}

impl Default for PipelineOptions {
    fn default() -> Self {
        Self {
            allow_hardware: true,
            always_encode: false,
        }
    }
}

type Ready = Sender<Result<VideoStreamInfo, String>>;

/// Aguarda o primeiro quadro para conhecer as dimensões reais.
fn first_frame(cap: &mut Capturer) -> Result<(u32, u32), String> {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        match cap.capture(100) {
            Ok(CaptureEvent::Updated { .. }) if cap.frame_size().0 > 0 => return Ok(cap.frame_size()),
            Ok(_) => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("Nenhuma imagem recebida do monitor (ele pode estar desligado ou bloqueado).".into())
}

/// Recria a captura após perda de acesso (troca de resolução, tela de
/// bloqueio, UAC). Tenta por até 10 s.
fn recreate(monitor_id: u32, control: &VideoControl) -> Result<Capturer, String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if control.is_stopped() {
            return Err("Transmissão encerrada".into());
        }
        match Capturer::new(monitor_id) {
            Ok(c) => return Ok(c),
            Err(e) if Instant::now() > deadline => {
                return Err(format!("Não foi possível retomar a captura da tela: {e}"))
            }
            Err(e) => debug!("aguardando para recriar captura: {e}"),
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

pub(crate) fn run_pipeline(
    monitor_id: u32,
    settings: VideoSettings,
    frames: FrameSender,
    control: Arc<VideoControl>,
    ready: Ready,
    options: PipelineOptions,
) {
    rd_capture::ensure_dpi_awareness();
    let settings = settings.clamped();

    let setup = (|| {
        // Uma transmissão anterior do mesmo monitor pode estar terminando
        // (ex.: reinício rápido): aguarda até 2 s antes de desistir.
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut cap = loop {
            match Capturer::new(monitor_id) {
                Ok(c) => break c,
                Err(CaptureError::Busy) if Instant::now() < deadline && !control.is_stopped() => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(CaptureError::Busy) => {
                    return Err("Este monitor já está sendo transmitido para outra sessão.".to_string())
                }
                Err(e) => return Err(e.to_string()),
            }
        };
        let (fw, fh) = first_frame(&mut cap)?;
        let (w, h) = (even(fw), even(fh));
        let enc = H264Encoder::new(
            EncoderConfig {
                width: w,
                height: h,
                fps: settings.max_fps as u32,
                bitrate_kbps: settings.bitrate_kbps,
            },
            options.allow_hardware,
        )
        .map_err(|e| e.to_string())?;
        Ok::<_, String>((cap, enc, w, h))
    })();

    let (mut cap, mut enc, w, h) = match setup {
        Ok(v) => v,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let encoder_name = enc.kind().describe();
    info!(monitor_id, w, h, encoder = %encoder_name, fps = settings.max_fps, "transmissão iniciada");
    let _ = ready.send(Ok(VideoStreamInfo {
        width: w,
        height: h,
        encoder: encoder_name,
    }));

    let interval = Duration::from_micros(1_000_000 / settings.max_fps.max(1) as u64);
    let mut nv12 = vec![0u8; nv12_size(w, h)];
    let start = Instant::now();
    let mut force_key = true;
    let mut pending_image = true; // já temos a primeira imagem capturada
    let mut skipped = 0u64;
    let mut stats = Stats::default();
    // Prazo do próximo quadro: no máximo um quadro por intervalo, sem
    // acumular atraso (se um quadro demorar, o próximo sai imediatamente).
    let mut next_due = Instant::now();

    let end_reason: Option<String> = loop {
        if control.is_stopped() || frames.is_closed() {
            break None;
        }
        if control.take_keyframe_request() {
            force_key = true;
        }

        if !pending_image {
            let now = Instant::now();
            if next_due > now {
                std::thread::sleep(next_due - now);
            }
            // Se precisamos de um quadro agora (quadro-chave pedido ou modo
            // de medição), não espera mudança; senão aguarda até 100 ms.
            let wait_ms = if force_key || options.always_encode { 0 } else { 100 };
            let t = Instant::now();
            let ev = cap.capture(wait_ms);
            stats.capture += t.elapsed();
            match ev {
                Ok(CaptureEvent::Updated { .. }) => {}
                Ok(CaptureEvent::NoChange) => {
                    // Tela parada: só codifica se pediram quadro-chave
                    // (ex.: novo decodificador) ou em modo de medição.
                    if !(force_key || options.always_encode) {
                        continue;
                    }
                }
                Err(CaptureError::AccessLost) => {
                    warn!(monitor_id, "acesso à tela perdido; recriando captura");
                    match recreate(monitor_id, &control) {
                        Ok(mut c) => match first_frame(&mut c) {
                            Ok((fw, fh)) if (even(fw), even(fh)) == (w, h) => {
                                cap = c;
                                force_key = true;
                                pending_image = true;
                                continue;
                            }
                            Ok(_) => break Some("A resolução do monitor mudou. Abra a transmissão novamente.".into()),
                            Err(e) => break Some(e),
                        },
                        Err(e) => break Some(e),
                    }
                }
                Err(e) => break Some(format!("Falha na captura da tela: {e}")),
            }
        }

        // Cliente ou rede atrasados: pula este quadro antes de codificar.
        if frames.capacity() == 0 {
            skipped += 1;
            pending_image = false;
            std::thread::sleep(interval / 2);
            continue;
        }

        let t = Instant::now();
        let converted = cap.read(|v| {
            if v.width < w || v.height < h {
                return false;
            }
            bgra_to_nv12(v.data, v.stride, w, h, &mut nv12);
            true
        });
        stats.convert += t.elapsed();
        match converted {
            Ok(Some(true)) => {}
            Ok(Some(false)) => break Some("A resolução do monitor mudou. Abra a transmissão novamente.".into()),
            Ok(None) => {
                pending_image = false;
                continue;
            }
            Err(e) => break Some(format!("Falha ao ler a imagem: {e}")),
        }
        pending_image = false;

        let pts = start.elapsed().as_micros() as u64;
        let t = Instant::now();
        let encoded = match enc.encode(&nv12, pts, force_key) {
            Ok(v) => v,
            Err(e) => break Some(format!("Falha no codificador de vídeo: {e}")),
        };
        stats.encode += t.elapsed();
        stats.frames += 1;
        force_key = false;
        let cursor = cap.cursor();
        let mut closed = false;
        for f in encoded {
            let frame = EncodedVideoFrame {
                pts_us: f.pts_us,
                keyframe: f.keyframe,
                cursor,
                data: f.data,
            };
            if frames.blocking_send(Ok(frame)).is_err() {
                closed = true;
                break;
            }
        }
        if closed {
            break None;
        }

        // Limita ao FPS pedido.
        next_due = (next_due + interval).max(Instant::now() - interval / 2);
        stats.maybe_report(monitor_id);
    };

    if skipped > 0 {
        debug!(monitor_id, skipped, "quadros pulados por atraso do cliente");
    }
    if let Some(reason) = end_reason {
        warn!(monitor_id, "transmissão interrompida: {reason}");
        let _ = frames.blocking_send(Err(reason));
    }
    info!(monitor_id, "transmissão encerrada");
}

/// Tempos médios por etapa (log em nível debug a cada 5 s).
struct Stats {
    since: Instant,
    frames: u32,
    capture: Duration,
    convert: Duration,
    encode: Duration,
}

impl Default for Stats {
    fn default() -> Self {
        Self {
            since: Instant::now(),
            frames: 0,
            capture: Duration::ZERO,
            convert: Duration::ZERO,
            encode: Duration::ZERO,
        }
    }
}

impl Stats {
    fn maybe_report(&mut self, monitor_id: u32) {
        let elapsed = self.since.elapsed();
        if elapsed < Duration::from_secs(5) || self.frames == 0 {
            return;
        }
        let n = self.frames as f64;
        let ms = |d: Duration| d.as_secs_f64() * 1000.0 / n;
        debug!(
            monitor_id,
            fps = format!("{:.1}", n / elapsed.as_secs_f64()),
            captura_ms = format!("{:.1}", ms(self.capture)),
            conversao_ms = format!("{:.1}", ms(self.convert)),
            codificacao_ms = format!("{:.1}", ms(self.encode)),
            "desempenho do pipeline"
        );
        *self = Stats::default();
    }
}
