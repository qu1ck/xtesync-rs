//! The OPDS client: root navigation and shelves, paging, search, cover and book bytes.

use anyhow::{Context as _, Result, bail};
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
    pub async fn download(&self, entry: &Entry, dest_dir: &Path) -> Result<PathBuf> {
        let link = entry
            .acquisition()
            .context("entry has no acquisition link")?;
        let url = Url::parse(&link.href).context("acquisition link is not a URL")?;
        let name = entry
            .download_name()
            .unwrap_or_else(|| "book.epub".to_string());
        let path = sanitize_name(&name).map(|n| dest_dir.join(n));
        let path = path.context("download name is empty")?;
        std::fs::create_dir_all(dest_dir)
            .with_context(|| format!("creating {}", dest_dir.display()))?;
        let bytes = self.bytes(&url).await?;
        std::fs::write(&path, bytes).with_context(|| format!("writing {}", path.display()))?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_name_drops_paths() {
        assert_eq!(
            sanitize_name("../../etc/passwd"),
            Some("passwd".to_string())
        );
        assert_eq!(sanitize_name("a\\b.epub"), Some("b.epub".to_string()));
        assert_eq!(sanitize_name(".."), None);
    }
}
