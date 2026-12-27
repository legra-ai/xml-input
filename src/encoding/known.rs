//! An encoding that is known from outside the document.

use std::fmt;
use std::str::FromStr;

use super::label::Label;
use super::signature::{ByteOrder, Signature};
use super::{Decoder, EncodingError};

/// A character encoding that can be read, such as the `charset` of an
/// HTTP `Content-Type` names it. Made from a name, in any case and with or
/// without ASCII white space around it:
///
/// ```
/// use xml_input::{CharacterEncoding, EncodingError};
///
/// let encoding: CharacterEncoding = "iso-8859-1".parse()?;
/// assert_eq!(encoding.name(), "ISO-8859-1");
/// assert!("utf-7".parse::<CharacterEncoding>().is_err());
/// # Ok::<(), EncodingError>(())
/// ```
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CharacterEncoding(Label);

impl CharacterEncoding {
    /// UTF-8, which is not decoded.
    pub const UTF_8: Self = Self(Label::Utf8);
    /// UTF-16 in the byte order that the document shows.
    pub const UTF_16: Self = Self(Label::Utf16(None));

    pub(super) const fn new(label: Label) -> Self {
        Self(label)
    }

    /// The usual name, whichever name this was made from.
    #[must_use]
    pub fn name(self) -> &'static str {
        self.0.name()
    }

    /// How to read a document that starts with `bytes`, at least
    /// [`Signature::LEN`] of them unless it is shorter, and is in this
    /// encoding if it has no byte order mark (RFC 7303, section 3).
    pub(crate) fn start(self, bytes: &[u8]) -> Result<Signature, EncodingError> {
        if let Some(marked) = Signature::of_mark(bytes) {
            return marked;
        }
        Ok(match self.0 {
            Label::Utf8 => Signature::Bytes,
            Label::Utf16(order) => Signature::Utf16 {
                order: order.unwrap_or(match bytes {
                    // Markup starts with ASCII characters.
                    [first, 0, ..] if *first != 0 => ByteOrder::Little,
                    _ => ByteOrder::Big,
                }),
                mark: false,
            },
            Label::Other(kind) => Signature::Given(kind),
        })
    }
}

/// Takes the names that IANA registers and other usual ones.
impl FromStr for CharacterEncoding {
    type Err = EncodingError;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        let name = name.trim_ascii();
        Label::parse(name)
            .map(Self)
            .ok_or_else(|| EncodingError::Unsupported { name: name.into() })
    }
}

impl fmt::Display for CharacterEncoding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl Decoder {
    /// The encoding that this decodes.
    pub(crate) const fn encoding(&self) -> CharacterEncoding {
        CharacterEncoding::new(self.label())
    }
}
