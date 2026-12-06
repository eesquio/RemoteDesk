//! Autenticação de dispositivos:
//! - [`pairing`]: código temporário + SPAKE2 com confirmação de chave;
//! - [`rate_limit`]: bloqueio temporário após tentativas inválidas.

pub mod pairing;
pub mod rate_limit;

pub use pairing::{PairingCode, PairingError, PairingExchange, PairingKeys, PairingWindow, Role};
pub use rate_limit::RateLimiter;
