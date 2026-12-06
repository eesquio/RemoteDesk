//! Vídeo e entrada de ponta a ponta com serviços de plataforma simulados.

use rd_identity::DeviceIdentity;
use rd_session::services::{
    EncodedVideoFrame, FrameSender, HostServices, InputSink, VideoControl, VideoStreamInfo,
};
use rd_session::{
    Client, ClientSession, Host, HostConfig, HostEvent, HostMessage, InputEvent, MonitorInfo,
    MouseButton, Permissions, VideoSettings,
};
use rd_storage::Database;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::timeout;

#[derive(Default)]
struct Recorded {
    events: Vec<InputEvent>,
    releases: usize,
}

struct FakeServices {
    recorded: Arc<Mutex<Recorded>>,
}

struct FakeSink(Arc<Mutex<Recorded>>);

impl InputSink for FakeSink {
    fn inject(&mut self, event: &InputEvent) -> Result<(), String> {
        self.0.lock().unwrap().events.push(event.clone());
        Ok(())
    }
    fn release_all(&mut self) {
        self.0.lock().unwrap().releases += 1;
    }
}

fn monitor(id: u32, x: i32) -> MonitorInfo {
    MonitorInfo {
        id,
        name: format!("Monitor {id}"),
        x,
        y: 0,
        width: 1920,
        height: 1080,
        primary: id == 1,
        rotation: 0,
        scale_percent: 100,
    }
}

impl HostServices for FakeServices {
    fn monitors(&self) -> Result<Vec<MonitorInfo>, String> {
        Ok(vec![monitor(1, 0), monitor(2, -1920)])
    }

