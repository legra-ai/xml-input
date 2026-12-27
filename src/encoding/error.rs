//! Why a document's characters cannot be read.

use std::num::NonZeroU64;

use super::CharacterEncoding;

/// The document is in an encoding that the reader does not know, says it is
/// in another one than it is, or has bytes that are wrong in its encoding.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum EncodingError {
    /// The XML declaration names this encoding, or the first bytes show it.
    #[error("unsupported character encoding {name}")]
    Unsupported {
        /// The name in the XML declaration, or the usual one.
        name: Box<str>,
    },
    /// The XML declaration names one encoding, and the first bytes of the
    /// document show that it is in another.
    #[error("the XML declaration says {declared}, but the document has {found}")]
    Contradiction {
        /// The name in the XML declaration.
        declared: Box<str>,
        /// What the first bytes are.
        found: &'static str,
    },
    /// The document looks like UTF-16, but has no byte order mark and no XML
    /// declaration that names UTF-16.
    #[error("UTF-16 without a byte order mark or an XML declaration that names it")]
    NoByteOrderMark,
    /// The XML declaration does not end in time.
    #[error("the XML declaration is longer than {limit} bytes")]
    DeclarationLimit {
        /// The longest one that is read.
        limit: usize,
    },
    /// The bytes at this place are no character in the document's encoding.
    #[error("invalid {encoding} at line {line}, byte {byte_offset}")]
    Malformed {
        /// The encoding that the document is read in.
        encoding: CharacterEncoding,
        /// Bytes of the document before the first wrong one.
        byte_offset: u64,
        /// The line of that byte, counted from one.
        line: NonZeroU64,
    },
}

impl EncodingError {
    /// The name that this error is about, if it comes from an XML
    /// declaration.
    pub(crate) const fn declared(&self) -> Option<&str> {
        match self {
            Self::Unsupported { name } => Some(name),
            Self::Contradiction { declared, .. } => Some(declared),
            Self::NoByteOrderMark | Self::DeclarationLimit { .. } | Self::Malformed { .. } => None,
        }
    }
}
