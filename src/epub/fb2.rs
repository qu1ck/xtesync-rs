//! FictionBook 2 (`.fb2`) → the pipeline's in-memory zip overlay. FictionBook is
//! plain XML with base64 `<binary>` payloads, so it is not a zip and
//! `read::Book::open` can never read it. This module parses it with the crate's
//! own DOM (`epub::dom`) and builds exactly the overlay `Book::open` produces:
//! `mimetype`, `META-INF/container.xml`, `content.opf`, `styles.css`,
//! `chapter-{n}.xhtml`, `images/*`. Steps 3–20 then run unchanged: the media-types
//! the generated OPF declares are the ones `structure::find_content_files`
//! dispatches on, and `structure::fix_toc` (step 17) generates `toc.ncx` from the
//! spine, so this module never writes it.

use super::dom::{Child, Node, parse_xml, serialize};
use super::read::Book;
use super::structure::{basename, quote_path};
use anyhow::{Context as _, Result};
use base64::Engine as _;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

const XML_DECL: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n";
const CONTAINER: &str = "<?xml version=\"1.0\"?>\n<container version=\"1.0\"><rootfiles><rootfile full-path=\"content.opf\" media-type=\"application/oebps-package+xml\"/></rootfiles></container>";
const DC_NS: &str = "http://purl.org/dc/elements/1.1/";

/// Selectors the generated chapters use; the unused-CSS step prunes what is not
/// referenced, so listing every class the mapping can emit is safe.
const STYLES_CSS: &str = "body{margin:0;padding:0}\n\
h1{font-size:1.3em;text-align:center}\n\
h2{font-size:1.2em}\n\
h3{font-size:1.1em}\n\
p{margin:0.5em 0;text-align:justify}\n\
.poem{margin:0.8em 0}\n\
.stanza{margin:0.4em 0}\n\
.epigraph,.cite{margin:0.6em 1em}\n\
.v{margin:0.2em 0}\n\
.text-author{text-align:right;font-size:0.9em}\n\
.source{text-align:right;font-size:0.9em}\n\
.footnote{font-size:0.9em;margin:0.6em 0}\n\
.empty-line{height:1em}\n\
.title{font-variant:small-caps}\n\
.subtitle,.date{font-style:italic}\n\
.text-area{text-align:center}\n";

/// Direct children that make a fb2 `<style>` wrapper a block, so it becomes a
/// `div` and not a `span`.
const BLOCK_CHILDREN: [&str; 6] = ["p", "poem", "stanza", "section", "table", "text-area"];

/// The encoding the XML declaration declares, lowercased.
fn declared_encoding(bytes: &[u8]) -> Option<String> {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(400)]).to_ascii_lowercase();
    let i = head.find("encoding=")?;
    let rest = &head[i + 9..];
    let q = rest.chars().next()?;
    if q != '"' && q != '\'' {
        return None;
    }
    let end = rest[1..].find(q)?;
    Some(rest[1..1 + end].to_string())
}

/// fb2 exports write Cyrillic in `windows-1251`/`koi8-r`, and `dom::parse_xml`
/// needs UTF-8, so the declared encoding is converted first. An undeclared or
/// unlabelled encoding stays UTF-8.
fn utf8_of(bytes: &[u8]) -> Result<String> {
    match declared_encoding(bytes)
        .as_deref()
        .and_then(|n| encoding_rs::Encoding::for_label(n.as_bytes()))
    {
        Some(enc) => {
            let (cow, _, _) = enc.decode(bytes);
            Ok(cow.into_owned())
        }
        None => std::str::from_utf8(bytes)
            .context("input is UTF-8")
            .map(|s| s.to_string()),
    }
}

#[derive(Default)]
struct Fb2Meta {
    title: String,
    author: String,
    lang: String,
    publisher: String,
    year: String,
    series: String,
    series_index: String,
    doc_id: String,
    genres: Vec<String>,
}

struct Img {
    key: String,
    bytes: Vec<u8>,
    media_type: String,
    fb2_name: String,
}

struct Chapter {
    title: String,
    content: Vec<Child>,
}

