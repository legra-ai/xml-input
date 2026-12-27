//! Labels, and the length that text had in its encoding.

use encoding_rs::{
    BIG5, EUC_JP, EUC_KR, Encoding, GB18030, GBK, KOI8_R, SHIFT_JIS, WINDOWS_1252, WINDOWS_1254,
};

use super::decoder::{Kind, Wide};
use super::label::Label;
use super::signature::ByteOrder;
use super::{Declaration, Decoder, EncodingError, Signature, Stop};

#[test]
fn names_mean_what_iana_says() {
    for (names, label) in [
        (&["utf-8", "UTF-8", "UTF8"][..], Label::Utf8),
        (&["UTF-16", "ISO-10646-UCS-2"], Label::Utf16(None)),
        (&["utf-16le"], Label::Utf16(Some(ByteOrder::Little))),
        (&["UTF-16BE"], Label::Utf16(Some(ByteOrder::Big))),
        (&["US-ASCII", "ascii", "us"], Label::Other(Kind::Ascii)),
        (
            &["ISO-8859-1", "iso-8859-1", "latin1", "ISO_8859-1", "cp819"],
            Label::Other(Kind::IsoSingle(WINDOWS_1252)),
        ),
        (
            &["windows-1252", "CP1252"],
            Label::Other(Kind::Single(WINDOWS_1252)),
        ),
        (
            &["ISO-8859-9", "latin5"],
            Label::Other(Kind::IsoSingle(WINDOWS_1254)),
        ),
        (&["windows-1254"], Label::Other(Kind::Single(WINDOWS_1254))),
        (&["KOI8-R"], Label::Other(Kind::Single(KOI8_R))),
        (&["GB2312"], Label::Other(Kind::Wide(GBK, Wide::Gb))),
    ] {
        for name in names {
            assert_eq!(Label::parse(name), Some(label), "{name}");
        }
    }
    for name in [
        "",
        "UTF-7",
        "UTF-32",
        "ISO-2022-JP",
        "ISO-2022-KR",
        "x-user-defined",
        "IBM037",
    ] {
        assert_eq!(Label::parse(name), None, "{name}");
    }
}

/// Every single byte of an ISO encoding, in pieces of any size.
#[test]
fn iso_8859_1_is_the_first_256_characters() {
    let bytes: Vec<u8> = (0..=255).collect();
    let expected: String = bytes.iter().map(|&byte| char::from(byte)).collect();
    let mut decoder = Decoder::new(Kind::IsoSingle(WINDOWS_1252));
    for room in 16..100 {
        let (mut text, mut read) = (Vec::new(), 0);
        while read < bytes.len() {
            let mut piece = vec![0; room];
            let part = decoder.decode(&bytes[read..], &mut piece, false);
            assert_ne!(part.written, 0);
            read += part.read;
            text.extend_from_slice(&piece[..part.written]);
        }
        assert_eq!(String::from_utf8(text).unwrap(), expected);
    }
    assert_eq!(decoder.source_len(expected.as_bytes()), 256);
}

/// Decodes `bytes`, one character or more, if they are complete and valid.
fn decoded(kind: Kind, bytes: &[u8]) -> Option<(String, u64)> {
    let mut decoder = Decoder::new(kind);
    let mut text = [0; 32];
    let part = decoder.decode(bytes, &mut text, true);
    (part.stop == Stop::SourceEmpty).then(|| {
        let text = str::from_utf8(&text[..part.written]).unwrap();
        (text.to_owned(), decoder.source_len(text.as_bytes()))
    })
}

/// All characters of one, two and three bytes: how many have another length
/// than [`Decoder::source_len`] says.
fn wrong_lengths(encoding: &'static Encoding, wide: Wide) -> Vec<String> {
    let kind = Kind::Wide(encoding, wide);
    let mut wrong = Vec::new();
    let mut check = |bytes: &[u8]| {
        let valid = decoded(kind, bytes);
        if let Some((text, len)) = &valid
            && *len != bytes.len() as u64
        {
            wrong.push(text.clone());
        }
        valid.is_some()
    };
    for first in 0..=255 {
        if check(&[first]) {
            continue;
        }
        for second in 0..=255 {
            if check(&[first, second]) || encoding != EUC_JP || first != 0x8F {
                continue;
            }
            for third in 0xA1..=0xFE {
                check(&[first, second, third]);
            }
        }
    }
    wrong
}

