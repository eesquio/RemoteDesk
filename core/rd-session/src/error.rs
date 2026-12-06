use rd_protocol::{FrameError, RejectReason};
use rd_storage::StorageError;
use rd_transport::TransportError;

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error(transparent)]
    Transport(#[from] TransportError),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error("erro na troca de mensagens: {0}")]
    Frame(#[from] FrameError),
    #[error("conexão encerrada: {0}")]
    Connection(#[from] rd_transport::ConnectionError),
    #[error("{}", .0.message())]
    Rejected(RejectReason),
    #[error("pareamento falhou: o código não confere ou a conexão foi interceptada")]
    PairingFailed,
    #[error("tempo esgotado aguardando o dispositivo remoto")]
    Timeout,
    #[error("resposta inesperada do dispositivo remoto: {0}")]
    Protocol(&'static str),
}

impl From<tokio::time::error::Elapsed> for SessionError {
    fn from(_: tokio::time::error::Elapsed) -> Self {
        SessionError::Timeout
    }
}