/// Read a `.fb2` file as the pipeline's overlay. `opf_key` is `content.opf` at
/// the zip root, so `dir_of(opf_key)` is empty for every later step.
pub fn to_book(path: &Path) -> Result<Book> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let text = utf8_of(&bytes)?;
    let root = parse_xml(text.as_bytes()).context("parsing fb2")?;
    if root.local() != "FictionBook" {
        return Err(anyhow::anyhow!(
            "not a FictionBook 2 file: root element is {}",
            root.name
        ));
    }
    let stem = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    // FictionBook 2.0 puts the meta block in <description>; fb2 1.2 books use <meta>.
    let description = root
        .find_child("description")
        .or_else(|| root.find_local("meta"));
    let meta = description.map(|d| meta_of(&root, d)).unwrap_or_default();

    let imgs = images_of(&root)?;
    let name_map: HashMap<String, String> = imgs
        .iter()
        .map(|i| (i.fb2_name.clone(), i.key.clone()))
        .collect();
    // fb2 keeps the book cover in `description/coverpage`; marking that image
    // `properties="cover-image"` is what `metadata::extract_metadata` strategy 1
    // reads, so the real cover survives and step 8 generates none.
    let cover_name = root
        .find_child("description")
        .or_else(|| root.find_local("meta"))
        .and_then(|d| d.find_local("coverpage"))
        .and_then(|cp| cp.find_local("image"))
        .and_then(|img| img.attr_local("href"))
        .map(|h| {
            let h = h.trim();
            h.strip_prefix('#').unwrap_or(h).to_string()
        })
        .filter(|n| !n.is_empty());
    let chapters = chapters_of(&root, &name_map)?;

    let mut entries: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    entries.insert("mimetype".to_string(), b"application/epub+zip".to_vec());
    entries.insert(
        "META-INF/container.xml".to_string(),
        CONTAINER.as_bytes().to_vec(),
    );
    entries.insert("styles.css".to_string(), STYLES_CSS.as_bytes().to_vec());
    for img in &imgs {
        entries.insert(img.key.clone(), img.bytes.clone());
    }
    for (i, ch) in chapters.iter().enumerate() {
        entries.insert(
            format!("chapter-{}.xhtml", i + 1),
            chapter_file(&ch.title, &meta.lang, ch.content.clone()),
        );
    }
    let opf = (XML_DECL.to_owned()
        + &serialize(&opf(&chapters, &imgs, &meta, &stem, cover_name.as_deref())))
        .into_bytes();
    entries.insert("content.opf".to_string(), opf);
    Ok(Book {
        opf_key: "content.opf".to_string(),
        entries,
    })
}

fn author_of(node: &Node) -> String {
    node.children
        .iter()
        .find(|c| matches!(c, Child::El(e) if e.local() == "author"))
        .map(|c| {
            let a = c.el_ref();
            ["first-name", "middle-name", "last-name"]
                .iter()
                .filter_map(|p| a.find_child(p).map(|n| n.all_text().trim().to_string()))
                .filter(|t| !t.is_empty())
                .collect::<Vec<String>>()
                .join(" ")
        })
        .unwrap_or_default()
}

fn genre_of(title_info: &Node) -> Vec<String> {
    title_info
        .children
        .iter()
        .filter(|c| matches!(c, Child::El(e) if e.local() == "genre"))
        .map(|c| {
            let g = c.el_ref();
            // fb2 genres are either a plain text label (the common export form)
            // or the nested scheme `<genre><h1>…<max>…`.
            let max = g
                .find_child("max")
                .map(|n| n.all_text().trim().to_string())
                .unwrap_or_default();
            if max.is_empty() {
                let h1 = g
                    .find_child("h1")
                    .map(|n| n.all_text().trim().to_string())
                    .unwrap_or_default();
                if h1.is_empty() {
                    g.all_text().trim().to_string()
                } else {
                    h1
                }
            } else {
                max
            }
        })
        .filter(|v| !v.is_empty())
        .collect()
}

