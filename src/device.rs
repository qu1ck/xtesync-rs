//! Crosspoint device HTTP client (file manipulation endpoints).

use crate::http::{LastLog, send_and_record};
use anyhow::{Context as _, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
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

    /// The last request this client made.
    pub fn last(&self) -> Option<crate::http::LastRequest> {
        self.last.last()
    }

    pub async fn status(&self) -> Result<DeviceStatus> {
        let url = format!("{}/api/status", self.base);
        let resp = send_and_record(&self.last, self.http.get(&url), "GET", &url, "").await?;
        let status = resp.status();
        if !status.is_success() {
            bail!("GET {url} returned {status}");
        }
        resp.json().await.context("parsing /api/status JSON")
    }

    /// Lists one directory; `path` is the device-side absolute path (e.g. `/Books`).
    pub async fn list(&self, path: &str) -> Result<Vec<FileEntry>> {
        let url = format!("{}/api/files", self.base);
        let resp = send_and_record(
            &self.last,
            self.http.get(&url).query(&[("path", path)]),
            "GET",
            &url,
            &format!("path={path}"),
        )
        .await?;
        let status = resp.status();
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
        let resp = send_and_record(
            &self.last,
            self.http.get(&url).query(&[("path", path)]),
            "GET",
            &url,
            &format!("path={path}"),
        )
        .await?;
        let status = resp.status();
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
    ///
    /// The local file name goes through [`sanitize_device_name`]: the device
    /// filesystem refuses reserved characters, so `Book?.epub` would otherwise
    /// fail with "Failed to create file on SD card". The mapping is
    /// deterministic - the same local name always lands on the same device
    /// name - so re-uploading a book replaces its copy on the device. A batch
    /// uploading several files resolves names that sanitize to the same device
    /// name itself, via [`unique_device_name`] and [`Self::upload_named`].
    pub async fn upload(&self, local: &Path, dest_dir: &str, overwrite: bool) -> Result<String> {
        let name = local
            .file_name()
            .context("local file has no name")?
            .to_string_lossy()
            .to_string();
        self.upload_named(local, &name, dest_dir, overwrite).await
    }

    /// Uploads `local` under `name`; `name` goes through
    /// [`sanitize_device_name`] again (sanitizing is idempotent), so a device
    /// name the caller already computed can be passed verbatim.
    pub async fn upload_named(
        &self,
        local: &Path,
        name: &str,
        dest_dir: &str,
        overwrite: bool,
    ) -> Result<String> {
        let url = format!("{}/upload", self.base);
        let file = std::fs::read(local).with_context(|| format!("reading {}", local.display()))?;
        let name = sanitize_device_name(name);
        let form = reqwest::multipart::Form::new().part(
            "file",
            reqwest::multipart::Part::bytes(file).file_name(name),
        );
        let mut query = vec![("path", dest_dir.to_string())];
        if overwrite {
            query.push(("overwrite", "1".to_string()));
        }
        let resp = send_and_record(
            &self.last,
            self.http.post(&url).query(&query).multipart(form),
            "POST",
            &url,
            &format!("path={dest_dir}"),
        )
        .await?;
        let status = resp.status();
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
        let resp = send_and_record(
            &self.last,
            self.http.post(&url).form(&[("paths", &json)]),
            "POST",
            &url,
            "",
        )
        .await?;
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            bail!("delete of {paths:?} failed ({status}): {body}");
        }
        Ok(())
    }

    /// `POST /mkdir`. Returns the folder name the device created, which
    /// [`sanitize_device_name`] may have changed.
    pub async fn mkdir(&self, parent: &str, name: &str) -> Result<String> {
        let name = sanitize_device_name(name);
        let url = format!("{}/mkdir", self.base);
        let resp = send_and_record(
            &self.last,
            self.http
                .post(&url)
                .form(&[("path", parent), ("name", name.as_str())]),
            "POST",
            &url,
            "",
        )
        .await?;
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            bail!("mkdir {name} in {parent} failed ({status}): {body}");
        }
        Ok(name)
    }
}

/// `FAT_MAX_LFN_LENGTH` (greiman/SdFat `src/common/FsStructs.h`): the longest
/// name the device filesystem creates, counted in UTF-16 code units.
const MAX_LFN_LEN: usize = 255;

/// The name the device filesystem accepts, derived from `name`.
///
/// Two layers reject characters, both read from the CrossPoint 2.0.0 firmware
/// and greiman/SdFat 2.3.1 (the library the firmware uses for the SD card):
///
/// - `FsHelpers::isSafePathComponent` refuses an empty name, `/`, `\`, `.` and
///   `..` ("Invalid file name").
/// - `FatFile::parsePathName` refuses any name whose long form holds a byte
///   `< 0x20` or one of `" * / : < > ? \ |` (`lfnReservedChar`,
///   `src/common/FsStructs.h`); the failed open surfaces as "Failed to create
///   file on SD card". A name over `MAX_LFN_LEN` UTF-16 code units fails the
///   same way.
///
/// Every rejected character becomes `-` (the firmware's own replacement in
/// `FsHelpers::sanitizePathComponentForFat32`); an over-long name keeps its
/// extension and is truncated before it. Everything else - spaces, punctuation,
/// non-ASCII titles - passes through unchanged.
pub(crate) fn sanitize_device_name(name: &str) -> String {
    let replaced: String = name
        .chars()
        .map(|c| {
            if c < '\x20' || matches!(c, '"' | '*' | '/' | ':' | '<' | '>' | '?' | '\\' | '|') {
                '-'
            } else {
                c
            }
        })
        .collect();
    truncate_lfn(&replaced)
}

