//! The text of an XML document in UTF-8, whatever encoding it is in.

mod decoding;
mod error;

use std::pin::Pin;
use std::task::{Context, Poll, ready};

use tokio::io::{AsyncRead, ReadBuf};

use self::decoding::Decoding;
pub use self::error::ReadError;
use crate::EncodingError;
use crate::encoding::{CharacterEncoding, Declaration, Signature};

/// Reads an XML document as UTF-8.
///
/// It finds the encoding by itself: that of the byte order mark, else the one
/// that the caller gives, else the one that the XML declaration names, else
/// UTF-8 (RFC 7303, section 3). The text starts with U+FEFF if the document
/// starts with a byte order mark. An XML declaration keeps its words, so a
/// parser behind this one ignores the encoding that it names.
///
/// The bytes of a document in UTF-8 go straight from the source into the
/// caller's buffer. They are *not* checked: that is left to the parser, which
/// has to look at them anyway. Another document is decoded in the caller's
/// buffer, so this holds no text itself, only what its first block had after
/// the XML declaration.
///
/// Every call asks the source for one block at most, unless that has no whole
/// character, so a caller that stops calling stops the source.
pub struct Utf8Source<R> {
    source: R,
    /// Bytes the source may still deliver.
    unread: u64,
    /// Bytes the source has delivered.
    read: u64,
    ended: bool,
    given: Option<CharacterEncoding>,
    state: State,
}

enum State {
    /// Reads the first bytes, of which these are there.
    Signature {
        head: [u8; Signature::LEN],
        len: usize,
    },
    /// Gives a document whose ASCII characters are single bytes, up to the
    /// end of its XML declaration, of which this is there.
    // bounded: `Declaration::of` refuses a longer declaration.
    Declaration(Signature, Vec<u8>),
    Utf8,
    Decoding(Box<Decoding>),
    /// The start of the document tells that it cannot be read: its XML
    /// declaration behind this signature, or else its first bytes.
    Failed(EncodingError, Option<Signature>),
}

impl<R> Utf8Source<R> {
    /// The room that a read needs unless the document is known to be in
    /// UTF-8. A character is then never divided over two reads.
    pub const MIN_ROOM: usize = 32;

    /// Reads at most `limit` bytes from `source`; the document seems to end
    /// there. To notice a document that is too long, allow one byte more and
    /// look at [`Self::bytes_read`].
    ///
    /// `source` gives the bytes of the document as they were stored or sent.
    /// Text that is already decoded still declares its old encoding and would
    /// be decoded a second time, without an error: with
    /// `encoding="ISO-8859-1"`, `é` becomes `Ã©`. For such text, use
    /// [`Self::with_encoding`] with [`CharacterEncoding::UTF_8`].
    pub const fn new(source: R, limit: u64) -> Self {
        Self {
            source,
            unread: limit,
            read: 0,
            ended: false,
            given: None,
            state: State::Signature {
                head: [0; Signature::LEN],
                len: 0,
            },
        }
    }

    /// Read a document of which the caller knows the encoding, such as from
    /// an HTTP `Content-Type`. Only a byte order mark outranks it; the XML
    /// declaration is not looked at.
    #[must_use]
    pub const fn with_encoding(mut self, encoding: CharacterEncoding) -> Self {
        self.given = Some(encoding);
        self
    }

    /// How many bytes the source has delivered, before decoding.
    pub const fn bytes_read(&self) -> u64 {
        self.read
    }

    /// The encoding in which the document is read, whatever its XML
    /// declaration says.
    ///
    /// `None` until it is known. A byte order mark, the first bytes of UTF-16
    /// and an encoding from the caller tell it with the first text; otherwise
    /// it is known once the XML declaration has ended, or its absence shows.
    /// Text in ASCII may have been given before that. From then on it stays
    /// the same, and at the end of a document it is always known.
    ///
    /// UTF-16 has its byte order: `UTF-16BE` or `UTF-16LE`, never `UTF-16`.
    ///
    /// After an [`EncodingError`] it is the encoding that was known by then.
    /// That is `None` for an unknown name in the XML declaration, unless a
    /// byte order mark or the first bytes of UTF-16 told the encoding.
    pub fn encoding(&self) -> Option<CharacterEncoding> {
        match &self.state {
            State::Signature { .. } | State::Failed(_, None) => None,
            State::Declaration(signature, _) | State::Failed(_, Some(signature)) => {
                signature.encoding()
            }
            State::Utf8 => Some(CharacterEncoding::UTF_8),
            State::Decoding(decoding) => Some(decoding.encoding()),
        }
    }

