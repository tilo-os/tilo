//! The [`Framing`] operations for tokio's `AsyncRead`/`AsyncWrite`.

use bytes::{Bytes, BytesMut};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::{FrameError, Framing, PREFIX_BYTES, PrefixRead, classify_prefix_error, truncated};

impl Framing {
    pub async fn write_async<W: AsyncWrite + Unpin + ?Sized>(
        self,
        writer: &mut W,
        payload: &[u8],
    ) -> Result<(), FrameError> {
        let prefix = self.encode_prefix(payload.len())?;
        writer.write_all(&prefix).await?;
        if !payload.is_empty() {
            writer.write_all(payload).await?;
        }
        Ok(())
    }

    pub async fn read_len_async<R: AsyncRead + Unpin + ?Sized>(
        self,
        reader: &mut R,
    ) -> Result<Option<usize>, FrameError> {
        let mut prefix = [0_u8; PREFIX_BYTES];
        let mut filled = 0_usize;
        while let Some(rest) = prefix.get_mut(filled..).filter(|rest| !rest.is_empty()) {
            match reader.read(rest).await {
                Ok(0) if filled == 0 => return Ok(None),
                Ok(0) => return Err(FrameError::Truncated),
                Ok(read) => filled = filled.saturating_add(read),
                Err(error) => match classify_prefix_error(error, filled)? {
                    PrefixRead::Retry => {}
                    PrefixRead::Closed => return Ok(None),
                },
            }
        }
        self.decode_prefix(prefix).map(Some)
    }

    pub async fn read_async<R: AsyncRead + Unpin + ?Sized>(
        self,
        reader: &mut R,
    ) -> Result<Option<Vec<u8>>, FrameError> {
        let mut payload = Vec::new();
        Ok(self
            .read_into_async(reader, &mut payload)
            .await?
            .then_some(payload))
    }

    pub async fn read_into_async<R: AsyncRead + Unpin + ?Sized>(
        self,
        reader: &mut R,
        buf: &mut Vec<u8>,
    ) -> Result<bool, FrameError> {
        buf.clear();
        let Some(len) = self.read_len_async(reader).await? else {
            return Ok(false);
        };
        buf.resize(len, 0);
        reader.read_exact(buf).await.map_err(truncated)?;
        Ok(true)
    }

    /// Read the next frame's payload as one shared buffer, or `None` if the stream ended
    /// cleanly before the frame began.
    ///
    /// The payload is read into the room a [`BytesMut`] holds for it and frozen there, so its
    /// bytes are written by the read alone: nothing clears the space first, and a caller that
    /// keeps the payload or slices a part of it out shares that one buffer rather than copying
    /// its bytes again.
    ///
    /// # Errors
    ///
    /// As [`read_len_async`](Self::read_len_async), or [`FrameError::Truncated`] if the stream
    /// ends inside the payload.
    pub async fn read_bytes_async<R: AsyncRead + Unpin + ?Sized>(
        self,
        reader: &mut R,
    ) -> Result<Option<Bytes>, FrameError> {
        let Some(len) = self.read_len_async(reader).await? else {
            return Ok(None);
        };
        let mut payload = BytesMut::with_capacity(len);
        while payload.len() < len {
            match reader.read_buf(&mut payload).await {
                Ok(0) => return Err(FrameError::Truncated),
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => return Err(truncated(error)),
            }
        }
        Ok(Some(payload.freeze()))
    }
}
