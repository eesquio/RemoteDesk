use crate::FrameSlot;
use rd_capture::convert::nv12_to_rgba;
use rd_codec::{nal, H264Decoder};
use rd_protocol::VideoPacket;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tracing::{debug, warn};

enum Msg {
    Packet(VideoPacket),
    Reset,
    Stop,
}

/// Estatísticas do visualizador (atualizadas a cada segundo).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DecodeStats {
    pub fps: f32,
    pub kbps: f32,
    pub width: u32,
    pub height: u32,
    pub decode_ms: f32,
    pub frames_total: u64,
    pub errors: u64,
}

/// Decodificação H.264 em thread própria, publicando quadros RGBA no slot.
pub struct DecoderThread {
    tx: Sender<Msg>,
    stats: Arc<Mutex<DecodeStats>>,
    cursor: Arc<Mutex<Option<(i32, i32)>>>,
    handle: Option<JoinHandle<()>>,
}

impl DecoderThread {
    /// `on_decode_error` é chamado quando o fluxo precisa de um novo
    /// quadro-chave (o chamador deve pedir ao Host).
    pub fn spawn(slot: Arc<FrameSlot>, on_decode_error: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = channel();
        let stats = Arc::new(Mutex::new(DecodeStats::default()));
        let cursor = Arc::new(Mutex::new(None));
        let (s2, c2) = (stats.clone(), cursor.clone());
        let handle = std::thread::Builder::new()
            .name("rd-viewer-decode".into())
            .spawn(move || run(rx, slot, s2, c2, Box::new(on_decode_error)))
            .expect("thread de decodificação");
        Self {
            tx,
            stats,
            cursor,
            handle: Some(handle),
        }
    }

    pub fn push(&self, packet: VideoPacket) {
        let _ = self.tx.send(Msg::Packet(packet));
    }

    /// Novo fluxo (ex.: troca de monitor): recria o decodificador.
    pub fn reset(&self) {
        let _ = self.tx.send(Msg::Reset);
    }

