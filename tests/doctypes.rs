//! What document type declarations say, and what they may cost.

use std::fmt::Write;

use xml_input::{CompletedTag, Doctype, DoctypeError, InvalidDoctype};

fn parse(subset: &str) -> Result<Doctype, InvalidDoctype> {
    Doctype::parse(&format!(" r [{subset}]"), false)
}

fn expand(subset: &str, name: &str) -> Result<String, DoctypeError> {
    parse(subset).unwrap().expand(name).map(str::to_owned)
}

type Attributes<'a> = &'a [(&'a str, &'a str)];

fn complete(
    doctype: &mut Doctype,
    name: &str,
    attributes: Attributes<'_>,
    limit: usize,
) -> Result<Option<CompletedTag>, DoctypeError> {
    doctype.complete(name, attributes.iter().copied().map(Ok), limit)
}

fn tag(subset: &str, name: &str, attributes: Attributes<'_>) -> Option<String> {
    let mut doctype = parse(subset).unwrap();
    let completed = complete(&mut doctype, name, attributes, 1000).unwrap();
    completed.map(|tag| tag.content)
}

#[test]
fn comments_instructions_and_other_declarations_are_passed() {
    let subset = "\n<!-- ]> <!ENTITY a 'no'> \" ' --><!---->\n<?p ]> \" ?><?q?>\
        <!ELEMENT r (d | e:x)*><!ELEMENT e:x EMPTY>\
        <!NOTATION n SYSTEM \"]>\"><!NOTATION m PUBLIC '-//X//EN'>\
        <!NOTATION o PUBLIC '-//X//EN' 'urn:x' >\
        <!ATTLIST e:x a CDATA #IMPLIED b CDATA #REQUIRED>\
        <!ENTITY a 'yes' >\n";
    assert_eq!(expand(subset, "a").unwrap(), "yes");
    let doctype = parse(subset).unwrap();
    assert_eq!(doctype.root(), "r");
    // An attribute without a default or a type changes nothing.
    assert!(doctype.has_entities() && !doctype.has_attributes());
}

/// Each with the text before the place that the error has.
#[test]
fn text_that_is_no_declaration_is_refused_where_it_is() {
    for (before, after) in [
        ("<!-- a --", " b -->"),
        ("", "text"),
        ("<!-- c -->\n", "<!OTHER a>"),
        ("<!ELEMENT a (%b;)>", ""),
        ("<!ENTITY a", ">"),
        ("<!ENTITY a ", "x>"),
        ("<!ENTITY a 'x' ", "y>"),
        ("<!ENTITY a", "'x'>"),
        ("<!ENTITY a PUBLIC 'x'", ">"),
        ("<!ENTITY a SYSTEM ", "x>"),
        ("<!ATTLIST a b OTHER", " #IMPLIED>"),
        ("<!ATTLIST a b CDATA ", ">"),
        ("<!ATTLIST a b CDATA '<'", ">"),
        ("<!ATTLIST a b CDATA '&later;'", "><!ENTITY later 'x'>"),
        ("<?xml", " version='1.0'?>"),
        ("%a", " ;"),
        ("<!ENTITY ok 'x'><!ENTITY ", "b 'x&#0;'>"),
        ("<!ENTITY ok 'x'><!ENTITY ", "b '&b;'>"),
        ("<!ENTITY ok 'x'><!ENTITY ", "b 'x%y'>"),
        ("<!ENTITY ok 'x", "\u{1}'>"),
        ("<!ATTLIST a b CDATA '", "&#0;'>"),
    ] {
        // Line ends count as they are written.
        let text = format!(" r\r\n[\r\n{before}{after}]");
        let Err(InvalidDoctype { offset, error }) = Doctype::parse(&text, false) else {
            panic!("{text}")
        };
        assert!(matches!(error, DoctypeError::Syntax(_)), "{text}: {error}");
        let expected = " r\r\n[\r\n".len() + before.len();
        assert_eq!(&text[offset..], &text[expected..], "{text}: {error}");
    }
    for text in [
        "",
        " ",
        " [",
        " r [",
        " r []x",
        " r SYSTEM",
        " 1",
        " a:b:c",
        " r PUBLIC 'x'",
    ] {
        assert!(Doctype::parse(text, false).is_err(), "{text:?}");
    }
}

