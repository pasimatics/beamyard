//! Minimal, tolerant XML DOM built on top of `quick-xml`.
//!
//! GDTF and MVR files are small (a few hundred KB at most), so building a
//! tree first and interpreting it afterwards keeps the model code simple and
//! makes it easy to ignore unknown elements.

use crate::GdtfError;
use quick_xml::XmlVersion;
use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;

/// One XML element with its attributes, children and concatenated text.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Element {
    /// Local name (namespace prefix stripped).
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Element>,
    pub text: String,
}

impl Element {
    /// Attribute value by name. Exact match first, then ASCII
    /// case-insensitive (real-world files are not always consistent).
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .or_else(|| {
                self.attrs
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(name))
            })
            .map(|(_, v)| v.as_str())
    }

    /// Attribute value, `None` if missing or empty/whitespace.
    pub fn attr_nonempty(&self, name: &str) -> Option<&str> {
        self.attr(name).map(str::trim).filter(|s| !s.is_empty())
    }

    /// Attribute value as owned string, empty if missing.
    pub fn attr_string(&self, name: &str) -> String {
        self.attr(name).unwrap_or_default().to_string()
    }

    /// First direct child with the given local name.
    pub fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.name == name)
    }

    /// All direct children with the given local name.
    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }

    /// Children of the first child called `container` that are named `item`.
    /// Convenience for the common `<Wheels><Wheel/>…</Wheels>` pattern.
    pub fn list<'a>(
        &'a self,
        container: &'a str,
        item: &'a str,
    ) -> impl Iterator<Item = &'a Element> + 'a {
        self.child(container)
            .into_iter()
            .flat_map(move |c| c.children_named(item))
    }

    /// Text content of the first child called `name`, trimmed.
    pub fn child_text(&self, name: &str) -> Option<&str> {
        self.child(name)
            .map(|c| c.text.trim())
            .filter(|s| !s.is_empty())
    }
}

fn local_name(raw: &str) -> String {
    match raw.rfind(':') {
        Some(i) => raw[i + 1..].to_string(),
        None => raw.to_string(),
    }
}

fn element_from_start(e: &BytesStart<'_>, reader_pos: u64) -> Result<Element, GdtfError> {
    let mut el = Element {
        name: local_name(e.name().as_ref()),
        ..Default::default()
    };
    for attr in e.attributes().with_checks(false) {
        let attr = attr.map_err(|err| GdtfError::Xml {
            position: reader_pos,
            message: err.to_string(),
        })?;
        let key = local_name(attr.key.as_ref());
        let value = match attr.normalized_value(XmlVersion::Implicit1_0) {
            Ok(v) => v.into_owned(),
            // Tolerate stray '&' and similar: keep raw value.
            Err(_) => attr.value.to_string(),
        };
        el.attrs.push((key, value));
    }
    Ok(el)
}

/// Parse an XML document and return its root element.
pub(crate) fn parse(xml: &str) -> Result<Element, GdtfError> {
    let xml = xml.strip_prefix('\u{feff}').unwrap_or(xml);
    let mut reader = Reader::from_str(xml);
    {
        let cfg = reader.config_mut();
        cfg.check_end_names = false;
        cfg.allow_unmatched_ends = true;
        cfg.allow_dangling_amp = true;
    }
    // Stack of open elements; a synthetic document node sits at the bottom.
    let mut stack: Vec<Element> = vec![Element::default()];
    loop {
        let pos = reader.buffer_position();
        let ev = reader.read_event().map_err(|err| GdtfError::Xml {
            position: pos,
            message: err.to_string(),
        })?;
        match ev {
            Event::Start(e) => stack.push(element_from_start(&e, pos)?),
            Event::Empty(e) => {
                let el = element_from_start(&e, pos)?;
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(el);
                }
            }
            Event::End(_) => {
                if stack.len() > 1 {
                    let el = stack.pop().expect("stack non-empty");
                    stack.last_mut().expect("document node").children.push(el);
                }
            }
            Event::Text(t) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&t.xml10_content());
                }
            }
            Event::CData(t) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&t.xml10_content());
                }
            }
            Event::GeneralRef(r) => {
                if let Some(top) = stack.last_mut() {
                    if let Ok(Some(c)) = r.resolve_char_ref() {
                        top.text.push(c);
                    } else {
                        let name = r.xml10_content();
                        if let Some(s) = resolve_predefined_entity(&name) {
                            top.text.push_str(s);
                        }
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    // Close unterminated elements gracefully.
    while stack.len() > 1 {
        let el = stack.pop().expect("stack non-empty");
        stack.last_mut().expect("document node").children.push(el);
    }
    let doc = stack.pop().expect("document node");
    doc.children
        .into_iter()
        .next()
        .ok_or_else(|| GdtfError::Xml {
            position: 0,
            message: "document has no root element".into(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tree_attrs_text_and_entities() {
        let root = parse(
            "\u{feff}<?xml version=\"1.0\"?><a x=\"1 &amp; 2\"><b/><ns:c>hi &lt;there&gt; &#65;</ns:c><b y='q'></b></a>",
        )
        .unwrap();
        assert_eq!(root.name, "a");
        assert_eq!(root.attr("x"), Some("1 & 2"));
        assert_eq!(root.attr("X"), Some("1 & 2"));
        assert_eq!(root.children_named("b").count(), 2);
        assert_eq!(root.child("c").unwrap().text, "hi <there> A");
    }

    #[test]
    fn tolerates_unclosed_elements() {
        let root = parse("<a><b><c/></b>").unwrap();
        assert_eq!(root.name, "a");
        assert!(root.child("b").unwrap().child("c").is_some());
    }

    #[test]
    fn empty_document_is_error() {
        assert!(parse("   ").is_err());
    }
}
