//! `remotedesk-cli` — ferramenta de teste e diagnóstico do núcleo RemoteDesk.
//!
//! Permite parear e abrir sessões autenticadas entre dois computadores antes
//! de a interface gráfica estar pronta. Usa os mesmos módulos do aplicativo.

use anyhow::{anyhow, bail, Context, Result};
use clap::{Parser, Subcommand};
use rd_identity::{DeviceIdentity, Fingerprint};
use rd_protocol::Permissions;
use rd_session::{Client, Host, HostConfig, HostEvent, PairingCode};
use rd_storage::{Database, KnownHost};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};

mod video;

#[derive(Parser)]
#[command(name = "remotedesk-cli", version, about = "RemoteDesk — ferramenta de teste do núcleo")]
struct Cli {
    /// Pasta de dados (padrão: %LOCALAPPDATA%\RemoteDesk). Use pastas
    /// diferentes para rodar dois dispositivos no mesmo computador.
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,

    /// Nome deste dispositivo (fica salvo).
    #[arg(long, global = true)]
    name: Option<String>,

    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Mostra a identidade deste dispositivo.
    Id,
    /// Ativa o Host (recebe conexões). Aprovações são respondidas no terminal.
    Host {
        /// Porta UDP.
        #[arg(long, default_value_t = rd_protocol::DEFAULT_PORT)]
        port: u16,
        /// Endereço local para escutar.
        #[arg(long, default_value = "0.0.0.0")]
        bind: String,
        /// Abre imediatamente uma janela de pareamento.
        #[arg(long)]
        pair: bool,
        /// Não compartilha a tela nem aceita controle (somente sessões de teste).
        #[arg(long)]
        no_screen: bool,
        /// Força o codificador de vídeo por software.
        #[arg(long)]
        software_encoder: bool,
    },
    /// Lista os monitores e codificadores de vídeo deste computador.
    Monitors,
    /// Mede captura + codificação localmente (sem rede).
    Bench {
        /// Monitor (ID); padrão: principal.
        #[arg(long)]
        monitor: Option<u32>,
        #[arg(long, default_value_t = 5)]
        seconds: u64,
        #[arg(long, default_value_t = 30)]
        fps: u8,
        #[arg(long, default_value_t = 8000)]
        kbps: u32,
        /// Força o codificador por software.
        #[arg(long)]
        software: bool,
    },
    /// Pareia com um Host usando o código exibido nele.
    Pair { address: String, code: String },
    /// Conecta a um computador pareado (por nome ou ID).
    Connect {
        host: String,
        /// Endereço a usar (padrão: o último endereço conhecido).
        #[arg(long)]
        addr: Option<String>,
        /// Solicita somente visualização.
        #[arg(long)]
        view_only: bool,
        /// Recebe o vídeo de um monitor remoto (ID ou "principal").
        #[arg(long)]
        video: Option<String>,
        /// Duração da recepção de vídeo, em segundos.
        #[arg(long, default_value_t = 10)]
        seconds: u64,
        /// Salva o vídeo H.264 recebido neste arquivo (.h264).
        #[arg(long)]
        save: Option<PathBuf>,
        /// Decodifica o vídeo recebido para validar a imagem.
        #[arg(long)]
        decode: bool,
        /// Move o ponteiro remoto em um pequeno quadrado (teste de controle).
        #[arg(long)]
        input_test: bool,
        #[arg(long, default_value_t = 30)]
        fps: u8,
        #[arg(long, default_value_t = 8000)]
        kbps: u32,
    },
    /// Lista os computadores que este dispositivo pode acessar.
    Hosts,
    /// Remove um computador da lista deste dispositivo.
    ForgetHost { host: String },
    /// Lista os dispositivos autorizados a acessar ESTE computador.
    Devices,
    /// Revoga a autorização de um dispositivo.
    Revoke { device: String },
    /// Define as permissões de um dispositivo autorizado.
    Permissions {
        device: String,
        #[arg(long)]
        view: bool,
        #[arg(long)]
        control: bool,
        #[arg(long)]
        send_files: bool,
        #[arg(long)]
        receive_files: bool,
    },
    /// Ativa/desativa acesso não supervisionado para um dispositivo.
    Unattended {
        device: String,
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },
    /// Mostra o registro local de eventos.
    Log {
        #[arg(long, default_value_t = 30)]
        limit: u32,
    },
}

struct Ctx {
    identity: Arc<DeviceIdentity>,
    db: Arc<Database>,
    name: String,
    data_dir: PathBuf,
}

fn default_data_dir() -> Result<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").ok_or_else(|| anyhow!("LOCALAPPDATA não definido; use --data-dir"))?;
    Ok(PathBuf::from(base).join("RemoteDesk"))
}

