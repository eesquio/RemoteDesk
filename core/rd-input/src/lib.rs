//! Execução de eventos de mouse e teclado recebidos de uma sessão AUTORIZADA.
//!
//! A verificação de permissão (`control_input`) é feita pela sessão antes de
//! chegar aqui. Este módulo:
//! - converte coordenadas normalizadas de um monitor para o desktop virtual
//!   (inclusive monitores em posições negativas);
//! - usa `SendInput`, a API oficial. Não contorna proteções do Windows:
//!   Ctrl+Alt+Del, tela de bloqueio, UAC e janelas de administrador continuam
//!   protegidos (UIPI);
//! - registra teclas e botões pressionados e os solta ao fim da sessão,
//!   evitando teclas "presas".

pub mod mapping;

#[cfg(windows)]
mod inject;

#[cfg(windows)]
pub use inject::InputInjector;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum InputError {
    #[error("monitor {0} não existe mais")]
    UnknownMonitor(u32),
    #[error("evento inválido: {0}")]
    Invalid(&'static str),
    #[error("o Windows recusou o evento (tela segura, UAC ou janela de administrador)")]
    Blocked,
}
