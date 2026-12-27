//! Documents whose characters cannot be read.

mod common;

use std::future::poll_fn;
use std::io::ErrorKind;
use std::pin::Pin;
use std::task::{Context, Poll};

use common::{Form, SIZES, known, read, source};
use tokio::io::{AsyncRead, ReadBuf};
use xml_input::{EncodingError, ReadError, Utf8Source};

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
        if bytes.contains(&0xFE) {
            // The byte order mark outranks the caller.
            for (size, room) in SIZES {
                let source = source(bytes, size).with_encoding(known("US-ASCII"));
                assert_eq!(read(source, room).await.error.as_ref(), Some(&expected));
            }
        }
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

/// A source that fails before every read, so that each has to be repeated.
struct Failing<R>(R, bool);

impl<R: AsyncRead + Unpin> AsyncRead for Failing<R> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        self.1 = !self.1;
        if self.1 {
            return Poll::Ready(Err(ErrorKind::ConnectionReset.into()));
        }
        Pin::new(&mut self.0).poll_read(cx, buffer)
    }
}

/// A failure of the source changes nothing, so the call can be repeated.
#[tokio::test]
async fn a_failed_read_can_be_repeated() {
    for (form, name) in [
        (Form::Utf8, "UTF-8"),
        (Form::Latin1, "ISO-8859-1"),
        (Form::Utf16Le, "UTF-16LE"),
    ] {
        let text = declared(name);
        let bytes = form.encode(&text);
        for size in [1, 7, usize::MAX] {
            let source = Failing(Slices(&bytes, size), false);
            let mut source = Utf8Source::new(source, u64::MAX);
            let (mut all, mut failures) = (Vec::new(), 0);
            let mut room = [0; 64];
            loop {
                let mut buffer = ReadBuf::new(&mut room);
                match poll_fn(|cx| source.poll_read(cx, &mut buffer)).await {
                    Ok(()) if buffer.filled().is_empty() => break,
                    Ok(()) => all.extend_from_slice(buffer.filled()),
                    Err(ReadError::Io(error)) => {
                        assert_eq!(error.kind(), ErrorKind::ConnectionReset);
                        assert!(buffer.filled().is_empty());
                        failures += 1;
                    }
                    Err(error) => panic!("{error}"),
                }
            }
            assert_eq!(str::from_utf8(&all), Ok(&*text));
            assert!(failures > 1);
        }
    }
}

/// So many bytes of a document a time.
struct Slices<'a>(&'a [u8], usize);

impl AsyncRead for Slices<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let len = self.0.len().min(self.1).min(buffer.remaining());
        let (now, later) = self.0.split_at(len);
        buffer.put_slice(now);
        self.0 = later;
        Poll::Ready(Ok(()))
    }
}
