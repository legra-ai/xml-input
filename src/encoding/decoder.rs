//! The streaming decoder of one document.

use encoding_rs::{DecoderResult, Encoding, UTF_16BE, UTF_16LE};

use super::label::Label;
use super::signature::ByteOrder;

/// How the bytes of an encoding other than UTF-8 become text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Kind {
    Ascii,
    Utf16,
    /// One byte for each character.
    Single(&'static Encoding),
    /// The same, where the bytes 80 to 9F are the control characters U+0080
    /// to U+009F, whatever the encoding's table has for them.
    IsoSingle(&'static Encoding),
    /// ASCII as single bytes, and mostly two for other characters.
    Wide(&'static Encoding, Wide),
}

/// The encodings with more than one byte for some characters.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Wide {
    Big5,
    EucJp,
    EucKr,
    /// GB2312, GBK and GB18030.
    Gb,
    ShiftJis,
}

/// Decodes a document piece by piece. A character may be cut anywhere
/// between two pieces.
pub(crate) struct Decoder {
    kind: Kind,
    /// The byte order of UTF-16.
    order: Option<ByteOrder>,
    /// Holds the bytes of an incomplete character. ASCII does not use it.
    table: encoding_rs::Decoder,
}

/// What one call of [`Decoder::decode`] did.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Decoded {
    /// Bytes taken from the source.
    pub(crate) read: usize,
    /// Bytes of text written, which are whole characters in UTF-8.
    pub(crate) written: usize,
    pub(crate) stop: Stop,
}

/// Why a call of [`Decoder::decode`] returned.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Stop {
    SourceEmpty,
    /// There is no room for the next character.
    TextFull,
    /// The bytes that start `back` bytes before the last one read, some of
    /// them maybe in an earlier piece, are no character.
    Malformed {
        back: usize,
    },
}

impl Decoder {
    /// Room for any character, so that [`Self::decode`] gets on.
    pub(crate) const MIN_TEXT: usize = 16;

    pub(super) fn new(kind: Kind) -> Self {
        let table = match kind {
            Kind::Single(table) | Kind::IsoSingle(table) | Kind::Wide(table, _) => table,
            Kind::Ascii | Kind::Utf16 => encoding_rs::UTF_8,
        };
        Self {
            kind,
            order: None,
            table: table.new_decoder_without_bom_handling(),
        }
    }

    pub(super) fn utf16(order: ByteOrder) -> Self {
        let table = match order {
            ByteOrder::Big => UTF_16BE,
            ByteOrder::Little => UTF_16LE,
        };
        Self {
            kind: Kind::Utf16,
            order: Some(order),
            table: table.new_decoder_without_bom_handling(),
        }
    }

    pub(super) const fn label(&self) -> Label {
        match self.kind {
            Kind::Utf16 => Label::Utf16(self.order),
            kind => Label::Other(kind),
        }
    }

    /// Decodes the next bytes of the document from `source` into `text`.
    /// `last` tells that the document ends with them; after
    /// [`Stop::SourceEmpty`] the decoder is then finished.
    pub(crate) fn decode(&mut self, source: &[u8], text: &mut [u8], last: bool) -> Decoded {
        match self.kind {
            Kind::Ascii => Self::decode_ascii(source, text),
            Kind::IsoSingle(_) => self.decode_iso(source, text, last),
            Kind::Utf16 | Kind::Single(_) | Kind::Wide(..) => self.decode_table(source, text, last),
        }
    }

    fn decode_table(&mut self, source: &[u8], text: &mut [u8], last: bool) -> Decoded {
        let (result, read, written) = self
            .table
            .decode_to_utf8_without_replacement(source, text, last);
        let stop = match result {
            DecoderResult::InputEmpty => Stop::SourceEmpty,
            DecoderResult::OutputFull => Stop::TextFull,
            DecoderResult::Malformed(length, after) => Stop::Malformed {
                back: usize::from(length) + usize::from(after),
            },
        };
        Decoded {
            read,
            written,
            stop,
        }
    }

    fn decode_ascii(source: &[u8], text: &mut [u8]) -> Decoded {
        let len = source.len().min(text.len());
        let valid = Encoding::ascii_valid_up_to(&source[..len]);
        text[..valid].copy_from_slice(&source[..valid]);
        let (read, stop) = if valid < len {
            (valid + 1, Stop::Malformed { back: 1 })
        } else if len < source.len() {
            (len, Stop::TextFull)
        } else {
            (len, Stop::SourceEmpty)
        };
        Decoded {
            read,
            written: valid,
            stop,
        }
    }

    /// Decodes up to each control character with the table, which has other
    /// characters in their place.
    fn decode_iso(&mut self, source: &[u8], text: &mut [u8], last: bool) -> Decoded {
        let is_control = |byte: &u8| matches!(byte, 0x80..=0x9F);
        let (mut read, mut written) = (0, 0);
        loop {
            let rest = &source[read..];
            // Nearly no document has one, and this looks at many bytes at once.
            let run = if rest.iter().fold(false, |any, byte| any | is_control(byte)) {
                rest.iter().position(is_control).unwrap_or(rest.len())
            } else {
                rest.len()
            };
            let ends = run == rest.len();
            let part = self.decode_table(&rest[..run], &mut text[written..], last && ends);
            read += part.read;
            written += part.written;
            let stop = if part.stop != Stop::SourceEmpty || ends {
                part.stop
            } else if text.len() - written < 2 {
                Stop::TextFull
            } else {
                // The control character has the number of its byte.
                let character = char::from(source[read]);
                written += character.encode_utf8(&mut text[written..]).len();
                read += 1;
                continue;
            };
            return Decoded {
                read,
                written,
                stop,
            };
        }
    }

    /// How many bytes to decode into and from a buffer of `room` bytes, so
    /// that the text of nearly every document fits.
    pub(crate) const fn fitting(&self, room: usize) -> usize {
        let bytes = match self.kind {
            Kind::Ascii => room / 2,
            // Twice as long in UTF-8, apart from signs such as that of the euro.
            Kind::Single(_) | Kind::IsoSingle(_) => room / 3,
            // Half as long again.
            Kind::Utf16 | Kind::Wide(..) => room * 2 / 5,
        };
        if bytes == 0 { 1 } else { bytes }
    }

    /// How many bytes of the document decoded to `text`; see
    /// [`Utf8Source::source_len`](crate::Utf8Source::source_len).
    pub(crate) fn source_len(&self, text: &[u8]) -> u64 {
        let characters = || text.iter().filter(|&byte| byte & 0xC0 != 0x80).count();
        let len = match self.kind {
            Kind::Ascii => text.len(),
            Kind::Single(_) | Kind::IsoSingle(_) => characters(),
            Kind::Utf16 => 2 * (characters() + text.iter().filter(|&&byte| byte >= 0xF0).count()),
            Kind::Wide(_, wide) => text
                .utf8_chunks()
                .flat_map(|chunk| chunk.valid().chars())
                .map(|character| wide.len_of(character))
                .sum(),
        };
        len as u64
    }
}

impl Wide {
    const fn len_of(self, character: char) -> usize {
        match (self, character) {
            (_, '\0'..='\x7F') => 1,
            // Big5 has these only as the second half of a character that
            // Unicode writes as two.
            (Self::Big5, '\u{304}' | '\u{30C}') => 0,
            (Self::ShiftJis, '\u{80}' | '\u{FF61}'..='\u{FF9F}') => 1,
            (Self::Gb, '\u{10000}'..) => 4,
            _ => 2,
        }
    }
}
