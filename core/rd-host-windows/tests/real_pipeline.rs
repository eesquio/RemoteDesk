//! Pipeline REAL neste computador: captura → NV12 → H.264 → decodificação.
#![cfg(windows)]

use rd_codec::{nal, H264Decoder};
use rd_host_windows::WindowsHostServices;
use rd_protocol::VideoSettings;
use rd_session::services::{HostServices, VideoControl};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// O Windows permite uma única duplicação por monitor e processo: os testes
/// que capturam a tela real rodam um de cada vez.
static SCREEN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Em compilação de depuração a conversão de cor é ~15× mais lenta.
fn min_frames(release: usize) -> usize {
    if cfg!(debug_assertions) {
        5
    } else {
        release
    }
}

async fn run(services: WindowsHostServices, seconds: u64) -> (String, usize, f64, usize) {
    let _screen = SCREEN.lock().await;
    let monitor = services
        .monitors()
        .unwrap()
        .into_iter()
        .find(|m| m.primary)
        .unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::channel(4);
    let control = Arc::new(VideoControl::default());
    let ctl = control.clone();
    let svc = services.clone();
    let info = tokio::task::spawn_blocking(move || {
        svc.start_video(
            monitor.id,
            VideoSettings {
                max_fps: 30,
                bitrate_kbps: 8000,
            },
            tx,
            ctl,
        )
    })
    .await
    .unwrap()
    .expect("transmissão deve iniciar");
    assert_eq!((info.width, info.height), (monitor.width & !1, monitor.height & !1));

    let mut dec = H264Decoder::new().unwrap();
    let start = Instant::now();
    let mut received = 0usize;
    let mut decoded = 0usize;
    let mut first = true;
    while start.elapsed() < Duration::from_secs(seconds) {
        let Ok(Some(msg)) = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await else {
            break;
        };
        let f = msg.expect("pipeline não deve falhar");
        if first {
            assert!(f.keyframe && nal::contains_parameter_sets(&f.data), "1º quadro deve ser chave com SPS/PPS");
            first = false;
        }
        received += 1;
        decoded += dec.decode(&f.data, f.pts_us).unwrap().len();
    }
    control.stop();
    let fps = received as f64 / start.elapsed().as_secs_f64();
    (info.encoder, received, fps, decoded)
}

#[tokio::test(flavor = "multi_thread")]
async fn real_capture_encode_decode_hardware_or_best() {
    let (encoder, n, fps, decoded) = run(WindowsHostServices::new().benchmark_mode(), 3).await;
    eprintln!("{encoder}: {n} quadros, {fps:.1} FPS, {decoded} decodificados");
    assert!(n >= min_frames(30), "poucos quadros: {n}");
    assert!(decoded + 2 >= n, "quadros não decodificáveis: {decoded}/{n}");
}

#[tokio::test(flavor = "multi_thread")]
async fn real_capture_encode_decode_software() {
    let (encoder, n, fps, decoded) = run(WindowsHostServices::new().software_only().benchmark_mode(), 3).await;
    eprintln!("{encoder}: {n} quadros, {fps:.1} FPS, {decoded} decodificados");
    assert!(encoder.contains("software"));
    assert!(n >= min_frames(10), "poucos quadros: {n}");
    assert!(decoded + 2 >= n);
}