    fn start_video(
        &self,
        monitor_id: u32,
        settings: VideoSettings,
        frames: FrameSender,
        control: Arc<VideoControl>,
    ) -> Result<VideoStreamInfo, String> {
        if monitor_id > 2 {
            return Err(format!("Monitor {monitor_id} não encontrado."));
        }
        assert!(settings.max_fps <= VideoSettings::MAX_FPS, "Host deve limitar o FPS");
        std::thread::spawn(move || {
            for i in 0..2000u64 {
                if control.is_stopped() {
                    break;
                }
                let keyframe = i == 0 || control.take_keyframe_request();
                let frame = EncodedVideoFrame {
                    pts_us: i * 10_000,
                    keyframe,
                    cursor: Some((10, 20)),
                    data: vec![monitor_id as u8; 64],
                };
                if frames.blocking_send(Ok(frame)).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        Ok(VideoStreamInfo {
            width: 1920,
            height: 1080,
            encoder: "simulado".into(),
        })
    }

    fn input_sink(&self) -> Box<dyn InputSink> {
        Box::new(FakeSink(self.recorded.clone()))
    }
}

struct Env {
    host: Host,
    addr: SocketAddr,
    host_db: Arc<Database>,
    client: Client,
    client_fp: rd_identity::Fingerprint,
    recorded: Arc<Mutex<Recorded>>,
}

async fn setup(with_services: bool) -> Env {
    let host_id = Arc::new(DeviceIdentity::generate().unwrap());
    let host_db = Arc::new(Database::open_in_memory().unwrap());
    let recorded = Arc::new(Mutex::new(Recorded::default()));
    let services: Option<Arc<dyn HostServices>> = with_services.then(|| {
        Arc::new(FakeServices {
            recorded: recorded.clone(),
        }) as Arc<dyn HostServices>
    });
    let (host, mut events) = Host::start_with_services(
        host_id,
        host_db.clone(),
        HostConfig {
            device_name: "PC".into(),
            bind: "127.0.0.1:0".parse().unwrap(),
            ..HostConfig::default()
        },
        services,
    )
    .unwrap();
    tokio::spawn(async move {
        while let Some(ev) = events.recv().await {
            if let HostEvent::ApprovalRequested(r) = ev {
                r.approve();
            }
        }
    });
    let addr = host.local_addr().unwrap();
    let client_id = Arc::new(DeviceIdentity::generate().unwrap());
    let client_fp = client_id.fingerprint();
    let client = Client::new(client_id, Arc::new(Database::open_in_memory().unwrap()), "Tablet".into());
    let code = host.start_pairing();
    client.pair(addr, &code).await.unwrap();
    Env {
        host,
        addr,
        host_db,
        client,
        client_fp,
        recorded,
    }
}

async fn connect(env: &Env) -> ClientSession {
    env.client
        .connect(env.host.fingerprint(), env.addr, Permissions::ALL, || {})
        .await
        .unwrap()
}

async fn wait_event(s: &ClientSession, pred: impl Fn(&HostMessage) -> bool) -> HostMessage {
    timeout(Duration::from_secs(5), async {
        loop {
            let ev = s.next_event().await.expect("canal encerrado");
            if pred(&ev) {
                return ev;
            }
        }
    })
    .await
    .expect("evento não recebido")
}

async fn wait_until(f: impl Fn() -> bool) {
    timeout(Duration::from_secs(5), async {
        while !f() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("condição não atingida");
}

#[tokio::test]
async fn monitors_video_and_input_flow() {
    let env = setup(true).await;
    let s = connect(&env).await;

    s.request_monitors().await.unwrap();
    match wait_event(&s, |e| matches!(e, HostMessage::Monitors { .. })).await {
        HostMessage::Monitors { monitors } => {
            assert_eq!(monitors.len(), 2);
            assert_eq!(monitors[1].x, -1920);
        }
        _ => unreachable!(),
    }

    s.start_video(
        2,
        VideoSettings {
            max_fps: 200,
            bitrate_kbps: 5000,
        },
    )
    .await
    .unwrap();
    let mut video = timeout(Duration::from_secs(5), s.accept_video()).await.unwrap().unwrap();
    assert_eq!((video.monitor_id, video.width, video.height), (2, 1920, 1080));
    match wait_event(&s, |e| matches!(e, HostMessage::VideoStarted { .. })).await {
        HostMessage::VideoStarted { encoder, .. } => assert_eq!(encoder, "simulado"),
        _ => unreachable!(),
    }

    let first = video.next().await.unwrap().unwrap();
    assert!(first.keyframe, "o primeiro quadro deve ser chave");
    assert_eq!(first.cursor, Some((10, 20)));
    assert_eq!(first.data, vec![2u8; 64]);
    let mut last_pts = first.pts_us;
    for _ in 0..10 {
        let p = video.next().await.unwrap().unwrap();
        assert!(p.pts_us > last_pts, "quadros fora de ordem");
        last_pts = p.pts_us;
    }

    // Quadro-chave sob demanda.
    s.request_keyframe(2).await.unwrap();
    timeout(Duration::from_secs(5), async {
        loop {
            if video.next().await.unwrap().unwrap().keyframe {
                break;
            }
        }
    })
    .await
    .expect("quadro-chave pedido não chegou");

    // Entrada.
    s.send_input(&InputEvent::MouseMove { monitor_id: 2, x: 0.5, y: 0.5 }).await.unwrap();
    s.send_input(&InputEvent::MouseButton { button: MouseButton::Left, down: true }).await.unwrap();
    s.send_input(&InputEvent::Key { vk: 0x41, down: true }).await.unwrap();
    let rec = env.recorded.clone();
    wait_until(move || rec.lock().unwrap().events.len() == 3).await;
    assert_eq!(
        env.recorded.lock().unwrap().events[0],
        InputEvent::MouseMove { monitor_id: 2, x: 0.5, y: 0.5 }
    );

    // Parar o vídeo encerra o fluxo.
    s.stop_video(2).await.unwrap();
    timeout(Duration::from_secs(5), async {
        while video.next().await.unwrap().is_some() {}
    })
    .await
    .expect("o fluxo de vídeo deveria terminar");

    // Fim da sessão solta teclas/botões pressionados.
    s.disconnect().await;
    let rec = env.recorded.clone();
    wait_until(move || rec.lock().unwrap().releases >= 1).await;
    env.host.shutdown().await;
}

#[tokio::test]
async fn view_only_session_cannot_control() {
    let env = setup(true).await;
    let view_only = Permissions {
        view_screen: true,
        ..Permissions::NONE
    };
    env.host_db.set_device_permissions(&env.client_fp, view_only).unwrap();
    let s = connect(&env).await;
    assert_eq!(s.granted, view_only);

    s.send_input(&InputEvent::Key { vk: 0x41, down: true }).await.unwrap();
    match wait_event(&s, |e| matches!(e, HostMessage::SessionNotice { .. })).await {
        HostMessage::SessionNotice { message } => assert!(message.contains("controlar")),
        _ => unreachable!(),
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(env.recorded.lock().unwrap().events.is_empty(), "o Host executou entrada sem permissão");

    // Visualização continua funcionando.
    s.start_video(1, VideoSettings::BALANCED).await.unwrap();
    let mut video = timeout(Duration::from_secs(5), s.accept_video()).await.unwrap().unwrap();
    assert!(video.next().await.unwrap().is_some());
    s.disconnect().await;
    env.host.shutdown().await;
}

#[tokio::test]
async fn session_without_view_permission_gets_no_video() {
    let env = setup(true).await;
    let control_only = Permissions {
        control_input: true,
        ..Permissions::NONE
    };
    env.host_db.set_device_permissions(&env.client_fp, control_only).unwrap();
    let s = connect(&env).await;
    s.request_monitors().await.unwrap();
    match wait_event(&s, |e| !matches!(e, HostMessage::Pong { .. })).await {
        HostMessage::SessionNotice { message } => assert!(message.contains("visualizar")),
        other => panic!("esperava aviso, recebeu {other:?}"),
    }
    s.start_video(1, VideoSettings::BALANCED).await.unwrap();
    assert!(
        timeout(Duration::from_millis(500), s.accept_video()).await.is_err(),
        "não deveria abrir fluxo de vídeo"
    );
    s.disconnect().await;
    env.host.shutdown().await;
}

#[tokio::test]
async fn invalid_monitor_reports_error() {
    let env = setup(true).await;
    let s = connect(&env).await;
    s.start_video(42, VideoSettings::BALANCED).await.unwrap();
    match wait_event(&s, |e| matches!(e, HostMessage::VideoStopped { .. })).await {
        HostMessage::VideoStopped { monitor_id, reason } => {
            assert_eq!(monitor_id, 42);
            assert!(reason.contains("não encontrado"));
        }
        _ => unreachable!(),
    }
    s.disconnect().await;
    env.host.shutdown().await;
}

#[tokio::test]
async fn host_without_screen_sharing_says_so() {
    let env = setup(false).await;
    let s = connect(&env).await;
    s.request_monitors().await.unwrap();
    match wait_event(&s, |_| true).await {
        HostMessage::SessionNotice { message } => assert!(message.contains("não está compartilhando")),
        other => panic!("esperava aviso, recebeu {other:?}"),
    }
    assert!(s.ping().await.is_ok(), "ping deve continuar funcionando");
    s.disconnect().await;
    env.host.shutdown().await;
}
