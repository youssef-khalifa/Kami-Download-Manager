//! Length-prefixed frames: a 4-byte little-endian length, then that many bytes of JSON.
//!
//! The same framing serves the pipe and native messaging (whose "native byte order" is
//! little-endian on every Windows architecture).

use std::io;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Largest frame in either direction (Chrome caps host → browser messages at 1 MiB).
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("frame of {size} bytes is over the {limit}-byte limit")]
    TooLarge { size: usize, limit: usize },
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// Reads one frame; `Ok(None)` on a clean end of stream before the length.
pub async fn read_frame<R: AsyncRead + Unpin>(
    reader: &mut R,
    limit: usize,
) -> Result<Option<Vec<u8>>, FrameError> {
    let mut length = [0u8; 4];
    if reader.read(&mut length[..1]).await? == 0 {
        return Ok(None);
    }
    reader.read_exact(&mut length[1..]).await?;
    let size = u32::from_le_bytes(length) as usize;
    if size > limit {
        return Err(FrameError::TooLarge { size, limit });
    }
    let mut payload = vec![0u8; size];
    reader.read_exact(&mut payload).await?;
    Ok(Some(payload))
}

/// Writes one frame and flushes.
pub async fn write_frame<W: AsyncWrite + Unpin>(
    writer: &mut W,
    payload: &[u8],
    limit: usize,
) -> Result<(), FrameError> {
    if payload.len() > limit {
        return Err(FrameError::TooLarge {
            size: payload.len(),
            limit,
        });
    }
    let length = u32::try_from(payload.len()).map_err(|_| FrameError::TooLarge {
        size: payload.len(),
        limit,
    })?;
    writer.write_all(&length.to_le_bytes()).await?;
    writer.write_all(payload).await?;
    writer.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn frames_round_trip() {
        let mut buffer = Vec::new();
        write_frame(&mut buffer, br#"{"v":1}"#, 64).await.unwrap();
        write_frame(&mut buffer, b"", 64).await.unwrap();
        assert_eq!(&buffer[..4], &7u32.to_le_bytes());
        let mut reader = buffer.as_slice();
        assert_eq!(
            read_frame(&mut reader, 64).await.unwrap().unwrap(),
            br#"{"v":1}"#
        );
        assert_eq!(read_frame(&mut reader, 64).await.unwrap().unwrap(), b"");
        assert_eq!(read_frame(&mut reader, 64).await.unwrap(), None);
    }

    #[tokio::test]
    async fn oversized_frames_are_refused_both_ways() {
        let mut buffer = Vec::new();
        assert!(matches!(
            write_frame(&mut buffer, &[0u8; 65], 64).await,
            Err(FrameError::TooLarge {
                size: 65,
                limit: 64
            })
        ));
        let declared = 2_000_000u32.to_le_bytes();
        let mut reader = &declared[..];
        assert!(matches!(
            read_frame(&mut reader, MAX_FRAME_BYTES).await,
            Err(FrameError::TooLarge {
                size: 2_000_000,
                ..
            })
        ));
    }

    #[tokio::test]
    async fn truncated_frames_are_errors() {
        let mut bytes = 10u32.to_le_bytes().to_vec();
        bytes.extend_from_slice(b"short");
        let mut reader = bytes.as_slice();
        assert!(matches!(
            read_frame(&mut reader, 64).await,
            Err(FrameError::Io(_))
        ));
        let mut half_length: &[u8] = &[1, 0];
        assert!(matches!(
            read_frame(&mut half_length, 64).await,
            Err(FrameError::Io(_))
        ));
    }
}
