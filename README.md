# xml-input

Two things that every streaming XML reader needs, and that belong to no format:

- `Utf8Source` reads a document in any usual character encoding and gives UTF-8.
- `Doctype` reads the document type declaration: the entities and the attributes with a
  default.

It is made for the readers of RDF/XML, OWL/XML and RDFa. It is no XML parser, and works
with any: it takes and gives text, and has no type of a parser in its interface.

- **It is async and streams.** `Utf8Source` reads a Tokio `AsyncRead` only when it is
  asked for text, one block at a time.
- **Its memory is bounded.** The text goes into the buffer of the caller. A document in
  UTF-8 is not copied or looked at: its bytes go from the source into that buffer.
- **Its errors are typed and have a place** in the document: a byte offset and a line.
- It does no file or network I/O, never fetches anything that a document names, and has no
  `unsafe` code.

## Encodings

> **Text that is already decoded.** `Utf8Source` takes the bytes of the document as they
> were stored or sent. The XML declaration of a document that was decoded before, such as a
> `String`, still names the old encoding, and `Utf8Source` would decode it a second time and
> give wrong characters without an error: with `encoding="ISO-8859-1"`, `é` becomes `Ã©`.
> Use `with_encoding(CharacterEncoding::UTF_8)` for such text. A reader that is made with
> this crate should have a constructor for a `&str` that does so.

```rust
use std::future::poll_fn;

use tokio::io::ReadBuf;
use xml_input::{CharacterEncoding, ReadError, Utf8Source};

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), ReadError> {
let document = b"<?xml version='1.0' encoding='ISO-8859-1'?><r>caf\xE9</r>";
let mut source = Utf8Source::new(&document[..], 1024 * 1024);

let mut text = String::new();
let mut bytes = [0; 256];
loop {
    let mut buffer = ReadBuf::new(&mut bytes);
    poll_fn(|cx| source.poll_read(cx, &mut buffer)).await?;
    if buffer.filled().is_empty() {
        break;
    }
    text.push_str(str::from_utf8(buffer.filled()).expect("this one was decoded"));
}
assert!(text.ends_with("<r>café</r>"));

// The charset of an HTTP Content-Type; an unknown one is refused here.
let charset: CharacterEncoding = "windows-1252".parse()?;
let source = Utf8Source::new(&document[..], 1024 * 1024).with_encoding(charset);
# let _ = source;
# Ok(())
# }
```

The encoding is the one of the byte order mark, else the one that the caller gives, else
the one that the XML declaration names, else UTF-8
([RFC 7303](https://www.rfc-editor.org/rfc/rfc7303#section-3)).

| Name | What happens |
|---|---|
| `UTF-8` | the caller gets the bytes as they are, and checks them |
| `UTF-16`, `UTF-16LE`, `UTF-16BE` | needs a byte order mark, an XML declaration that names it, or the caller's word |
| `US-ASCII` | every other byte is refused |
| `ISO-8859-1` | the real one, as XML and IANA define it: the bytes 80 to 9F are the control characters U+0080 to U+009F, not the quotes and dashes of `windows-1252`, as web browsers read them. `ISO-8859-9` and `ISO-8859-11` likewise |
| `windows-1252` and the other names of the [Encoding Standard](https://encoding.spec.whatwg.org/#names-and-labels) | as that standard says: the other parts of ISO-8859, the Windows code pages, KOI8, `GB18030`, `Big5`, `Shift_JIS`, `EUC-JP`, `EUC-KR` and so on |
| `ISO-2022-JP`, UTF-32, UTF-7, EBCDIC and unknown names | refused with `EncodingError::Unsupported` |

- `Utf8Source::encoding` tells the encoding in which the document is read, once it is known, and
  `UTF-16` with its byte order. It still answers after an error. `Utf8Source::refused_name` is the
  name in the XML declaration for which a document was refused.
- A name in the XML declaration that the byte order mark or the first bytes contradict is
  `EncodingError::Contradiction`. With an encoding from the caller, the name is not looked at.
- Bytes that are wrong in the encoding are `EncodingError::Malformed`, with the place of the
  first one. All text before it is given first.
- An `EncodingError` is final: every later call returns the same one. After an I/O error of the
  source, the call can be repeated.
- `Utf8Source::source_len` tells how many bytes of the document gave a text, so that a parser
  can report places in the document. It is exact, except in GB2312, GBK, GB18030 and EUC-JP:
  there every character outside ASCII counts as two bytes, or four beyond U+FFFF, and a few
  rare ones have another length.
- In a document that is not in UTF-8, the bytes that the first read had after the XML
  declaration are kept until they are decoded: at most one buffer of the caller.

The tables come from [`encoding_rs`](https://crates.io/crates/encoding_rs).

## Document type declarations

```rust
use xml_input::{Doctype, DoctypeError, InvalidDoctype};

// What is between `<!DOCTYPE` and its `>`.
let text = " rdf:RDF [<!ENTITY owl 'http://www.w3.org/2002/07/owl#'>
    <!ATTLIST rdf:RDF xml:lang CDATA 'en'>]";
let standalone = false;
let mut doctype = Doctype::parse(text, standalone)?;

assert_eq!(doctype.normalize("&owl;Class").unwrap(), "http://www.w3.org/2002/07/owl#Class");
assert_eq!(doctype.expand("owl").unwrap(), "http://www.w3.org/2002/07/owl#");
assert!(doctype.expand("other").is_err());

let attributes = [Ok::<_, DoctypeError>(("a", "b"))];
let tag = doctype.complete("rdf:RDF", attributes, 1024).unwrap().unwrap();
assert_eq!(tag.content, "rdf:RDF a=\"b\" xml:lang=\"en\"");
# Ok::<(), InvalidDoctype>(())
```

| In the DOCTYPE | What happens |
|---|---|
| Entity with text | its references are resolved; the first declaration of a name counts |
| Entity with markup in its text | a reference to it is refused |
| External entity | a reference to it is refused (`DoctypeError::ExternalEntity`) |
| External DTD (`SYSTEM`, `PUBLIC`) | not read; a reference to an entity that the document does not declare itself is `DoctypeError::ExternalSubset` |
| Parameter entity | not read; entity declarations after a reference to it do not count, unless the document is `standalone="yes"`, and a default or a type of an attribute after it is refused |
| `<!ATTLIST>` | `Doctype::complete` adds the defaults, and normalizes the spaces of attributes that are not `CDATA` |
| `<!ELEMENT>`, `<!NOTATION>`, comments, processing instructions | passed; nothing is validated |

A small document cannot become a large one:

| Limit | Value |
|---|---|
| A chain of references | 16 |
| The text of all entities and defaults together | 1 MiB |
| What references and defaults add to a document (`Doctype::check_growth`) | 8 MiB, and 32 bytes for each byte of the document |
| The attributes of one start tag | what the caller says, checked before they are expanded |

Reading a declaration takes time and memory linear in its length, besides the text of the
entities. The caller finds the end of the declaration and bounds its length.
