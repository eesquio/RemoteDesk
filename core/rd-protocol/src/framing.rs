//! Enquadramento: `u32` little-endian com o tamanho, seguido do corpo `postcard`.

use serde::{de::DeserializeOwned, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("erro de E/S: {0}")]
    Io(#[from] std::io::Error),
    #[error("mensagem excede o tamanho máximo ({size} > {max})")]
    TooLarge { size: usize, max: usize },
    #[error("mensagem inválida: {0}")]
    Decode(#[from] postcard::Error),
}

/// Serializa e envia uma mensagem.
pub async fn write_frame<W, T>(w: &mut W, msg: &T, max: usize) -> Result<(), FrameError>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let body = postcard::to_stdvec(msg)?;
    if body.len() > max {
        return Err(FrameError::TooLarge { size: body.len(), max });
    }
    let mut buf = Vec::with_capacity(4 + body.len());
    buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
    buf.extend_from_slice(&body);
    w.write_all(&buf).await?;
    w.flush().await?;
    Ok(())
}

/// Lê uma mensagem completa. Recusa corpos acima de `max` antes de alocar.
pub async fn read_frame<R, T>(r: &mut R, max: usize) -> Result<T, FrameError>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    let mut len_buf = [0u8; 4];
    r.read_exact(&mut len_buf).await?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len > max {
        return Err(FrameError::TooLarge { size: len, max });
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).await?;
    Ok(postcard::from_bytes(&body)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClientMessage, Hello, Platform, MAX_CONTROL_FRAME};

    #[tokio::test]
    async fn roundtrip() {
        let (mut a, mut b) = tokio::io::duplex(1024);
        let msg = ClientMessage::Hello(Hello {
            protocol_version: 1,
            device_name: "PC do Pai".into(),
            platform: Platform::Windows,
        });
        write_frame(&mut a, &msg, MAX_CONTROL_FRAME).await.unwrap();
        let got: ClientMessage = read_frame(&mut b, MAX_CONTROL_FRAME).await.unwrap();
        assert_eq!(got, msg);
    }

    #[tokio::test]
    async fn rejects_oversized_length_without_allocating() {
        let (mut a, mut b) = tokio::io::duplex(64);
        a.write_all(&(10_000_000u32).to_le_bytes()).await.unwrap();
        let r: Result<ClientMessage, _> = read_frame(&mut b, 1024).await;
        assert!(matches!(r, Err(FrameError::TooLarge { .. })));
    }

    #[tokio::test]
    async fn rejects_garbage() {
        let (mut a, mut b) = tokio::io::duplex(64);
        a.write_all(&3u32.to_le_bytes()).await.unwrap();
        a.write_all(&[0xff, 0xff, 0xff]).await.unwrap();
        let r: Result<ClientMessage, _> = read_frame(&mut b, 1024).await;
        assert!(matches!(r, Err(FrameError::Decode(_))));
    }
}