#[test]
fn the_length_of_wide_characters() {
    for (encoding, wide) in [
        (BIG5, Wide::Big5),
        (EUC_KR, Wide::EucKr),
        (SHIFT_JIS, Wide::ShiftJis),
    ] {
        assert_eq!(
            wrong_lengths(encoding, wide),
            [""; 0],
            "{}",
            encoding.name()
        );
    }
    // One byte for the euro sign, which has two as well.
    assert_eq!(wrong_lengths(GBK, Wide::Gb), ["€"]);
    // Those of JIS X 0212, which have three bytes.
    let rare = wrong_lengths(EUC_JP, Wide::EucJp);
    assert_eq!(rare.len(), 6067);
    // Four bytes are right beyond U+FFFF, and two for most of the others.
    for (character, len) in [("𠀀", 4), ("中", 2), ("ä", 2)] {
        let decoder = Decoder::new(Kind::Wide(GB18030, Wide::Gb));
        assert_eq!(decoder.source_len(character.as_bytes()), len);
    }
}

#[test]
fn first_bytes_tell_the_family() {
    let utf16 = |order, mark| Ok(Signature::Utf16 { order, mark });
    for (bytes, expected) in [
        (&b"<?xm"[..], Ok(Signature::Bytes)),
        (b"", Ok(Signature::Bytes)),
        (b"\xEF\xBB\xBF", Ok(Signature::Utf8Mark)),
        (b"\xFE\xFF\0<", utf16(ByteOrder::Big, true)),
        (b"\xFF\xFE<\0", utf16(ByteOrder::Little, true)),
        (b"\0<\0?", utf16(ByteOrder::Big, false)),
        (b"<\0?\0", utf16(ByteOrder::Little, false)),
    ] {
        assert_eq!(Signature::of(bytes), expected, "{bytes:?}");
    }
    for bytes in [
        &b"\0\0\xFE\xFF"[..],
        b"\xFF\xFE\0\0",
        b"\0\0\0<",
        b"<\0\0\0",
        b"\x4C\x6F\xA7\x94",
        b"<\0r\0",
        b"\0<\0r",
    ] {
        Signature::of(bytes).unwrap_err();
    }
}

#[test]
fn the_declaration_names_the_encoding() {
    let present = |text: &'static str, name| {
        let len = text.find("?>").unwrap() + 2;
        assert_eq!(
            Declaration::of(text.as_bytes()),
            Ok(Declaration::Present { len, name }),
            "{text}"
        );
        // The first bytes of a document have the whole mark.
        let mark = text.find('<').unwrap();
        for end in mark..len {
            let part = Declaration::of(&text.as_bytes()[..end]);
            assert_eq!(part, Ok(Declaration::Incomplete), "{text}, {end}");
        }
    };
    present("<?xml version='1.0' encoding='a'?><r/>", Some("a"));
    present(
        "\u{FEFF}<?xml version=\"1.0\"\n\tencoding = \"a-b\" ?>",
        Some("a-b"),
    );
    present("<?xml version='encoding=\"x\"' encoding=\"'\"?>", Some("'"));
    present("<?xml version='1.0' standalone='yes'?>", None);
    present("<?xml encoding?>", None);
    present("<?xml ?>", None);
    for text in ["<r/>", "<?xml-stylesheet a='b'?>", " <?xml ?>", "x"] {
        assert_eq!(Declaration::of(text.as_bytes()), Ok(Declaration::Absent));
    }
    let long = format!("<?xml {}", " ".repeat(1024));
    assert_eq!(
        Declaration::of(long.as_bytes()),
        Err(EncodingError::DeclarationLimit { limit: 1024 })
    );
}
