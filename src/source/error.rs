//! Why a document cannot be read.

use std::io;

use crate::EncodingError;

/// A failure of [`Utf8Source::poll_read`](crate::Utf8Source::poll_read).
#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    /// The source failed.
    #[error(transparent)]
    Io(#[from] io::Error),
    /// The document is in no encoding that can be read, or has wrong bytes.
    #[error(transparent)]
    Encoding(#[from] EncodingError),
}

impl ReadError {
    pub(super) fn small_buffer() -> Self {
        Self::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "too little room to decode a document",
        ))
    }
}
