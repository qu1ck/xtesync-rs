//! The OPDS client: root navigation and shelves, paging, search, cover and book bytes.

use anyhow::{Context as _, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use url::Url;

use crate::config::ServerConfig;
use crate::http::{LastLog, send_and_record};
use crate::opds::parse::{parse_feed, parse_opensearch_template, resolve};
use crate::opds::{Entry, Feed, Nav, Shelf};

#[derive(Clone)]
pub struct OpdsClient {
    http: reqwest::Client,
    base_url: Url,
    username: String,
    password: String,
    /// The last request this client made, shared across its clones.
    last: LastLog,
}

impl OpdsClient {
    pub fn new(cfg: &ServerConfig) -> Result<Self> {
        let base_url = Url::parse(&cfg.base_url)
            .with_context(|| format!("invalid OPDS base_url {}", cfg.base_url))?;
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::limited(10))
            .build()
            .context("building HTTP client")?;
        Ok(Self {
            http,
            base_url,
            username: cfg.username.clone(),
            password: cfg.password.clone(),
            last: LastLog::default(),
        })
    }

    pub fn base_url(&self) -> &Url {
        &self.base_url
    }

    /// The last request this client made, shared across its clones.
    pub fn last(&self) -> Option<crate::http::LastRequest> {
        self.last.last()
    }

    /// GET with the configured HTTP Basic credentials.
    fn get(&self, url: &Url) -> reqwest::RequestBuilder {
        self.http
            .get(url.as_str())
            .basic_auth(&self.username, Some(&self.password))
    }

    /// GETs an OPDS feed and parses it; links in the returned feed are resolved
    /// against `url` so callers can fetch them directly.
    pub async fn feed(&self, url: &Url) -> Result<Feed> {
        let resp = send_and_record(&self.last, self.get(url), "GET", url.as_str(), "").await?;
        let status = resp.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            bail!("OPDS login failed for {url} (401); check config username/password");
        }
        if !status.is_success() {
            bail!("GET {url} returned {status}");
        }
        let body = resp.text().await.context("reading feed body")?;
        let mut feed = parse_feed(&body)?;
        for link in &mut feed.links {
            link.href = resolve(url, &link.href)?.to_string();
        }
        for entry in &mut feed.entries {
            for link in &mut entry.links {
                link.href = resolve(url, &link.href)?.to_string();
            }
        }
        Ok(feed)
    }

    pub async fn root(&self) -> Result<Feed> {
        self.feed(&self.base_url.clone()).await
    }

    pub async fn shelves(&self) -> Result<Vec<Shelf>> {
        Ok(self.browse().await?.1)
    }

    /// Root navigation entries plus the shelf list, in one pass: Calibre-web lists
    /// shelf entries in the root feed (`urn:opds:cpl:shelf:<uuid>`); Grimmory keeps
    /// them in a `Shelves` sub-feed.
    pub async fn browse(&self) -> Result<(Vec<Nav>, Vec<Shelf>)> {
        let root = self.root().await?;
        let nav = root.nav();
        let direct = root.shelves();
        if !direct.is_empty() {
            return Ok((nav, direct));
        }
        let target = nav.iter().find(|n| n.title.eq_ignore_ascii_case("shelves"));
        match target {
            Some(n) => {
                let url = Url::parse(&n.href).context("shelves link is not a URL")?;
                Ok((nav, self.feed(&url).await?.shelves_feed()))
            }
            None => Ok((nav, Vec::new())),
        }
    }

    /// Runs a server-side search using the OpenSearch template the root advertises.
    /// Falls back to appending `?query=...` when no template is advertised.
    /// Returns the searched URL (the crumb) with the parsed feed.
    pub async fn search(&self, query: &str) -> Result<(Url, Feed)> {
        let root = self.root().await?;
        let template = self.search_template(&root).await?;
        let url = match template {
            Some(t) if t.contains("{searchTerms}") => {
                let encoded =
                    url::form_urlencoded::byte_serialize(query.as_bytes()).collect::<String>();
                let filled = t.replace("{searchTerms}", &encoded);
                resolve(&self.base_url, &filled).with_context(|| format!("search template {t}"))?
            }
            _ => {
                let mut url = self.base_url.clone();
                url.query_pairs_mut().append_pair("query", query);
                url
            }
        };
        Ok((url.clone(), self.feed(&url).await?))
    }

    /// Template URL for server-side search: the `rel="search"` href when it is itself a
    /// template (Calibre-web), otherwise the OpenSearchDescription document that URL
    /// points at (Grimmory's `search.opds`).
    pub async fn search_template(&self, root: &Feed) -> Result<Option<String>> {
        let Some(link) = root.search_link() else {
            return Ok(None);
        };
        if link.href.contains("{searchTerms}") {
            return Ok(Some(link.href.clone()));
        }
        let url = Url::parse(&link.href).context("search link is not a URL")?;
        let body = self.bytes(&url).await?;
        Ok(parse_opensearch_template(&String::from_utf8_lossy(&body)))
    }

    /// Downloads a book file into `dest_dir` and returns the written path.
    ///
    /// A name already in `dest_dir` belongs to another book unless the
    /// download manifest records it as this entry's own file from this
    /// server - a re-download, which replaces it. A real collision takes
    /// the other book's author (`Title - Author.ext`) when the authors
    /// differ, else the first free `Title (n).ext` number suffix.
    pub async fn download(&self, entry: &Entry, dest_dir: &Path) -> Result<PathBuf> {
        let link = entry
            .acquisition()
            .context("entry has no acquisition link")?;
        let url = Url::parse(&link.href).context("acquisition link is not a URL")?;
        let name = entry
            .download_name()
            .unwrap_or_else(|| "book.epub".to_string());
        let name = sanitize_name(&name).context("download name is empty")?;
        std::fs::create_dir_all(dest_dir)
            .with_context(|| format!("creating {}", dest_dir.display()))?;
        let mut manifest = load_manifest(dest_dir);
        let name = resolve_staging_name(dest_dir, entry, &name, self.base_url.as_str(), &manifest);
        let path = dest_dir.join(&name);
        let bytes = self.bytes(&url).await?;
        std::fs::write(&path, bytes).with_context(|| format!("writing {}", path.display()))?;
        manifest.insert(
            name.clone(),
            DownloadRecord {
                id: entry.id.clone(),
                author: entry.author.clone(),
                server: self.base_url.as_str().to_string(),
            },
        );
        save_manifest(dest_dir, &mut manifest)
            .with_context(|| format!("recording the download in {}", dest_dir.display()))?;
        Ok(path)
    }

    pub async fn bytes(&self, url: &Url) -> Result<Vec<u8>> {
        let resp = send_and_record(&self.last, self.get(url), "GET", url.as_str(), "").await?;
        let status = resp.status();
        if !status.is_success() {
            bail!("GET {url} returned {status}");
        }
        Ok(resp.bytes().await.context("reading bytes")?.to_vec())
    }
}

