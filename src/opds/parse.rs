//! Feed parsing: Atom feed, entry and link extraction, plus the OpenSearch template.

use anyhow::{Context as _, Result};
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;
use url::Url;

use crate::opds::{Entry, Feed, Link};

/// Parses an OPDS Atom feed. Namespace prefixes are ignored; matching is on local names.
pub fn parse_feed(xml: &str) -> Result<Feed> {
    let mut reader = Reader::from_str(xml);
    let mut feed = Feed {
        id: String::new(),
        title: String::new(),
        links: Vec::new(),
        entries: Vec::new(),
        total: None,
        per_page: None,
    };
    // Raw markup of the current entry's summary/content element; Calibre stores book
    // comments as HTML, so the child tags are re-serialised instead of flattened.
    let mut in_summary = false;
    let mut summary_markup = String::new();
    // Text accumulation keyed by the element we are inside.
    let mut text = String::new();
    let mut entry: Option<Entry> = None;
    let mut inside_entry = false;
    let mut author = String::new();
    let mut in_author_name = false;

    loop {
        match reader.read_event()? {
            Event::Eof => break,
            Event::Start(el) => {
                let name = el.name().local_name().into_inner().to_string();
                if in_summary {
                    summary_markup.push('<');
                    summary_markup.push_str(&name);
                    push_attrs(&el, &mut summary_markup);
                    summary_markup.push('>');
                } else {
                    match name.as_bytes() {
                        b"entry" => {
                            inside_entry = true;
                            summary_markup.clear();
                            entry = Some(Entry {
                                id: String::new(),
                                title: String::new(),
                                author: String::new(),
                                updated: String::new(),
                                summary: String::new(),
                                links: Vec::new(),
                                num_entries: None,
                            });
                        }
                        b"summary" | b"content" if inside_entry => {
                            in_summary = true;
                            text.clear();
                        }
                        b"author" => author = String::new(),
                        b"name" if inside_entry => in_author_name = true,
                        _ => text.clear(),
                    }
                }
            }
            Event::Empty(el) => {
                if in_summary {
                    let name = el.name().local_name().into_inner().to_string();
                    summary_markup.push('<');
                    summary_markup.push_str(&name);
                    push_attrs(&el, &mut summary_markup);
                    summary_markup.push_str("/>");
                } else {
                    let link = read_link(&el)?;
                    match &mut entry {
                        Some(e) => e.links.push(link),
                        None => feed.links.push(link),
                    }
                }
            }
            Event::Text(t) => {
                let s = t.xml10_content();
                if in_summary {
                    summary_markup.push_str(&s);
                } else {
                    text.push_str(&s);
                    if in_author_name {
                        author.push_str(&s);
                    }
                }
            }
            Event::GeneralRef(r) => {
                if in_summary {
                    summary_markup.push('&');
                    summary_markup.push_str(r.as_ref());
                    summary_markup.push(';');
                } else {
                    let entity = format!("&{};", r.as_ref());
                    let s = quick_xml::escape::unescape(&entity)
                        .with_context(|| format!("entity {entity} is not decodable"))?;
                    text.push_str(&s);
                    if in_author_name {
                        author.push_str(&s);
                    }
                }
            }
            Event::End(el) => {
                let name = el.name().local_name().into_inner().to_string();
                if in_summary {
                    if matches!(name.as_bytes(), b"summary" | b"content") {
                        in_summary = false;
                        if let Some(e) = &mut entry {
                            e.summary = std::mem::take(&mut summary_markup);
                        }
                        text.clear();
                    } else {
                        summary_markup.push_str("</");
                        summary_markup.push_str(&name);
                        summary_markup.push('>');
                    }
                } else {
                    match name.as_bytes() {
                        b"title" => {
                            if let Some(e) = &mut entry {
                                e.title = std::mem::take(&mut text);
                            } else {
                                feed.title = std::mem::take(&mut text);
                            }
                        }
                        b"id" => {
                            if let Some(e) = &mut entry {
                                e.id = std::mem::take(&mut text);
                            } else {
                                feed.id = std::mem::take(&mut text);
                            }
                        }
                        b"updated" => {
                            if let Some(e) = &mut entry {
                                e.updated = std::mem::take(&mut text);
                            }
                        }
                        b"totalResults" => {
                            let n = text.trim().parse().ok();
                            if let Some(e) = &mut entry {
                                e.num_entries = n;
                            } else {
                                feed.total = n;
                            }
                        }
                        b"itemsPerPage" => {
                            if !inside_entry {
                                feed.per_page = text.trim().parse().ok();
                            }
                        }
                        b"name" => in_author_name = false,
                        b"author" => {
                            if let Some(e) = &mut entry {
                                e.author = std::mem::take(&mut author);
                            }
                        }
                        b"entry" => {
                            if let Some(e) = entry.take() {
                                feed.entries.push(e);
                            }
                            inside_entry = false;
                            text.clear();
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    Ok(feed)
}

/// Re-serialises an element's attributes into the captured summary markup.
fn push_attrs(el: &BytesStart, out: &mut String) {
    for attr in el.attributes() {
        let attr = match attr {
            Ok(a) => a,
            Err(_) => continue,
        };
        out.push(' ');
        out.push_str(attr.key.local_name().into_inner());
        out.push_str("=\"");
        let value = String::from(attr.value);
        out.push_str(&quick_xml::escape::escape(&value));
        out.push('"');
    }
}

fn read_link(el: &BytesStart) -> Result<Link> {
    let mut link = Link {
        rel: String::new(),
        href: String::new(),
        mime: String::new(),
        title: String::new(),
    };
    for attr in el.attributes() {
        let attr = attr?;
        let key = attr.key.local_name().into_inner().to_string();
        let value = attr
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)?
            .to_string();
        match key.as_str() {
            "rel" => link.rel = value,
            "href" => link.href = value,
            "type" => link.mime = value,
            "title" => link.title = value,
            _ => {}
        }
    }
    Ok(link)
}

/// Resolves `href` against the feed URL the way Atom requires (base of the feed document).
pub fn resolve(base: &Url, href: &str) -> Result<Url> {
    base.join(href)
        .with_context(|| format!("resolving link {href} against {base}"))
}

/// Human-readable label from an OPDS `rel`, used when a link carries no title.
pub(crate) fn humanize_rel(rel: &str) -> String {
    let rest = rel
        .strip_prefix("urn:opds:cpl:nav:")
        .or_else(|| rel.strip_prefix("urn:opds:nav:"))
        .unwrap_or(rel);
    if rest.is_empty() {
        return rel.to_string();
    }
    let mut label = rest.replace(':', " ");
    label[..1].make_ascii_uppercase();
    label
}

/// Template URL of an OpenSearchDescription document: the first `Url` element's
/// `template` attribute.
pub fn parse_opensearch_template(xml: &str) -> Option<String> {
    let mut reader = Reader::from_str(xml);
    loop {
        match reader.read_event() {
            Ok(Event::Empty(el)) | Ok(Event::Start(el)) => {
                if el.name().as_ref() == "Url" {
                    for attr in el.attributes() {
                        if let Ok(attr) = attr
                            && attr.key.local_name().as_ref() == "template"
                        {
                            return Some(
                                attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                                    .ok()?
                                    .to_string(),
                            );
                        }
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom" xmlns:opensearch="http://a9.com/-/spec/opensearch/1.1/">
  <id>urn:opds:root</id>
  <title>OPDS Catalog</title>
  <link rel="self" href="/api/v1/opds" type="application/atom+xml;profile=opds-catalog;kind=navigation"/>
  <link rel="start" href="/api/v1/opds" type="application/atom+xml;profile=opds-catalog;kind=navigation"/>
  <link rel="urn:opds:nav:shelves" href="/api/v1/opds/shelves" type="application/atom+xml;profile=opds-catalog;kind=navigation"/>
  <link rel="search" href="/api/v1/opds/search?query={searchTerms}" type="application/opensearchdescription+xml"/>
  <entry>
    <title>Shelves</title>
    <link rel="urn:opds:nav:shelves" href="/api/v1/opds/shelves" type="application/atom+xml;profile=opds-catalog;kind=navigation"/>
  </entry>
  <entry>
    <title>Sci-Fi</title>
    <link rel="urn:opds:cpl:shelf:12345" href="/api/v1/opds/shelf/12345" type="application/atom+xml;profile=opds-catalog;kind=acquisition"/>
  </entry>
</feed>"#;

    const SHELF: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <id>urn:opds:shelf:12345</id>
  <title>Sci-Fi</title>
  <link rel="self" href="/api/v1/opds/shelf/12345" type="application/atom+xml;profile=opds-catalog;kind=acquisition"/>
  <entry>
    <id>urn:uuid:book-1</id>
    <title>Dune</title>
    <author><name>Frank Herbert</name></author>
    <updated>2024-01-02T00:00:00Z</updated>
    <summary>The desert planet</summary>
    <link rel="http://opds-spec.org/acquisition" href="/api/v1/opds/book/1/download" type="application/epub+zip"/>
  </entry>
</feed>"#;

    #[test]
    fn parses_navigation_links_and_shelves() {
        let feed = parse_feed(ROOT).unwrap();
        assert_eq!(feed.title, "OPDS Catalog");
        assert_eq!(
            feed.search_link().unwrap().href,
            "/api/v1/opds/search?query={searchTerms}"
        );
        let shelves = feed.shelves();
        assert_eq!(shelves.len(), 1);
        assert_eq!(shelves[0].title, "Sci-Fi");
        assert_eq!(shelves[0].href, "/api/v1/opds/shelf/12345");
        assert!(
            feed.nav()
                .iter()
                .any(|n| n.title == "Shelves" && n.href == "/api/v1/opds/shelves")
        );
    }

    /// Grimmory-style root: navigation lives in entries, not feed links.
    const GRIMMORY: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom" xmlns:opds="http://opds-spec.org/2010/catalog">
  <id>urn:booklore:root</id>
  <title>Grimmory Catalog</title>
  <updated>2024-01-01T00:00:00Z</updated>
  <link rel="self" href="/api/v1/opds" type="application/atom+xml;profile=opds-catalog;kind=navigation"/>
  <link rel="search" type="application/opensearchdescription+xml" title="Search" href="/api/v1/opds/search.opds"/>
  <entry>
    <title>All Books</title>
    <id>urn:booklore:catalog:all</id>
    <link rel="subsection" href="/api/v1/opds/catalog?page=1&amp;size=50" type="application/atom+xml;profile=opds-catalog;kind=acquisition"/>
    <content type="text">Browse all available books</content>
  </entry>
  <entry>
    <title>Shelves</title>
    <id>urn:booklore:navigation:shelves</id>
    <link rel="subsection" href="/api/v1/opds/shelves" type="application/atom+xml;profile=opds-catalog;kind=navigation"/>
  </entry>
</feed>"#;

    #[test]
    fn entry_subsection_links_become_navigation() {
        let feed = parse_feed(GRIMMORY).unwrap();
        let nav: Vec<(String, String)> =
            feed.nav().into_iter().map(|n| (n.title, n.href)).collect();
        assert_eq!(
            nav,
            [
                (
                    "All Books".to_string(),
                    "/api/v1/opds/catalog?page=1&size=50".to_string()
                ),
                ("Shelves".to_string(), "/api/v1/opds/shelves".to_string())
            ]
        );
        assert_eq!(
            feed.shelves().len(),
            0,
            "root entries are navigation, not shelves"
        );
        assert_eq!(feed.entries[0].summary, "Browse all available books");
    }

    #[test]
    fn opensearch_document_template_is_parsed() {
        let doc = r#"<?xml version="1.0" encoding="UTF-8"?>
<OpenSearchDescription xmlns="http://a9.com/-/spec/opensearch/1.1/">
  <ShortName>Grimmory</ShortName>
  <Url type="application/atom+xml;profile=opds-catalog;kind=acquisition"
       template="/api/v1/opds/catalog?q={searchTerms}&amp;page=1&amp;size=50"/>
</OpenSearchDescription>"#;
        assert_eq!(
            parse_opensearch_template(doc),
            Some("/api/v1/opds/catalog?q={searchTerms}&page=1&size=50".to_string())
        );
        assert_eq!(parse_opensearch_template("<OpenSearchDescription/>"), None);
    }

    #[test]
    fn parses_entry_fields_and_acquisition() {
        let feed = parse_feed(SHELF).unwrap();
        let entry = &feed.entries[0];
        assert_eq!(entry.title, "Dune");
        assert_eq!(entry.author, "Frank Herbert");
        assert_eq!(entry.summary, "The desert planet");
        let link = entry.acquisition().unwrap();
        assert_eq!(link.mime, "application/epub+zip");
        assert_eq!(entry.download_name().unwrap(), "Dune.epub");
    }

    #[test]
    fn fb2_acquisition_names_the_fb2_extension() {
        // Grimmory's download href has no filename, so the extension comes from the MIME.
        let entry = Entry {
            id: "urn:booklore:book:5".to_string(),
            title: "Покоритель Звездных врат".to_string(),
            author: String::new(),
            updated: String::new(),
            summary: String::new(),
            links: vec![Link {
                rel: "http://opds-spec.org/acquisition".to_string(),
                href: "http://opds.local:6060/api/v1/opds/5/download?fileId=7".to_string(),
                mime: "application/x-fictionbook+xml".to_string(),
                title: "FB2".to_string(),
            }],
            num_entries: None,
        };
        assert!(
            entry.acquisition().is_some(),
            "the fb2 mime is an acquisition"
        );
        assert_eq!(
            entry.download_name().unwrap(),
            "Покоритель Звездных врат.fb2"
        );
    }

    #[test]
    fn resolves_relative_links_against_feed_url() {
        let base = Url::parse("http://opds.local:6060/api/v1/opds/shelf/12345").unwrap();
        let u = resolve(&base, "/api/v1/opds/book/1/download").unwrap();
        assert_eq!(
            u.as_str(),
            "http://opds.local:6060/api/v1/opds/book/1/download"
        );
    }

    #[test]
    fn escaped_text_is_decoded() {
        let xml = r#"<feed><title>Tom &amp; Jerry</title></feed>"#;
        let feed = parse_feed(xml).unwrap();
        assert_eq!(feed.title, "Tom & Jerry");
    }

    #[test]
    fn named_html_entities_in_feed_text_decode() {
        // The XML reader requires the closing `;` (semicolon-less refs are `html.rs`'s
        // job); the fix is that named entities beyond the five XML built-ins decode
        // instead of failing the whole feed.
        let xml = r#"<feed><title>A &nbsp; B &mdash; C &#x41D;</title></feed>"#;
        let feed = parse_feed(xml).expect("named HTML entities must not fail the feed");
        assert_eq!(feed.title, "A \u{a0} B \u{2014} C \u{41d}");
    }

    #[test]
    fn acquisition_by_mime_without_rel() {
        let xml = r#"<feed><entry><title>B</title><link href="/f.epub" type="application/epub+zip"/></entry></feed>"#;
        let feed = parse_feed(xml).unwrap();
        assert!(feed.entries[0].acquisition().is_some());
    }
}