    /// The name in the XML declaration, as it is written, for which the
    /// document was refused: it is unknown, or the first bytes contradict it.
    ///
    /// No text shows this declaration, and [`EncodingError::Unsupported`]
    /// does not tell whether the name was written or the first bytes show it.
    pub fn refused_name(&self) -> Option<&str> {
        match &self.state {
            State::Failed(error, Some(_)) => error.declared(),
            State::Decoding(decoding) => decoding.failure()?.declared(),
            _ => None,
        }
    }

    /// How many bytes of the document gave `text`, a part of what was read
    /// from here, for the places in error messages.
    ///
    /// It is exact, except in GB2312, GBK, GB18030 and EUC-JP: there every
    /// character outside ASCII counts as two bytes, or as four beyond
    /// U+FFFF, while a few rare ones take one, three or four. A character
    /// that `text` has only a part of may count wrong too.
    #[inline]
    pub fn source_len(&self, text: &[u8]) -> u64 {
        match &self.state {
            State::Decoding(decoding) => decoding.source_len(text),
            _ => text.len() as u64,
        }
    }

    /// How much room the next read needs: one byte in a document that is
    /// known to be in UTF-8, and before that or in another encoding [`Self::MIN_ROOM`].
    #[inline]
    pub const fn needed_room(&self) -> usize {
        if matches!(self.state, State::Utf8) {
            1
        } else {
            Self::MIN_ROOM
        }
    }

    /// The source, wherever reading was.
    pub fn into_inner(self) -> R {
        self.source
    }
}