/// Keeps only a plain filename, dropping any path components a server might send.
fn sanitize_name(name: &str) -> Option<String> {
    let last = name.rsplit(['/', '\\']).next()?;
    if last.is_empty() || last == "." || last == ".." {
        return None;
    }
    Some(last.to_string())
}

/// The download bookkeeping file in a destination directory: each downloaded
/// file name mapped to the entry it came from, so a re-download replaces its
/// own file while a same-named book from another entry takes a distinct name.
pub(crate) const DOWNLOAD_MANIFEST: &str = ".downloads.json";

#[derive(Debug, Serialize, Deserialize)]
struct DownloadRecord {
    id: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    server: String,
}

/// The manifest as it stands; a missing, unreadable, or malformed one loads
/// as empty - every collision then takes an author or number suffix instead
/// of an overwrite - and the next download rewrites it.
fn load_manifest(dir: &Path) -> HashMap<String, DownloadRecord> {
    std::fs::read(dir.join(DOWNLOAD_MANIFEST))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Writes the manifest back, dropping records whose file is gone (staged
/// books cleared or moved behind the app's back).
fn save_manifest(dir: &Path, manifest: &mut HashMap<String, DownloadRecord>) -> Result<()> {
    manifest.retain(|name, _| dir.join(name).is_file());
    let bytes = serde_json::to_vec_pretty(manifest).context("serializing the manifest")?;
    std::fs::write(dir.join(DOWNLOAD_MANIFEST), bytes).context("writing the manifest")
}

/// The file name `entry` downloads under in `dir`: `base` while it is free
/// or recorded as this entry's own file; on a real collision, the other
/// book's author when the authors differ (`Title - Author.ext`), else the
/// first free `Stem (n).ext` variant.
fn resolve_staging_name(
    dir: &Path,
    entry: &Entry,
    base: &str,
    server: &str,
    manifest: &HashMap<String, DownloadRecord>,
) -> String {
    if !dir.join(base).exists() {
        return base.to_string();
    }
    if manifest
        .get(base)
        .is_some_and(|r| r.id == entry.id && r.server == server)
    {
        return base.to_string();
    }
    let owner_author = manifest.get(base).map(|r| r.author.as_str()).unwrap_or("");
    let preferred = if !entry.author.is_empty() && entry.author != owner_author {
        let (stem, ext) = split_extension(base);
        let author: String = entry
            .author
            .chars()
            .filter(|c| !matches!(c, '/' | '\\' | ':'))
            .collect();
        format!("{stem} - {author}{ext}")
    } else {
        base.to_string()
    };
    if !dir.join(&preferred).exists() {
        return preferred;
    }
    let (stem, ext) = split_extension(&preferred);
    let mut n = 2;
    loop {
        let candidate = format!("{stem} ({n}){ext}");
        if !dir.join(&candidate).exists() {
            return candidate;
        }
        n += 1;
    }
}

/// Splits at the last `.`, extension included; a dotless name keeps its
/// whole text in the stem.
fn split_extension(name: &str) -> (&str, &str) {
    match name.rfind('.').filter(|i| *i > 0) {
        Some(i) => name.split_at(i),
        None => (name, ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn sanitize_name_drops_paths() {
        assert_eq!(
            sanitize_name("../../etc/passwd"),
            Some("passwd".to_string())
        );
        assert_eq!(sanitize_name("a\\b.epub"), Some("b.epub".to_string()));
        assert_eq!(sanitize_name(".."), None);
    }

    const SERVER: &str = "http://opds.local/api/v1/opds";

    fn entry(id: &str, author: &str) -> Entry {
        Entry {
            id: id.to_string(),
            title: "Dune".to_string(),
            author: author.to_string(),
            updated: String::new(),
            summary: String::new(),
            links: Vec::new(),
            num_entries: None,
        }
    }

    fn record(id: &str, author: &str) -> DownloadRecord {
        DownloadRecord {
            id: id.to_string(),
            author: author.to_string(),
            server: SERVER.to_string(),
        }
    }

    #[test]
    fn free_name_is_taken_as_is() {
        let tmp = TempDir::new().unwrap();
        let e = entry("urn:booklore:book:1", "Frank Herbert");
        assert_eq!(
            resolve_staging_name(tmp.path(), &e, "Dune.epub", SERVER, &HashMap::new()),
            "Dune.epub"
        );
    }

    #[test]
    fn re_download_of_the_same_entry_replaces_its_file() {
        let tmp = TempDir::new().unwrap();
        std::fs::write(tmp.path().join("Dune.epub"), b"old").unwrap();
        let mut manifest = HashMap::new();
        manifest.insert(
            "Dune.epub".to_string(),
            record("urn:booklore:book:1", "Frank Herbert"),
        );
        let e = entry("urn:booklore:book:1", "Frank Herbert");
        assert_eq!(
            resolve_staging_name(tmp.path(), &e, "Dune.epub", SERVER, &manifest),
            "Dune.epub"
        );
    }

    #[test]
    fn same_id_from_another_server_is_a_collision() {
        let tmp = TempDir::new().unwrap();
        std::fs::write(tmp.path().join("Dune.epub"), b"old").unwrap();
        let mut manifest = HashMap::new();
        manifest.insert(
            "Dune.epub".to_string(),
            DownloadRecord {
                id: "urn:booklore:book:1".to_string(),
                author: "Frank Herbert".to_string(),
                server: "http://other.local/api/v1/opds".to_string(),
            },
        );
        let e = entry("urn:booklore:book:1", "Brian Herbert");
        assert_eq!(
            resolve_staging_name(tmp.path(), &e, "Dune.epub", SERVER, &manifest),
            "Dune - Brian Herbert.epub"
        );
    }

    #[test]
    fn different_author_appends_the_author() {
        let tmp = TempDir::new().unwrap();
        std::fs::write(tmp.path().join("Dune.epub"), b"old").unwrap();
        let mut manifest = HashMap::new();
        manifest.insert(
            "Dune.epub".to_string(),
            record("urn:booklore:book:1", "Frank Herbert"),
        );
        let e = entry("urn:booklore:book:2", "Brian Herbert");
        assert_eq!(
            resolve_staging_name(tmp.path(), &e, "Dune.epub", SERVER, &manifest),
            "Dune - Brian Herbert.epub"
        );
    }

    #[test]
    fn same_author_gets_a_number_suffix() {
        let tmp = TempDir::new().unwrap();
        std::fs::write(tmp.path().join("Dune.epub"), b"old").unwrap();
        std::fs::write(tmp.path().join("Dune (2).epub"), b"old").unwrap();
        let mut manifest = HashMap::new();
        manifest.insert(
            "Dune.epub".to_string(),
            record("urn:booklore:book:1", "Frank Herbert"),
        );
        let e = entry("urn:booklore:book:2", "Frank Herbert");
        assert_eq!(
            resolve_staging_name(tmp.path(), &e, "Dune.epub", SERVER, &manifest),
            "Dune (3).epub"
        );
    }

    #[test]
    fn unrecorded_file_is_treated_as_another_book() {
        let tmp = TempDir::new().unwrap();
        std::fs::write(tmp.path().join("Dune.epub"), b"manual copy").unwrap();
        let with_author = entry("urn:booklore:book:2", "Frank Herbert");
        assert_eq!(
            resolve_staging_name(
                tmp.path(),
                &with_author,
                "Dune.epub",
                SERVER,
                &HashMap::new()
            ),
            "Dune - Frank Herbert.epub"
        );
        let nameless = entry("urn:booklore:book:2", "");
        assert_eq!(
            resolve_staging_name(tmp.path(), &nameless, "Dune.epub", SERVER, &HashMap::new()),
            "Dune (2).epub"
        );
    }

    #[test]
    fn a_taken_author_name_falls_to_a_number_suffix() {
        let tmp = TempDir::new().unwrap();
        std::fs::write(tmp.path().join("Dune.epub"), b"old").unwrap();
        std::fs::write(tmp.path().join("Dune - Brian Herbert.epub"), b"old").unwrap();
        let mut manifest = HashMap::new();
        manifest.insert(
            "Dune.epub".to_string(),
            record("urn:booklore:book:1", "Frank Herbert"),
        );
        let e = entry("urn:booklore:book:3", "Brian Herbert");
        assert_eq!(
            resolve_staging_name(tmp.path(), &e, "Dune.epub", SERVER, &manifest),
            "Dune - Brian Herbert (2).epub"
        );
    }

    #[test]
    fn author_path_characters_are_dropped() {
        let tmp = TempDir::new().unwrap();
        std::fs::write(tmp.path().join("Dune.epub"), b"old").unwrap();
        let mut manifest = HashMap::new();
        manifest.insert(
            "Dune.epub".to_string(),
            record("urn:booklore:book:1", "Frank Herbert"),
        );
        let e = entry("urn:booklore:book:2", "A/B\\C:D");
        assert_eq!(
            resolve_staging_name(tmp.path(), &e, "Dune.epub", SERVER, &manifest),
            "Dune - ABCD.epub"
        );
    }

    #[test]
    fn manifest_round_trip_prunes_gone_files_and_tolerates_garbage() {
        let tmp = TempDir::new().unwrap();
        std::fs::write(tmp.path().join("Dune.epub"), b"old").unwrap();
        let mut manifest = HashMap::new();
        manifest.insert(
            "Dune.epub".to_string(),
            record("urn:booklore:book:1", "Frank Herbert"),
        );
        manifest.insert(
            "deleted.epub".to_string(),
            record("urn:booklore:book:2", "Someone"),
        );
        save_manifest(tmp.path(), &mut manifest).unwrap();
        let loaded = load_manifest(tmp.path());
        assert_eq!(
            loaded.len(),
            1,
            "the gone file's record is pruned: {loaded:?}"
        );
        assert_eq!(loaded["Dune.epub"].id, "urn:booklore:book:1");
        std::fs::write(tmp.path().join(DOWNLOAD_MANIFEST), b"not json").unwrap();
        assert!(
            load_manifest(tmp.path()).is_empty(),
            "garbage loads as empty"
        );
    }
}