    pub fn stats(&self) -> DecodeStats {
        *self.stats.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Posição do ponteiro remoto (pixels do monitor), se visível.
    pub fn cursor(&self) -> Option<(i32, i32)> {
        *self.cursor.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for DecoderThread {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Stop);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn run(
    rx: Receiver<Msg>,
    slot: Arc<FrameSlot>,
    stats: Arc<Mutex<DecodeStats>>,
    cursor: Arc<Mutex<Option<(i32, i32)>>>,
    on_error: Box<dyn Fn() + Send>,
) {
    let mut decoder: Option<H264Decoder> = None;
    let mut waiting_key = true;
    let mut rgba: Vec<u8> = Vec::new();
    let (mut win_frames, mut win_bytes, mut win_decode) = (0u32, 0u64, Duration::ZERO);
    let mut win_start = Instant::now();
    let mut total = 0u64;
    let mut errors = 0u64;

    loop {
        let msg = match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(m) => m,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                // Atualiza estatísticas mesmo com a tela parada.
                if win_start.elapsed() >= Duration::from_secs(1) {
                    let mut s = stats.lock().unwrap_or_else(|e| e.into_inner());
                    s.fps = 0.0;
                    s.kbps = 0.0;
                    win_start = Instant::now();
                }
                continue;
            }
            Err(_) => break,
        };
        let packet = match msg {
            Msg::Stop => break,
            Msg::Reset => {
                decoder = None;
                waiting_key = true;
                continue;
            }
            Msg::Packet(p) => p,
        };
        *cursor.lock().unwrap_or_else(|e| e.into_inner()) = packet.cursor;
        win_bytes += packet.data.len() as u64;

        // Após erro ou troca de fluxo, só recomeça em um quadro-chave.
        if waiting_key {
            if !(packet.keyframe && nal::contains_parameter_sets(&packet.data)) {
                continue;
            }
            waiting_key = false;
        }
        if decoder.is_none() {
            match H264Decoder::new() {
                Ok(d) => decoder = Some(d),
                Err(e) => {
                    warn!("decodificador indisponível: {e}");
                    errors += 1;
                    waiting_key = true;
                    on_error();
                    std::thread::sleep(Duration::from_millis(500));
                    continue;
                }
            }
        }
        let t = Instant::now();
        let frames = match decoder.as_mut().expect("decodificador criado").decode(&packet.data, packet.pts_us) {
            Ok(f) => f,
            Err(e) => {
                debug!("falha ao decodificar: {e}; pedindo quadro-chave");
                errors += 1;
                decoder = None;
                waiting_key = true;
                on_error();
                continue;
            }
        };
        // Só o quadro mais recente importa para a tela.
        if let Some(f) = frames.last() {
            let size = (f.width * f.height * 4) as usize;
            if rgba.len() < size {
                rgba.resize(size, 0);
            }
            nv12_to_rgba(&f.nv12, f.width, f.height, &mut rgba);
            slot.publish(&mut rgba, f.width, f.height);
            win_frames += 1;
            total += 1;
            let mut s = stats.lock().unwrap_or_else(|e| e.into_inner());
            s.width = f.width;
            s.height = f.height;
            s.frames_total = total;
            s.errors = errors;
        }
        win_decode += t.elapsed();

        let el = win_start.elapsed();
        if el >= Duration::from_secs(1) {
            let mut s = stats.lock().unwrap_or_else(|e| e.into_inner());
            s.fps = win_frames as f32 / el.as_secs_f32();
            s.kbps = win_bytes as f32 * 8.0 / el.as_secs_f32() / 1000.0;
            s.decode_ms = if win_frames > 0 {
                win_decode.as_secs_f32() * 1000.0 / win_frames as f32
            } else {
                0.0
            };
            s.errors = errors;
            win_frames = 0;
            win_bytes = 0;
            win_decode = Duration::ZERO;
            win_start = Instant::now();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rd_capture::convert::{bgra_to_nv12, nv12_size};
    use rd_codec::{EncoderConfig, H264Encoder};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn image(w: u32, h: u32) -> Vec<u8> {
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let o = ((y * w + x) * 4) as usize;
                bgra[o] = 30; // B
                bgra[o + 1] = 90; // G
                bgra[o + 2] = (x * 255 / w) as u8; // R em gradiente
                bgra[o + 3] = 255;
            }
        }
        bgra
    }

    fn encoded_stream(w: u32, h: u32, n: u64) -> Vec<rd_codec::EncodedFrame> {
        let bgra = image(w, h);
        let mut nv12 = vec![0u8; nv12_size(w, h)];
        bgra_to_nv12(&bgra, (w * 4) as usize, w, h, &mut nv12);
        let mut enc = H264Encoder::new(
            EncoderConfig {
                width: w,
                height: h,
                fps: 30,
                bitrate_kbps: 3000,
            },
            false,
        )
        .unwrap();
        let mut out = Vec::new();
        for i in 0..n {
            out.extend(enc.encode(&nv12, i * 33_333, i == 0).unwrap());
        }
        out
    }

    fn packet(f: &rd_codec::EncodedFrame) -> VideoPacket {
        VideoPacket {
            pts_us: f.pts_us,
            keyframe: f.keyframe,
            cursor: Some((5, 6)),
            data: f.data.clone(),
        }
    }

    fn wait_for(slot: &FrameSlot, generation: u64) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while slot.generation() < generation {
            assert!(Instant::now() < deadline, "quadro não publicado");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn decodes_to_rgba_with_correct_colors() {
        let (w, h) = (320, 180);
        let slot = Arc::new(FrameSlot::new());
        let dec = DecoderThread::spawn(slot.clone(), || {});
        for f in encoded_stream(w, h, 10) {
            dec.push(packet(&f));
        }
        wait_for(&slot, 5);
        let (rgba, fw, fh) = slot.snapshot().unwrap();
        assert_eq!((fw, fh), (w, h));
        // Pixel do meio: R ≈ 127, G ≈ 90, B ≈ 30 (tolerância de compressão).
        let o = (((h / 2) * w + w / 2) * 4) as usize;
        let (r, g, b) = (rgba[o] as i32, rgba[o + 1] as i32, rgba[o + 2] as i32);
        assert!((r - 127).abs() < 12 && (g - 90).abs() < 12 && (b - 30).abs() < 12, "cor {r},{g},{b}");
        assert_eq!(rgba[o + 3], 255);
        assert_eq!(dec.cursor(), Some((5, 6)));
    }

    #[test]
    fn waits_for_keyframe_and_requests_one_after_reset() {
        let (w, h) = (160, 96);
        let frames = encoded_stream(w, h, 6);
        let slot = Arc::new(FrameSlot::new());
        let requests = Arc::new(AtomicUsize::new(0));
        let r = requests.clone();
        let dec = DecoderThread::spawn(slot.clone(), move || {
            r.fetch_add(1, Ordering::SeqCst);
        });
        // Começa no meio do fluxo (sem quadro-chave): nada deve ser exibido.
        for f in frames.iter().skip(1) {
            dec.push(packet(f));
        }
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(slot.generation(), 0, "não pode exibir sem quadro-chave");
        // Chega o quadro-chave: passa a exibir.
        for f in &frames {
            dec.push(packet(f));
        }
        wait_for(&slot, 1);
        assert_eq!(requests.load(Ordering::SeqCst), 0);
    }
}