fn open_ctx(cli: &Cli) -> Result<Ctx> {
    let data_dir = match &cli.data_dir {
        Some(d) => d.clone(),
        None => default_data_dir()?,
    };
    std::fs::create_dir_all(&data_dir).with_context(|| format!("criando {}", data_dir.display()))?;
    #[cfg(windows)]
    let protector = rd_identity::DpapiProtector;
    #[cfg(not(windows))]
    compile_error!("remotedesk-cli requer Windows nesta versão");
    let identity = DeviceIdentity::load_or_create(&data_dir.join("device.rdid"), &protector)
        .context("carregando identidade do dispositivo")?;
    let db = Database::open(&data_dir.join("remotedesk.db")).context("abrindo banco de dados")?;
    let name = match &cli.name {
        Some(n) => {
            let n = rd_protocol::sanitize_device_name(n);
            db.set_setting("device.name", &n)?;
            n
        }
        None => db
            .get_setting("device.name")?
            .unwrap_or_else(rd_session::local_device_name),
    };
    Ok(Ctx {
        identity: Arc::new(identity),
        db: Arc::new(db),
        name,
        data_dir,
    })
}

fn fmt_time(ts: Option<i64>) -> String {
    match ts {
        Some(t) => format!("{t} (unix)"),
        None => "nunca".into(),
    }
}

fn find_device(ctx: &Ctx, q: &str) -> Result<Fingerprint> {
    let all = ctx.db.list_authorized_devices()?;
    let hits: Vec<_> = all
        .iter()
        .filter(|d| d.fingerprint.matches_id(q) || d.name.eq_ignore_ascii_case(q))
        .collect();
    match hits.as_slice() {
        [one] => Ok(one.fingerprint),
        [] => bail!("nenhum dispositivo autorizado corresponde a \"{q}\""),
        _ => bail!("mais de um dispositivo corresponde a \"{q}\"; use o ID"),
    }
}

fn find_host(ctx: &Ctx, q: &str) -> Result<KnownHost> {
    let all = ctx.db.list_known_hosts()?;
    let hits: Vec<_> = all
        .into_iter()
        .filter(|h| h.fingerprint.matches_id(q) || h.name.eq_ignore_ascii_case(q))
        .collect();
    match hits.len() {
        1 => Ok(hits.into_iter().next().unwrap()),
        0 => bail!("nenhum computador cadastrado corresponde a \"{q}\""),
        _ => bail!("mais de um computador corresponde a \"{q}\"; use o ID"),
    }
}

