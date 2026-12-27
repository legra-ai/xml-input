//! The character encodings of XML documents: which one a document is in, by
//! its first bytes and its XML declaration (XML 1.0, section 4.3.3 and
//! appendix F), and the decoder of each.

mod declaration;
mod decoder;
mod error;
mod known;
mod label;
mod signature;

pub(crate) use self::declaration::Declaration;
pub(crate) use self::decoder::{Decoded, Decoder, Stop};
pub use self::error::EncodingError;
pub use self::known::CharacterEncoding;
pub(crate) use self::signature::Signature;

#[cfg(test)]
mod tests;
