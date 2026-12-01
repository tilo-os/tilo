//! Shared validation of the existing durable deferred-message queue.
use super::{NeighbourMsg, VecDeque};

#[derive(Debug, PartialEq, Eq)]
pub(in crate::state) enum PendingError {
    Bytes,
    Encoding(postcard::Error),
}
impl std::fmt::Display for PendingError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Bytes => formatter.write_str("durable pending queue byte accounting mismatch"),
            Self::Encoding(error) => error.fmt(formatter),
        }
    }
}

pub(in crate::state) fn validate(
    pending: &VecDeque<([u8; 32], NeighbourMsg, bool)>,
    declared: usize,
) -> Result<(), PendingError> {
    // The closed NeighbourMsg Serialize graph borrows its fixed scalars and
    // owned fields. Counting writes neither allocates nor copies payloads.
    let mut measured = 0usize;
    for (_, message, _) in pending {
        let size = crate::postcard_sink::encoded_len(message, usize::MAX)
            .map_err(PendingError::Encoding)?;
        measured = measured.checked_add(size).ok_or(PendingError::Bytes)?;
    }
    if measured != declared {
        return Err(PendingError::Bytes);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
