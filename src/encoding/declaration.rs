//! The encoding name in the XML declaration that starts a document.

use memchr::memmem;

use super::EncodingError;

/// What the start of a document says, as far as it is there.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Declaration<'a> {
    /// It may still be, or go on as, an XML declaration.
    Incomplete,
    /// The document has no XML declaration.
    Absent,
    /// The declaration is the first `len` bytes.
    Present { len: usize, name: Option<&'a str> },
}

impl<'a> Declaration<'a> {
    /// The longest declaration that is read. A usual one has 60 bytes.
    const MAX_LEN: usize = 1024;
    const OPENING: &'static [u8] = b"<?xml";
    const MARK: &'static [u8] = b"\xEF\xBB\xBF";

    /// Looks at `text`, the start of a document in which ASCII characters
    /// are single bytes. It may have a byte order mark in UTF-8.
    pub(crate) fn of(text: &'a [u8]) -> Result<Self, EncodingError> {
        let markup = text.strip_prefix(Self::MARK).unwrap_or(text);
        let Some(content) = markup.strip_prefix(Self::OPENING) else {
            return Ok(if Self::OPENING.starts_with(markup) {
                Self::Incomplete
            } else {
                Self::Absent
            });
        };
        if content.first().is_some_and(|byte| !Self::is_space(byte)) {
            // Another instruction, such as `<?xml-stylesheet`.
            return Ok(Self::Absent);
        }
        let mark = text.len() - markup.len();
        let within = &content[..content.len().min(Self::MAX_LEN)];
        let Some(end) = memmem::find(within, b"?>") else {
            if content.len() < Self::MAX_LEN {
                return Ok(Self::Incomplete);
            }
            return Err(EncodingError::DeclarationLimit {
                limit: Self::MAX_LEN,
            });
        };
        Ok(Self::Present {
            len: mark + Self::OPENING.len() + end + 2,
            name: Self::encoding(&content[..end]),
        })
    }

    /// The value of `encoding` in the declaration. Whether the declaration
    /// is valid is for the parser to tell.
    fn encoding(content: &'a [u8]) -> Option<&'a str> {
        let mut rest = str::from_utf8(content).ok()?;
        loop {
            let (name, after) = rest.split_once('=')?;
            let after = after.trim_ascii_start();
            let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            let (value, after) = after[1..].split_once(quote)?;
            if name.trim_ascii() == "encoding" {
                return Some(value);
            }
            rest = after;
        }
    }

    const fn is_space(byte: &u8) -> bool {
        matches!(byte, b' ' | b'\t' | b'\r' | b'\n')
    }
}
