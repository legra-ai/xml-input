//! Characters that a declaration may have, and its line ends.

use std::borrow::Cow;

/// White space as XML 1.0 defines it.
pub(super) const fn xml_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

/// Whether XML 1.0 allows `c` in a document.
pub(super) const fn is_xml_character(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r') || (c >= ' ' && !matches!(c, '\u{FFFE}' | '\u{FFFF}'))
}

/// `text` with a line feed for each line end (XML 1.0 section 2.11).
pub(super) fn normalize_line_ends(text: &str) -> Cow<'_, str> {
    if text.contains('\r') {
        Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(text)
    }
}

/// The offset in `text` of what is at `offset` in its normalized form.
pub(super) fn offset_before_normalizing(text: &str, offset: usize) -> usize {
    let mut removed = 0;
    for (at, _) in text.match_indices("\r\n") {
        if at - removed >= offset {
            break;
        }
        removed += 1;
    }
    offset + removed
}

/// Append `text` with a space for each tab and line end.
pub(super) fn push_spaced(value: &mut String, text: &str) {
    value.extend(text.chars().map(|c| if xml_space(c) { ' ' } else { c }));
}

/// Append `text` as it is written in an attribute: a line end in it, which
/// may be two characters, is one space.
pub(super) fn push_attribute_text(value: &mut String, text: &str) {
    if text.bytes().any(|b| matches!(b, b'\t' | b'\r' | b'\n')) {
        push_spaced(value, &text.replace("\r\n", "\n"));
    } else {
        value.push_str(text);
    }
}

/// The character of an entity that every document has (XML 1.0 section 4.6).
pub(super) fn predefined_entity(name: &str) -> Option<&'static str> {
    Some(match name {
        "lt" => "<",
        "gt" => ">",
        "amp" => "&",
        "apos" => "'",
        "quot" => "\"",
        _ => return None,
    })
}