fn meta_of(root: &Node, description: &Node) -> Fb2Meta {
    let title_info = description.find_child("title-info");
    let title = description
        .find_local("book-title")
        .map(|n| n.all_text().trim().to_string())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| {
            title_info
                .and_then(|ti| ti.find_child("title"))
                .map(|t| t.all_text().trim().to_string())
                .unwrap_or_default()
        });
    let author = title_info
        .map(author_of)
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| {
            description
                .find_child("translate-info")
                .map(author_of)
                .unwrap_or_default()
        });
    let lang = title_info
        .and_then(|ti| {
            ti.find_child("lang")
                .map(|n| n.all_text().trim().to_string())
                .filter(|l| !l.is_empty())
                .or_else(|| ti.attr("lang").map(|l| l.to_string()))
        })
        .unwrap_or_default();
    let genres = title_info.map(genre_of).unwrap_or_default();
    // fb2 2.0 writes `<publish-info>` with a plain-text `<publisher>`; fb2 1.2
    // nests `<publisher><name>`.
    let publish = description
        .find_child("publish-info")
        .or_else(|| description.find_child("publish"));
    let publisher = publish
        .and_then(|p| p.find_child("publisher"))
        .map(|p| {
            p.find_child("name")
                .map(|n| n.all_text().trim().to_string())
                .unwrap_or_else(|| p.all_text().trim().to_string())
        })
        .unwrap_or_default();
    let year = publish
        .and_then(|p| p.find_child("year"))
        .map(|n| n.all_text().trim().to_string())
        .unwrap_or_default();
    // fb2 2.0 stores the book id in `document-info/id`; fb2 1.2 in `document-id`.
    let doc_id = description
        .find_child("document-id")
        .map(|n| n.all_text().trim().to_string())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| {
            description
                .find_local("document-info")
                .and_then(|di| di.find_child("id"))
                .map(|n| n.all_text().trim().to_string())
                .unwrap_or_default()
        });
    // `<sequence>` sits under `title-info` in exports and under `body` in the
    // schema, so it is looked up from the root.
    let sequence = root.find_local("sequence");
    Fb2Meta {
        title,
        author,
        lang,
        publisher,
        year,
        series: sequence
            .map(|s| s.attr("name").unwrap_or(""))
            .unwrap_or_default()
            .to_string(),
        series_index: sequence
            .map(|s| s.attr("number").unwrap_or(""))
            .unwrap_or_default()
            .to_string(),
        doc_id,
        genres,
    }
}

/// Every `<binary>`, decoded and keyed under `images/`; two binaries with the same
/// basename get the `{stem}_{n}.{ext}` collision rule step 6 already uses, so no
/// entry is silently overwritten.
fn images_of(root: &Node) -> Result<Vec<Img>> {
    let mut out: Vec<Img> = Vec::new();
    for b in root.find_all_local("binary") {
        // fb2 2.0 names a binary by `name`; real exports (Elib2Ebook, FBE) use
        // `id` and reference it as `href="#id"`, so both spellings key the map.
        let name = b
            .attr("name")
            .or_else(|| b.attr("id"))
            .unwrap_or("")
            .trim()
            .to_string();
        if name.is_empty() {
            return Err(anyhow::anyhow!(
                "fb2 binary element has no name or id attribute"
            ));
        }
        // `encoding` is fixed to base64 by the schema, and exports omit it.
        let enc = b.attr("encoding").unwrap_or("").trim();
        if !enc.is_empty() && enc != "base64" {
            return Err(anyhow::anyhow!(
                "fb2 binary {name}: encoding {enc} is not base64"
            ));
        }
        let content_type = b.attr("content-type").unwrap_or("").trim().to_lowercase();
        let payload: String = b.children.iter().fold(String::new(), |mut acc, c| {
            if let Child::Text(t) = c {
                acc.push_str(t);
            }
            acc
        });
        // `STANDARD` rejects the newlines fb2 wraps its base64 with, so strip all whitespace.
        let stripped: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(stripped)
            .with_context(|| format!("fb2 base64 image {name} failed to decode"))?;
        // The extension decides both the media-type and the image step's
        // `should_process`; real files lie about `content-type` (a `.png`
        // labelled `image/jpg`), so the name's extension wins and a name with no
        // extension takes its type from `content-type`.
        let base = basename(&name);
        let (stem, ext) = match base.rsplit_once('.') {
            Some((s, e)) => (s.to_string(), e.to_ascii_lowercase()),
            None => (base.clone(), ext_of(&content_type)),
        };
        let mut key = format!("images/{stem}.{ext}");
        let mut n = 2;
        while out.iter().any(|i| i.key == key) {
            key = format!("images/{stem}_{n}.{ext}");
            n += 1;
        }
        out.push(Img {
            key,
            bytes,
            media_type: media_type(&ext, &content_type),
            fb2_name: name,
        });
    }
    Ok(out)
}

/// Extension for a binary whose name has none, from its `content-type`.
fn ext_of(content_type: &str) -> String {
    match content_type {
        "image/png" => "png",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/bmp" => "bmp",
        "image/svg+xml" => "svg",
        _ => "jpg",
    }
    .to_string()
}

