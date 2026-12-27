//! What a source tells about the encoding that it reads a document in.

mod common;

use std::future::poll_fn;

use common::{Form, SIZES, known, read, source};
use tokio::io::ReadBuf;
use xml_input::{CharacterEncoding, EncodingError};

fn declared(name: &str) -> String {
    format!("<?xml version='1.0' encoding='{name}'?><r>e</r>")
}

/// A document in `form` that is read to its end, or to its error, is in the
/// encoding `expected`, however it arrives.
async fn is_read_as(
    form: Form,
    text: &str,
    given: Option<&str>,
    expected: Option<&str>,
) -> (Option<EncodingError>, Option<String>) {
    let bytes = form.encode(text);
    let mut results = Vec::new();
    for (size, room) in SIZES {
        let mut source = source(&bytes, size);
        if let Some(given) = given {
            source = source.with_encoding(known(given));
        }
        assert_eq!(source.encoding(), None, "nothing is read yet");
        assert_eq!(source.refused_name(), None);
        let outcome = read(source, room).await;
        assert_eq!(
            outcome.encoding.map(CharacterEncoding::name),
            expected,
            "{text:?} in {form:?}, given {given:?}, pieces of {size}, room for {room}"
        );
        results.push((outcome.error, outcome.refused_name));
    }
    assert!(results.iter().all(|result| *result == results[0]));
    results.remove(0)
}

#[tokio::test]
async fn the_encoding_of_a_document() {
    let mark = |text: &str| format!("\u{FEFF}{text}");
    let bare = "<r>e</r>".to_owned();
    let unnamed = "<?xml version='1.0'?><r/>".to_owned();
    for (form, text, given, expected) in [
        // Nothing tells it.
        (Form::Utf8, bare.clone(), None, "UTF-8"),
        (Form::Utf8, unnamed.clone(), None, "UTF-8"),
        (Form::Utf8, String::new(), None, "UTF-8"),
        (Form::Utf8, "<?xml".to_owned(), None, "UTF-8"),
        // The XML declaration.
        (Form::Utf8, declared("utf8"), None, "UTF-8"),
        (Form::Latin1, declared("latin1"), None, "ISO-8859-1"),
        (Form::Latin1, declared("cp1252"), None, "windows-1252"),
        (Form::Utf8, declared("ascii"), None, "US-ASCII"),
        (Form::Utf16Be, declared("UTF-16"), None, "UTF-16BE"),
        (Form::Utf16Le, declared("utf-16"), None, "UTF-16LE"),
        // The byte order mark.
        (Form::Utf8, mark(&bare), None, "UTF-8"),
        (Form::Utf16Be, mark(&bare), None, "UTF-16BE"),
        (Form::Utf16Le, mark(&unnamed), None, "UTF-16LE"),
        (Form::Utf16Le, mark(&bare), Some("latin1"), "UTF-16LE"),
        (Form::Utf8, mark(&bare), Some("UTF-16"), "UTF-8"),
        // The caller, whatever the declaration says.
        (Form::Utf8, declared("latin1"), Some("utf-8"), "UTF-8"),
        (Form::Utf8, declared("x-unknown"), Some("utf-8"), "UTF-8"),
        (Form::Latin1, declared("utf-8"), Some("koi8-r"), "KOI8-R"),
        (Form::Utf16Be, bare.clone(), Some("utf-16"), "UTF-16BE"),
        (Form::Utf16Le, bare.clone(), Some("utf-16"), "UTF-16LE"),
    ] {
        let result = is_read_as(form, &text, given, Some(expected)).await;
        assert_eq!(result, (None, None), "{text:?}");
    }
}

#[tokio::test]
async fn a_refused_name() {
    let marked = |name| format!("\u{FEFF}{}", declared(name));
    for (form, text, name, expected) in [
        (Form::Utf8, declared("x-unknown"), "x-unknown", None),
        (Form::Utf8, declared("UTF-32"), "UTF-32", None),
        (Form::Utf8, declared(" UTF-8"), " UTF-8", None),
        (Form::Utf8, declared("UTF-16"), "UTF-16", None),
        // The first bytes told the encoding.
        (Form::Utf8, marked("Latin1"), "Latin1", Some("UTF-8")),
        (Form::Utf8, marked("x-unknown"), "x-unknown", Some("UTF-8")),
        (Form::Utf16Be, marked("utf-8"), "utf-8", Some("UTF-16BE")),
        (
            Form::Utf16Le,
            declared("UTF-32"),
            "UTF-32",
            Some("UTF-16LE"),
        ),
    ] {
        let (error, refused) = is_read_as(form, &text, None, expected).await;
        assert!(error.is_some(), "{text:?}");
        assert_eq!(refused.as_deref(), Some(name));
    }
}

/// Other errors than those of a name leave what is known too.
#[tokio::test]
async fn an_error_without_a_name() {
    for bytes in [&b"\0\0\0<\0\0\0r"[..], b"\x4C\x6F\xA7\x94\x93", b"<\0r\0"] {
        for (size, room) in SIZES {
            let outcome = read(source(bytes, size), room).await;
            assert!(outcome.error.is_some());
            assert_eq!(outcome.encoding, None);
            assert_eq!(outcome.refused_name, None);
        }
    }
    let endless = format!("<?xml version='1.0'{}", " ".repeat(2000));
    let (error, refused) = is_read_as(Form::Utf8, &endless, None, None).await;
    assert_eq!(error, Some(EncodingError::DeclarationLimit { limit: 1024 }));
    assert_eq!(refused, None);
    // A character outside US-ASCII.
    let wrong = format!("{}é", declared("US-ASCII"));
    let (error, refused) = is_read_as(Form::Utf8, &wrong, None, Some("US-ASCII")).await;
    assert!(matches!(error, Some(EncodingError::Malformed { .. })));
    assert_eq!(refused, None);
}

/// It is known with the end of the XML declaration, and then stays.
#[tokio::test]
async fn it_is_known_after_the_declaration() {
    for (name, expected) in [
        ("UTF-8", CharacterEncoding::UTF_8),
        ("ISO-8859-1", known("ISO-8859-1")),
    ] {
        let text = declared(name);
        let end = text.find("?>").unwrap() + 2;
        let mut source = source(text.as_bytes(), 1);
        let mut len = 0;
        loop {
            let mut bytes = [0; 64];
            let mut buffer = ReadBuf::new(&mut bytes);
            poll_fn(|cx| source.poll_read(cx, &mut buffer))
                .await
                .unwrap();
            if buffer.filled().is_empty() {
                break;
            }
            len += buffer.filled().len();
            assert_eq!(source.encoding(), (len >= end).then_some(expected), "{len}");
        }
        assert_eq!(len, text.len());
        assert_eq!(source.encoding(), Some(expected));
    }
}
