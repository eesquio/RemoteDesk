//! Testes reais de codificação → decodificação no hardware desta máquina.

use super::*;
use std::time::Instant;

fn pattern(w: u32, h: u32, t: u32) -> Vec<u8> {
    // Imagem BGRA com gradiente e uma faixa que se move (conteúdo variável).
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let o = ((y * w + x) * 4) as usize;
            let band = ((x + t * 8) / 32).is_multiple_of(2);
            bgra[o] = (x * 255 / w) as u8;
            bgra[o + 1] = (y * 255 / h) as u8;
            bgra[o + 2] = if band { 220 } else { 40 };
            bgra[o + 3] = 255;
        }
    }
    let mut nv12 = vec![0u8; rd_capture::convert::nv12_size(w, h)];
    rd_capture::convert::bgra_to_nv12(&bgra, (w * 4) as usize, w, h, &mut nv12);
    nv12
}

fn psnr_y(a: &[u8], b: &[u8], w: u32, h: u32) -> f64 {
    let n = (w * h) as usize;
    let mse: f64 = a[..n]
        .iter()
        .zip(&b[..n])
        .map(|(x, y)| {
            let d = *x as f64 - *y as f64;
            d * d
        })
        .sum::<f64>()
        / n as f64;
    if mse == 0.0 {
        99.0
    } else {
        10.0 * (255.0 * 255.0 / mse).log10()
    }
}

fn roundtrip(allow_hardware: bool) -> (EncoderKind, f64, usize, usize) {
    let (w, h) = (640u32, 360u32);
    let mut enc = H264Encoder::new(
        EncoderConfig {
            width: w,
            height: h,
            fps: 30,
            bitrate_kbps: 4000,
        },
        allow_hardware,
    )
    .expect("codificador deve iniciar");
    let mut dec = H264Decoder::new().expect("decodificador deve iniciar");
    let mut decoded = Vec::new();
    let mut sources = Vec::new();
    let mut first_key = None;
    for t in 0..45u32 {
        let src = pattern(w, h, t);
        for f in enc.encode(&src, t as u64 * 33_333, t == 0).unwrap() {
            if first_key.is_none() {
                first_key = Some(f.keyframe);
                assert!(nal::contains_parameter_sets(&f.data), "1º quadro sem SPS/PPS");
            }
            decoded.extend(dec.decode(&f.data, f.pts_us).unwrap());
        }
        sources.push(src);
    }
    assert_eq!(first_key, Some(true), "o primeiro quadro deve ser quadro-chave");
    let last = decoded.last().expect("nenhum quadro decodificado");
    assert_eq!((last.width, last.height), (w, h));
    // Compara o último quadro decodificado com a fonte correspondente.
    let idx = ((last.pts_us + 16_000) / 33_333) as usize;
    let p = psnr_y(&last.nv12, &sources[idx.min(sources.len() - 1)], w, h);
    (enc.kind().clone(), p, decoded.len(), sources.len())
}

#[test]
fn software_encoder_roundtrip() {
    let (kind, psnr, n, total) = roundtrip(false);
    eprintln!("{} → {n}/{total} quadros, PSNR(Y) {psnr:.1} dB", kind.describe());
    assert_eq!(kind, EncoderKind::Software);
    assert!(n >= total - 3, "poucos quadros decodificados: {n}");
    assert!(psnr > 30.0, "qualidade baixa: {psnr:.1} dB");
}

#[test]
fn best_available_encoder_roundtrip() {
    eprintln!("hardware registrado: {:?}", list_hardware_encoders());
    let (kind, psnr, n, total) = roundtrip(true);
    eprintln!("{} → {n}/{total} quadros, PSNR(Y) {psnr:.1} dB", kind.describe());
    assert!(n >= total - 5, "poucos quadros decodificados: {n}");
    assert!(psnr > 30.0, "qualidade baixa: {psnr:.1} dB");
}

/// Captura a tela real, converte, codifica e decodifica, medindo tempos.
#[test]
fn real_screen_pipeline() {
    rd_capture::ensure_dpi_awareness();
    let mon = rd_capture::list_monitors()
        .unwrap()
        .into_iter()
        .find(|m| m.primary)
        .unwrap();
    let mut cap = rd_capture::Capturer::new(mon.id).unwrap();
    // Obtém um quadro.
    let start = Instant::now();
    loop {
        if let rd_capture::CaptureEvent::Updated { .. } = cap.capture(100).unwrap() {
            if cap.frame_size().0 > 0 {
                break;
            }
        }
        assert!(start.elapsed().as_secs() < 3, "sem quadro da tela");
    }
    let (fw, fh) = cap.frame_size();
    let (w, h) = (rd_capture::convert::even(fw), rd_capture::convert::even(fh));
    let mut nv12 = vec![0u8; rd_capture::convert::nv12_size(w, h)];
    let t0 = Instant::now();
    cap.read(|v| rd_capture::convert::bgra_to_nv12(v.data, v.stride, w, h, &mut nv12))
        .unwrap()
        .unwrap();
    let convert_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let mut enc = H264Encoder::new(
        EncoderConfig {
            width: w,
            height: h,
            fps: 30,
            bitrate_kbps: 8000,
        },
        true,
    )
    .unwrap();
    let mut dec = H264Decoder::new().unwrap();
    let t1 = Instant::now();
    let mut frames = Vec::new();
    for i in 0..5u64 {
        frames.extend(enc.encode(&nv12, i * 33_333, i == 0).unwrap());
    }
    let encode_ms = t1.elapsed().as_secs_f64() * 1000.0 / 5.0;
    let mut out = Vec::new();
    for f in &frames {
        eprintln!("quadro codificado: {} bytes, chave={}", f.data.len(), f.keyframe);
        out.extend(dec.decode(&f.data, f.pts_us).unwrap());
    }
    eprintln!("codificados={} decodificados={}", frames.len(), out.len());
    let last = out.last().expect("tela não decodificada");
    let p = psnr_y(&last.nv12, &nv12, w, h);
    eprintln!(
        "Tela {w}x{h} | conversão {convert_ms:.1} ms | codificação {encode_ms:.1} ms/quadro ({}) | 1º quadro {} KB | PSNR(Y) {p:.1} dB",
        enc.kind().describe(),
        frames[0].data.len() / 1024
    );
    assert!(p > 28.0);
}
