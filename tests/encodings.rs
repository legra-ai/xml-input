//! Documents in each encoding give the same text.

mod common;

use std::future::poll_fn;

use common::{Form, Pieces, SIZES, known, read, source};
use tokio::io::ReadBuf;
use xml_input::{CharacterEncoding, EncodingError, Utf8Source};

/// A document with `word` in every place that takes characters, and long
/// enough for several buffers.
fn document(name: &str, word: &str) -> String {
    format!(
        "<?xml version='1.0' encoding='{name}'?>\r\n<!-- {word} -->\n\
         <!DOCTYPE {word} [<!-- {word} --><!ENTITY e '{word}'>]>\n\
         <{word} {word}='{word}'>{word}<![CDATA[{word}]]>{long}</{word}>",
        long = word.repeat(500),
    )
}

/// `bytes` give `text`, and the offsets are those of the same characters.
async fn gives(
    bytes: &[u8],
    given: Option<CharacterEncoding>,
    text: &str,
    encode: impl Fn(&str) -> usize,
    context: &str,
) {
    for (size, room) in SIZES {
        let mut source = source(bytes, size);
        if let Some(given) = given {
            source = source.with_encoding(given);
        }
        let outcome = read(source, room).await;
        let context = format!("{context}, pieces of {size}, room for {room}");
        assert_eq!(outcome.error, None, "{context}");
        assert_eq!(str::from_utf8(&outcome.text), Ok(text), "{context}");
        assert_eq!(outcome.bytes_read, bytes.len() as u64, "{context}");
        for (index, &(end, offset)) in outcome.places.iter().enumerate() {
            // Each one takes time for all text before it.
            if index % 997 == 0 || end == text.len() {
                // UTF-8 is given as it comes.
                let is_utf8 = bytes == text.as_bytes();
                assert!(text.is_char_boundary(end) || is_utf8, "{context}");
                if text.is_char_boundary(end) {
                    assert_eq!(offset, encode(&text[..end]) as u64, "{context}");
                }
            }
        }
    }
}

async fn reads(form: Form, mark: &str, name: &str, word: &str) {
    let text = format!("{mark}{}", document(name, word));
    let bytes = form.encode(&text);
    gives(&bytes, None, &text, |part| form.encode(part).len(), name).await;
}

#[tokio::test]
async fn single_byte_encodings() {
    reads(Form::Utf8, "", "US-ASCII", "word").await;
    reads(Form::Utf8, "", "utf-8", "wórd").await;
    reads(Form::Utf8, "\u{FEFF}", "UTF-8", "wórd").await;
    reads(Form::Latin1, "", "ISO-8859-1", "Größe").await;
    reads(Form::Latin1, "", "latin1", "éèçàÿ").await;
    for (name, word) in [
        ("windows-1252", "Œuvre€"),
        ("ISO-8859-2", "źródło"),
        ("ISO-8859-5", "слово"),
        ("ISO-8859-7", "λέξη"),
        ("ISO-8859-9", "ığüşöç"),
        ("ISO-8859-15", "Œuvreß"),
        ("windows-1250", "źródło"),
        ("windows-1251", "слово"),
        ("KOI8-R", "слово"),
        ("IBM866", "слово"),
        ("macintosh", "Größe"),
    ] {
        reads(Form::named(name), "", name, word).await;
    }
}

#[tokio::test]
async fn multi_byte_encodings() {
    for (name, word) in [
        ("GB2312", "中文字"),
        ("GBK", "中文字"),
        ("GB18030", "中𠀀字"),
        ("Big5", "中文字"),
        ("Shift_JIS", "日本語カナｶﾅ"),
        ("EUC-JP", "日本語カナ"),
        ("EUC-KR", "한국어"),
    ] {
        reads(Form::named(name), "", name, word).await;
    }
}

#[tokio::test]
async fn utf_16() {
    // Characters of one unit and of two, and of one byte to four in UTF-8.
    let word = "aé中𠀀b";
    for (form, mark, name) in [
        (Form::Utf16Be, "\u{FEFF}", "UTF-16"),
        (Form::Utf16Le, "\u{FEFF}", "utf-16"),
        (Form::Utf16Le, "\u{FEFF}", "UTF-16LE"),
        (Form::Utf16Be, "", "UTF-16BE"),
        (Form::Utf16Le, "", "UTF-16"),
    ] {
        reads(form, mark, name, word).await;
    }
}

#[tokio::test]
async fn a_byte_order_mark_needs_no_declaration() {
    for text in [
        "\u{FEFF}<r>aé中𠀀b</r>",
        "\u{FEFF}<?xml version='1.0'?><r>é</r>",
    ] {
        for form in [Form::Utf8, Form::Utf16Be, Form::Utf16Le] {
            let bytes = form.encode(text);
            gives(&bytes, None, text, |part| form.encode(part).len(), text).await;
        }
    }
}

