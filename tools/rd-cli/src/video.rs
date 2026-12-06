//! Comandos de vídeo e entrada da CLI: listagem de monitores, medição local
//! e teste de transmissão/controle em uma sessão real.

use anyhow::{anyhow, bail, Context, Result};
use rd_host_windows::WindowsHostServices;
use rd_protocol::{HostMessage, InputEvent, MonitorInfo, VideoSettings};
use rd_session::services::{HostServices, VideoControl};
use rd_session::ClientSession;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::time::timeout;

fn describe_monitor(m: &MonitorInfo) -> String {
    format!(
        "[{}] {} — {}×{} em ({}, {}){}{}{}",
        m.id,
        m.name,
        m.width,
        m.height,
        m.x,
        m.y,
        if m.primary { " · principal" } else { "" },
        if m.scale_percent != 100 { format!(" · escala {}%", m.scale_percent) } else { String::new() },
        if m.rotation != 0 { format!(" · girado {}°", m.rotation) } else { String::new() },
    )
}

pub fn list_monitors() -> Result<()> {
    let svc = WindowsHostServices::new();
    let monitors = svc.monitors().map_err(|e| anyhow!(e))?;
    println!("Monitores ({}):", monitors.len());
    for m in &monitors {
        println!("  {}", describe_monitor(m));
    }
    let hw = rd_codec::list_hardware_encoders();
    println!("Codificadores H.264 de hardware registrados:");
    if hw.is_empty() {
        println!("  nenhum (será usado o codificador por software do Windows)");
    }
    for n in hw {
        println!("  {n}");
    }
    Ok(())
}

/// Tempo de CPU (usuário + kernel) do processo, em segundos.
fn process_cpu_seconds() -> f64 {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe {
        if GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u).is_err() {
            return 0.0;
        }
    }
    let t = |f: FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 1e7;
    t(k) + t(u)
}

pub async fn bench(monitor: Option<u32>, seconds: u64, fps: u8, kbps: u32, software: bool) -> Result<()> {
    let svc = WindowsHostServices::new().benchmark_mode();
    let svc = if software { svc.software_only() } else { svc };
    let monitors = svc.monitors().map_err(|e| anyhow!(e))?;
    let target = match monitor {
        Some(id) => monitors.iter().find(|m| m.id == id).ok_or_else(|| anyhow!("monitor {id} não existe"))?,
        None => monitors.iter().find(|m| m.primary).ok_or_else(|| anyhow!("monitor principal não encontrado"))?,
    }
    .clone();
    println!("Monitor: {}", describe_monitor(&target));

    let settings = VideoSettings {
        max_fps: fps,
        bitrate_kbps: kbps,
    }
    .clamped();
    let (tx, mut rx) = tokio::sync::mpsc::channel(4);
    let control = Arc::new(VideoControl::default());
    let (svc2, ctl) = (svc.clone(), control.clone());
    let setup_start = Instant::now();
    let info = tokio::task::spawn_blocking(move || svc2.start_video(target.id, settings, tx, ctl))
        .await?
        .map_err(|e| anyhow!(e))?;
    println!(
        "Codificador: {}  ({}×{}, preparado em {} ms)",
        info.encoder,
        info.width,
        info.height,
        setup_start.elapsed().as_millis()
    );

    let cpu0 = process_cpu_seconds();
    let start = Instant::now();
    let (mut frames, mut bytes, mut keys, mut key_bytes) = (0u64, 0u64, 0u64, 0u64);
    while start.elapsed() < Duration::from_secs(seconds) {
        match timeout(Duration::from_secs(2), rx.recv()).await {
            Ok(Some(Ok(f))) => {
                frames += 1;
                bytes += f.data.len() as u64;
                if f.keyframe {
                    keys += 1;
                    key_bytes += f.data.len() as u64;
                }
            }
            Ok(Some(Err(e))) => bail!("pipeline falhou: {e}"),
            Ok(None) | Err(_) => break,
        }
    }
    control.stop();
    let wall = start.elapsed().as_secs_f64();
    let cpu = process_cpu_seconds() - cpu0;
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) as f64;
    println!("Resultado ({wall:.1} s, codificando todo quadro, pior caso):");
    println!("  FPS médio:        {:.1} (alvo {})", frames as f64 / wall, settings.max_fps);
    println!("  Taxa média:       {:.0} kbit/s (alvo {})", bytes as f64 * 8.0 / wall / 1000.0, settings.bitrate_kbps);
    if frames > 0 {
        println!("  Quadro médio:     {:.1} KB", bytes as f64 / frames as f64 / 1024.0);
    }
    if keys > 0 {
        println!("  Quadro-chave:     {:.1} KB ({} no período)", key_bytes as f64 / keys as f64 / 1024.0, keys);
    }
    println!(
        "  CPU do processo:  {:.1}% do total ({:.0}% de um núcleo; {} núcleos lógicos)",
        cpu / wall / cores * 100.0,
        cpu / wall * 100.0,
        cores
    );
    Ok(())
}