fn perms_line(p: Permissions) -> String {
    let d = p.describe();
    if d.is_empty() {
        "nenhuma".into()
    } else {
        d.join(", ")
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("REMOTEDESK_LOG")
                .unwrap_or_else(|_| "warn".into()),
        )
        .init();
    let cli = Cli::parse();

    // Comandos de diagnóstico local: não precisam de identidade nem banco.
    match &cli.cmd {
        Cmd::Monitors => return video::list_monitors(),
        Cmd::Bench {
            monitor,
            seconds,
            fps,
            kbps,
            software,
        } => return video::bench(*monitor, *seconds, *fps, *kbps, *software).await,
        _ => {}
    }

    let ctx = open_ctx(&cli)?;

    match cli.cmd {
        Cmd::Monitors | Cmd::Bench { .. } => unreachable!("tratado acima"),
        Cmd::Id => {
            println!("Nome:        {}", ctx.name);
            println!("ID:          {}", ctx.identity.fingerprint().short_id());
            println!("Impressão:   {}", ctx.identity.fingerprint().to_hex());
            println!("Dados em:    {}", ctx.data_dir.display());
        }
        Cmd::Host {
            port,
            bind,
            pair,
            no_screen,
            software_encoder,
        } => run_host(&ctx, &bind, port, pair, !no_screen, software_encoder).await?,
        Cmd::Pair { address, code } => {
            let code = PairingCode::parse(&code).ok_or_else(|| anyhow!("o código deve ter 8 dígitos"))?;
            let addr = rd_session::resolve_address(&address).await?;
            let client = Client::new(ctx.identity.clone(), ctx.db.clone(), ctx.name.clone());
            println!("Pareando com {addr}...");
            let host = client.pair(addr, &code).await?;
            println!("✔ Pareado com \"{}\" (ID {})", host.name, host.fingerprint.short_id());
            println!("  Use: remotedesk-cli connect \"{}\"", host.name);
        }
        Cmd::Connect {
            host,
            addr,
            view_only,
            video,
            seconds,
            save,
            decode,
            input_test,
            fps,
            kbps,
        } => {
            let opts = video::ConnectVideo {
                monitor: video,
                seconds,
                save,
                decode,
                input_test,
                settings: rd_protocol::VideoSettings {
                    max_fps: fps,
                    bitrate_kbps: kbps,
                },
            };
            run_connect(&ctx, &host, addr, view_only, opts).await?
        }
        Cmd::Hosts => {
            let hosts = ctx.db.list_known_hosts()?;
            if hosts.is_empty() {
                println!("Nenhum computador cadastrado.");
            }
            for h in hosts {
                println!("• {}  [{}]  {}", h.name, h.fingerprint.short_id(), h.platform.label());
                println!("    Endereços: {}", h.addresses.join(", "));
                println!("    Última conexão: {}", fmt_time(h.last_connected_at));
            }
        }
        Cmd::ForgetHost { host } => {
            let h = find_host(&ctx, &host)?;
            ctx.db.remove_known_host(&h.fingerprint)?;
            println!("Computador \"{}\" removido deste dispositivo.", h.name);
        }
        Cmd::Devices => {
            let devices = ctx.db.list_authorized_devices()?;
            if devices.is_empty() {
                println!("Nenhum dispositivo autorizado.");
            }
            for d in devices {
                println!("• {}  [{}]  {}", d.name, d.fingerprint.short_id(), d.platform.label());
                println!("    Permissões: {}", perms_line(d.permissions));
                println!(
                    "    Acesso não supervisionado: {}",
                    if d.unattended { "ATIVADO" } else { "desativado" }
                );
                println!("    Última conexão: {}", fmt_time(d.last_connected_at));
            }
        }
        Cmd::Revoke { device } => {
            let fp = find_device(&ctx, &device)?;
            ctx.db.revoke_device(&fp)?;
            ctx.db.log_event("dispositivo_revogado", Some(&fp), "via CLI")?;
            println!("Acesso revogado. Sessões ativas deste dispositivo são encerradas na próxima verificação do Host (alguns segundos).");
        }
        Cmd::Permissions {
            device,
            view,
            control,
            send_files,
            receive_files,
        } => {
            let fp = find_device(&ctx, &device)?;
            let p = Permissions {
                view_screen: view,
                control_input: control,
                send_files,
                receive_files,
            };
            ctx.db.set_device_permissions(&fp, p)?;
            println!("Permissões atualizadas: {}", perms_line(p));
        }
        Cmd::Unattended { device, state } => {
            let fp = find_device(&ctx, &device)?;
            let on = state == "on";
            if on {
                print!("Permitir que este dispositivo acesse o computador SEM confirmação manual? Digite SIM para confirmar: ");
                std::io::stdout().flush()?;
                let mut line = String::new();
                std::io::stdin().read_line(&mut line)?;
                if line.trim() != "SIM" {
                    println!("Cancelado.");
                    return Ok(());
                }
            }
            ctx.db.set_device_unattended(&fp, on)?;
            ctx.db.log_event(
                if on { "nao_supervisionado_ativado" } else { "nao_supervisionado_desativado" },
                Some(&fp),
                "via CLI",
            )?;
            println!("Acesso não supervisionado {}.", if on { "ATIVADO" } else { "desativado" });
        }
        Cmd::Log { limit } => {
            for e in ctx.db.recent_events(limit)? {
                let id = e.fingerprint.map(|f| f.short_id()).unwrap_or_default();
                println!("{}  {:<28} {:<20} {}", e.ts, e.kind, id, e.detail);
            }
        }
    }
    Ok(())
}

