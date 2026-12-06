//! H.264 com os componentes do próprio Windows (Media Foundation).
//!
//! - [`H264Encoder`]: tenta os codificadores de HARDWARE registrados no
//!   sistema (NVIDIA NVENC, Intel Quick Sync, AMD AMF — o que existir) e, se
//!   nenhum funcionar, usa o codificador por SOFTWARE da Microsoft. Nada é
//!   presumido: a escolha é feita testando o que o computador realmente tem.
//! - [`H264Decoder`]: decodificador da Microsoft (usado pelo visualizador
//!   Windows e pelos testes).
//!
//! Saída/entrada em Annex B (códigos de início 00 00 00 01).

pub mod nal;

#[cfg(windows)]
mod decoder;
#[cfg(windows)]
mod encoder;
#[cfg(windows)]
mod mf;

#[cfg(windows)]
pub use decoder::{DecodedFrame, H264Decoder};
#[cfg(windows)]
pub use encoder::{list_hardware_encoders, EncoderConfig, EncoderKind, H264Encoder};

#[cfg(all(test, windows))]
mod tests;

#[derive(Debug, thiserror::Error)]
pub enum CodecError {
    #[error("nenhum codificador H.264 disponível: {0}")]
    NoEncoder(String),
    #[error("Media Foundation indisponível (edições \"N\" do Windows precisam do Media Feature Pack): {0}")]
    MediaFoundation(String),
    #[error("erro do codificador: {0}")]
    Codec(String),
    #[error("parâmetros inválidos: {0}")]
    Invalid(&'static str),
}

#[cfg(windows)]
impl From<windows::core::Error> for CodecError {
    fn from(e: windows::core::Error) -> Self {
        CodecError::Codec(format!("{} (0x{:08X})", e.message(), e.code().0 as u32))
    }
}

/// Quadro codificado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedFrame {
    pub data: Vec<u8>,
    pub keyframe: bool,
    pub pts_us: u64,
}
