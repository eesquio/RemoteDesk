//! Implementação de [`rd_session::services::HostServices`] para Windows.
//!
//! Pipeline de vídeo (uma thread por monitor transmitido):
//! captura DXGI → BGRA→NV12 → H.264 (hardware ou software) → canal da sessão.
//!
//! - Tela parada não gera tráfego (nenhum quadro é enviado).
//! - Movimento só do ponteiro gera um quadro pequeno com a nova posição.
//! - Se o cliente/rede não acompanha, quadros são pulados ANTES de codificar,
//!   sem corromper o fluxo H.264.
//! - Perda de acesso à tela (troca de resolução, bloqueio, UAC) é tratada
//!   recriando a captura com um novo quadro-chave.

#[cfg(windows)]
mod pipeline;
#[cfg(windows)]
mod services;

#[cfg(windows)]
pub use services::WindowsHostServices;
