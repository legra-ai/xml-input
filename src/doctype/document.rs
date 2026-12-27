//! The entities and attributes that a document declares.

use std::borrow::Cow;
use std::collections::BTreeMap;

use super::CompletedTag;
use super::attribute_lists::AttributeLists;
use super::characters::{
    is_xml_character, normalize_line_ends, offset_before_normalizing, predefined_entity,
    push_attribute_text,
};
use super::cursor::Cursor;
use super::declarations::Declarations;
use super::error::{DoctypeError, InvalidDoctype};
use super::expansion::{Entity, Expansion, Replacement, character_reference};

/// What the document type declaration of a document says.
///
/// These are the general entities whose text is character data, possibly built
/// from references, and the attributes with a default or a type other than
/// `CDATA`. Nothing external is ever fetched, and parameter entities are not
/// read. An entity that cannot be used is an error only where the document
/// uses it. The [`Default`] is a document without a DOCTYPE.
///
/// Fixed limits bound chains of references, all replacement text together,
/// and what references and defaults add to the document.
#[derive(Default)]
pub struct Doctype {
    root: String,
    // bounded: total replacement text capped by `expansion::MAX_EXPANDED_BYTES`.
    pub(super) entities: BTreeMap<String, Entity>,
    attributes: AttributeLists,
    /// Whether an external subset or a parameter entity was not read, which
    /// may declare more.
    incomplete: bool,
    /// Bytes that references and defaults have added to the document so far.
    added: u64,
}

impl Doctype {
    /// What references may add to a document of any size.
    const FREE_BYTES: u64 = 8 * 1024 * 1024;

    /// What they may add besides, for each byte of the document. A reference
    /// to a namespace of 60 bytes adds about 10 for each of its own bytes, and
    /// it does not stand alone.
    const BYTES_PER_BYTE: u64 = 32;

    /// Reads what is between `<!DOCTYPE` and the `>` that ends it.
    /// `standalone` tells whether the XML declaration calls the document that.
    /// The time and the memory are linear in the length of `text`, besides
    /// the text of the entities, which has a limit.
    ///
    /// # Errors
    ///
    /// The declaration is not valid, or its entities exceed a limit.
    pub fn parse(text: &str, standalone: bool) -> Result<Self, InvalidDoctype> {
        let normalized = normalize_line_ends(text);
        Self::parse_normalized(&normalized, standalone).map_err(|(offset, error)| InvalidDoctype {
            offset: offset_before_normalizing(text, offset),
            error,
        })
    }

    fn parse_normalized(text: &str, standalone: bool) -> Result<Self, (usize, DoctypeError)> {
        if let Some((at, _)) = text.char_indices().find(|&(_, c)| !is_xml_character(c)) {
            return Err((at, DoctypeError::Syntax("invalid XML 1.0 character")));
        }
        let mut cursor = Cursor::new(text);
        let declarations = Declarations::parse(&mut cursor, standalone)
            .map_err(|error| (cursor.offset(), error))?;
        // The names and values are parts of the text.
        let place = |(part, error): (&str, DoctypeError)| {
            (part.as_ptr().addr() - text.as_ptr().addr(), error)
        };
        let mut doctype = Self {
            root: declarations.root.to_owned(),
            entities: Expansion::new(&declarations.entities)
                .expand_all()
                .map_err(place)?,
            incomplete: declarations.incomplete,
            ..Self::default()
        };
        doctype.attributes =
            AttributeLists::new(&declarations.attributes, &doctype).map_err(place)?;
        Ok(doctype)
    }

    /// The name of the document element; empty without a DOCTYPE.
    #[must_use]
    pub fn root(&self) -> &str {
        &self.root
    }

    /// Whether the document declares any entity. If not, there is no need
    /// for [`Self::check_values`].
    #[inline]
    #[must_use]
    pub fn has_entities(&self) -> bool {
        !self.entities.is_empty()
    }

    /// Whether the document declares any attribute that changes a start tag.
    /// If not, there is no need for [`Self::complete`].
    #[inline]
    #[must_use]
    pub fn has_attributes(&self) -> bool {
        !self.attributes.is_empty()
    }

    /// The error for a reference to an entity that is not declared.
    const fn undeclared(&self) -> DoctypeError {
        if self.incomplete {
            DoctypeError::ExternalSubset
        } else {
            DoctypeError::Syntax("undeclared XML entity")
        }
    }

    /// The text of a declared entity.
    fn declared(&self, name: &str) -> Result<&Replacement, DoctypeError> {
        match self.entities.get(name) {
            Some(Entity::Text(replacement)) => Ok(replacement),
            Some(Entity::Markup) => Err(DoctypeError::Unsupported(
                "XML entity with markup in its text",
            )),
            Some(Entity::External(name)) => Err(DoctypeError::ExternalEntity {
                name: name.to_string(),
            }),
            Some(Entity::Undeclared) | None => Err(self.undeclared()),
        }
    }

