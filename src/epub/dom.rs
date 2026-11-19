//! Minimal XML DOM over quick-xml events, replacing lxml for the epubkit port.
//!
//! Nodes keep prefix-qualified names (`dc:title`, `xlink:href`) so serialization
//! round-trips namespaces. Text lives as children in document order; the head text
//! of a node is `children[0]` when it is a Text child, and a node's tail text is the
//! Text child right after it in the parent's children.

use anyhow::{Context as _, Result};
use quick_xml::Reader;
use quick_xml::events::Event;

#[derive(Debug, Clone, PartialEq)]
pub enum Child {
    El(Node),
    Text(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Child>,
    /// The DOCTYPE line, kept on the root so serialization keeps it.
    pub doctype: String,
}

impl Node {
    pub fn new(name: &str) -> Node {
        Node {
            name: name.to_string(),
            attrs: Vec::new(),
            children: Vec::new(),
            doctype: String::new(),
        }
    }

    pub fn local(&self) -> String {
        local(&self.name)
    }

    /// First direct child with the given local name.
    pub fn find_child(&self, tag: &str) -> Option<&Node> {
        for c in &self.children {
            if let Child::El(el) = c
                && el.local() == tag
            {
                return Some(el);
            }
        }
        None
    }

    pub fn find_child_mut(&mut self, tag: &str) -> Option<&mut Node> {
        for c in &mut self.children {
            if let Child::El(el) = c
                && el.local() == tag
            {
                return Some(el);
            }
        }
        None
    }

    /// Alias for `attr`.
    pub fn get_attr(&self, key: &str) -> Option<&str> {
        self.attr(key)
    }

    /// Alias for `find_all_local`.
    pub fn find_all(&self, tag: &str) -> Vec<&Node> {
        self.find_all_local(tag)
    }

    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// Attribute by local name (matches `xlink:href` for key `href`).
    pub fn attr_local(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| local(k) == key)
            .map(|(_, v)| v.as_str())
    }

    pub fn set_attr(&mut self, key: &str, value: &str) {
        for pair in &mut self.attrs {
            if pair.0 == key {
                pair.1 = value.to_string();
                return;
            }
        }
        self.attrs.push((key.to_string(), value.to_string()));
    }

    /// lxml `el.text`: the first Text child.
    pub fn text_of(&self) -> Option<&str> {
        match self.children.first() {
            Some(Child::Text(t)) => Some(t),
            _ => None,
        }
    }

    pub fn text_of_mut(&mut self) -> Option<&mut String> {
        match self.children.first_mut() {
            Some(Child::Text(t)) => Some(t),
            _ => None,
        }
    }

    /// lxml `''.join(el.itertext())`.
    pub fn all_text(&self) -> String {
        let mut out = String::new();
        collect_text(self, &mut out);
        out
    }

    /// First descendant with the given local name (lxml `.//tag`).
    pub fn find_local(&self, tag: &str) -> Option<&Node> {
        for child in &self.children {
            if let Child::El(el) = child {
                if el.local() == tag {
                    return Some(el);
                }
                if let Some(found) = el.find_local(tag) {
                    return Some(found);
                }
            }
        }
        None
    }

    /// All descendants with the given local name.
    pub fn find_all_local(&self, tag: &str) -> Vec<&Node> {
        let mut out = Vec::new();
        self.collect_local(tag, &mut out);
        out
    }

    fn collect_local<'a>(&'a self, tag: &str, out: &mut Vec<&'a Node>) {
        for child in &self.children {
            if let Child::El(el) = child {
                if el.local() == tag {
                    out.push(el);
                }
                el.collect_local(tag, out);
            }
        }
    }

    /// Document-order iteration of every node, like lxml `tree.iter()`.
    pub fn iter(&self) -> Vec<&Node> {
        let mut out = Vec::new();
        self.collect_nodes(&mut out);
        out
    }

    fn collect_nodes<'a>(&'a self, out: &mut Vec<&'a Node>) {
        out.push(self);
        for child in &self.children {
            if let Child::El(el) = child {
                el.collect_nodes(out);
            }
        }
    }
}

fn collect_text(node: &Node, out: &mut String) {
    for child in &node.children {
        match child {
            Child::Text(t) => out.push_str(t),
            Child::El(el) => collect_text(el, out),
        }
    }
}

impl Child {
    pub fn el_ref(&self) -> &Node {
        match self {
            Child::El(el) => el,
            Child::Text(_) => panic!("not an element"),
        }
    }

    pub fn el_mut(&mut self) -> &mut Node {
        match self {
            Child::El(el) => el,
            Child::Text(_) => panic!("not an element"),
        }
    }

    pub fn text_mut(&mut self) -> &mut String {
        match self {
            Child::Text(t) => t,
            Child::El(_) => panic!("not a text node"),
        }
    }
}

