//! Crosspoint device HTTP client (file manipulation endpoints).

use crate::http::LastLog;
use anyhow::{Context as _, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// `GET /api/status` response.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceStatus {
    pub version: String,
    pub firmware_family: String,
    #[serde(default)]
    pub plugin_api: u32,
    #[serde(default)]
    pub plugin_capabilities: String,
    #[serde(default)]
    pub ip: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub rssi: i32,
    #[serde(default)]
    pub free_heap: u64,
    #[serde(default)]
    pub uptime: u64,
    #[serde(default)]
    pub device: String,
}

/// One item in `GET /api/files`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub name: String,
    pub size: u64,
    pub is_directory: bool,
    pub is_epub: bool,
}

pub struct DeviceClient {
    http: reqwest::Client,
    base: String,
    /// The last request this client made, shared across its clones.
    last: LastLog,
}

impl DeviceClient {
    /// `host` is a hostname, IPv4, or `host:port`; port defaults to 80.
    pub fn new(host: &str) -> Result<Self> {
        let base = if host.contains("://") {
            host.to_string()
        } else if host.contains(':') {
            format!("http://{host}")
        } else {
            format!("http://{host}:80")
        };
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::limited(10))
            .build()
            .context("building device HTTP client")?;
        Ok(Self {
            http,
            base,
            last: LastLog::default(),
        })
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    /// Records one finished request into the shared log.
    fn record(&self, method: &str, url: &str, status: u16) {
        self.last.record(method, url, status);
    }

    /// The last request this client made.
    pub fn last(&self) -> Option<crate::http::LastRequest> {
        self.last.last()
    }

    pub async fn status(&self) -> Result<DeviceStatus> {
        let url = format!("{}/api/status", self.base);
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .with_context(|| format!("GET {url}"))?;
        let status = resp.status();
        self.record("GET", &url, status.as_u16());
        if !status.is_success() {
            bail!("GET {url} returned {status}");
        }
        resp.json().await.context("parsing /api/status JSON")
    }

    /// Lists one directory; `path` is the device-side absolute path (e.g. `/Books`).
    pub async fn list(&self, path: &str) -> Result<Vec<FileEntry>> {
        let url = format!("{}/api/files", self.base);
        let resp = self
            .http
            .get(&url)
            .query(&[("path", path)])
            .send()
            .await
            .with_context(|| format!("GET {url} path={path}"))?;
        let status = resp.status();
        self.record("GET", &url, status.as_u16());
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            bail!("GET {url} path={path} returned {status}: {body}");
        }
        resp.json().await.context("parsing /api/files JSON")
    }

    /// Downloads a device file into `dest_dir` (filename taken from the path).
    pub async fn download(&self, path: &str, dest_dir: &Path) -> Result<PathBuf> {
        let url = format!("{}/download", self.base);
        let name = path.rsplit('/').next().context("path has no filename")?;
        if name.is_empty() {
            bail!("cannot download directory {path}");
        }
        let out = dest_dir.join(name);
        let resp = self
            .http
            .get(&url)
            .query(&[("path", path)])
            .send()
            .await
            .with_context(|| format!("GET {url} path={path}"))?;
        let status = resp.status();
        self.record("GET", &url, status.as_u16());
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            bail!("GET {url} path={path} returned {status}: {body}");
        }
        let bytes = resp.bytes().await.context("reading download body")?;
        std::fs::create_dir_all(dest_dir)
            .with_context(|| format!("creating {}", dest_dir.display()))?;
        std::fs::write(&out, bytes).with_context(|| format!("writing {}", out.display()))?;
        Ok(out)
    }

    /// `POST /upload` multipart. Without `overwrite`, an existing name fails with 400.
    pub async fn upload(&self, local: &Path, dest_dir: &str, overwrite: bool) -> Result<String> {
        let url = format!("{}/upload", self.base);
        let file = std::fs::read(local).with_context(|| format!("reading {}", local.display()))?;
        let name = local
            .file_name()
            .context("local file has no name")?
            .to_string_lossy()
            .to_string();
        let form = reqwest::multipart::Form::new().part(
            "file",
            reqwest::multipart::Part::bytes(file).file_name(name),
        );
        let mut query = vec![("path", dest_dir.to_string())];
        if overwrite {
            query.push(("overwrite", "1".to_string()));
        }
        let resp = self
            .http
            .post(&url)
            .query(&query)
            .multipart(form)
            .send()
            .await
            .with_context(|| format!("POST {url} path={dest_dir}"))?;
        let status = resp.status();
        self.record("POST", &url, status.as_u16());
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            bail!("upload of {} failed ({status}): {body}", local.display());
        }
        Ok(body)
    }

    /// `POST /delete` with a JSON array of paths.
    pub async fn delete(&self, paths: &[String]) -> Result<()> {
        if paths.is_empty() {
            bail!("delete requires at least one path");
        }
        let url = format!("{}/delete", self.base);
        let json = serde_json::to_string(&paths).context("encoding paths")?;
        let resp = self
            .http
            .post(&url)
            .form(&[("paths", &json)])
            .send()
            .await
            .with_context(|| format!("POST {url}"))?;
        let status = resp.status();
        self.record("POST", &url, status.as_u16());
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            bail!("delete of {paths:?} failed ({status}): {body}");
        }
        Ok(())
    }

    /// `POST /mkdir`.
    pub async fn mkdir(&self, parent: &str, name: &str) -> Result<()> {
        let url = format!("{}/mkdir", self.base);
        let resp = self
            .http
            .post(&url)
            .form(&[("path", parent), ("name", name)])
            .send()
            .await
            .with_context(|| format!("POST {url}"))?;
        let status = resp.status();
        self.record("POST", &url, status.as_u16());
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            bail!("mkdir {name} in {parent} failed ({status}): {body}");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_normalises_to_base_url() {
        assert_eq!(
            DeviceClient::new("192.168.1.10").unwrap().base(),
            "http://192.168.1.10:80"
        );
        assert_eq!(
            DeviceClient::new("crosspoint.local:8080").unwrap().base(),
            "http://crosspoint.local:8080"
        );
    }

    #[test]
    fn status_json_uses_camel_case_fields() {
        let json = r#"{"version":"1.0.0","firmwareFamily":"crosspoint","pluginApi":1,
            "pluginCapabilities":"catalog.lists","ip":"192.168.1.100","mode":"STA",
            "rssi":-45,"freeHeap":123456,"uptime":3600,"device":"X4"}"#;
        let s: DeviceStatus = serde_json::from_str(json).unwrap();
        assert_eq!(s.device, "X4");
        assert_eq!(s.firmware_family, "crosspoint");
        assert_eq!(s.rssi, -45);
    }

    #[test]
    fn files_json_matches_device_shape() {
        let json = r#"[{"name":"MyBook.epub","size":1234567,"isDirectory":false,"isEpub":true},
                        {"name":"Notes","size":0,"isDirectory":true,"isEpub":false}]"#;
        let files: Vec<FileEntry> = serde_json::from_str(json).unwrap();
        assert_eq!(files[0].name, "MyBook.epub");
        assert!(files[0].is_epub);
        assert!(files[1].is_directory);
    }
}
