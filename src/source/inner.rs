//! The source behind a [`Utf8Source`].

use super::Utf8Source;

impl<R> Utf8Source<R> {
    /// The source, for what it can tell about itself. What is read from it
    /// here is missing in the document.
    pub const fn get_ref(&self) -> &R {
        &self.source
    }

    /// The source, wherever reading was.
    pub fn into_inner(self) -> R {
        self.source
    }
}