/// Documents without a declaration, and shorter than any signature.
#[tokio::test]
async fn short_documents() {
    let long = format!("<?xml version='1.0'{}?><r/>é", " ".repeat(500));
    for text in [
        "",
        "<",
        "<r/>",
        "é",
        "<?xml",
        "<?xml ",
        "<?xml-s?>é",
        "<?xml ?>",
        &long,
    ] {
        gives(text.as_bytes(), None, text, str::len, text).await;
        // The caller's encoding makes no difference here.
        let utf8 = Some(CharacterEncoding::UTF_8);
        gives(text.as_bytes(), utf8, text, str::len, text).await;
    }
}

/// The real ISO-8859-1 has control characters where windows-1252 has
/// quotes and dashes.
#[tokio::test]
async fn iso_8859_1_is_not_windows_1252() {
    for (name, expected) in [("ISO-8859-1", "\u{93}x\u{94}"), ("windows-1252", "“x”")] {
        let head = format!("<?xml version='1.0' encoding='{name}'?>");
        let bytes = [head.as_bytes(), b"\x93x\x94"].concat();
        let text = format!("{head}{expected}");
        gives(&bytes, None, &text, |part| part.chars().count(), name).await;
    }
}

/// RFC 7303, section 3: a byte order mark, then the caller's encoding, then
/// the XML declaration, then UTF-8.
#[tokio::test]
async fn the_encoding_of_the_caller() {
    let declared = "<?xml version='1.0' encoding='ISO-8859-1'?><r>слово</r>";
    let bare = "<r>слово</r>";
    let koi8 = Form::named("koi8-r");
    for (given, mark, form, text) in [
        // The caller's encoding, whatever the declaration says.
        ("utf-8", "", Form::Utf8, declared),
        ("koi8-r", "", koi8, declared),
        ("utf-16", "", Form::Utf16Be, declared),
        ("utf-16", "", Form::Utf16Le, declared),
        ("utf-16le", "", Form::Utf16Le, declared),
        // Without a declaration.
        ("utf-16", "", Form::Utf16Be, bare),
        ("utf-16", "", Form::Utf16Le, bare),
        ("koi8-r", "", koi8, bare),
        // The byte order mark.
        ("koi8-r", "\u{FEFF}", Form::Utf8, declared),
        ("utf-8", "\u{FEFF}", Form::Utf16Le, declared),
        ("utf-16le", "\u{FEFF}", Form::Utf16Be, bare),
    ] {
        let text = format!("{mark}{text}");
        let bytes = form.encode(&text);
        let encode = |part: &str| form.encode(part).len();
        gives(&bytes, Some(known(given)), &text, encode, given).await;
    }
}

#[test]
fn a_known_encoding_is_made_from_a_name() {
    for (name, expected) in [
        ("UTF8", "UTF-8"),
        ("utf-16", "UTF-16"),
        ("Latin1", "ISO-8859-1"),
        ("cp1252", "windows-1252"),
        ("us-ascii", "US-ASCII"),
    ] {
        let encoding = known(name);
        assert_eq!(encoding.to_string(), expected);
        assert_eq!(known(encoding.name()), encoding);
    }
    assert_eq!(known("utf-8"), CharacterEncoding::UTF_8);
    assert_eq!(known("utf-16"), CharacterEncoding::UTF_16);
    let unknown = "x-unknown".parse::<CharacterEncoding>();
    let name = "x-unknown".into();
    assert_eq!(unknown, Err(EncodingError::Unsupported { name }));
}

/// Never more bytes are taken than the limit, and the text ends there.
#[tokio::test]
async fn the_limit_counts_the_bytes_of_the_document() {
    let text = document("ISO-8859-1", "é");
    for form in [Form::Utf8, Form::Latin1, Form::Utf16Le] {
        let name = match form {
            Form::Utf8 => "UTF-8",
            Form::Latin1 => "ISO-8859-1",
            _ => "UTF-16",
        };
        let bytes = form.encode(&text);
        for limit in [0, 1, 3, 10, 60, 500, bytes.len()] {
            for (size, room) in SIZES {
                let source = Utf8Source::new(Pieces::new(&bytes, size), limit as u64)
                    .with_encoding(known(name));
                let outcome = read(source, room).await;
                assert_eq!(outcome.bytes_read, limit as u64);
                let is_part = text.as_bytes().starts_with(&outcome.text);
                assert!(is_part, "{name}, {limit}");
            }
        }
    }
}

/// The source can be asked while its document is decoded.
#[tokio::test]
async fn the_source_stays_in_reach() {
    let document = b"<?xml version='1.0' encoding='ISO-8859-1'?><r>\xE9</r>";
    let mut source = Utf8Source::new(&document[..], 1000);
    assert_eq!(source.get_ref().len(), document.len());
    let mut bytes = [0; 256];
    let mut buffer = ReadBuf::new(&mut bytes);
    poll_fn(|cx| source.poll_read(cx, &mut buffer))
        .await
        .unwrap();
    assert!(source.get_ref().is_empty());
}
