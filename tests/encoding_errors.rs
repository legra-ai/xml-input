//! Documents whose characters cannot be read.

mod common;

use std::future::poll_fn;

use common::{Form, SIZES, known, read, source};
use tokio::io::ReadBuf;
use xml_input::{EncodingError, ReadError};

#[tokio::test]
async fn wrong_bytes_are_reported_where_they_are() {
    for (form, name, wrong) in [
        (Form::Utf8, "US-ASCII", &b"\xE9"[..]),
        (Form::named("windows-1253"), "windows-1253", b"\xAA"),
        (Form::named("Shift_JIS"), "Shift_JIS", b"\x82<"),
        (Form::named("GB18030"), "GB18030", b"\x81\x30\x81<"),
        // A second half without a first, a first half without a second, and
        // half of a character of one unit.
        (Form::Utf16Be, "UTF-16BE", b"\xDC\x00"),
        (Form::Utf16Be, "UTF-16BE", b"\xD8\x00\0<"),
        (Form::Utf16Le, "UTF-16LE", b"\x00\xD8<\0"),
        (Form::Utf16Le, "UTF-16LE", b"\x00\xD8"),
        (Form::Utf16Le, "UTF-16LE", b"<"),
    ] {
        let ends = wrong == b"\x00\xD8" || wrong == b"<";
        for before in ["", "\n", "<r>\r\ntext\n", &"\nlong text ".repeat(900)] {
            let text = format!("<?xml version='1.0' encoding='{name}'?>{before}");
            let mut bytes = form.encode(&text);
            let expected = EncodingError::Malformed {
                encoding: known(name),
                byte_offset: bytes.len() as u64,
                line: (1 + text.matches('\n').count() as u64).try_into().unwrap(),
            };
            bytes.extend(wrong);
            if !ends {
                bytes.extend(form.encode(" and more text after it"));
            }
            for (size, room) in SIZES {
                let outcome = read(source(&bytes, size), room).await;
                let context = format!("{name}, {wrong:?}, pieces of {size}, room for {room}");
                assert_eq!(outcome.error.as_ref(), Some(&expected), "{context}");
                // All before it has been given.
                assert_eq!(str::from_utf8(&outcome.text), Ok(&*text), "{context}");
            }
        }
    }
}

async fn refused(bytes: &[u8]) -> EncodingError {
    let mut errors = Vec::new();
    for (size, room) in SIZES {
        errors.push(read(source(bytes, size), room).await.error.unwrap());
    }
    assert!(errors.iter().all(|error| *error == errors[0]), "{errors:?}");
    errors.remove(0)
}

fn declared(name: &str) -> String {
    format!("<?xml version='1.0' encoding='{name}'?>\n<r>é</r>")
}

#[tokio::test]
async fn names_that_are_not_known_are_refused() {
    for name in [
        "UTF-7",
        "UTF-32",
        "ISO-2022-JP",
        "x-unknown",
        "EBCDIC-CP-US",
        "",
        " UTF-8",
        "UTF-8 ",
        "8859-1",
    ] {
        let expected = EncodingError::Unsupported { name: name.into() };
        assert_eq!(refused(declared(name).as_bytes()).await, expected);
        let marked = Form::Utf16Be.encode(&format!("\u{FEFF}{}", declared(name)));
        assert_eq!(refused(&marked).await, expected);
    }
    for (bytes, name) in [
        (&b"\0\0\xFE\xFF\0\0\0<"[..], "UTF-32"),
        (b"\xFF\xFE\0\0<\0\0\0", "UTF-32"),
        (b"\0\0\0<\0\0\0r", "UTF-32"),
        (b"<\0\0\0r\0\0\0", "UTF-32"),
        (b"\x4C\x6F\xA7\x94\x93", "EBCDIC"),
    ] {
        let expected = EncodingError::Unsupported { name: name.into() };
        assert_eq!(refused(bytes).await, expected);
    }
}

#[tokio::test]
async fn names_that_the_bytes_contradict_are_refused() {
    for (form, mark, name) in [
        (Form::Utf8, "", "UTF-16"),
        (Form::Utf8, "", "UTF-16LE"),
        (Form::Utf8, "\u{FEFF}", "ISO-8859-1"),
        (Form::Utf8, "\u{FEFF}", "UTF-16"),
        (Form::Utf16Be, "\u{FEFF}", "UTF-8"),
        (Form::Utf16Be, "\u{FEFF}", "UTF-16LE"),
        (Form::Utf16Le, "\u{FEFF}", "UTF-16BE"),
        (Form::Utf16Le, "", "ISO-8859-1"),
    ] {
        let bytes = form.encode(&format!("{mark}{}", declared(name)));
        let error = refused(&bytes).await;
        assert!(
            matches!(&error, EncodingError::Contradiction { declared, .. } if **declared == *name),
            "{error:?}"
        );
    }
    for text in ["<?xml version='1.0'?><r/>", "<r/>", "<?p?>"] {
        for form in [Form::Utf16Be, Form::Utf16Le] {
            let error = refused(&form.encode(text)).await;
            assert_eq!(error, EncodingError::NoByteOrderMark, "{text}");
        }
    }
}

#[tokio::test]
async fn an_endless_declaration_is_refused() {
    let text = format!("<?xml version='1.0'{}", " ".repeat(2000));
    let expected = EncodingError::DeclarationLimit { limit: 1024 };
    assert_eq!(refused(text.as_bytes()).await, expected);
    let utf16 = Form::Utf16Le.encode(&text);
    assert_eq!(refused(&utf16).await, expected);
}

#[tokio::test]
async fn a_buffer_without_room_is_refused() {
    let mut source = source(b"<r/>", 1);
    assert_eq!(source.needed_room(), 32);
    let mut bytes = [0; 31];
    let result = poll_fn(|cx| source.poll_read(cx, &mut ReadBuf::new(&mut bytes))).await;
    assert!(matches!(result, Err(ReadError::Io(_))), "{result:?}");
}
