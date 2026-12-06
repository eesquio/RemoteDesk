use serde::{Deserialize, Serialize};

/// Plataforma do dispositivo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Platform {
    Windows,
    Android,
}

impl Platform {
    /// Plataforma em que o binário atual foi compilado.
    pub fn current() -> Self {
        if cfg!(target_os = "android") {
            Platform::Android
        } else {
            Platform::Windows
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Platform::Windows => "windows",
            Platform::Android => "android",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "windows" => Some(Platform::Windows),
            "android" => Some(Platform::Android),
            _ => None,
        }
    }

    /// Nome exibido na interface (pt-BR).
    pub fn label(self) -> &'static str {
        match self {
            Platform::Windows => "Windows",
            Platform::Android => "Android",
        }
    }
}

/// Permissões de uma sessão. Sempre verificadas pelo Host.
///
/// `send_files`: o cliente pode enviar arquivos ao Host.
/// `receive_files`: o cliente pode baixar arquivos do Host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Permissions {
    pub view_screen: bool,
    pub control_input: bool,
    pub send_files: bool,
    pub receive_files: bool,
}

impl Permissions {
    pub const NONE: Permissions = Permissions {
        view_screen: false,
        control_input: false,
        send_files: false,
        receive_files: false,
    };

    pub const ALL: Permissions = Permissions {
        view_screen: true,
        control_input: true,
        send_files: true,
        receive_files: true,
    };

    /// Permissões efetivas: somente o que foi pedido E está autorizado.
    pub fn intersect(self, other: Permissions) -> Permissions {
        Permissions {
            view_screen: self.view_screen && other.view_screen,
            control_input: self.control_input && other.control_input,
            send_files: self.send_files && other.send_files,
            receive_files: self.receive_files && other.receive_files,
        }
    }

    pub fn is_empty(self) -> bool {
        self == Permissions::NONE
    }

    /// Descrição curta em pt-BR, para notificações e listas.
    pub fn describe(self) -> Vec<&'static str> {
        let mut v = Vec::new();
        if self.view_screen {
            v.push("Visualizar tela");
        }
        if self.control_input {
            v.push("Controlar mouse e teclado");
        }
        if self.send_files {
            v.push("Enviar arquivos");
        }
        if self.receive_files {
            v.push("Receber arquivos");
        }
        v
    }
}

/// Primeira mensagem do cliente em qualquer conexão.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub protocol_version: u16,
    pub device_name: String,
    pub platform: Platform,
}

/// Mensagens enviadas pelo cliente no canal de controle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClientMessage {
    Hello(Hello),
    /// Início do pareamento (mensagem SPAKE2 do lado A).
    PairStart { spake_msg: Vec<u8> },
    /// Confirmação de chave do cliente (HMAC sobre a chave SPAKE2).
    PairConfirm { mac: Vec<u8> },
    /// Pedido de sessão de um dispositivo já pareado.
    ConnectRequest { requested: Permissions },
    Ping { seq: u64 },
    Bye,
    // --- Sessão ativa (v2) ---
    /// Pede a lista de monitores do Host.
    ListMonitors,
    /// Inicia a transmissão de um monitor (exige `view_screen`).
    StartVideo { monitor_id: u32, settings: VideoSettings },
    StopVideo { monitor_id: u32 },
    /// Pede um quadro-chave (ex.: após perda de dados no decodificador).
    RequestKeyframe { monitor_id: u32 },
}

/// Parâmetros de vídeo pedidos pelo cliente. O Host aplica limites.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoSettings {
    pub max_fps: u8,
    pub bitrate_kbps: u32,
}

impl VideoSettings {
    pub const MIN_FPS: u8 = 1;
    pub const MAX_FPS: u8 = 60;
    pub const MIN_KBPS: u32 = 300;
    pub const MAX_KBPS: u32 = 50_000;

    /// Perfil "Equilibrado" (padrão): 30 FPS.
    pub const BALANCED: VideoSettings = VideoSettings {
        max_fps: 30,
        bitrate_kbps: 8_000,
    };

    /// Aplica os limites aceitos pelo Host.
    pub fn clamped(self) -> VideoSettings {
        VideoSettings {
            max_fps: self.max_fps.clamp(Self::MIN_FPS, Self::MAX_FPS),
            bitrate_kbps: self.bitrate_kbps.clamp(Self::MIN_KBPS, Self::MAX_KBPS),
        }
    }
}

/// Monitor do Host, com dados reais do Windows.
///
/// `x`/`y` são a posição no desktop virtual (podem ser negativas para
/// monitores à esquerda ou acima do principal), em pixels físicos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorInfo {
    pub id: u32,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
    /// Rotação em graus (0, 90, 180, 270).
    pub rotation: u16,
    /// Escala de exibição do Windows (ex.: 100, 125, 150).
    pub scale_percent: u16,
}

/// Mensagens enviadas pelo Host no canal de controle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostMessage {
    HelloAck {
        protocol_version: u16,
        device_name: String,
        platform: Platform,
    },
    /// Resposta SPAKE2 do lado B.
    PairChallenge { spake_msg: Vec<u8> },
    /// Confirmação de chave do Host; pareamento concluído.
    PairResult { mac: Vec<u8> },
    /// Aguardando aprovação do usuário no computador remoto.
    Pending,
    Accepted {
        session_id: [u8; 16],
        granted: Permissions,
    },
    Rejected { reason: RejectReason },
    Pong { seq: u64 },
    Bye,
    // --- Sessão ativa (v2) ---
    Monitors { monitors: Vec<MonitorInfo> },
    /// A transmissão começou; o vídeo chega por um fluxo unidirecional.
    VideoStarted {
        monitor_id: u32,
        width: u32,
        height: u32,
        encoder: String,
    },
    VideoStopped { monitor_id: u32, reason: String },
    /// Pedido negado ou falha (mensagem em pt-BR).
    SessionNotice { message: String },
}