    /// The text of the reference `&name;` in the content of an element, which
    /// counts as added. It is text: a `<` or `&` in it is no markup.
    ///
    /// # Errors
    ///
    /// The document does not declare the entity, or not as text.
    pub fn expand(&mut self, name: &str) -> Result<&str, DoctypeError> {
        if let Some(replacement) = predefined_entity(name) {
            return Ok(replacement);
        }
        let added = Self::growth(name.len(), &self.declared(name)?.text);
        self.added += added as u64;
        Ok(&self.declared(name)?.text)
    }

    /// The start tag of the element `name` with the attributes that the
    /// DOCTYPE gives it, which count as added; `None` if it changes nothing.
    /// It takes the names and the values of the `attributes` as written, and
    /// looks at them only for an element with declared attributes.
    ///
    /// # Errors
    ///
    /// The tag would be longer than `limit`, or a value has a reference that
    /// cannot be used. An error in `attributes` is returned as it is.
    pub fn complete<'e, V: AsRef<str>, E: From<DoctypeError>>(
        &mut self,
        name: &str,
        attributes: impl IntoIterator<Item = Result<(&'e str, V), E>>,
        limit: usize,
    ) -> Result<Option<CompletedTag>, E> {
        if !self.has_attributes() {
            return Ok(None);
        }
        let completed = self.attributes.complete(name, attributes, self, limit)?;
        if let Some(tag) = &completed {
            self.added += tag.added as u64;
        }
        Ok(completed)
    }

    /// How many bytes longer `replacement` is than the reference to a name of
    /// `name` bytes.
    const fn growth(name: usize, replacement: &str) -> usize {
        replacement.len().saturating_sub(name + "&;".len())
    }

    /// Refuses a document that grows too much by its references and
    /// defaults: by 8 MiB, and 32 bytes for each byte of the document so far,
    /// which `read` tells. It is asked only when that can matter.
    ///
    /// # Errors
    ///
    /// The document has grown too much.
    #[inline]
    pub fn check_growth(&self, read: impl FnOnce() -> u64) -> Result<(), DoctypeError> {
        if self.added <= Self::FREE_BYTES {
            return Ok(());
        }
        let limit = Self::FREE_BYTES + read().saturating_mul(Self::BYTES_PER_BYTE);
        if self.added > limit {
            return Err(DoctypeError::ExpansionLimit {
                limit: usize::try_from(limit).unwrap_or(usize::MAX),
            });
        }
        Ok(())
    }

    /// The value of an attribute that is written as `raw` between its quotes:
    /// with the text of its references, and a space for each tab and line end
    /// (XML 1.0 section 3.3.3). It is not checked for invalid characters.
    ///
    /// # Errors
    ///
    /// A reference that is not valid or cannot be used.
    #[inline]
    pub fn normalize<'a>(&self, raw: &'a str) -> Result<Cow<'a, str>, DoctypeError> {
        if raw
            .bytes()
            .any(|b| matches!(b, b'&' | b'\t' | b'\r' | b'\n'))
        {
            self.normalized(raw).map(Cow::Owned)
        } else {
            Ok(Cow::Borrowed(raw))
        }
    }

    pub(super) fn normalized(&self, raw: &str) -> Result<String, DoctypeError> {
        let mut value = String::with_capacity(raw.len());
        let mut rest = raw;
        while let Some((before, after)) = rest.split_once('&') {
            push_attribute_text(&mut value, before);
            let (reference, tail) = after
                .split_once(';')
                .ok_or(DoctypeError::Syntax("unterminated XML entity reference"))?;
            if let Some(number) = reference.strip_prefix('#') {
                value.push(character_reference(number)?);
            } else if let Some(predefined) = predefined_entity(reference) {
                value.push_str(predefined);
            } else {
                value.push_str(self.declared(reference)?.attribute());
            }
            rest = tail;
        }
        push_attribute_text(&mut value, rest);
        Ok(value)
    }

    /// Refuses a start tag whose attribute values, as written, would expand
    /// to more than `limit` bytes, before any of them is expanded, and counts
    /// what their references add. It does not look at `values` if the
    /// document declares no entities.
    ///
    /// # Errors
    ///
    /// The values are too long. An error in `values` is returned as it is.
    pub fn check_values<V: AsRef<str>, E: From<DoctypeError>>(
        &mut self,
        values: impl IntoIterator<Item = Result<V, E>>,
        limit: usize,
    ) -> Result<(), E> {
        if !self.has_entities() {
            return Ok(());
        }
        let mut bytes = 0usize;
        let mut added = 0usize;
        for value in values {
            let value = value?;
            let more = self.added_bytes(value.as_ref());
            added = added.saturating_add(more);
            bytes = bytes
                .saturating_add(value.as_ref().len())
                .saturating_add(more);
            if bytes > limit {
                return Err(DoctypeError::TagLimit { limit }.into());
            }
        }
        self.added += added as u64;
        Ok(())
    }

    /// What the references to declared entities in `raw` add to it.
    #[must_use]
    pub fn added_bytes(&self, raw: &str) -> usize {
        let mut bytes = 0usize;
        for reference in raw.split('&').skip(1) {
            let Some((name, _)) = reference.split_once(';') else {
                continue;
            };
            if let Some(Entity::Text(replacement)) = self.entities.get(name) {
                bytes = bytes.saturating_add(Self::growth(name.len(), &replacement.text));
            }
        }
        bytes
    }
}