/// Media-type for the manifest: the known extensions first, then a `content-type`
/// that is at least an image, then jpeg. `image/jpg` (a common export spelling)
/// is not a registered type, so it never reaches the manifest verbatim.
fn media_type(ext: &str, content_type: &str) -> String {
    match ext {
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "jpg" | "jpeg" => "image/jpeg",
        _ => {
            if content_type == "image/jpg" {
                "image/jpeg"
            } else if content_type.starts_with("image/") {
                content_type
            } else {
                "image/jpeg"
            }
        }
    }
    .to_string()
}

/// Chapters: a `<section>` at depth 0 or 1 (a book part, then its chapters)
/// starts its own chapter file; deeper sections stay inside as headings. A run
/// of non-section content is a chapter titled `Chapter {n}`. Document order
/// across every `<body>`.
fn chapters_of(root: &Node, images: &HashMap<String, String>) -> Result<Vec<Chapter>> {
    let bodies: Vec<&Node> = root
        .children
        .iter()
        .filter_map(|c| match c {
            Child::El(el) if el.local() == "body" => Some(el),
            _ => None,
        })
        .collect();
    if bodies.is_empty() {
        return Err(anyhow::anyhow!("fb2 has no <body>"));
    }
    let mut split = Split::default();
    for body in bodies {
        split.walk(body.children.iter().collect(), 0, images);
        split.flush();
    }
    if split.chapters.is_empty() {
        return Err(anyhow::anyhow!("fb2 body is empty"));
    }
    Ok(split.chapters)
}

#[derive(Default)]
struct Split {
    chapters: Vec<Chapter>,
    cur: Vec<Child>,
    title: String,
}

impl Split {
    fn flush(&mut self) {
        if self.cur.is_empty() {
            return;
        }
        let content = std::mem::take(&mut self.cur);
        let title = if self.title.is_empty() {
            format!("Chapter {}", self.chapters.len() + 1)
        } else {
            std::mem::take(&mut self.title)
        };
        self.chapters.push(Chapter { title, content });
    }

    /// `depth` is the section nesting level: below 2 a section becomes a chapter
    /// with an `h1`, at 2 and deeper it is one heading level deeper than its
    /// chapter.
    fn walk(&mut self, children: Vec<&Child>, depth: usize, images: &HashMap<String, String>) {
        for child in children {
            if let Child::El(el) = child
                && el.local() == "section"
            {
                let title = el
                    .find_child("title")
                    .map(|t| t.all_text().trim().to_string())
                    .unwrap_or_default();
                if depth < 2 {
                    self.flush();
                    // Exports use punctuation-only section titles (`***`) as
                    // chapter markers; a TOC entry of `***` is not navigable, so
                    // those sections get a numbered title.
                    let title = if title.chars().any(|c| c.is_alphanumeric()) {
                        title
                    } else {
                        format!("Chapter {}", self.chapters.len() + 1)
                    };
                    self.title = title.clone();
                    self.cur.push(Child::El(heading(1, &title)));
                } else if !title.is_empty() {
                    self.cur.push(Child::El(heading(depth, &title)));
                }
                self.walk(
                    el.children
                        .iter()
                        .filter(|c| !matches!(c, Child::El(e) if e.local() == "title"))
                        .collect(),
                    depth + 1,
                    images,
                );
                continue;
            }
            for c in convert_child(child, images, depth) {
                // Whitespace at the start of a chapter is not content.
                if let Child::Text(t) = &c
                    && t.trim().is_empty()
                    && self.cur.is_empty()
                {
                    continue;
                }
                self.cur.push(c);
            }
        }
    }
}

fn heading(level: usize, text: &str) -> Node {
    let mut h = Node::new(&format!("h{}", level.min(6)));
    h.children.push(Child::Text(text.to_string()));
    h
}

fn convert_child(child: &Child, images: &HashMap<String, String>, depth: usize) -> Vec<Child> {
    match child {
        Child::Text(t) => vec![Child::Text(t.clone())],
        Child::El(el) => convert_node(el, images, depth),
    }
}

fn convert_children(node: &Node, images: &HashMap<String, String>, depth: usize) -> Vec<Child> {
    let mut out: Vec<Child> = Vec::new();
    for c in &node.children {
        out.extend(convert_child(c, images, depth));
    }
    out
}

