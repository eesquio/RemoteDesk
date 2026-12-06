//! Visualizador do RemoteDesk.
//!
//! - [`FrameSlot`]: buffer duplo de quadros RGBA lido pela interface (textura
//!   do Flutter). A interface "empresta" o quadro atual sem bloquear o
//!   decodificador; um quadro novo que chegue durante a leitura fica pendente.
//! - [`DecoderThread`] (Windows): decodifica H.264 em uma thread própria e
//!   publica sempre o quadro mais recente.

mod slot;
pub use slot::FrameSlot;

#[cfg(windows)]
mod decode;
#[cfg(windows)]
pub use decode::{DecodeStats, DecoderThread};