impl<R: AsyncRead + Unpin> Utf8Source<R> {
    /// Reads more text into `buffer`. Nothing new in a buffer that had room
    /// is the end of the document. A pending call can be repeated, also with
    /// another buffer, and nothing is lost when it is not.
    ///
    /// Bytes that are wrong in the encoding are an error once the text before
    /// them has been given. That does not hold for UTF-8, which the caller
    /// checks.
    ///
    /// # Errors
    ///
    /// The source fails, or the document is in no encoding that can be read.
    /// `buffer` has less room than [`Self::needed_room`].
    ///
    /// `buffer` then has nothing new. A [`ReadError::Encoding`] is final:
    /// every later call returns the same one. After a [`ReadError::Io`] the
    /// call can be repeated, and nothing is lost if the source can go on.
    #[inline]
    pub fn poll_read(
        &mut self,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<Result<(), ReadError>> {
        if matches!(self.state, State::Utf8) {
            return self.poll_source(cx, buffer).map_err(ReadError::Io);
        }
        let start = buffer.filled().len();
        let result = self.poll_begin_or_decode(cx, buffer);
        if let Poll::Ready(Err(error)) = &result {
            buffer.set_filled(start);
            if let ReadError::Encoding(error) = error {
                match self.state {
                    State::Declaration(signature, _) => {
                        self.state = State::Failed(error.clone(), Some(signature));
                    }
                    State::Signature { .. } => {
                        self.state = State::Failed(error.clone(), None);
                    }
                    // One that shows while decoding is kept there, where the
                    // text before it can still be measured.
                    State::Utf8 | State::Decoding(_) | State::Failed(..) => {}
                }
            }
        }
        result
    }

    /// Reads bytes into `buffer` within the limit.
    fn poll_source(
        &mut self,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let start = buffer.filled().len();
        let room = buffer.remaining();
        match usize::try_from(self.unread) {
            Ok(unread) if unread < room => {
                let mut part = ReadBuf::new(buffer.initialize_unfilled_to(unread));
                if unread > 0 {
                    ready!(Pin::new(&mut self.source).poll_read(cx, &mut part))?;
                }
                let count = part.filled().len();
                buffer.advance(count);
            }
            _ => ready!(Pin::new(&mut self.source).poll_read(cx, buffer))?,
        }
        let count = buffer.filled().len() - start;
        self.ended = count == 0;
        self.read += count as u64;
        self.unread -= count as u64;
        Poll::Ready(Ok(()))
    }

    #[inline(never)]
    fn poll_begin_or_decode(
        &mut self,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<Result<(), ReadError>> {
        let failure = match &self.state {
            State::Failed(error, _) => Some(error),
            State::Decoding(decoding) => decoding.failure(),
            _ => None,
        };
        // The text before a wrong byte was given by an earlier call.
        if let Some(error) = failure {
            return Poll::Ready(Err(error.clone().into()));
        }
        if buffer.remaining() < Self::MIN_ROOM {
            return Poll::Ready(Err(ReadError::small_buffer()));
        }
        let start = buffer.filled().len();
        if let State::Signature { .. } = self.state {
            ready!(self.poll_signature(cx, buffer))?;
        } else if let State::Declaration(..) = self.state {
            ready!(self.poll_source(cx, buffer))?;
        }
        if let State::Declaration(..) = self.state {
            self.declared(buffer, start)?;
        }
        if buffer.filled().len() > start {
            return Poll::Ready(Ok(()));
        }
        self.poll_decode(cx, buffer)
    }

    /// Reads until the first bytes tell the family of the encoding, and
    /// leaves them in `buffer` if they are text.
    fn poll_signature(
        &mut self,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<Result<(), ReadError>> {
        let start = buffer.filled().len();
        while let State::Signature { head, len } = self.state {
            buffer.put_slice(&head[..len]);
            let read = self.poll_source(cx, buffer);
            if !matches!(read, Poll::Ready(Ok(()))) {
                buffer.set_filled(start);
                return read.map_err(ReadError::Io);
            }
            let bytes = &buffer.filled()[start..];
            if bytes.len() < Signature::LEN && !self.ended {
                let len = bytes.len();
                let mut head = [0; Signature::LEN];
                head[..len].copy_from_slice(bytes);
                self.state = State::Signature { head, len };
                buffer.set_filled(start);
                continue;
            }
            let signature = match self.given {
                Some(given) => given.start(bytes)?,
                None => Signature::of(bytes)?,
            };
            if let Some(decoder) = signature.decoder() {
                let checked = self.given.is_none().then_some(signature);
                self.state = State::Decoding(Box::new(Decoding::from_start(
                    decoder,
                    bytes.to_vec(),
                    checked,
                )));
                buffer.set_filled(start);
            } else if self.given.is_some() {
                self.state = State::Utf8;
            } else {
                self.state = State::Declaration(signature, Vec::new());
            }
        }
        Poll::Ready(Ok(()))
    }

    /// Looks for the end of the XML declaration in the new text of `buffer`,
    /// from `start`, and takes back what follows it in another encoding.
    fn declared(&mut self, buffer: &mut ReadBuf<'_>, start: usize) -> Result<(), ReadError> {
        let State::Declaration(signature, before) = &mut self.state else {
            return Ok(());
        };
        let new = &buffer.filled()[start..];
        let earlier = before.len();
        // Usually the first read has all of it, and nothing is copied.
        let text = if earlier == 0 {
            new
        } else {
            before.extend_from_slice(new);
            before.as_slice()
        };
        self.state = match Declaration::of(text)? {
            Declaration::Incomplete if self.ended => State::Utf8,
            Declaration::Incomplete => {
                if earlier == 0 {
                    *before = new.to_vec();
                }
                return Ok(());
            }
            Declaration::Absent => State::Utf8,
            Declaration::Present { len, name } => match signature.declared(name)? {
                None => State::Utf8,
                Some(decoder) => {
                    let end = start + len - earlier;
                    let rest = buffer.filled()[end..].to_vec();
                    let decoding = Decoding::after(&text[..len], decoder, rest);
                    buffer.set_filled(end);
                    State::Decoding(Box::new(decoding))
                }
            },
        };
        Ok(())
    }

    fn poll_decode(
        &mut self,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<Result<(), ReadError>> {
        // The source cannot be borrowed while the state is.
        let State::Decoding(mut decoding) = std::mem::replace(&mut self.state, State::Utf8) else {
            return Poll::Ready(Ok(()));
        };
        let result = loop {
            let room = buffer.initialize_unfilled();
            let read = if decoding.is_waiting() || decoding.is_done() {
                0
            } else {
                // The bytes go to the end of the room, their text before them.
                let start = decoding.block_start(room.len());
                let mut block = ReadBuf::new(&mut room[start..]);
                match self.poll_source(cx, &mut block) {
                    Poll::Pending => break Poll::Pending,
                    Poll::Ready(Err(error)) => break Poll::Ready(Err(error.into())),
                    Poll::Ready(Ok(())) => block.filled().len(),
                }
            };
            match decoding.decode(room, read, self.ended) {
                Ok(0) if !decoding.is_done() => {}
                Ok(written) => {
                    buffer.advance(written);
                    break Poll::Ready(Ok(()));
                }
                Err(error) => break Poll::Ready(Err(error.into())),
            }
        };
        self.state = State::Decoding(decoding);
        result
    }
}
