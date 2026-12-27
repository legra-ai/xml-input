#![doc = include_str!("../README.md")]

mod doctype;
mod encoding;
mod source;

pub use doctype::{CompletedTag, Doctype, DoctypeError, InvalidDoctype};
pub use encoding::{CharacterEncoding, EncodingError};
pub use source::{ReadError, Utf8Source};