#[test]
fn the_first_declaration_of_an_entity_counts() {
    let subset = "<!ENTITY a 'first'><!ENTITY a '<b/>'><!ENTITY a SYSTEM 'urn:x'>";
    assert_eq!(expand(subset, "a").unwrap(), "first");
}

#[test]
fn predefined_entities_can_be_declared_as_what_they_are() {
    let subset = "<!ENTITY lt '&#38;#60;'><!ENTITY gt '&#62;'><!ENTITY amp '&#x26;#x26;'>\
        <!ENTITY apos \"'\"><!ENTITY quot '&#38;#34;'>";
    let doctype = parse(subset).unwrap();
    assert_eq!(
        doctype.normalize("&lt;&gt;&amp;&apos;&quot;").unwrap(),
        "<>&'\""
    );
    for subset in [
        "<!ENTITY lt '&#60;'>",
        "<!ENTITY amp '&#38;'>",
        "<!ENTITY gt 'x'>",
        "<!ENTITY lt SYSTEM 'urn:x'>",
    ] {
        assert!(parse(subset).is_err(), "{subset}");
    }
}

#[test]
fn an_entity_with_markup_is_refused_where_it_is_used() {
    let subset = "<!ENTITY a '<b/>'><!ENTITY b '&#60;b/>'><!ENTITY c 'x &a;'>\
        <!ENTITY d 'x &#38; y'><!ENTITY e '<!-- x -->'><!ENTITY f ']]>'>\
        <!ENTITY ok '&#38;#60;b/&gt;'>";
    assert_eq!(expand(subset, "ok").unwrap(), "<b/>");
    for name in ["a", "b", "c", "d", "e", "f"] {
        let error = expand(subset, name).unwrap_err();
        assert!(matches!(error, DoctypeError::Unsupported(_)), "{name}");
    }
}

/// XML 1.0 sections 3.3.3 and 4.5: a reference to a reference gives the
/// character, all other white space becomes a space.
#[test]
fn white_space_in_an_attribute() {
    let doctype = parse("<!ENTITY a \"1\n2&#10;3&#38;#10;4\"><!ENTITY b '&a;'>").unwrap();
    assert_eq!(doctype.normalize("&b;").unwrap(), "1 2 3\n4");
    let none = Doctype::default();
    assert_eq!(none.normalize("a\tb\r\nc\rd\ne").unwrap(), "a b c d e");
    assert_eq!(none.normalize("&#9;&#xA;&#13;&#x20;").unwrap(), "\t\n\r ");
    assert!(matches!(
        none.normalize("plain é").unwrap(),
        std::borrow::Cow::Borrowed(_)
    ));
    for raw in [
        "&",
        "&a",
        "&a;",
        "&;",
        "&#;",
        "&#0;",
        "&#x110000;",
        "&#+1;",
        "& amp;",
    ] {
        let result = none.normalize(raw);
        assert!(matches!(result, Err(DoctypeError::Syntax(_))), "{raw}");
    }
}