/// Primeiro quadro de um fluxo unidirecional, identificando seu conteúdo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum StreamHello {
    /// Host → cliente: vídeo H.264 (Annex B) de um monitor.
    Video {
        monitor_id: u32,
        width: u32,
        height: u32,
    },
    /// Cliente → Host: eventos de entrada.
    Input,
}

/// Quadro de vídeo codificado (H.264 Annex B).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoPacket {
    /// Carimbo de tempo de captura, em microssegundos desde o início.
    pub pts_us: u64,
    pub keyframe: bool,
    /// Posição do ponteiro do mouse relativa ao monitor, se visível.
    pub cursor: Option<(i32, i32)>,
    pub data: Vec<u8>,
}

/// Botões do mouse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

/// Eventos de entrada enviados pelo cliente. Exigem `control_input`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum InputEvent {
    /// Posição absoluta normalizada (0.0–1.0) dentro do monitor.
    MouseMove { monitor_id: u32, x: f32, y: f32 },
    MouseButton { button: MouseButton, down: bool },
    /// Rolagem em unidades do Windows (120 = um "dente" da roda).
    MouseWheel { delta_x: i16, delta_y: i16 },
    /// Tecla por código virtual do Windows (VK_*).
    Key { vk: u16, down: bool },
    /// Texto Unicode digitado (ex.: teclado virtual do Android).
    Text { text: String },
    /// Solta todas as teclas e botões pressionados.
    ReleaseAll,
    /// Tecla pela POSIÇÃO FÍSICA (código USB HID, página 0x07). O Host converte
    /// para o código de varredura e o layout do Host decide o caractere —
    /// funciona com ABNT2 e outros layouts quando os dois lados usam o mesmo.
    KeyHid { usage: u32, down: bool },
}

/// Tamanho máximo de texto em um evento `Text`.
pub const MAX_INPUT_TEXT_CHARS: usize = 1024;

/// Motivos de recusa enviados ao cliente.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RejectReason {
    UnsupportedVersion,
    PairingNotActive,
    PairingFailed,
    UnknownDevice,
    DeniedByUser,
    ApprovalTimeout,
    RateLimited,
    NoPermission,
    ProtocolError,
}

impl RejectReason {
    /// Mensagem em pt-BR para o usuário.
    pub fn message(self) -> &'static str {
        match self {
            RejectReason::UnsupportedVersion => "Versão do RemoteDesk incompatível entre os dispositivos.",
            RejectReason::PairingNotActive => "O computador remoto não está aguardando pareamento.",
            RejectReason::PairingFailed => "Código de pareamento incorreto ou expirado.",
            RejectReason::UnknownDevice => "Este dispositivo não está autorizado no computador remoto.",
            RejectReason::DeniedByUser => "O acesso foi recusado no computador remoto.",
            RejectReason::ApprovalTimeout => "A solicitação expirou sem resposta.",
            RejectReason::RateLimited => "Muitas tentativas. Aguarde alguns minutos.",
            RejectReason::NoPermission => "Nenhuma das permissões solicitadas está autorizada.",
            RejectReason::ProtocolError => "Erro de comunicação entre os dispositivos.",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intersect_only_keeps_common_permissions() {
        let requested = Permissions::ALL;
        let allowed = Permissions {
            view_screen: true,
            ..Permissions::NONE
        };
        let granted = requested.intersect(allowed);
        assert!(granted.view_screen);
        assert!(!granted.control_input && !granted.send_files && !granted.receive_files);
        assert!(Permissions::NONE.intersect(Permissions::ALL).is_empty());
    }

    #[test]
    fn video_settings_are_clamped() {
        let s = VideoSettings {
            max_fps: 240,
            bitrate_kbps: 1,
        }
        .clamped();
        assert_eq!(s.max_fps, VideoSettings::MAX_FPS);
        assert_eq!(s.bitrate_kbps, VideoSettings::MIN_KBPS);
        assert_eq!(VideoSettings::BALANCED.clamped(), VideoSettings::BALANCED);
    }

    #[test]
    fn new_messages_roundtrip() {
        let msgs = vec![
            HostMessage::Monitors {
                monitors: vec![MonitorInfo {
                    id: 1,
                    name: "DELL".into(),
                    x: -1920,
                    y: 0,
                    width: 1920,
                    height: 1080,
                    primary: false,
                    rotation: 0,
                    scale_percent: 125,
                }],
            },
            HostMessage::VideoStarted {
                monitor_id: 1,
                width: 1920,
                height: 1080,
                encoder: "x".into(),
            },
        ];
        for m in msgs {
            let b = postcard::to_stdvec(&m).unwrap();
            assert_eq!(postcard::from_bytes::<HostMessage>(&b).unwrap(), m);
        }
        let ev = InputEvent::MouseMove {
            monitor_id: 2,
            x: 0.5,
            y: 0.25,
        };
        let b = postcard::to_stdvec(&ev).unwrap();
        assert_eq!(postcard::from_bytes::<InputEvent>(&b).unwrap(), ev);
    }

    #[test]
    fn platform_roundtrip() {
        for p in [Platform::Windows, Platform::Android] {
            assert_eq!(Platform::parse(p.as_str()), Some(p));
        }
        assert_eq!(Platform::parse("ios"), None);
    }
}