/// One fb2 element → the xhtml nodes it becomes; wrappers that map to one node
/// return a one-element vec, flattening wrappers return their converted children.
fn convert_node(node: &Node, images: &HashMap<String, String>, depth: usize) -> Vec<Child> {
    let name = node.local();
    match name.as_str() {
        "p" => {
            let mut el = Node::new("p");
            if let Some(style) = node.attr("style")
                && !style.is_empty()
            {
                el.set_attr("class", style);
            }
            el.children = convert_children(node, images, depth);
            vec![Child::El(el)]
        }
        "empty-line" => {
            let mut el = Node::new("p");
            el.set_attr("class", "empty-line");
            // A truly empty `p` is deleted by the whitespace step, so keep one nbsp.
            el.children.push(Child::Text("\u{a0}".to_string()));
            vec![Child::El(el)]
        }
        "image" => {
            // Exports reference a binary as `href="#id"`, plain names as
            // `href="cover.png"`; the leading fragment marker is not part of the key.
            let href = node.attr_local("href").unwrap_or("");
            let href = href.strip_prefix('#').unwrap_or(href);
            match images.get(href) {
                Some(key) => {
                    let mut img = Node::new("img");
                    img.set_attr("src", key);
                    img.set_attr("alt", "");
                    vec![Child::El(img)]
                }
                None => Vec::new(),
            }
        }
        "poem" | "stanza" | "epigraph" | "cite" | "footnote" | "table" | "text-area" | "source" => {
            let mut el = Node::new("div");
            el.set_attr("class", &name);
            el.children = convert_children(node, images, depth);
            vec![Child::El(el)]
        }
        "section" => {
            let title = node
                .find_child("title")
                .map(|t| t.all_text().trim().to_string())
                .unwrap_or_default();
            let mut out: Vec<Child> = Vec::new();
            if !title.is_empty() {
                out.push(Child::El(heading(depth + 1, &title)));
            }
            for c in &node.children {
                if matches!(c, Child::El(e) if e.local() == "title") {
                    continue;
                }
                out.extend(convert_child(c, images, depth + 1));
            }
            out
        }
        "style" => {
            let class = node.attr("name").unwrap_or("");
            let block = node
                .children
                .iter()
                .any(|c| matches!(c, Child::El(e) if BLOCK_CHILDREN.contains(&e.local().as_str())));
            let mut el = Node::new(if block { "div" } else { "span" });
            if !class.is_empty() {
                el.set_attr("class", class);
            }
            el.children = convert_children(node, images, depth);
            vec![Child::El(el)]
        }
        "strong" | "em" | "strike" | "sup" | "sub" | "abbr" => {
            let tag = match name.as_str() {
                "strong" => "b",
                "em" => "i",
                "strike" => "del",
                other => other,
            };
            let mut el = Node::new(tag);
            el.children = convert_children(node, images, depth);
            vec![Child::El(el)]
        }
        "v" => {
            // A fb2 verse line: one `p` per `<v>`, so poems keep their line breaks.
            let mut el = Node::new("p");
            el.set_attr("class", "v");
            el.children = convert_children(node, images, depth);
            vec![Child::El(el)]
        }
        "date" | "title" | "subtitle" | "genre-title" | "text-author" => {
            // fb2 allows these inline, and as a block wrapper at body level
            // (`<title><p>…</p></title>` is the title page), where `span` around
            // a `p` is invalid xhtml.
            let block = node
                .children
                .iter()
                .any(|c| matches!(c, Child::El(e) if BLOCK_CHILDREN.contains(&e.local().as_str())));
            let mut el = Node::new(if block { "div" } else { "span" });
            el.set_attr("class", &name);
            el.children = convert_children(node, images, depth);
            vec![Child::El(el)]
        }
        "anchor" => {
            let mut el = Node::new("span");
            if let Some(id) = node.attr("name") {
                el.set_attr("id", id);
            }
            el.children = convert_children(node, images, depth);
            vec![Child::El(el)]
        }
        "link" => {
            let mut el = Node::new("a");
            el.set_attr("href", node.attr_local("href").unwrap_or(""));
            el.children = convert_children(node, images, depth);
            vec![Child::El(el)]
        }
        // Anything else keeps its content, flattened in place.
        _ => convert_children(node, images, depth),
    }
}

