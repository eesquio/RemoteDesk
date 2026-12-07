//! Captura de tela do Windows.
//!
//! - [`list_monitors`]: monitores reais (DXGI + DisplayConfig): nome amigável,
//!   posição no desktop virtual (inclusive negativa), resolução, rotação e
//!   escala.
//! - [`Capturer`]: DXGI Desktop Duplication de UM monitor. O dispositivo
//!   Direct3D é criado no adaptador que controla aquele monitor, o que
//!   funciona em GPUs integradas, dedicadas e notebooks híbridos.
//! - [`convert`]: conversão BGRA → NV12 (BT.709, faixa limitada) para o
//!   codificador H.264.

pub mod convert;
pub mod hdr;

#[cfg(windows)]
mod dpi;
#[cfg(windows)]
mod duplication;
#[cfg(windows)]
mod monitors;

#[cfg(windows)]
pub use dpi::ensure_dpi_awareness;
#[cfg(windows)]
pub use duplication::{CaptureEvent, Capturer, FrameView};
#[cfg(windows)]
pub use monitors::list_monitors;

#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("monitor {0} não encontrado")]
    MonitorNotFound(u32),
    #[error("acesso à tela perdido (troca de resolução, tela de bloqueio ou UAC); recriando captura")]
    AccessLost,
    #[error("a captura de tela não é suportada neste monitor/adaptador: {0}")]
    Unsupported(String),
    #[error("este monitor já está sendo transmitido por outra sessão")]
    Busy,
    #[error("erro do Windows: {0}")]
    Windows(String),
}

#[cfg(windows)]
impl From<windows::core::Error> for CaptureError {
    fn from(e: windows::core::Error) -> Self {
        use windows::Win32::Graphics::Dxgi::{DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_UNSUPPORTED};
        match e.code() {
            c if c == DXGI_ERROR_ACCESS_LOST => CaptureError::AccessLost,
            c if c == DXGI_ERROR_UNSUPPORTED => CaptureError::Unsupported(e.message()),
            _ => CaptureError::Windows(format!("{} (0x{:08X})", e.message(), e.code().0 as u32)),
        }
    }
}
