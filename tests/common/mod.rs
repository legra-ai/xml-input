//! Documents in any encoding, read in pieces of any size.

#![allow(dead_code)]

use std::future::poll_fn;
use std::pin::Pin;
use std::task::{Context, Poll};

use encoding_rs::Encoding;
use tokio::io::{AsyncRead, ReadBuf};
use xml_input::{CharacterEncoding, EncodingError, ReadError, Utf8Source};

/// Delivers so many bytes a time, and is not ready every other time.
pub struct Pieces<'a> {
    bytes: &'a [u8],
    size: usize,
    waits: bool,
}

impl<'a> Pieces<'a> {
    pub fn new(bytes: &'a [u8], size: usize) -> Self {
        Self {
            bytes,
            size,
            waits: false,
        }
    }
}

impl AsyncRead for Pieces<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        self.waits = !self.waits;
        if self.waits {
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        let len = self.bytes.len().min(self.size).min(buffer.remaining());
        let (now, later) = self.bytes.split_at(len);
        buffer.put_slice(now);
        self.bytes = later;
        Poll::Ready(Ok(()))
    }
}

/// How a test writes a document.
#[derive(Clone, Copy, Debug)]
pub enum Form {
    Utf8,
    Latin1,
    Utf16Be,
    Utf16Le,
    Table(&'static Encoding),
}

impl Form {
    pub fn named(name: &str) -> Self {
        Self::Table(Encoding::for_label(name.as_bytes()).unwrap())
    }

    pub fn encode(self, text: &str) -> Vec<u8> {
        match self {
            Self::Utf8 => text.into(),
            Self::Latin1 => text.chars().map(|c| u8::try_from(c).unwrap()).collect(),
            Self::Utf16Be => text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
            Self::Utf16Le => text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
            Self::Table(encoding) => {
                let (bytes, _, unmappable) = encoding.encode(text);
                assert!(!unmappable, "{text}");
                bytes.into_owned()
            }
        }
    }
}

/// What a source gives until it ends or fails.
pub struct Outcome {
    pub text: Vec<u8>,
    /// The offset in the document of the end of each part of the text.
    pub places: Vec<(usize, u64)>,
    pub error: Option<EncodingError>,
    pub bytes_read: u64,
    pub encoding: Option<CharacterEncoding>,
    pub refused_name: Option<String>,
}

/// Reads all of a source, `room` bytes a time.
pub async fn read(mut source: Utf8Source<Pieces<'_>>, room: usize) -> Outcome {
    let mut outcome = Outcome {
        text: Vec::new(),
        places: Vec::new(),
        error: None,
        bytes_read: 0,
        encoding: None,
        refused_name: None,
    };
    let mut offset = 0;
    let mut bytes = vec![0; room];
    loop {
        let mut buffer = ReadBuf::new(&mut bytes);
        let result = poll_fn(|cx| source.poll_read(cx, &mut buffer)).await;
        let part = buffer.filled();
        match result {
            Ok(()) if part.is_empty() => break,
            Ok(()) => {
                offset += source.source_len(part);
                outcome.text.extend_from_slice(part);
                outcome.places.push((outcome.text.len(), offset));
            }
            Err(ReadError::Encoding(error)) => {
                assert!(part.is_empty(), "text with {error:?}");
                stays(&mut source, &error, room).await;
                outcome.error = Some(error);
                break;
            }
            Err(ReadError::Io(error)) => panic!("{error}"),
        }
    }
    outcome.bytes_read = source.bytes_read();
    outcome.encoding = source.encoding();
    outcome.refused_name = source.refused_name().map(Into::into);
    outcome
}

/// Every later call must fail like the one that failed first, with any room.
async fn stays(source: &mut Utf8Source<Pieces<'_>>, expected: &EncodingError, room: usize) {
    let read = source.bytes_read();
    for room in [room, 4096, 1] {
        let mut bytes = vec![0; room];
        let mut buffer = ReadBuf::new(&mut bytes);
        let result = poll_fn(|cx| source.poll_read(cx, &mut buffer)).await;
        assert!(
            matches!(&result, Err(ReadError::Encoding(error)) if error == expected),
            "{result:?} after {expected:?}"
        );
        assert!(buffer.filled().is_empty(), "text after {expected:?}");
    }
    assert_eq!(source.bytes_read(), read);
}

/// The sizes of the pieces that sources deliver and of buffers.
pub const SIZES: [(usize, usize); 8] = [
    (1, 32),
    (1, 4096),
    (2, 33),
    (3, 47),
    (7, 100),
    (1000, 512),
    (usize::MAX, 32),
    (usize::MAX, 4096),
];

pub fn source(bytes: &[u8], size: usize) -> Utf8Source<Pieces<'_>> {
    Utf8Source::new(Pieces::new(bytes, size), u64::MAX)
}

pub fn known(name: &str) -> CharacterEncoding {
    name.parse().unwrap()
}