fn chapter_file(title: &str, lang: &str, content: Vec<Child>) -> Vec<u8> {
    let mut html = Node::new("html");
    html.set_attr("xmlns", "http://www.w3.org/1999/xhtml");
    if !lang.is_empty() {
        html.set_attr("xml:lang", lang);
    }
    let mut head = Node::new("head");
    let mut t = Node::new("title");
    t.children.push(Child::Text(title.to_string()));
    head.children.push(Child::El(t));
    let mut link = Node::new("link");
    link.set_attr("rel", "stylesheet");
    link.set_attr("type", "text/css");
    link.set_attr("href", "styles.css");
    head.children.push(Child::El(link));
    html.children.push(Child::El(head));
    let mut body = Node::new("body");
    body.children = content;
    html.children.push(Child::El(body));
    (XML_DECL.to_owned() + &serialize(&html)).into_bytes()
}

fn opf(
    chapters: &[Chapter],
    imgs: &[Img],
    meta: &Fb2Meta,
    stem: &str,
    cover: Option<&str>,
) -> Node {
    let mut pkg = Node::new("package");
    pkg.set_attr("xmlns", "http://www.idpf.org/2007/opf");
    pkg.set_attr("version", "3.0");
    pkg.set_attr("unique-identifier", "bookid");
    if !meta.lang.is_empty() {
        pkg.set_attr("xml:lang", &meta.lang);
    }
    let mut md = Node::new("metadata");
    if !meta.title.is_empty() {
        md.children.push(Child::El(dc("title", &meta.title)));
    }
    if !meta.lang.is_empty() {
        md.children.push(Child::El(dc("language", &meta.lang)));
    }
    if !meta.author.is_empty() {
        md.children.push(Child::El(dc("creator", &meta.author)));
    }
    let identifier = if meta.doc_id.is_empty() {
        format!("urn:uuid:xtesync-{stem}")
    } else {
        meta.doc_id.clone()
    };
    let mut id = dc("identifier", &identifier);
    id.set_attr("id", "bookid");
    md.children.push(Child::El(id));
    for genre in &meta.genres {
        md.children.push(Child::El(dc("subject", genre)));
    }
    if !meta.publisher.is_empty() {
        md.children
            .push(Child::El(dc("publisher", &meta.publisher)));
    }
    if !meta.year.is_empty() {
        md.children.push(Child::El(dc("date", &meta.year)));
    }
    if !meta.series.is_empty() {
        let mut m = Node::new("meta");
        m.set_attr("name", "series");
        m.set_attr("content", &meta.series);
        md.children.push(Child::El(m));
        if !meta.series_index.is_empty() {
            let mut mi = Node::new("meta");
            mi.set_attr("name", "series:index");
            mi.set_attr("content", &meta.series_index);
            md.children.push(Child::El(mi));
        }
    }
    pkg.children.push(Child::El(md));

    // The media-types below are the ones `structure::find_content_files` dispatches
    // on: chapters → xhtml, css → css, `image/*` → images.
    let mut man = Node::new("manifest");
    push_item(&mut man, "css", "styles.css", "text/css");
    for i in 1..=chapters.len() {
        push_item(
            &mut man,
            &format!("chapter-{i}"),
            &format!("chapter-{i}.xhtml"),
            "application/xhtml+xml",
        );
    }
    for (i, img) in imgs.iter().enumerate() {
        let mut item = Node::new("item");
        item.set_attr("id", &format!("img-{i}"));
        item.set_attr("href", &quote_path(&img.key));
        item.set_attr("media-type", &img.media_type);
        if cover == Some(img.fb2_name.as_str()) {
            item.set_attr("properties", "cover-image");
        }
        man.children.push(Child::El(item));
    }
    pkg.children.push(Child::El(man));

    // `toc="ncx"` with no ncx item: step 17 (`structure::fix_toc`) generates the
    // NCX from the spine chapters and adds the item.
    let mut spine = Node::new("spine");
    spine.set_attr("toc", "ncx");
    for i in 1..=chapters.len() {
        let mut r = Node::new("itemref");
        r.set_attr("idref", &format!("chapter-{i}"));
        spine.children.push(Child::El(r));
    }
    pkg.children.push(Child::El(spine));
    pkg
}

fn dc(name: &str, value: &str) -> Node {
    let mut n = Node::new(&format!("dc:{name}"));
    n.set_attr("xmlns:dc", DC_NS);
    n.children.push(Child::Text(value.to_string()));
    n
}

fn push_item(man: &mut Node, id: &str, href: &str, media: &str) {
    let mut item = Node::new("item");
    item.set_attr("id", id);
    item.set_attr("href", href);
    item.set_attr("media-type", media);
    man.children.push(Child::El(item));
}