async fn run_host(
    ctx: &Ctx,
    bind: &str,
    port: u16,
    pair: bool,
    share_screen: bool,
    software_encoder: bool,
) -> Result<()> {
    let ip: std::net::IpAddr = bind.parse().context("endereço --bind inválido")?;
    let config = HostConfig {
        device_name: ctx.name.clone(),
        bind: std::net::SocketAddr::new(ip, port),
        ..HostConfig::default()
    };
    let services: Option<Arc<dyn rd_session::services::HostServices>> = if share_screen {
        let s = rd_host_windows::WindowsHostServices::new();
        let s = if software_encoder { s.software_only() } else { s };
        Some(Arc::new(s))
    } else {
        None
    };
    let (host, mut events) =
        Host::start_with_services(ctx.identity.clone(), ctx.db.clone(), config, services)?;
    println!("Host ativo: \"{}\"  ID {}  em {}", ctx.name, host.fingerprint().short_id(), host.local_addr()?);
    println!(
        "Compartilhamento de tela e controle: {}",
        if share_screen { "ATIVADO (somente para sessões aprovadas)" } else { "desativado" }
    );
    println!("Comandos: [p] novo código de pareamento  [l] sessões  [x] encerrar sessões  [q] sair");
    if pair {
        show_code(&host.start_pairing());
    }

    let mut stdin = BufReader::new(tokio::io::stdin()).lines();
    let mut pending: Option<rd_session::ApprovalRequest> = None;
    loop {
        tokio::select! {
            ev = events.recv() => {
                let Some(ev) = ev else { break };
                match ev {
                    HostEvent::ApprovalRequested(req) => {
                        println!();
                        println!("━━ Solicitação de acesso remoto ━━");
                        println!("Dispositivo: {} ({}) [{}]", req.device.name, req.device.platform.label(), req.device.fingerprint.short_id());
                        println!("Endereço:    {}", req.remote);
                        println!("Permissões:  {}", perms_line(req.granted_if_approved));
                        println!("Permitir? [s] Permitir  [n] Recusar  (expira em 30 s)");
                        if let Some(old) = pending.replace(req) { old.deny(); }
                    }
                    HostEvent::DevicePaired(d) => println!("✔ Dispositivo pareado: {} [{}]", d.name, d.fingerprint.short_id()),
                    HostEvent::PairingFailed { remote } => println!("✖ Tentativa de pareamento inválida de {remote}"),
                    HostEvent::SessionStarted(s) => println!("● SESSÃO REMOTA ATIVA: {} ({}) — {}", s.device_name, s.remote, perms_line(s.granted)),
                    HostEvent::SessionEnded { session, reason } => println!("○ Sessão encerrada: {} — {}", session.device_name, reason),
                    HostEvent::ConnectionRejected { remote, device_name, reason } => {
                        println!("✖ Conexão recusada de {} ({}): {}", device_name.unwrap_or_else(|| "desconhecido".into()), remote, reason.message());
                    }
                }
            }
            line = stdin.next_line() => {
                let Ok(Some(line)) = line else { break };
                match line.trim() {
                    "s" | "S" => match pending.take() { Some(r) => { r.approve(); println!("Acesso permitido."); } None => println!("Nenhuma solicitação pendente.") },
                    "n" | "N" => match pending.take() { Some(r) => { r.deny(); println!("Acesso recusado."); } None => println!("Nenhuma solicitação pendente.") },
                    "p" => show_code(&host.start_pairing()),
                    "l" => {
                        let s = host.active_sessions();
                        if s.is_empty() { println!("Nenhuma sessão ativa."); }
                        for s in s { println!("● {} ({}) — {}", s.device_name, s.remote, perms_line(s.granted)); }
                    }
                    "x" => { for s in host.active_sessions() { host.disconnect_session(&s.id); } }
                    "q" => break,
                    "" => {}
                    other => println!("Comando desconhecido: {other}"),
                }
            }
            _ = tokio::signal::ctrl_c() => break,
        }
    }
    if let Some(r) = pending.take() {
        r.deny();
    }
    println!("Encerrando o Host...");
    host.shutdown().await;
    Ok(())
}

fn show_code(code: &PairingCode) {
    println!();
    println!("Código de pareamento: {}   (válido por 5 minutos, uso único)", code.display());
    println!("No outro dispositivo: remotedesk-cli pair <endereço-deste-computador> {}", code.display());
}

async fn run_connect(
    ctx: &Ctx,
    query: &str,
    addr: Option<String>,
    view_only: bool,
    video_opts: video::ConnectVideo,
) -> Result<()> {
    let host = find_host(ctx, query)?;
    let addr_str = match addr {
        Some(a) => a,
        None => host
            .addresses
            .first()
            .cloned()
            .ok_or_else(|| anyhow!("nenhum endereço conhecido; use --addr"))?,
    };
    let addr = rd_session::resolve_address(&addr_str).await?;
    let requested = if view_only {
        Permissions {
            view_screen: true,
            ..Permissions::NONE
        }
    } else {
        Permissions::ALL
    };
    let client = Client::new(ctx.identity.clone(), ctx.db.clone(), ctx.name.clone());
    println!("Conectando a \"{}\" em {addr}...", host.name);
    let session = client
        .connect(host.fingerprint, addr, requested, || {
            println!("Aguardando aprovação no computador remoto...")
        })
        .await?;
    println!("✔ Sessão autenticada com \"{}\"", session.host_name);
    println!("  Permissões concedidas: {}", perms_line(session.granted));

    if video_opts.monitor.is_some() || video_opts.input_test {
        let r = video::run_session_test(&session, &video_opts).await;
        session.disconnect().await;
        return r;
    }
    println!("  (Ctrl+C para desconectar)");

    let mut tick = tokio::time::interval(Duration::from_secs(2));
    loop {
        tokio::select! {
            _ = tick.tick() => {
                match session.ping().await {
                    Ok(rtt) => println!("  latência do canal de controle: {:.1} ms", rtt.as_secs_f64() * 1000.0),
                    Err(_) if session.is_closed() => {}
                    Err(e) => println!("  falha no ping: {e}"),
                }
            }
            end = session.closed() => {
                println!("Sessão encerrada: {}", end.message());
                return Ok(());
            }
            _ = tokio::signal::ctrl_c() => break,
        }
    }
    session.disconnect().await;
    println!("Desconectado.");
    Ok(())
}