pub struct ConnectVideo {
    pub monitor: Option<String>,
    pub seconds: u64,
    pub save: Option<PathBuf>,
    pub decode: bool,
    pub input_test: bool,
    pub settings: VideoSettings,
}

async fn fetch_monitors(session: &ClientSession) -> Result<Vec<MonitorInfo>> {
    session.request_monitors().await?;
    timeout(Duration::from_secs(5), async {
        loop {
            match session.next_event().await {
                Some(HostMessage::Monitors { monitors }) => return Ok(monitors),
                Some(HostMessage::SessionNotice { message }) => bail!("{message}"),
                Some(_) => continue,
                None => bail!("sessão encerrada"),
            }
        }
    })
    .await
    .context("o computador remoto não respondeu a lista de monitores")?
}

fn pick(monitors: &[MonitorInfo], wanted: Option<&str>) -> Result<MonitorInfo> {
    let m = match wanted {
        None | Some("principal") | Some("primary") => monitors.iter().find(|m| m.primary).or(monitors.first()),
        Some(s) => {
            let id: u32 = s.parse().context("monitor deve ser um número ou \"principal\"")?;
            monitors.iter().find(|m| m.id == id)
        }
    };
    m.cloned().ok_or_else(|| anyhow!("monitor não encontrado no computador remoto"))
}

