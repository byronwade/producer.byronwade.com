//! A small, bounded XML tree. No DTDs, no external files, and only the five built-in entities.
use media_core::Result;
use quick_xml::{events::Event, Reader, XmlVersion};
use std::fmt::Write;

const MAX_DEPTH: usize = 100;
const MAX_NODES: usize = 4_000_000;

#[derive(Debug, Default)]
pub struct Node {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub kids: Vec<Node>,
    pub text: String,
}

impl Node {
    pub fn kid(&self, name: &str) -> Option<&Node> {
        self.kids.iter().find(|k| k.name == name)
    }
    /// The trimmed text of a child, if it has any.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.kid(name).map(|k| k.text.trim()).filter(|t| !t.is_empty())
    }
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|a| a.0 == name).map(|a| a.1.as_str())
    }
}

pub fn parse(text: &str) -> Result<Node> {
    let broken = |e: &dyn std::fmt::Display| format!("This XML file is damaged or incomplete: {e}");
    let mut reader = Reader::from_str(text);
    let mut open: Vec<Node> = vec![];
    let mut root = None;
    let mut count = 0;
    loop {
        let event = reader.read_event().map_err(|e| broken(&e))?;
        match event {
            Event::Start(_) | Event::Empty(_) => {
                let (tag, closed) = match &event {
                    Event::Start(t) => (t, false),
                    Event::Empty(t) => (t, true),
                    _ => unreachable!(),
                };
                count += 1;
                if count > MAX_NODES || open.len() >= MAX_DEPTH {
                    return Err("This XML file is too large or too deeply nested to open safely".into());
                }
                if root.is_some() {
                    return Err(broken(&"it has more than one top level"));
                }
                let mut node = Node { name: tag.name().as_ref().to_string(), ..Default::default() };
                for a in tag.attributes() {
                    let a = a.map_err(|e| broken(&e))?;
                    let value = a.normalized_value(XmlVersion::Implicit1_0).map_err(|e| broken(&e))?;
                    node.attrs.push((a.key.as_ref().to_string(), value.into_owned()));
                }
                if closed {
                    close(node, &mut open, &mut root);
                } else {
                    open.push(node);
                }
            }
            Event::End(_) => {
                let node = open.pop().ok_or_else(|| broken(&"a tag closes twice"))?;
                close(node, &mut open, &mut root);
            }
            Event::Text(t) => {
                if let Some(node) = open.last_mut() {
                    node.text.push_str(&t.xml10_content());
                }
            }
            Event::CData(t) => {
                if let Some(node) = open.last_mut() {
                    node.text.push_str(&t.xml10_content());
                }
            }
            Event::GeneralRef(r) => {
                let name: &str = &r;
                let c = match name {
                    "amp" => '&',
                    "lt" => '<',
                    "gt" => '>',
                    "quot" => '"',
                    "apos" => '\'',
                    _ => r.resolve_char_ref().ok().flatten().ok_or("This XML file uses custom entities, which are refused for safety")?,
                };
                if let Some(node) = open.last_mut() {
                    node.text.push(c);
                }
            }
            // Editors write a bare <!DOCTYPE xmeml>. Anything more could define entities or fetch files.
            Event::DocType(d) => {
                let name: &str = &d;
                if !name.trim().bytes().all(|b| b.is_ascii_alphanumeric()) {
                    return Err("This XML file defines its own document type, which is refused for safety".into());
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !open.is_empty() {
        return Err(broken(&"it ends early"));
    }
    root.ok_or_else(|| broken(&"it is empty"))
}

fn close(node: Node, open: &mut [Node], root: &mut Option<Node>) {
    match open.last_mut() {
        Some(parent) => parent.kids.push(node),
        None => *root = Some(node),
    }
}

/// Escape text and leave out characters XML cannot hold.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' | '\t' | '\r' => write!(out, "&#{};", c as u32).unwrap(),
            c if c < ' ' || matches!(c, '\u{fffe}' | '\u{ffff}') => {}
            c => out.push(c),
        }
    }
    out
}

/// Writes indented XML.
pub struct Writer {
    out: String,
    open: Vec<&'static str>,
    /// The last thing written was an opening tag.
    fresh: bool,
}

impl Writer {
    pub fn new(doctype: &str) -> Writer {
        Writer { out: format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE {doctype}>\n"), open: vec![], fresh: false }
    }
    /// Close every open tag and hand over the text.
    pub fn finish(mut self) -> String {
        while !self.open.is_empty() {
            self.end();
        }
        self.out
    }
    fn tag(&mut self, name: &str, attrs: &[(&str, String)]) {
        self.fresh = false;
        self.out.extend(std::iter::repeat_n(' ', self.open.len()));
        write!(self.out, "<{name}").unwrap();
        for (k, v) in attrs.iter().filter(|a| !a.1.is_empty()) {
            write!(self.out, " {k}=\"{}\"", escape(v)).unwrap();
        }
    }
    pub fn start(&mut self, name: &'static str, attrs: &[(&str, String)]) {
        self.tag(name, attrs);
        self.out.push_str(">\n");
        self.open.push(name);
        self.fresh = true;
    }
    pub fn end(&mut self) {
        let name = self.open.pop().expect("balanced tags");
        if std::mem::take(&mut self.fresh) {
            self.out.truncate(self.out.len() - 2);
            self.out.push_str("/>\n");
            return;
        }
        self.out.extend(std::iter::repeat_n(' ', self.open.len()));
        writeln!(self.out, "</{name}>").unwrap();
    }
    pub fn empty(&mut self, name: &str, attrs: &[(&str, String)]) {
        self.tag(name, attrs);
        self.out.push_str("/>\n");
    }
    pub fn text(&mut self, name: &str, value: impl std::fmt::Display) {
        self.tag(name, &[]);
        writeln!(self.out, ">{}</{name}>", escape(&value.to_string())).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_xml_is_refused() {
        let bomb = r#"<!DOCTYPE xmeml [<!ENTITY a "ha"><!ENTITY b "&a;&a;">]><xmeml>&b;</xmeml>"#;
        assert!(parse(bomb).unwrap_err().contains("safety"));
        let outside = r#"<!DOCTYPE xmeml SYSTEM "file:///C:/Windows/win.ini"><xmeml/>"#;
        assert!(parse(outside).unwrap_err().contains("safety"));
        assert!(parse("<xmeml>&secret;</xmeml>").unwrap_err().contains("safety"));
        let deep = "<a>".repeat(5000) + &"</a>".repeat(5000);
        assert!(parse(&deep).unwrap_err().contains("nested"));
        for cut in ["<a><b></b>", "<a><b></a>", "<a", "", "<a/><b/>", "<a x=\"&bad;\"/>"] {
            assert!(parse(cut).is_err(), "{cut}");
        }
    }

    #[test]
    fn text_survives() {
        let n = parse("<!DOCTYPE xmeml>\n<a t=\"x &amp; &#233;\"><b>A&amp;B &#x65E5;<![CDATA[<c>]]></b></a>").unwrap();
        assert_eq!(n.attr("t"), Some("x & é"));
        assert_eq!(n.get("b"), Some("A&B 日<c>"));
        let odd = "日本 & <b> \"q\" \u{1}";
        let round = parse(&format!("<a t=\"{0}\">{0}</a>", escape(odd))).unwrap();
        assert_eq!(round.text, "日本 & <b> \"q\" ");
        assert_eq!(round.attr("t"), Some("日本 & <b> \"q\" "));
    }
}
