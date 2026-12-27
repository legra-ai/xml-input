//! The attributes that a DOCTYPE declares for its elements.

use std::collections::{BTreeMap, BTreeSet};

use super::Doctype;
use super::characters::xml_space;
use super::cursor::Cursor;
use super::error::DoctypeError;
use super::expansion::MAX_EXPANDED_BYTES;

/// The first definition of each attribute of each element.
// bounded: declared in one DOCTYPE event, capped by the per-event input budget.
pub(super) type Definitions<'a> = BTreeMap<&'a str, BTreeMap<&'a str, Definition<'a>>>;

/// What a declaration says about one attribute.
pub(super) struct Definition<'a> {
    /// Whether the type is another than `CDATA`, so that spaces do not count.
    tokenized: bool,
    pub(super) default: Option<&'a str>,
}

impl<'a> Definition<'a> {
    /// Read the type and the default.
    pub(super) fn parse(cursor: &mut Cursor<'a>) -> Result<Self, DoctypeError> {
        let kind = cursor.until(|c| xml_space(c) || c == '(');
        let (tokenized, choice) = match kind {
            "CDATA" => (false, false),
            "ID" | "IDREF" | "IDREFS" | "ENTITY" | "ENTITIES" | "NMTOKEN" | "NMTOKENS" => {
                (true, false)
            }
            "NOTATION" => {
                cursor.separator()?;
                (true, true)
            }
            "" => (true, true),
            _ => return Err(DoctypeError::Syntax("invalid XML attribute type")),
        };
        if choice
            && (!cursor.take("(") || cursor.through(")")?.contains(['<', '>', '"', '\'', '%']))
        {
            return Err(DoctypeError::Syntax("invalid XML attribute type"));
        }
        cursor.separator()?;
        if cursor.take("#REQUIRED") || cursor.take("#IMPLIED") {
            return Ok(Self {
                tokenized,
                default: None,
            });
        }
        if cursor.take("#FIXED") {
            cursor.separator()?;
        }
        let default = cursor
            .literal()?
            .ok_or(DoctypeError::Syntax("invalid XML attribute default"))?;
        Ok(Self {
            tokenized,
            default: Some(default),
        })
    }

    /// Whether the definition changes what a document says.
    pub(super) const fn has_effect(&self) -> bool {
        self.tokenized || self.default.is_some()
    }
}

/// The definitions of one element that change its start tags.
#[derive(Default)]
struct AttributeList {
    /// Attributes whose spaces do not count.
    tokenized: BTreeSet<String>,
    /// Attributes to add, each as it is written in a tag.
    defaults: BTreeMap<String, String>,
}

/// The definitions that change start tags, for each element.
#[derive(Default)]
pub(super) struct AttributeLists {
    // bounded: defaults capped by `MAX_EXPANDED_BYTES`, names by the DOCTYPE event.
    elements: BTreeMap<String, AttributeList>,
}

impl AttributeLists {
    #[inline]
    pub(super) fn is_empty(&self) -> bool {
        self.elements.is_empty()
    }

    /// Prepare `definitions`, whose values may refer to `entities`. An error
    /// comes with the default value in which it is.
    pub(super) fn new<'a>(
        definitions: &Definitions<'a>,
        entities: &Doctype,
    ) -> Result<Self, (&'a str, DoctypeError)> {
        let mut lists = Self::default();
        let mut bytes = 0usize;
        for (&element, attributes) in definitions {
            let mut list = AttributeList::default();
            for (&name, definition) in attributes {
                if definition.tokenized {
                    list.tokenized.insert(name.to_owned());
                }
                let Some(value) = definition.default else {
                    continue;
                };
                bytes = bytes
                    .saturating_add(value.len())
                    .saturating_add(entities.added_bytes(value));
                if bytes > MAX_EXPANDED_BYTES {
                    let limit = MAX_EXPANDED_BYTES;
                    return Err((value, DoctypeError::ExpansionLimit { limit }));
                }
                let mut attribute = String::new();
                let value = entities.normalized(value).map_err(|error| (value, error))?;
                write(&mut attribute, name, &value, definition.tokenized);
                list.defaults.insert(name.to_owned(), attribute);
            }
            if !(list.tokenized.is_empty() && list.defaults.is_empty()) {
                lists.elements.insert(element.to_owned(), list);
            }
        }
        Ok(lists)
    }

    /// The tag as the definitions complete it; `None` if they do not change
    /// it.
    pub(super) fn complete<'e, V: AsRef<str>, E: From<DoctypeError>>(
        &self,
        name: &str,
        attributes: impl IntoIterator<Item = Result<(&'e str, V), E>>,
        entities: &Doctype,
        limit: usize,
    ) -> Result<Option<CompletedTag>, E> {
        let Some(list) = self.elements.get(name) else {
            return Ok(None);
        };
        let too_long = || Err(DoctypeError::TagLimit { limit }.into());
        let mut content = name.to_owned();
        let mut added = 0usize;
        // bounded: the attributes of one start tag, which the caller holds.
        let mut present = BTreeSet::new();
        for attribute in attributes {
            let (key, value) = attribute?;
            let value = value.as_ref();
            if list.tokenized.contains(key) {
                let more = entities.added_bytes(value);
                added = added.saturating_add(more);
                let len = content.len().saturating_add(value.len());
                if len.saturating_add(more) > limit {
                    return too_long();
                }
                write(&mut content, key, &entities.normalized(value)?, true);
            } else {
                content.push(' ');
                content.push_str(key);
                content.push_str("=\"");
                content.push_str(&value.replace('"', "&quot;"));
                content.push('"');
            }
            present.insert(key);
        }
        for (name, attribute) in &list.defaults {
            if present.contains(name.as_str()) {
                continue;
            }
            added = added.saturating_add(attribute.len());
            if content.len() + attribute.len() > limit {
                return too_long();
            }
            content.push_str(attribute);
        }
        Ok(Some(CompletedTag { content, added }))
    }
}

/// A start tag with the attributes that the DOCTYPE gives it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompletedTag {
    /// What is between `<` and `>`: the name of the element, and all its
    /// attributes as they can be written in a document.
    pub content: String,
    /// How many bytes the DOCTYPE added.
    pub added: usize,
}

/// Append an attribute with its normalized value. In a tokenized one, the
/// spaces at both ends and the repeated ones do not count.
fn write(tag: &mut String, name: &str, value: &str, tokenized: bool) {
    tag.push(' ');
    tag.push_str(name);
    tag.push_str("=\"");
    if tokenized {
        for (index, token) in value
            .split(' ')
            .filter(|token| !token.is_empty())
            .enumerate()
        {
            if index > 0 {
                tag.push(' ');
            }
            escape(tag, token);
        }
    } else {
        escape(tag, value);
    }
    tag.push('"');
}

fn escape(tag: &mut String, value: &str) {
    for c in value.chars() {
        match c {
            '&' => tag.push_str("&amp;"),
            '<' => tag.push_str("&lt;"),
            '"' => tag.push_str("&quot;"),
            '\t' => tag.push_str("&#9;"),
            '\n' => tag.push_str("&#10;"),
            '\r' => tag.push_str("&#13;"),
            c => tag.push(c),
        }
    }
}
