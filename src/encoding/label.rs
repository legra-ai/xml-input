//! The names of encodings in XML declarations.

use encoding_rs::{
    BIG5, EUC_JP, EUC_KR, Encoding, GB18030, GBK, ISO_2022_JP, REPLACEMENT, SHIFT_JIS, UTF_8,
    UTF_16BE, UTF_16LE, WINDOWS_874, WINDOWS_1252, WINDOWS_1254, X_USER_DEFINED,
};

use super::decoder::{Kind, Wide};
use super::signature::ByteOrder;

/// What an encoding name stands for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Label {
    Utf8,
    /// UTF-16, in the byte order that the name gives, if any.
    Utf16(Option<ByteOrder>),
    /// An encoding with ASCII as single bytes.
    Other(Kind),
}

impl Label {
    /// Names of US-ASCII that IANA registers or that occur. The Encoding
    /// Standard has only some, and takes them for windows-1252.
    const ASCII: [&'static str; 10] = [
        "US-ASCII",
        "ASCII",
        "ANSI_X3.4-1968",
        "ANSI_X3.4-1986",
        "ISO646-US",
        "ISO-IR-6",
        "US",
        "IBM367",
        "CP367",
        "csASCII",
    ];

    /// The meaning of `name`, in any case and with ASCII white space around
    /// it; `None` when it is not supported.
    pub(super) fn parse(name: &str) -> Option<Self> {
        // The table trims it too, and everything here must see the same name.
        let name = name.trim_ascii();
        if Self::ASCII
            .iter()
            .any(|ascii| ascii.eq_ignore_ascii_case(name))
        {
            return Some(Self::Other(Kind::Ascii));
        }
        let encoding = Encoding::for_label(name.as_bytes())?;
        Some(if encoding == UTF_8 {
            Self::Utf8
        } else if encoding == UTF_16BE {
            Self::Utf16(Some(ByteOrder::Big))
        } else if encoding == UTF_16LE {
            // The standard takes every other name of UTF-16 for this one.
            Self::Utf16(
                name.eq_ignore_ascii_case("UTF-16LE")
                    .then_some(ByteOrder::Little),
            )
        } else if [ISO_2022_JP, REPLACEMENT, X_USER_DEFINED].contains(&encoding) {
            // A `<` may be half of another character there, or the name
            // stands for no encoding at all.
            return None;
        } else {
            Self::Other(Self::kind(encoding, name))
        })
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf16(None) => "UTF-16",
            Self::Utf16(Some(ByteOrder::Big)) => "UTF-16BE",
            Self::Utf16(Some(ByteOrder::Little)) => "UTF-16LE",
            Self::Other(Kind::Ascii) => "US-ASCII",
            Self::Other(Kind::IsoSingle(page)) if page == WINDOWS_1252 => "ISO-8859-1",
            Self::Other(Kind::IsoSingle(page)) if page == WINDOWS_1254 => "ISO-8859-9",
            Self::Other(Kind::IsoSingle(_)) => "ISO-8859-11",
            Self::Other(Kind::Single(encoding) | Kind::Wide(encoding, _)) => encoding.name(),
            Self::Other(Kind::Utf16) => "UTF-16",
        }
    }

    fn kind(encoding: &'static Encoding, name: &str) -> Kind {
        let wide = [
            (BIG5, Wide::Big5),
            (EUC_JP, Wide::EucJp),
            (EUC_KR, Wide::EucKr),
            (GBK, Wide::Gb),
            (GB18030, Wide::Gb),
            (SHIFT_JIS, Wide::ShiftJis),
        ];
        if let Some(&(_, wide)) = wide.iter().find(|(wide, _)| *wide == encoding) {
            return Kind::Wide(encoding, wide);
        }
        // The standard takes these ISO encodings for the Windows code pages
        // that put characters where ISO has control characters.
        let page = [
            (WINDOWS_1252, "1252"),
            (WINDOWS_1254, "1254"),
            (WINDOWS_874, "874"),
        ];
        let is_iso = page
            .iter()
            .any(|&(page, number)| page == encoding && !name.ends_with(number));
        if is_iso {
            Kind::IsoSingle(encoding)
        } else {
            Kind::Single(encoding)
        }
    }
}