#[test]
fn nothing_external_is_used() {
    let subset = "<!ENTITY a SYSTEM 'file:///etc/passwd'><!ENTITY b PUBLIC '-//X//EN' 'urn:x'>\
        <!ENTITY c SYSTEM 'x.png' NDATA png><!ENTITY d 'x &a;'>";
    for (name, external) in [("a", "a"), ("b", "b"), ("c", "c"), ("d", "a")] {
        let name_of_it = external.to_owned();
        assert_eq!(
            expand(subset, name),
            Err(DoctypeError::ExternalEntity { name: name_of_it })
        );
    }
    let undeclared = DoctypeError::Syntax("undeclared XML entity");
    assert_eq!(expand(subset, "e"), Err(undeclared));
    for id in [
        "SYSTEM 'urn:x'",
        "PUBLIC \"-//X//EN\"\n'urn:x' ",
        "SYSTEM 'a[]>b' [<!ENTITY a 'x'>]",
    ] {
        let mut doctype = Doctype::parse(&format!(" r {id}"), false).unwrap();
        assert_eq!(doctype.expand("e"), Err(DoctypeError::ExternalSubset));
        assert_eq!(doctype.expand("amp"), Ok("&"));
    }
}

#[test]
fn declarations_after_a_parameter_entity_do_not_count() {
    let subset = "<!ENTITY % p SYSTEM 'urn:x'><!ENTITY % q '<!ENTITY b \"x\">'>\
        <!ENTITY a '1'>%p;<!ENTITY b '2'><!ATTLIST r a CDATA #IMPLIED>";
    assert_eq!(expand(subset, "a").unwrap(), "1");
    assert_eq!(expand(subset, "b"), Err(DoctypeError::ExternalSubset));
    let mut standalone = Doctype::parse(&format!("\nr[{subset}]\n"), true).unwrap();
    assert_eq!(standalone.expand("b"), Ok("2"));
    for definition in ["xml:lang CDATA 'en'", "a ID #IMPLIED"] {
        let result = parse(&format!("<!ENTITY % p 'x'>%p;<!ATTLIST r {definition}>"));
        assert!(matches!(
            result.map(|_| ()).unwrap_err().error,
            DoctypeError::Unsupported(_)
        ));
    }
}

#[test]
fn attribute_defaults_and_types() {
    let subset = "<!ENTITY n 'http://n.example/'><!ENTITY s '  x '>\
        <!ATTLIST r xmlns CDATA #FIXED '&n;' kind (a|b) ' a ' note CDATA \"1 &amp;&#10;'2'\">\
        <!ATTLIST r kind CDATA 'second'><!ATTLIST b c NMTOKENS '  x   y '>\
        <!ATTLIST t id ID #REQUIRED>";
    assert_eq!(
        tag(subset, "r", &[("note", "a \"b\" &lt;")]).unwrap(),
        "r note=\"a &quot;b&quot; &lt;\" kind=\"a\" xmlns=\"http://n.example/\""
    );
    assert_eq!(
        tag(subset, "r", &[]).unwrap(),
        "r kind=\"a\" note=\"1 &amp;&#10;'2'\" xmlns=\"http://n.example/\""
    );
    assert_eq!(tag(subset, "b", &[]).unwrap(), "b c=\"x y\"");
    assert_eq!(
        tag(subset, "t", &[("id", " &s; y"), ("o", " z ")]).unwrap(),
        "t id=\"x y\" o=\" z \""
    );
    assert_eq!(tag(subset, "other", &[("id", " ")]), None);
    // The caller's own errors pass, and only for an element that is declared.
    let mut doctype = parse(subset).unwrap();
    let invalid = [Err::<(&str, &str), _>(DoctypeError::Syntax("mine"))];
    let other: Result<_, DoctypeError> = doctype.complete("other", invalid.clone(), 9);
    assert_eq!(other, Ok(None));
    assert_eq!(
        doctype.complete("t", invalid, 9),
        Err(DoctypeError::Syntax("mine"))
    );
}

#[test]
fn chains_of_references_are_bounded() {
    let chain = |length: usize| {
        let mut subset = "<!ENTITY e0 'x'>".to_owned();
        for n in 1..length {
            write!(subset, "<!ENTITY e{n} '&e{};'>", n - 1).unwrap();
        }
        parse(&subset)
    };
    assert!(chain(16).is_ok());
    let error = chain(17).map(|_| ()).unwrap_err().error;
    assert_eq!(error, DoctypeError::DepthLimit { limit: 16 });
}

