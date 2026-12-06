//! Teste de ponta a ponta da API usada pelo app: cadastro → conexão →
//! vídeo REAL (captura + codificador deste PC) → quadros RGBA lidos pela
//! mesma função C usada pela textura do Flutter → entrada.

use crate::api::{app, client};
use crate::texture::{rd_viewer_acquire_frame, rd_viewer_release_frame, RdFrame};
use rd_identity::DeviceIdentity;
use rd_session::{Host, HostConfig, HostEvent};
use rd_storage::Database;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[test]
fn app_api_pairs_connects_and_receives_real_frames() {
    let dir = tempfile::tempdir().unwrap();
    app::init_core(dir.path().join("cliente").display().to_string()).unwrap();

    // Host em processo, com serviços reais do Windows.
    let rt = crate::api::host::runtime();
    let host_db = Arc::new(Database::open_in_memory().unwrap());
    let (host, mut events) = {
        let _g = rt.enter();
        Host::start_with_services(
            Arc::new(DeviceIdentity::generate().unwrap()),
            host_db.clone(),
            HostConfig {
                device_name: "PC-Host-Teste".into(),
                bind: "127.0.0.1:0".parse().unwrap(),
                ..HostConfig::default()
            },
            Some(Arc::new(rd_host_windows::WindowsHostServices::new())),
        )
        .unwrap()
    };
    rt.spawn(async move {
        while let Some(ev) = events.recv().await {
            if let HostEvent::ApprovalRequested(r) = ev {
                r.approve();
            }
        }
    });
    let addr = host.local_addr().unwrap();

    // Cadastro pela API do app.
    let code = host.start_pairing();
    let known = client::client_pair(addr.to_string(), code.display()).unwrap();
    assert_eq!(known.name, "PC-Host-Teste");
    assert_eq!(app::list_known_hosts().unwrap().len(), 1);

    // Conexão pelo visualizador.
    let id = client::viewer_open(known.id.clone()).unwrap();
    client::viewer_connect(id).unwrap();

    // Aguarda quadros RGBA pela função C da textura.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut got = None;
    while Instant::now() < deadline {
        let mut f = RdFrame {
            data: std::ptr::null(),
            width: 0,
            height: 0,
            handle: std::ptr::null(),
        };
        if unsafe { rd_viewer_acquire_frame(id, &mut f) } {
            let px = unsafe { std::slice::from_raw_parts(f.data, (f.width * f.height * 4) as usize) };
            let alpha_ok = px.iter().skip(3).step_by(4).take(1000).all(|&a| a == 255);
            got = Some((f.width, f.height, alpha_ok));
            unsafe { rd_viewer_release_frame(f.handle) };
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let (w, h, alpha_ok) = got.expect("nenhum quadro chegou ao visualizador");
    let primary = rd_capture::list_monitors().unwrap().into_iter().find(|m| m.primary).unwrap();
    assert_eq!((w, h), (primary.width & !1, primary.height & !1));
    assert!(alpha_ok, "quadro deve ser RGBA opaco");

    // Estatísticas e entrada não travam (o Host recebe e executa).
    std::thread::sleep(Duration::from_millis(1200));
    let st = client::viewer_stats(id);
    assert!(st.encoder.contains("hardware") || st.encoder.contains("software"), "{}", st.encoder);
    client::viewer_release_all(id);
    eprintln!("visualizador: {w}x{h}, {:.0} FPS, {}", st.fps, st.encoder);

    client::viewer_disconnect(id).unwrap();
    assert!(!unsafe {
        let mut f = RdFrame {
            data: std::ptr::null(),
            width: 0,
            height: 0,
            handle: std::ptr::null(),
        };
        rd_viewer_acquire_frame(id, &mut f)
    });
    rt.block_on(host.shutdown());
}
