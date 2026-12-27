//! Reads the pieces of a document type declaration.

use iri_namespace::LocalGrammar;

use super::characters::xml_space;
use super::error::DoctypeError;

/// The part of a document type declaration that is not read yet.
pub(super) struct Cursor<'a> {
    text: &'a str,
    rest: &'a str,
}

impl<'a> Cursor<'a> {
    pub(super) const fn new(text: &'a str) -> Self {
        Self { text, rest: text }
    }

    /// The offset of the part that is not read yet.
    pub(super) const fn offset(&self) -> usize {
        self.text.len() - self.rest.len()
    }

    pub(super) const fn is_empty(&self) -> bool {
        self.rest.is_empty()
    }

    /// Pass `token`, if it is next.
    pub(super) fn take(&mut self, token: &str) -> bool {
        let rest = self.rest.strip_prefix(token);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    /// Pass white space and tell whether there was any.
    pub(super) fn space(&mut self) -> bool {
        let rest = self.rest.trim_start_matches(xml_space);
        let passed = rest.len() < self.rest.len();
        self.rest = rest;
        passed
    }

    /// Pass the white space that has to be here.
    pub(super) fn separator(&mut self) -> Result<(), DoctypeError> {
        if self.space() {
            return Ok(());
        }
        Err(DoctypeError::Syntax("expected white space in the DOCTYPE"))
    }

    /// The text before the first character that `ends` accepts.
    pub(super) fn until(&mut self, ends: impl Fn(char) -> bool) -> &'a str {
        let (text, rest) = self
            .rest
            .split_at(self.rest.find(ends).unwrap_or(self.rest.len()));
        self.rest = rest;
        text
    }

    /// The text before `delimiter`, which is passed too.
    pub(super) fn through(&mut self, delimiter: &str) -> Result<&'a str, DoctypeError> {
        let (text, rest) = self.rest.split_once(delimiter).ok_or(DoctypeError::Syntax(
            "unterminated declaration in the DOCTYPE",
        ))?;
        self.rest = rest;
        Ok(text)
    }

    /// The name of an entity, a notation or the target of an instruction,
    /// which the namespace recommendation gives no colon.
    pub(super) fn name(&mut self) -> Result<&'a str, DoctypeError> {
        let name = self.until(|c| xml_space(c) || matches!(c, ';' | '>' | '"' | '\'' | '?'));
        if LocalGrammar::NcName.validate(name).is_err() {
            return Err(DoctypeError::Syntax("invalid name in the DOCTYPE"));
        }
        Ok(name)
    }

    /// The text of a literal, if one is next.
    pub(super) fn literal(&mut self) -> Result<Option<&'a str>, DoctypeError> {
        for quote in ["\"", "'"] {
            if self.take(quote) {
                return self.through(quote).map(Some);
            }
        }
        Ok(None)
    }

    /// Pass the end of a declaration.
    pub(super) fn end(&mut self) -> Result<(), DoctypeError> {
        self.space();
        if self.take(">") {
            return Ok(());
        }
        Err(DoctypeError::Syntax(
            "unexpected end of a declaration in the DOCTYPE",
        ))
    }

    /// Pass `SYSTEM "..."` or `PUBLIC "..." "..."` and tell whether there was
    /// one. What it names is never fetched.
    pub(super) fn external_id(&mut self) -> Result<bool, DoctypeError> {
        let literals = if self.take("SYSTEM") {
            1
        } else if self.take("PUBLIC") {
            2
        } else {
            return Ok(false);
        };
        for _ in 0..literals {
            self.separator()?;
            self.literal()?.ok_or(DoctypeError::Syntax(
                "expected a quoted identifier in the DOCTYPE",
            ))?;
        }
        Ok(true)
    }
}
