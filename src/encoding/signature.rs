//! What the first bytes of a document tell about its encoding.

use super::decoder::Kind;
use super::label::Label;
use super::{CharacterEncoding, Decoder, EncodingError};

/// The encoding family of a document, by its first bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Signature {
    /// No mark: UTF-8, or the encoding that the XML declaration names, in
    /// which the declaration itself reads as ASCII.
    Bytes,
    Utf8Mark,
    Utf16 {
        order: ByteOrder,
        mark: bool,
    },
    /// Known from outside the document.
    Given(Kind),
}

/// Which byte of a UTF-16 unit comes first.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ByteOrder {
    Big,
    Little,
}

impl Signature {
    /// How many bytes decide, unless the document is shorter.
    pub(crate) const LEN: usize = 4;

    /// The signature of a document that starts with `bytes`.
    pub(crate) fn of(bytes: &[u8]) -> Result<Self, EncodingError> {
        if let Some(marked) = Self::of_mark(bytes) {
            return marked;
        }
        let utf16 = |order| Ok(Self::Utf16 { order, mark: false });
        match bytes {
            [0, 0, 0, b'<', ..] | [b'<', 0, 0, 0, ..] => Err(Self::unsupported("UTF-32")),
            [0x4C, 0x6F, 0xA7, 0x94, ..] => Err(Self::unsupported("EBCDIC")),
            [0, b'<', 0, b'?', ..] => utf16(ByteOrder::Big),
            [b'<', 0, b'?', 0, ..] => utf16(ByteOrder::Little),
            [0, b'<', ..] | [b'<', 0, ..] => Err(EncodingError::NoByteOrderMark),
            _ => Ok(Self::Bytes),
        }
    }

    /// The signature of a document that starts with a byte order mark.
    pub(super) fn of_mark(bytes: &[u8]) -> Option<Result<Self, EncodingError>> {
        let utf16 = |order| Some(Ok(Self::Utf16 { order, mark: true }));
        match bytes {
            [0, 0, 0xFE, 0xFF, ..] | [0xFF, 0xFE, 0, 0, ..] => {
                Some(Err(Self::unsupported("UTF-32")))
            }
            [0xEF, 0xBB, 0xBF, ..] => Some(Ok(Self::Utf8Mark)),
            [0xFE, 0xFF, ..] => utf16(ByteOrder::Big),
            [0xFF, 0xFE, ..] => utf16(ByteOrder::Little),
            _ => None,
        }
    }

    fn unsupported(name: &str) -> EncodingError {
        EncodingError::Unsupported { name: name.into() }
    }

    /// The encoding of the document, if this tells it without the XML
    /// declaration.
    pub(crate) const fn encoding(self) -> Option<CharacterEncoding> {
        Some(CharacterEncoding::new(match self {
            Self::Bytes => return None,
            Self::Utf8Mark => Label::Utf8,
            Self::Utf16 { order, .. } => Label::Utf16(Some(order)),
            Self::Given(kind) => Label::Other(kind),
        }))
    }

    /// The decoder of the document from its start; `None` for UTF-8.
    pub(crate) fn decoder(self) -> Option<Decoder> {
        match self {
            Self::Bytes | Self::Utf8Mark => None,
            Self::Utf16 { order, .. } => Some(Decoder::utf16(order)),
            Self::Given(kind) => Some(Decoder::new(kind)),
        }
    }

    /// The decoder of what follows the XML declaration, which names the
    /// encoding `declared` or none; `None` to go on as before.
    pub(crate) fn declared(self, declared: Option<&str>) -> Result<Option<Decoder>, EncodingError> {
        let Some(name) = declared else {
            return match self {
                Self::Utf16 { mark: false, .. } => Err(EncodingError::NoByteOrderMark),
                _ => Ok(None),
            };
        };
        let label = Label::parse(name)
            .filter(|_| Self::is_encoding_name(name))
            .ok_or_else(|| Self::unsupported(name))?;
        let agrees = match (self, label) {
            (Self::Bytes, Label::Other(kind)) => return Ok(Some(Decoder::new(kind))),
            (Self::Bytes | Self::Utf8Mark, Label::Utf8) => true,
            (Self::Utf16 { order, .. }, Label::Utf16(named)) => {
                named.is_none_or(|named| named == order)
            }
            (Self::Given(_), _) => true,
            _ => false,
        };
        if agrees {
            return Ok(None);
        }
        Err(EncodingError::Contradiction {
            declared: name.into(),
            found: match self {
                Self::Bytes | Self::Given(_) => "one byte for each ASCII character",
                Self::Utf8Mark => "the byte order mark of UTF-8",
                Self::Utf16 {
                    order: ByteOrder::Big,
                    ..
                } => "UTF-16 characters with the high byte first",
                Self::Utf16 {
                    order: ByteOrder::Little,
                    ..
                } => "UTF-16 characters with the low byte first",
            },
        })
    }

    /// The production `EncName` of XML 1.0.
    fn is_encoding_name(name: &str) -> bool {
        name.starts_with(|c: char| c.is_ascii_alphabetic())
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
    }
}
