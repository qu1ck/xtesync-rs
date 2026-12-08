//! OPDS 1.2 client: feed parsing (Atom), navigation, shelves, search, acquisition.
//!
//! The feed types the app renders live here; `parse` reads an Atom document,
//! `client` talks to the server.

pub mod client;
pub mod parse;

pub use client::OpdsClient;
pub use parse::{parse_feed, parse_opensearch_template, resolve};

use serde::Serialize;

use crate::opds::parse::humanize_rel;

/// A link inside an Atom feed or entry.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Link {
    pub rel: String,
    pub href: String,
    pub mime: String,
    pub title: String,
    /// RFC 6570 template (`{?query,limit}` in `href`): not directly fetchable.
    pub templated: bool,
}

impl Link {
    /// Feed links (OPDS catalogs, any kind) are browsable; file links are not.
    /// OPDS 2.0 feeds use the `application/opds+json` media type.
    pub fn is_navigation(&self) -> bool {
        self.mime.contains("application/atom+xml") || self.mime.contains("application/opds+json")
    }

    pub fn is_shelf(&self) -> bool {
        self.rel.starts_with("urn:opds:cpl:shelf")
    }

    pub fn is_search(&self) -> bool {
        self.rel == "search"
    }

    pub fn is_acquisition(&self) -> bool {
        const ACQUISITION_REL: [&str; 3] = [
            "acquisition",
            "http://opds-spec.org/acquisition",
            "http://opds-spec.org/acquisition/open-access",
        ];
        const BOOK_MIMES: [&str; 7] = [
            "application/epub+zip",
            "application/pdf",
            "application/x-mobipocket-ebook",
            "application/x-fictionbook+xml",
            "application/x-ptl",
            "text/plain",
            "application/x-palm",
        ];
        ACQUISITION_REL.contains(&self.rel.as_str()) || BOOK_MIMES.contains(&self.mime.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub author: String,
    pub updated: String,
    pub summary: String,
    pub links: Vec<Link>,
    pub num_entries: Option<usize>,
}

impl Entry {
    /// The link to fetch the book file from the server, if the entry offers one.
    pub fn acquisition(&self) -> Option<&Link> {
        self.links.iter().find(|l| l.is_acquisition())
    }

    /// Filename to store the download under: the acquisition href's last segment
    /// when it names a file, otherwise the entry title with an extension chosen
    /// from the MIME type.
    pub fn download_name(&self) -> Option<String> {
        let link = self.acquisition()?;
        let last = link.href.rsplit('/').next()?;
        if last.contains('.') {
            return Some(last.to_string());
        }
        let ext = match link.mime.as_str() {
            "application/epub+zip" => "epub",
            // Grimmory's fb2 acquisition type is x-fictionbook+xml; other servers use the
            // label without the +xml suffix.
            "application/x-fictionbook+xml" | "application/x-fictionbook" => "fb2",
            "application/pdf" => "pdf",
            "application/x-mobipocket-ebook" => "mobi",
            // Grimmory labels both azw and azw3 Kindle files
            // application/vnd.amazon.ebook; azw3 is the modern KF8 format.
            "application/vnd.amazon.ebook" => "azw3",
            "text/plain" => "txt",
            _ => "bin",
        };
        let title: String = self
            .title
            .chars()
            .filter(|c| !matches!(c, '/' | '\\' | ':'))
            .collect();
        if title.is_empty() {
            return None;
        }
        Some(format!("{title}.{ext}"))
    }

    /// A container entry (shelf, author list, series, …): it points at a sub-feed and
    /// offers no file. Books keep their acquisition link, so acquisition wins; only a
    /// `subsection` link opens a row, so a book's `related`/`collection` catalog links
    /// (OpenLibrary author pages, categories) never render it as a shelf.
    pub fn container_link(&self) -> Option<&Link> {
        if self.acquisition().is_some() {
            return None;
        }
        self.links
            .iter()
            .find(|l| l.rel == "subsection" && l.is_navigation())
    }

    /// The sub-feed to open for a container entry.
    pub fn open_url(&self) -> Option<String> {
        self.container_link().map(|l| l.href.clone())
    }

    /// The cover to thumbnail for the book row: Calibre serves the same file under both
    /// `image` and `image/thumbnail`, so the thumbnail rel is preferred; OpenLibrary
    /// labels its `images[]` entries with the plain `cover` rel.
    pub fn cover_url(&self) -> Option<String> {
        self.links
            .iter()
            .find(|l| l.rel.ends_with("/image/thumbnail"))
            .or_else(|| self.links.iter().find(|l| l.rel.ends_with("/image")))
            .or_else(|| self.links.iter().find(|l| l.rel == "cover"))
            .map(|l| l.href.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Feed {
    pub id: String,
    pub title: String,
    pub links: Vec<Link>,
    pub entries: Vec<Entry>,
    /// Feed-level OpenSearch `totalResults` / `itemsPerPage`, when advertised.
    pub total: Option<usize>,
    pub per_page: Option<usize>,
}

impl Feed {
    /// Navigable destinations in feed order: feed-level OPDS catalog links
    /// (Calibre-web style) and entry `subsection` links (Grimmory style).
    pub fn nav(&self) -> Vec<Nav> {
        let mut out: Vec<Nav> = self
            .links
            .iter()
            .filter(|l| {
                l.is_navigation()
                    && !l.templated
                    && !matches!(
                        l.rel.as_str(),
                        "self" | "start" | "search" | "first" | "prev" | "next" | "last"
                    )
            })
            .map(|l| Nav {
                title: if l.title.is_empty() {
                    humanize_rel(&l.rel)
                } else {
                    l.title.clone()
                },
                href: l.href.clone(),
            })
            .collect();
        out.extend(self.entries.iter().filter_map(|e| {
            let link = e
                .links
                .iter()
                .find(|l| l.rel == "subsection" && l.is_navigation())?;
            Some(Nav {
                title: e.title.clone(),
                href: link.href.clone(),
            })
        }));
        out
    }

    /// Shelf entries in a root feed, marked by Calibre-web's `urn:opds:cpl:shelf:<uuid>` rel.
    pub fn shelves(&self) -> Vec<Shelf> {
        self.entries
            .iter()
            .filter_map(|e| {
                let link = e.links.iter().find(|l| l.is_shelf())?;
                Some(Shelf {
                    title: e.title.clone(),
                    href: link.href.clone(),
                })
            })
            .collect()
    }

    /// Every entry of a shelves sub-feed is a shelf (Grimmory marks them with plain
    /// `subsection` links).
    pub fn shelves_feed(&self) -> Vec<Shelf> {
        self.entries
            .iter()
            .filter_map(|e| {
                let link = e.links.iter().find(|l| l.is_navigation())?;
                Some(Shelf {
                    title: e.title.clone(),
                    href: link.href.clone(),
                })
            })
            .collect()
    }

    /// OpenSearch search link, if the feed advertises one.
    pub fn search_link(&self) -> Option<&Link> {
        self.links.iter().find(|l| l.is_search())
    }

    /// `rel="next"` / `rel="prev"` paging links; the app follows the URLs the feed advertises.
    pub fn page_link(&self, rel: &str) -> Option<&Link> {
        self.links
            .iter()
            .find(|l| l.rel == rel && l.is_navigation())
    }
}

/// A navigable destination: a title to show and the feed to fetch.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Nav {
    pub title: String,
    pub href: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Shelf {
    pub title: String,
    pub href: String,
}