/// A billion laughs, and a large text that is used often.
#[test]
fn all_replacement_text_is_bounded() {
    let mut subset = "<!ENTITY e0 'laughter'>".to_owned();
    for n in 1..10 {
        let text = format!("&e{};", n - 1).repeat(10);
        write!(subset, "<!ENTITY e{n} '{text}'>").unwrap();
    }
    let limit = DoctypeError::ExpansionLimit { limit: 1024 * 1024 };
    assert_eq!(parse(&subset).map(|_| ()).unwrap_err().error, limit);
    let long = "x".repeat(100_000);
    let mut subset = format!("<!ENTITY l '{long}'>");
    for n in 0..20 {
        write!(subset, "<!ATTLIST b a{n} CDATA '&l;'>").unwrap();
    }
    assert_eq!(parse(&subset).map(|_| ()).unwrap_err().error, limit);
}

#[test]
fn a_start_tag_is_bounded_before_it_expands() {
    let long = "x".repeat(1000);
    let subset = format!(
        "<!ENTITY l '{long}'><!ATTLIST d a CDATA '{long}'><!ATTLIST t a NMTOKENS #IMPLIED>"
    );
    let mut doctype = parse(&subset).unwrap();
    let limit = |limit| DoctypeError::TagLimit { limit };
    let values = |count: usize| std::iter::repeat_n(Ok::<_, DoctypeError>("&l;"), count);
    assert_eq!(doctype.check_values(values(2), 2000), Ok(()));
    assert_eq!(doctype.check_values(values(2), 1999), Err(limit(1999)));
    // The tag has ` a="…"` and its name besides.
    let len = 1006;
    let tag = complete(&mut doctype, "d", &[], len).unwrap().unwrap();
    assert_eq!((tag.content.len(), tag.added), (len, len - 1));
    assert_eq!(
        complete(&mut doctype, "d", &[], len - 1),
        Err(limit(len - 1))
    );
    let used = complete(&mut doctype, "t", &[("a", "&l;")], 1000);
    assert_eq!(used, Err(limit(1000)));
}

/// 8 MiB, and 32 bytes for each byte of the document.
#[test]
fn a_document_may_not_grow_without_end() {
    let long = "x".repeat(1024 * 1024 - 1);
    let mut doctype = parse(&format!("<!ENTITY l '{long}'>")).unwrap();
    let unasked = || panic!("nobody needs the length yet");
    for _ in 0..8 {
        doctype.expand("l").unwrap();
        assert_eq!(doctype.check_growth(unasked), Ok(()));
    }
    doctype.expand("l").unwrap();
    let enough = 1024 * 1024 / 32;
    assert_eq!(doctype.check_growth(|| enough), Ok(()));
    assert_eq!(
        doctype.check_growth(|| 1),
        Err(DoctypeError::ExpansionLimit {
            limit: 8 * 1024 * 1024 + 32
        })
    );
}

#[test]
fn headers_of_well_known_documents_are_read() {
    let owl = " rdf:RDF [\n    <!ENTITY owl \"http://www.w3.org/2002/07/owl#\" >\n    \
        <!ENTITY rdfs \"http://www.w3.org/2000/01/rdf-schema#\" >\n]";
    let mut doctype = Doctype::parse(owl, false).unwrap();
    assert_eq!(doctype.root(), "rdf:RDF");
    assert_eq!(doctype.expand("owl"), Ok("http://www.w3.org/2002/07/owl#"));
    let xhtml = " html PUBLIC \"-//W3C//DTD XHTML+RDFa 1.0//EN\"\n    \
        \"http://www.w3.org/MarkUp/DTD/xhtml-rdfa-1.dtd\"";
    assert_eq!(Doctype::parse(xhtml, false).unwrap().root(), "html");
}