/// UTF-16 code units SdFat counts against `MAX_LFN_LEN`; a supplementary code
/// point counts two.
fn utf16_len(s: &str) -> usize {
    s.chars()
        .map(|c| if (c as u32) <= 0xFFFF { 1 } else { 2 })
        .sum()
}

/// Truncates to `MAX_LFN_LEN` UTF-16 code units, keeping the extension (the
/// part after the last `.`, when there is one past position 0).
fn truncate_lfn(name: &str) -> String {
    if utf16_len(name) <= MAX_LFN_LEN {
        return name.to_string();
    }
    if let Some(i) = name.rfind('.').filter(|i| *i > 0) {
        let (stem, ext) = name.split_at(i);
        let ext_len = utf16_len(ext);
        if ext_len < MAX_LFN_LEN {
            let mut out = truncate_to_utf16(stem, MAX_LFN_LEN - ext_len);
            out.push_str(ext);
            return out;
        }
    }
    truncate_to_utf16(name, MAX_LFN_LEN)
}

fn truncate_to_utf16(s: &str, budget: usize) -> String {
    let mut out = String::with_capacity(s.len());
    let mut used = 0;
    for c in s.chars() {
        let w = if (c as u32) <= 0xFFFF { 1 } else { 2 };
        if used + w > budget {
            break;
        }
        used += w;
        out.push(c);
    }
    out
}

/// `name` when free, else the first `Stem (n).ext` variant that is not.
///
/// The upload batch uses this to keep two staged files that sanitize to the
/// same device name (`Twin?.epub`, `Twin*.epub`) from replacing each other.
pub(crate) fn unique_device_name(name: &str, taken: &HashSet<String>) -> String {
    if !taken.contains(name) {
        return name.to_string();
    }
    let ext_start = name.rfind('.').filter(|i| *i > 0);
    for n in 2.. {
        let candidate = match ext_start {
            Some(i) => format!("{} ({}){}", &name[..i], n, &name[i..]),
            None => format!("{name} ({n})"),
        };
        if !taken.contains(&candidate) {
            return candidate;
        }
    }
    // `taken` is finite, so the loop above always finds a free variant.
    unreachable!()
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

    #[test]
    fn sanitize_replaces_device_reserved_characters() {
        assert_eq!(
            sanitize_device_name(
                "Free Vacation? Free Use. A Resort Story (Free Use Vacations Book 1).opt.epub"
            ),
            "Free Vacation- Free Use. A Resort Story (Free Use Vacations Book 1).opt.epub"
        );
        assert_eq!(
            sanitize_device_name("a\"b*c/d:e<f>g?h|i\\j"),
            "a-b-c-d-e-f-g-h-i-j"
        );
        assert_eq!(sanitize_device_name("tab\there\n"), "tab-here-");
        // Everything else passes through, non-ASCII included.
        assert_eq!(
            sanitize_device_name("Жизнь! [Complete] (2021) {rev}.epub"),
            "Жизнь! [Complete] (2021) {rev}.epub"
        );
        assert_eq!(sanitize_device_name("emoji🎉.epub"), "emoji🎉.epub");
    }

    #[test]
    fn sanitize_truncates_to_255_utf16_units_keeping_the_extension() {
        let out = sanitize_device_name(&format!("{}{}", "L".repeat(300), ".epub"));
        assert_eq!(out, format!("{}{}", "L".repeat(250), ".epub"));
        // Exactly at the limit: untouched. A supplementary code point counts two.
        let at_limit = format!("{}{}", "L".repeat(250), ".epub");
        assert_eq!(sanitize_device_name(&at_limit), at_limit);
        let out = sanitize_device_name(&format!("{}{}", "🎉".repeat(126), ".epub"));
        assert_eq!(utf16_len(&out), 255);
        assert!(out.ends_with(".epub"));
    }

    #[test]
    fn unique_name_avoids_taken_names() {
        let taken: HashSet<String> = ["Book-.epub".to_string(), "Book- (2).epub".to_string()]
            .into_iter()
            .collect();
        assert_eq!(unique_device_name("Other.epub", &taken), "Other.epub");
        assert_eq!(unique_device_name("Book-.epub", &taken), "Book- (3).epub");
        assert_eq!(unique_device_name("noext", &HashSet::new()), "noext");
    }
}