pub fn local(name: &str) -> String {
    match name.split_once(':') {
        Some((_, rest)) => rest.to_string(),
        None => name.to_string(),
    }
}

pub fn parse_xml(bytes: &[u8]) -> Result<Node> {
    let text = std::str::from_utf8(bytes).context("input is UTF-8")?;
    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(false);
    let mut stack: Vec<Node> = Vec::new();
    let mut root: Option<Node> = None;
    let mut doctype = String::new();
    loop {
        match reader.read_event().context("parsing XML")? {
            Event::Start(e) => {
                stack.push(Node {
                    name: decode(e.name().into_inner()),
                    attrs: attrs_of(&e),
                    children: Vec::new(),
                    doctype: String::new(),
                });
            }
            Event::Empty(e) => {
                let node = Node {
                    name: decode(e.name().into_inner()),
                    attrs: attrs_of(&e),
                    children: Vec::new(),
                    doctype: String::new(),
                };
                match stack.last_mut() {
                    Some(parent) => parent.children.push(Child::El(node)),
                    None => root = Some(node),
                }
            }
            Event::Text(e) => {
                let text = e.into_inner();
                if let Some(parent) = stack.last_mut() {
                    push_text(parent, text.into_owned());
                }
            }
            Event::CData(e) => {
                let text = e.into_inner();
                if let Some(parent) = stack.last_mut() {
                    push_text(parent, text.into_owned());
                }
            }
            Event::End(e) => {
                let node = stack.pop().context("unbalanced end tag in XML")?;
                if node.name != e.name().into_inner() {
                    return Err(anyhow::anyhow!(
                        "mismatched end tag: expected </{}> got </{}>",
                        node.name,
                        e.name().into_inner()
                    ));
                }
                match stack.last_mut() {
                    Some(parent) => parent.children.push(Child::El(node)),
                    None => {
                        if root.is_none() {
                            root = Some(node);
                        }
                    }
                }
            }
            Event::Decl(_) | Event::Comment(_) | Event::PI(_) => {}
            Event::DocType(e) => {
                doctype = e.into_inner().into_owned();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !stack.is_empty() {
        return Err(anyhow::anyhow!("unclosed tags in XML"));
    }
    match root {
        Some(mut node) => {
            node.doctype = doctype;
            Ok(node)
        }
        None => Err(anyhow::anyhow!("no root element in XML")),
    }
}

fn push_text(parent: &mut Node, text: String) {
    if let Some(Child::Text(t)) = parent.children.last_mut() {
        t.push_str(&text);
    } else {
        parent.children.push(Child::Text(text));
    }
}

fn decode(s: &str) -> String {
    s.to_string()
}

fn attrs_of(e: &quick_xml::events::BytesStart) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for attr in e.attributes().flatten() {
        out.push((decode(attr.key.into_inner()), attr.value.into_owned()));
    }
    out
}

pub fn serialize(node: &Node) -> String {
    let mut s = String::new();
    if !node.doctype.is_empty() {
        s.push_str(&node.doctype);
        s.push('\n');
    }
    write_node(&mut s, node);
    s
}

fn write_node(s: &mut String, node: &Node) {
    s.push('<');
    s.push_str(&node.name);
    for (k, v) in &node.attrs {
        s.push(' ');
        s.push_str(k);
        s.push_str("=\"");
        escape(v, s, true);
        s.push('"');
    }
    if node.children.is_empty() {
        s.push_str("/>");
        return;
    }
    s.push('>');
    for child in &node.children {
        match child {
            Child::Text(t) => escape(t, s, false),
            Child::El(el) => write_node(s, el),
        }
    }
    s.push_str("</");
    s.push_str(&node.name);
    s.push('>');
}

fn escape(text: &str, s: &mut String, in_attr: bool) {
    for ch in text.chars() {
        match ch {
            '&' => s.push_str("&amp;"),
            '<' => s.push_str("&lt;"),
            '>' => s.push_str("&gt;"),
            '"' if in_attr => s.push_str("&quot;"),
            _ => s.push(ch),
        }
    }
}

/// `collect_used_selectors` from html_cleaner.py: every class, id, and lowercased
/// element name used in the document.
pub fn collect_used_selectors(root: &Node) -> (Vec<String>, Vec<String>, Vec<String>) {
    let mut classes = Vec::new();
    let mut ids = Vec::new();
    let mut elements = Vec::new();
    for node in root.iter() {
        elements.push(node.local().to_lowercase());
        if let Some(class_attr) = node.attr("class") {
            for cls in class_attr.split_whitespace() {
                classes.push(cls.to_string());
            }
        }
        if let Some(id_attr) = node.attr("id") {
            ids.push(id_attr.to_string());
        }
    }
    (classes, ids, elements)
}