pub async fn run_session_test(session: &ClientSession, opts: &ConnectVideo) -> Result<()> {
    let monitors = fetch_monitors(session).await?;
    println!("Monitores remotos:");
    for m in &monitors {
        println!("  {}", describe_monitor(m));
    }
    let target = pick(&monitors, opts.monitor.as_deref())?;

    if opts.input_test {
        if !session.granted.control_input {
            println!("Esta sessão não tem permissão de controle; teste de entrada ignorado.");
        } else {
            println!("Movendo o ponteiro remoto no monitor {} (quadrado no centro)...", target.id);
            for (x, y) in [(0.5, 0.5), (0.45, 0.45), (0.55, 0.45), (0.55, 0.55), (0.45, 0.55), (0.5, 0.5)] {
                session
                    .send_input(&InputEvent::MouseMove {
                        monitor_id: target.id,
                        x,
                        y,
                    })
                    .await?;
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            println!("✔ Eventos de mouse enviados. Confira o ponteiro no computador remoto.");
        }
    }

    if opts.monitor.is_none() {
        return Ok(());
    }

    session.start_video(target.id, opts.settings).await?;
    let mut receiver = timeout(Duration::from_secs(20), async {
        tokio::select! {
            v = session.accept_video() => v.map_err(anyhow::Error::from),
            r = async {
                loop {
                    match session.next_event().await {
                        Some(HostMessage::VideoStopped { reason, .. }) => break anyhow!("{reason}"),
                        Some(HostMessage::SessionNotice { message }) => break anyhow!("{message}"),
                        Some(HostMessage::VideoStarted { encoder, .. }) => {
                            println!("Codificador no computador remoto: {encoder}");
                            continue;
                        }
                        Some(_) => continue,
                        None => break anyhow!("sessão encerrada"),
                    }
                }
            } => Err(r),
        }
    })
    .await
    .context("o vídeo não começou a tempo")??;
    println!("Recebendo vídeo do monitor {}: {}×{}", receiver.monitor_id, receiver.width, receiver.height);

    // Leitura do fluxo em tarefa própria (leitura não pode ser cancelada no meio).
    let (ptx, mut prx) = tokio::sync::mpsc::channel(8);
    let reader = tokio::spawn(async move {
        while let Ok(Some(p)) = receiver.next().await {
            if ptx.send(p).await.is_err() {
                break;
            }
        }
    });

    let mut file = match &opts.save {
        Some(p) => Some(std::fs::File::create(p).with_context(|| format!("criando {}", p.display()))?),
        None => None,
    };
    let mut decoder = if opts.decode { Some(rd_codec::H264Decoder::new()?) } else { None };

    let start = Instant::now();
    let mut last_report = Instant::now();
    let (mut frames, mut bytes, mut decoded, mut win_frames, mut win_bytes) = (0u64, 0u64, 0u64, 0u64, 0u64);
    let mut last_size = None;
    let mut first_delay = None;
    while start.elapsed() < Duration::from_secs(opts.seconds) {
        tokio::select! {
            p = prx.recv() => {
                let Some(p) = p else { println!("O Host encerrou a transmissão."); break };
                if first_delay.is_none() {
                    first_delay = Some(start.elapsed());
                }
                frames += 1;
                win_frames += 1;
                bytes += p.data.len() as u64;
                win_bytes += p.data.len() as u64;
                if let Some(f) = file.as_mut() {
                    f.write_all(&p.data)?;
                }
                if let Some(d) = decoder.as_mut() {
                    match d.decode(&p.data, p.pts_us) {
                        Ok(v) => {
                            if let Some(f) = v.last() {
                                last_size = Some((f.width, f.height));
                            }
                            decoded += v.len() as u64;
                        }
                        Err(e) => {
                            println!("  falha ao decodificar ({e}); pedindo quadro-chave");
                            session.request_keyframe(receiver_id(&target)).await?;
                        }
                    }
                }
            }
            ev = session.next_event() => match ev {
                Some(HostMessage::VideoStopped { reason, .. }) => { println!("Transmissão interrompida: {reason}"); break }
                Some(HostMessage::SessionNotice { message }) => println!("Aviso do Host: {message}"),
                Some(HostMessage::VideoStarted { encoder, .. }) => println!("Codificador no computador remoto: {encoder}"),
                Some(_) => {}
                None => { println!("Sessão encerrada."); break }
            },
            // Garante o relatório e o fim no horário mesmo com a tela parada.
            _ = tokio::time::sleep(Duration::from_millis(250)) => {}
        }
        if last_report.elapsed() >= Duration::from_secs(1) {
            let secs = last_report.elapsed().as_secs_f64();
            println!(
                "  {:.0} FPS · {:.0} kbit/s{}",
                win_frames as f64 / secs,
                win_bytes as f64 * 8.0 / secs / 1000.0,
                if opts.decode { format!(" · {decoded} quadros decodificados") } else { String::new() }
            );
            win_frames = 0;
            win_bytes = 0;
            last_report = Instant::now();
        }
    }
    let _ = session.stop_video(target.id).await;
    reader.abort();

    let secs = start.elapsed().as_secs_f64();
    println!("Resumo: {frames} quadros em {secs:.1} s ({:.1} FPS), {:.0} kbit/s em média", frames as f64 / secs, bytes as f64 * 8.0 / secs / 1000.0);
    if let Some(d) = first_delay {
        println!("  Primeiro quadro após {} ms", d.as_millis());
    }
    if opts.decode {
        println!("  Decodificados: {decoded} quadros; última imagem {:?}", last_size);
        if decoded == 0 && frames > 0 {
            bail!("nenhum quadro pôde ser decodificado");
        }
    }
    if let Some(p) = &opts.save {
        println!("  Vídeo salvo em {} (H.264 bruto; abre no VLC)", p.display());
    }
    if frames == 0 {
        println!("  Nenhum quadro recebido: a tela remota pode estar parada. Mova algo nela e tente de novo.");
    }
    Ok(())
}

fn receiver_id(m: &MonitorInfo) -> u32 {
    m.id
}
