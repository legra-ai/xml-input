//! Document type declarations.

mod attribute_lists;
mod characters;
mod cursor;
mod declarations;
mod document;
mod error;
mod expansion;

pub use self::attribute_lists::CompletedTag;
pub use self::document::Doctype;
pub use self::error::{DoctypeError, InvalidDoctype};

#[cfg(test)]
mod tests;
