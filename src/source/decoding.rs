//! A document that is not in UTF-8, decoded in the buffer of the caller.

use std::num::NonZeroU64;

use crate::EncodingError;
use crate::encoding::{CharacterEncoding, Declaration, Decoded, Decoder, Signature, Stop};

pub(super) struct Decoding {
    decoder: Decoder,
    /// Bytes for whose text the caller's buffer had no room yet.
    // bounded: what one read of the caller's buffer had after the XML
    // declaration, or a part of a later one.
    rest: Vec<u8>,
    /// How many of them are decoded.
    taken: usize,
    /// The offset in the document of the next byte to decode.
    offset: u64,
    /// The line of that byte.
    line: NonZeroU64,
    /// What the first bytes told and the start of the text, until the XML
    /// declaration is known to agree.
    // bounded: `Declaration::of` refuses a longer declaration.
    declaration: Option<(Signature, Vec<u8>)>,
    /// Whether the decoder has seen the end of the document.
    finished: bool,
    /// Why there is no more text.
    failure: Option<EncodingError>,
}

impl Decoding {
    /// Decodes a document that starts with `bytes`. If `checked`, the XML
    /// declaration has to agree with that signature.
    pub(super) fn from_start(decoder: Decoder, bytes: Vec<u8>, checked: Option<Signature>) -> Self {
        Self {
            decoder,
            rest: bytes,
            taken: 0,
            offset: 0,
            line: NonZeroU64::MIN,
            declaration: checked.map(|signature| (signature, Vec::new())),
            finished: false,
            failure: None,
        }
    }

    /// Decodes what follows `declaration`, of which `bytes` are there.
    pub(super) fn after(declaration: &[u8], decoder: Decoder, bytes: Vec<u8>) -> Self {
        Self {
            offset: declaration.len() as u64,
            line: NonZeroU64::MIN.saturating_add(Self::line_feeds(declaration)),
            ..Self::from_start(decoder, bytes, None)
        }
    }

    pub(super) const fn encoding(&self) -> CharacterEncoding {
        self.decoder.encoding()
    }

    pub(super) fn source_len(&self, text: &[u8]) -> u64 {
        self.decoder.source_len(text)
    }

    /// Whether there are bytes to decode without a read.
    pub(super) const fn is_waiting(&self) -> bool {
        !self.rest.is_empty()
    }

    /// Whether there is nothing more to read.
    pub(super) const fn is_done(&self) -> bool {
        self.finished || self.failure.is_some()
    }

    /// Why there is no more text, once all before it has been given.
    pub(super) const fn failure(&self) -> Option<&EncodingError> {
        self.failure.as_ref()
    }

    /// Where in a buffer of `room` bytes to read the next ones, so that there
    /// is room before them for their text.
    pub(super) const fn block_start(&self, room: usize) -> usize {
        room - self.decoder.fitting(room - Decoder::MIN_TEXT)
    }

    /// Decodes the bytes that wait, or else the `read` bytes from
    /// [`Self::block_start`] of `room` on, into the start of `room`. Returns
    /// the length of the text. The document ends there if `ended`.
    pub(super) fn decode(
        &mut self,
        room: &mut [u8],
        read: usize,
        ended: bool,
    ) -> Result<usize, EncodingError> {
        if self.is_done() {
            return self.failure.clone().map_or(Ok(0), Err);
        }
        let decoded = if self.is_waiting() {
            let decoded = self.decoder.decode(&self.rest[self.taken..], room, false);
            self.taken += decoded.read;
            if self.taken == self.rest.len() {
                self.forget_rest(room.len());
            }
            decoded
        } else {
            let (text, block) = room.split_at_mut(self.block_start(room.len()));
            let decoded = self.decoder.decode(&block[..read], text, ended);
            self.rest.extend_from_slice(&block[decoded.read..read]);
            self.finished = ended && decoded.stop == Stop::SourceEmpty;
            decoded
        };
        let text = &room[..decoded.written];
        self.count(decoded, text);
        if let Err(error) = self.check_declaration(text) {
            self.failure = Some(error.clone());
            return Err(error);
        }
        match &self.failure {
            Some(failure) if text.is_empty() => Err(failure.clone()),
            _ => Ok(text.len()),
        }
    }

    /// Keeps the allocation only while it is small beside the caller's.
    fn forget_rest(&mut self, room: usize) {
        self.taken = 0;
        self.rest.clear();
        self.rest.shrink_to(room / 8);
    }

    /// Goes on behind what was decoded to `text`.
    fn count(&mut self, decoded: Decoded, text: &[u8]) {
        self.offset += decoded.read as u64;
        self.line = self.line.saturating_add(Self::line_feeds(text));
        if let Stop::Malformed { back } = decoded.stop {
            self.failure = Some(EncodingError::Malformed {
                encoding: self.decoder.encoding(),
                byte_offset: self.offset - back as u64,
                line: self.line,
            });
        }
    }

    fn line_feeds(text: &[u8]) -> u64 {
        memchr::memchr_iter(b'\n', text).count() as u64
    }

    /// Checks the name in the XML declaration once that is there.
    fn check_declaration(&mut self, new: &[u8]) -> Result<(), EncodingError> {
        let ended = self.is_done();
        let Some((signature, text)) = &mut self.declaration else {
            return Ok(());
        };
        text.extend_from_slice(new);
        let name = match Declaration::of(text)? {
            Declaration::Incomplete if !ended => return Ok(()),
            Declaration::Incomplete | Declaration::Absent => None,
            Declaration::Present { name, .. } => name,
        };
        signature.declared(name)?;
        self.declaration = None;
        Ok(())
    }
}
