//! Mock Crosspoint device and mock OPDS server: test fixtures, `--smoke`, and the mock bins.
//!
//! Both servers are built on hyper (HTTP/1.1, `hyper_util` auto builder) so the
//! client code under test sees a real HTTP/1.1 connection.

use anyhow::{Context as _, Result};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use bytes::Bytes;
use http::{Request, Response, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder;
use serde_json::json;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;
use tokio::net::{TcpListener, UdpSocket};

use crate::device::FileEntry;

// ---------------------------------------------------------------------------
// Mock Crosspoint device
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct MockDevice {
    pub http_addr: SocketAddr,
    pub udp_addr: SocketAddr,
    pub hostname: String,
    pub ws_port: u16,
}

#[derive(Debug, Clone)]
struct DeviceState {
    root: PathBuf,
    hostname: String,
    ws_port: u16,
    show_hidden: bool,
}

/// Loopback with an ephemeral port: the default bind for tests, `--smoke`, and a
/// mock launched without `--addr`.
pub fn mock_bind() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 0))
}

/// Starts a mock device whose SD card lives in `root`. `http_addr` and `udp_addr`
/// are the real bind addresses; a zero port means the OS picks an ephemeral one.
/// The discovery reply advertises the bound HTTP port, as a real device advertises
/// the port its web server listens on.
pub async fn start_mock_device(
    root: PathBuf,
    hostname: &str,
    show_hidden: bool,
    http_addr: SocketAddr,
    udp_addr: SocketAddr,
) -> Result<MockDevice> {
    let listener = TcpListener::bind(http_addr)
        .await
        .context("binding mock device HTTP to {http_addr}")?;
    let http_addr = listener.local_addr().context("mock device HTTP addr")?;
    let udp = UdpSocket::bind(udp_addr)
        .await
        .context("binding mock device UDP to {udp_addr}")?;
    let udp_addr = udp.local_addr().context("mock device UDP addr")?;

    let ws_port = http_addr.port();
    let st = DeviceState {
        root,
        hostname: hostname.to_string(),
        ws_port,
        show_hidden,
    };
    let udp_st = st.clone();

    tokio::spawn(async move {
        let mut buf = [0u8; 128];
        loop {
            let (len, from) = match udp.recv_from(&mut buf).await {
                Ok(v) => v,
                Err(_) => break,
            };
            if &buf[..len] == b"hello" {
                let reply = format!("crosspoint (on {});{}", udp_st.hostname, udp_st.ws_port);
                tracing::debug!("mock device: hello from {from}, replying {reply}");
                let _ = udp.send_to(reply.as_bytes(), from).await;
            } else {
                tracing::debug!(
                    "mock device: {len} bytes from {from}, not hello: {}",
                    String::from_utf8_lossy(&buf[..len])
                );
            }
        }
    });

    tokio::spawn(async move {
        loop {
            let (stream, _) = match listener.accept().await {
                Ok(v) => v,
                Err(_) => break,
            };
            let st = st.clone();
            let io = TokioIo::new(stream);
            tokio::spawn(async move {
                let service = service_fn(move |req: Request<Incoming>| {
                    let st = st.clone();
                    async move { handle_device(req, st).await }
                });
                let _ = Builder::new(TokioExecutor::new())
                    .serve_connection(io, service)
                    .await;
            });
        }
    });

    Ok(MockDevice {
        http_addr,
        udp_addr,
        hostname: hostname.to_string(),
        ws_port,
    })
}

async fn handle_device(req: Request<Incoming>, st: DeviceState) -> Result<Response<Full<Bytes>>> {
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let query = req.uri().query().unwrap_or("").to_string();
    tracing::debug!("mock device: {method} {path} {query}");
    let content_type = req
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let body = req
        .into_body()
        .collect()
        .await
        .context("reading request body")?
        .to_bytes();
    let resp = match (method.as_str(), path.as_str()) {
        ("GET", "/api/status") => json_resp(
            StatusCode::OK,
            json!({
                "version": "2.0.0",
                "firmwareFamily": "crosspoint",
                "pluginApi": 1,
                "pluginCapabilities": "catalog.lists,catalog.notices",
                "ip": st.http_ip(),
                "mode": "STA",
                "rssi": -50,
                "freeHeap": 123456,
                "uptime": 3600,
                "device": "X4",
            }),
        ),
        ("GET", "/api/files") => list_files(&st, &query),
        ("GET", "/download") => download_file(&st, &query),
        ("POST", "/upload") => upload_file(&st, &query, &content_type, &body),
        ("POST", "/delete") => delete_paths(&st, &body),
        ("POST", "/mkdir") => make_dir(&st, &body),
        ("POST", "/rename") => rename_path(&st, &body),
        ("POST", "/move") => move_path(&st, &body),
        ("GET", "/") => text_resp(StatusCode::OK, "CrossPoint Reader"),
        _ => text_resp(StatusCode::NOT_FOUND, "Not Found"),
    };
    Ok(resp)
}

impl DeviceState {
    fn http_ip(&self) -> String {
        "127.0.0.1".to_string()
    }

    /// Maps a device-side absolute path onto the virtual SD card root.
    fn resolve(&self, path: &str) -> Result<PathBuf> {
        let trimmed = path.trim_start_matches('/');
        let mut out = self.root.clone();
        for seg in trimmed.split('/') {
            if seg.is_empty() {
                continue;
            }
            if seg == ".." {
                anyhow::bail!("path traversal rejected: {path}");
            }
            out.push(seg);
        }
        Ok(out)
    }
}

/// Credential stores, `System Volume Information`, and `XTCache` are protected.
fn is_protected(path: &str) -> bool {
    const STORES: [&str; 3] = ["wifi.json", "opds.json", "koreader.json"];
    let segs: Vec<&str> = path
        .trim_start_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    if segs
        .iter()
        .any(|s| *s == "System Volume Information" || *s == "XTCache")
    {
        return true;
    }
    segs.windows(2)
        .any(|w| w[0] == ".crosspoint" && STORES.contains(&w[1]))
}

fn list_files(st: &DeviceState, query: &str) -> Response<Full<Bytes>> {
    let dir = query_pair(query, "path").unwrap_or_else(|| "/".to_string());
    let full = match st.resolve(&dir) {
        Ok(p) => p,
        Err(e) => return text_resp(StatusCode::BAD_REQUEST, e.to_string()),
    };
    if !full.is_dir() {
        return text_resp(StatusCode::NOT_FOUND, format!("Directory not found: {dir}"));
    }
    let mut entries: Vec<FileEntry> = Vec::new();
    for item in std::fs::read_dir(&full).into_iter().flatten() {
        let Ok(entry) = item else { continue };
        let name = entry.file_name().to_string_lossy().to_string();
        if name == "System Volume Information" || name == "XTCache" {
            continue;
        }
        if !st.show_hidden && name.starts_with('.') {
            continue;
        }
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        entries.push(FileEntry {
            name,
            size: entry.metadata().map(|m| m.len()).unwrap_or(0),
            is_directory: is_dir,
            is_epub: !is_dir
                && entry
                    .path()
                    .extension()
                    .map(|e| e.eq_ignore_ascii_case("epub"))
                    .unwrap_or(false),
        });
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    json_resp(StatusCode::OK, json!(entries))
}

fn download_file(st: &DeviceState, query: &str) -> Response<Full<Bytes>> {
    let path = match query_pair(query, "path") {
        Some(p) => p,
        None => return text_resp(StatusCode::BAD_REQUEST, "path is required"),
    };
    if is_protected(&path) {
        return text_resp(StatusCode::FORBIDDEN, "This file cannot be downloaded");
    }
    let full = match st.resolve(&path) {
        Ok(p) => p,
        Err(e) => return text_resp(StatusCode::BAD_REQUEST, e.to_string()),
    };
    if full.is_dir() {
        return text_resp(StatusCode::BAD_REQUEST, "path is a directory");
    }
    match std::fs::read(&full) {
        Ok(data) => {
            let ctype = if full
                .extension()
                .map(|e| e.eq_ignore_ascii_case("epub"))
                .unwrap_or(false)
            {
                "application/epub+zip"
            } else {
                "application/octet-stream"
            };
            let mut resp = Response::new(Full::new(Bytes::from(data)));
            resp.headers_mut()
                .insert("content-type", ctype.parse().unwrap());
            resp
        }
        Err(_) => text_resp(StatusCode::NOT_FOUND, format!("File not found: {path}")),
    }
}

fn upload_file(
    st: &DeviceState,
    query: &str,
    content_type: &str,
    body: &Bytes,
) -> Response<Full<Bytes>> {
    let dest_dir = query_pair(query, "path").unwrap_or_else(|| "/".to_string());
    let overwrite = matches!(
        query_pair(query, "overwrite").as_deref(),
        Some("1") | Some("true")
    );
    let dir = match st.resolve(&dest_dir) {
        Ok(p) => p,
        Err(e) => return text_resp(StatusCode::BAD_REQUEST, e.to_string()),
    };
    if !dir.is_dir() {
        return text_resp(
            StatusCode::BAD_REQUEST,
            format!("Directory not found: {dest_dir}"),
        );
    }
    let Some((name, data)) = extract_multipart(content_type, body) else {
        return text_resp(StatusCode::BAD_REQUEST, "multipart file part is required");
    };
    if name.is_empty() || name.contains('/') || name == ".." {
        return text_resp(StatusCode::BAD_REQUEST, "invalid file name");
    }
    let target = dir.join(&name);
    let protected = format!("{dest_dir}/{name}");
    if is_protected(&protected) {
        return text_resp(StatusCode::FORBIDDEN, "This file cannot be written");
    }
    if target.is_dir() {
        return text_resp(
            StatusCode::BAD_REQUEST,
            format!("A folder with this name already exists: {name}"),
        );
    }
    if target.exists() && !overwrite {
        return text_resp(
            StatusCode::BAD_REQUEST,
            format!("File already exists: {name}"),
        );
    }
    // Overwrite writes to `<name>.part` and renames only when complete.
    let write_to = if overwrite {
        dir.join(format!("{name}.part"))
    } else {
        target.clone()
    };
    if std::fs::write(&write_to, &data).is_err() {
        return text_resp(StatusCode::INTERNAL_SERVER_ERROR, "write failed");
    }
    if overwrite && std::fs::rename(&write_to, &target).is_err() {
        return text_resp(StatusCode::INTERNAL_SERVER_ERROR, "rename failed");
    }
    text_resp(
        StatusCode::OK,
        format!("File uploaded successfully: {name}"),
    )
}

fn delete_paths(st: &DeviceState, body: &Bytes) -> Response<Full<Bytes>> {
    let text = String::from_utf8_lossy(body).to_string();
    let pairs: Vec<(String, String)> = url::form_urlencoded::parse(text.as_bytes())
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let mut paths: Vec<String> = Vec::new();
    for (k, v) in pairs {
        match k.as_str() {
            "path" => paths.push(v),
            "paths" => match serde_json::from_str::<Vec<String>>(&v) {
                Ok(list) => paths.extend(list),
                Err(_) => {
                    return text_resp(
                        StatusCode::BAD_REQUEST,
                        format!("paths is not a JSON array: {v}"),
                    );
                }
            },
            _ => {}
        }
    }
    if paths.is_empty() {
        return text_resp(StatusCode::BAD_REQUEST, "path is required");
    }
    for path in &paths {
        if is_protected(path) {
            return text_resp(StatusCode::FORBIDDEN, format!("Cannot delete {path}"));
        }
        let full = match st.resolve(path) {
            Ok(p) => p,
            Err(e) => return text_resp(StatusCode::BAD_REQUEST, e.to_string()),
        };
        if full.is_dir() {
            let non_empty = std::fs::read_dir(&full)
                .map(|mut r| r.next().is_some())
                .unwrap_or(true);
            if non_empty {
                return text_resp(
                    StatusCode::BAD_REQUEST,
                    format!("Folder is not empty: {path}"),
                );
            }
            if std::fs::remove_dir(&full).is_err() {
                return text_resp(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("cannot delete {path}"),
                );
            }
        } else if full.is_file() {
            if std::fs::remove_file(&full).is_err() {
                return text_resp(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("cannot delete {path}"),
                );
            }
        } else {
            return text_resp(StatusCode::NOT_FOUND, format!("File not found: {path}"));
        }
    }
    text_resp(StatusCode::OK, "Deleted")
}

fn make_dir(st: &DeviceState, body: &Bytes) -> Response<Full<Bytes>> {
    let (name, parent) = form_pair(body, "name", "path");
    let Some(name) = name else {
        return text_resp(StatusCode::BAD_REQUEST, "name is required");
    };
    if name.is_empty() || name.contains('/') {
        return text_resp(StatusCode::BAD_REQUEST, "invalid folder name");
    }
    let parent = parent.unwrap_or_else(|| "/".to_string());
    let dir = match st.resolve(&parent) {
        Ok(p) => p,
        Err(e) => return text_resp(StatusCode::BAD_REQUEST, e.to_string()),
    };
    if !dir.is_dir() {
        return text_resp(
            StatusCode::NOT_FOUND,
            format!("Directory not found: {parent}"),
        );
    }
    let target = dir.join(&name);
    if target.exists() {
        return text_resp(
            StatusCode::BAD_REQUEST,
            format!("Already exists: {parent}/{name}"),
        );
    }
    if std::fs::create_dir(&target).is_err() {
        return text_resp(StatusCode::INTERNAL_SERVER_ERROR, "mkdir failed");
    }
    text_resp(StatusCode::OK, format!("Folder created: {name}"))
}

fn rename_path(st: &DeviceState, body: &Bytes) -> Response<Full<Bytes>> {
    let (path, name) = form_pair(body, "path", "name");
    let (Some(path), Some(name)) = (path, name) else {
        return text_resp(StatusCode::BAD_REQUEST, "path and name are required");
    };
    if name.contains('/') {
        return text_resp(StatusCode::BAD_REQUEST, "name must not contain a path");
    }
    if is_protected(&format!("{path}/{name}")) {
        return text_resp(StatusCode::FORBIDDEN, "This file cannot be renamed");
    }
    let src = match st.resolve(&path) {
        Ok(p) => p,
        Err(e) => return text_resp(StatusCode::BAD_REQUEST, e.to_string()),
    };
    if !src.is_file() {
        return text_resp(StatusCode::NOT_FOUND, format!("File not found: {path}"));
    }
    let Some(dir) = src.parent() else {
        return text_resp(StatusCode::BAD_REQUEST, "file has no parent directory");
    };
    if std::fs::rename(&src, dir.join(&name)).is_err() {
        return text_resp(StatusCode::INTERNAL_SERVER_ERROR, "rename failed");
    }
    text_resp(StatusCode::OK, format!("Renamed to: {name}"))
}

fn move_path(st: &DeviceState, body: &Bytes) -> Response<Full<Bytes>> {
    let (path, dest) = form_pair(body, "path", "dest");
    let (Some(path), Some(dest)) = (path, dest) else {
        return text_resp(StatusCode::BAD_REQUEST, "path and dest are required");
    };
    let src = match st.resolve(&path) {
        Ok(p) => p,
        Err(e) => return text_resp(StatusCode::BAD_REQUEST, e.to_string()),
    };
    let dst = match st.resolve(&dest) {
        Ok(p) => p,
        Err(e) => return text_resp(StatusCode::BAD_REQUEST, e.to_string()),
    };
    if !src.is_file() {
        return text_resp(StatusCode::NOT_FOUND, format!("File not found: {path}"));
    }
    if !dst.is_dir() {
        return text_resp(
            StatusCode::BAD_REQUEST,
            format!("Destination folder not found: {dest}"),
        );
    }
    let Some(name) = src.file_name() else {
        return text_resp(StatusCode::BAD_REQUEST, "file has no name");
    };
    if std::fs::rename(&src, dst.join(name)).is_err() {
        return text_resp(StatusCode::INTERNAL_SERVER_ERROR, "move failed");
    }
    text_resp(StatusCode::OK, format!("Moved to: {dest}"))
}

/// One query parameter from a URL query string.
fn query_pair(query: &str, key: &str) -> Option<String> {
    url::form_urlencoded::parse(query.as_bytes())
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.to_string())
}

/// `(value_of_first_key, value_of_second_key)` from a form body.
fn form_pair(body: &Bytes, first: &str, second: &str) -> (Option<String>, Option<String>) {
    let text = String::from_utf8_lossy(body).to_string();
    let mut a = None;
    let mut b = None;
    for (k, v) in url::form_urlencoded::parse(text.as_bytes()) {
        if k == first {
            a = Some(v.to_string());
        }
        if k == second {
            b = Some(v.to_string());
        }
    }
    (a, b)
}

/// Pulls the `name="file"` part out of a multipart body: (filename, bytes).
fn extract_multipart(content_type: &str, body: &Bytes) -> Option<(String, Bytes)> {
    let boundary = content_type
        .split("boundary=")
        .nth(1)?
        .trim()
        .trim_matches('"');
    let marker = format!("--{boundary}");
    let bytes = body.as_ref();
    let part_start = find(bytes, marker.as_bytes())? + marker.len();
    let part = &bytes[part_start..];
    let headers_end = find(part, b"\r\n\r\n")?;
    let headers = String::from_utf8_lossy(&part[..headers_end]).to_string();
    let pos = headers.to_lowercase().find("filename=\"")? + 10;
    let filename = headers[pos..].split('"').next()?.to_string();
    let data_start = headers_end + 4;
    let data_end = find(&part[data_start..], format!("--{boundary}").as_bytes())? + data_start;
    let mut data = &part[data_start..data_end];
    if data.ends_with(b"\r\n") {
        data = &data[..data.len() - 2];
    }
    Some((filename, Bytes::copy_from_slice(data)))
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn text_resp(code: StatusCode, body: impl Into<String>) -> Response<Full<Bytes>> {
    let mut resp = Response::new(Full::new(Bytes::from(body.into())));
    resp.headers_mut()
        .insert("content-type", "text/plain".parse().unwrap());
    *resp.status_mut() = code;
    resp
}

fn json_resp(code: StatusCode, value: serde_json::Value) -> Response<Full<Bytes>> {
    let mut resp = Response::new(Full::new(Bytes::from(value.to_string())));
    resp.headers_mut()
        .insert("content-type", "application/json".parse().unwrap());
    *resp.status_mut() = code;
    resp
}

// ---------------------------------------------------------------------------
// Mock OPDS server
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct MockOpds {
    pub addr: SocketAddr,
}

#[derive(Debug, Clone)]
pub struct MockOpdsConfig {
    pub username: String,
    pub password: String,
    /// Root path the catalog is served under, e.g. `/api/v1/opds`.
    pub root_path: String,
}

pub async fn start_mock_opds(cfg: MockOpdsConfig) -> Result<MockOpds> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .context("binding mock OPDS")?;
    let addr = listener.local_addr().context("mock OPDS addr")?;
    tokio::spawn(async move {
        loop {
            let (stream, _) = match listener.accept().await {
                Ok(v) => v,
                Err(_) => break,
            };
            let cfg = cfg.clone();
            let io = TokioIo::new(stream);
            tokio::spawn(async move {
                let service = service_fn(move |req: Request<Incoming>| {
                    let cfg = cfg.clone();
                    async move { handle_opds(req, cfg).await }
                });
                let _ = Builder::new(TokioExecutor::new())
                    .serve_connection(io, service)
                    .await;
            });
        }
    });
    Ok(MockOpds { addr })
}

pub fn opds_base_url(addr: SocketAddr) -> String {
    format!("http://{addr}/api/v1/opds")
}

async fn handle_opds(req: Request<Incoming>, cfg: MockOpdsConfig) -> Result<Response<Full<Bytes>>> {
    let auth = req
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let expected = format!(
        "Basic {}",
        BASE64.encode(format!("{}:{}", cfg.username, cfg.password))
    );
    if auth != expected {
        let mut resp = text_resp(
            StatusCode::UNAUTHORIZED,
            "HTTP Status 401 - Full authentication is required to access this resource",
        );
        resp.headers_mut().insert(
            "www-authenticate",
            r#"Basic realm="CrossPoint OPDS""#.parse().unwrap(),
        );
        return Ok(resp);
    }
    let path = req.uri().path().to_string();
    let query = req.uri().query().unwrap_or("").to_string();
    // A cover request with `delay=N` answers N seconds late; tests use it to keep a
    // download in flight while they cancel it.
    if path.ends_with("/cover") {
        let delay = query
            .split('&')
            .find_map(|kv| kv.strip_prefix("delay="))
            .and_then(|v| v.parse::<u64>().ok());
        if let Some(secs) = delay {
            tokio::time::sleep(Duration::from_secs(secs)).await;
        }
    }
    let resp = route_opds(&cfg.root_path, &path, &query);
    Ok(resp)
}

fn route_opds(root: &str, path: &str, query: &str) -> Response<Full<Bytes>> {
    let rest = path.strip_prefix(root).unwrap_or("");
    let rest = rest.trim_start_matches('/');
    match rest {
        "" => xml_resp(StatusCode::OK, root_feed(root)),
        "shelves" => xml_resp(StatusCode::OK, shelves_feed(root)),
        "libraries" => xml_resp(StatusCode::OK, libraries_feed(root)),
        "search.opds" => xml_resp(StatusCode::OK, opensearch_doc(root)),
        "catalog" | "recent" => xml_resp(StatusCode::OK, catalog_feed(root, query)),
        sub => {
            let segs: Vec<&str> = sub.split('/').collect();
            match segs[..] {
                [_id, "download"] => {
                    let mut resp = Response::new(Full::new(Bytes::from(sample_epub())));
                    resp.headers_mut()
                        .insert("content-type", "application/epub+zip".parse().unwrap());
                    resp
                }
                [_id, "cover"] => {
                    let id = _id.parse::<u32>().unwrap_or(0);
                    let Some((w, h)) = BOOKS.iter().find(|b| b.id == id).and_then(|b| b.cover)
                    else {
                        return text_resp(StatusCode::NOT_FOUND, "no cover for this book");
                    };
                    let mut resp = Response::new(Full::new(Bytes::from(cover_bytes(w, h, id))));
                    resp.headers_mut()
                        .insert("content-type", "image/jpeg".parse().unwrap());
                    resp
                }
                _ => text_resp(StatusCode::NOT_FOUND, "Not Found"),
            }
        }
    }
}

fn xml_resp(code: StatusCode, body: impl Into<String>) -> Response<Full<Bytes>> {
    let mut resp = Response::new(Full::new(Bytes::from(body.into())));
    resp.headers_mut().insert(
        "content-type",
        "application/atom+xml; charset=utf-8".parse().unwrap(),
    );
    *resp.status_mut() = code;
    resp
}

pub struct Book {
    pub id: u32,
    pub title: &'static str,
    pub author: &'static str,
    pub shelves: &'static [u32],
    /// Book comment as Calibre stores it: HTML markup.
    pub summary: &'static str,
    /// The cover the mock serves: source width and height; None means the book has no
    /// cover link at all.
    pub cover: Option<(u32, u32)>,
}

pub const BOOKS: &[Book] = &[
    Book {
        id: 1,
        title: "Dune",
        author: "Frank Herbert",
        shelves: &[1],
        cover: Some((250, 350)),
        summary: "<p>A <b>desert</b> planet with <em>dunes</em> and <i>spice</i>.</p>",
    },
    Book {
        id: 2,
        title: "Neuromancer",
        author: "William Gibson",
        shelves: &[1, 2],
        cover: Some((300, 420)),
        summary: "<p>Case is a <b>console cowboy</b>; see <a href=\"https://example.org/molly\">Molly</a>.</p>",
    },
    Book {
        id: 3,
        title: "Foundation",
        author: "Isaac Asimov",
        shelves: &[1],
        cover: Some((120, 160)),
        summary: "<div><p>Psychohistory predicts the <b>fall</b> of the Empire.</p><p><i>Seldon</i> plans the <b>Foundation</b>.</p></div>",
    },
    Book {
        id: 4,
        title: "The Hobbit",
        author: "J. R. R. Tolkien",
        shelves: &[3],
        cover: None,
        summary: "<p>Entropy & <b>ruin</b>, — a © note.</p>",
    },
];

pub const SHELVES: &[(&str, &str)] = &[("1", "Sci-Fi"), ("2", "Cyberpunk"), ("3", "Fantasy")];

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

const NOW: &str = "2024-01-01T00:00:00Z";

/// One entry that navigates to a sub-feed, in Grimmory's root/shelves shape.
fn nav_entry(title: &str, id: &str, href: &str, kind: &str, content: &str) -> String {
    format!(
        "  <entry>\n    <title>{title}</title>\n    <id>{id}</id>\n    <updated>{NOW}</updated>\n    <link rel=\"subsection\" href=\"{href}\" type=\"application/atom+xml;profile=opds-catalog;kind={kind}\"/>\n    <content type=\"text\">{content}</content>\n  </entry>"
    )
}

fn root_feed(root: &str) -> String {
    let entries = [
        nav_entry(
            "All Books",
            "urn:booklore:catalog:all",
            &format!("{root}/catalog?page=1&amp;size=50"),
            "acquisition",
            "Browse all available books",
        ),
        nav_entry(
            "Recently Added",
            "urn:booklore:catalog:recent",
            &format!("{root}/recent?page=1&amp;size=50"),
            "acquisition",
            "Recently added books",
        ),
        nav_entry(
            "Libraries",
            "urn:booklore:navigation:libraries",
            &format!("{root}/libraries"),
            "navigation",
            "Browse books by library",
        ),
        nav_entry(
            "Shelves",
            "urn:booklore:navigation:shelves",
            &format!("{root}/shelves"),
            "navigation",
            "Browse your personal shelves",
        ),
    ]
    .join("\n");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom" xmlns:opds="http://opds-spec.org/2010/catalog">
  <id>urn:booklore:root</id>
  <title>Grimmory Catalog</title>
  <updated>{NOW}</updated>
  <link rel="self" href="{root}" type="application/atom+xml;profile=opds-catalog;kind=navigation"/>
  <link rel="start" href="{root}" type="application/atom+xml;profile=opds-catalog;kind=navigation"/>
  <link rel="search" type="application/opensearchdescription+xml" title="Search" href="{root}/search.opds"/>
{entries}
</feed>"#
    )
}

fn shelves_feed(root: &str) -> String {
    let entries = SHELVES
        .iter()
        .map(|(id, name)| {
            nav_entry(
                name,
                &format!("urn:booklore:shelf:{id}"),
                &format!("{root}/catalog?shelfId={id}"),
                "acquisition",
                "Personal shelf collection",
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom" xmlns:opds="http://opds-spec.org/2010/catalog">
  <id>urn:booklore:navigation:shelves</id>
  <title>Shelves</title>
  <updated>{NOW}</updated>
  <link rel="self" href="{root}/shelves" type="application/atom+xml;profile=opds-catalog;kind=navigation"/>
  <link rel="start" href="{root}" type="application/atom+xml;profile=opds-catalog;kind=navigation"/>
  <link rel="search" type="application/opensearchdescription+xml" title="Search" href="{root}/search.opds"/>
{entries}
</feed>"#
    )
}

fn libraries_feed(root: &str) -> String {
    let entry = nav_entry(
        "Main Library",
        "urn:booklore:library:1",
        &format!("{root}/catalog?libraryId=1"),
        "acquisition",
        "All books in the main library",
    );
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom" xmlns:opds="http://opds-spec.org/2010/catalog">
  <id>urn:booklore:navigation:libraries</id>
  <title>Libraries</title>
  <updated>{NOW}</updated>
  <link rel="self" href="{root}/libraries" type="application/atom+xml;profile=opds-catalog;kind=navigation"/>
  <link rel="start" href="{root}" type="application/atom+xml;profile=opds-catalog;kind=navigation"/>
{entry}
</feed>"#
    )
}

fn opensearch_doc(root: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<OpenSearchDescription xmlns="http://a9.com/-/spec/opensearch/1.1/">
  <ShortName>Grimmory</ShortName>
  <Description>Search Grimmory catalog</Description>
  <Url type="application/atom+xml;profile=opds-catalog;kind=acquisition"
       template="{root}/catalog?q={{searchTerms}}&amp;page=1&amp;size=50"/>
</OpenSearchDescription>"#
    )
}

/// Catalog feed with the OpenSearch pagination block, filtered by `q`, `shelfId` and
/// paging, mirroring Grimmory's `catalog` endpoint.
fn catalog_feed(root: &str, query: &str) -> String {
    let q = query_pair(query, "q").unwrap_or_default();
    let shelf = query_pair(query, "shelfId").and_then(|s| s.parse::<u32>().ok());
    let size = query_pair(query, "size")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(50)
        .max(1);
    let matched: Vec<&Book> = BOOKS
        .iter()
        .filter(|b| {
            shelf.map(|s| b.shelves.contains(&s)).unwrap_or(true)
                && (q.is_empty()
                    || b.title.to_lowercase().contains(&q.to_lowercase())
                    || b.author.to_lowercase().contains(&q.to_lowercase()))
        })
        .collect();
    let total = matched.len();
    let pages = total.div_ceil(size).max(1);
    let page = query_pair(query, "page")
        .and_then(|p| p.parse::<usize>().ok())
        .unwrap_or(1)
        .clamp(1, pages);
    let start = (page - 1) * size;
    let entries = matched
        .iter()
        .skip(start)
        .take(size)
        .map(|b| book_entry(root, b))
        .collect::<Vec<_>>()
        .join("\n");
    let feed_link = "application/atom+xml;profile=opds-catalog;kind=acquisition";
    let page_link = |p: usize| {
        let mut params: Vec<String> = Vec::new();
        if !q.is_empty() {
            params.push(format!("q={}", escape(&q)));
        }
        if let Some(s) = shelf {
            params.push(format!("shelfId={s}"));
        }
        params.push(format!("page={p}"));
        params.push(format!("size={size}"));
        format!("{root}/catalog?{}", params.join("&amp;"))
    };
    let mut paging = format!(
        "  <link rel=\"first\" href=\"{}\" type=\"{feed_link}\"/>",
        page_link(1)
    );
    if page < pages {
        paging.push_str(&format!(
            "\n  <link rel=\"next\" href=\"{}\" type=\"{feed_link}\"/>",
            page_link(page + 1)
        ));
    }
    if page > 1 {
        paging.push_str(&format!(
            "\n  <link rel=\"prev\" href=\"{}\" type=\"{feed_link}\"/>",
            page_link(page - 1)
        ));
    }
    paging.push_str(&format!(
        "\n  <link rel=\"last\" href=\"{}\" type=\"{feed_link}\"/>",
        page_link(pages)
    ));
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom" xmlns:dc="http://purl.org/dc/terms/" xmlns:opds="http://opds-spec.org/2010/catalog" xmlns:opensearch="http://a9.com/-/spec/opensearch/1.1/">
  <id>urn:booklore:catalog</id>
  <title>Grimmory Catalog</title>
  <updated>{NOW}</updated>
  <link rel="self" href="{}" type="{feed_link}"/>
  <link rel="start" href="{root}" type="application/atom+xml;profile=opds-catalog;kind=navigation"/>
  <link rel="search" type="application/opensearchdescription+xml" title="Search" href="{root}/search.opds"/>
  <opensearch:totalResults>{total}</opensearch:totalResults>
  <opensearch:startIndex>{start1}</opensearch:startIndex>
  <opensearch:itemsPerPage>{size}</opensearch:itemsPerPage>
{paging}
{entries}
</feed>"#,
        page_link(page),
        start1 = start + 1,
    )
}

fn book_entry(root: &str, book: &Book) -> String {
    let min = book.id % 9 + 1;
    let cover = book
        .cover
        .map(|_| {
            format!(
                "    <link rel=\"http://opds-spec.org/image/thumbnail\" href=\"{root}/{id}/cover?2024-01-0{min}T00:00:00Z\" type=\"image/jpeg\"/>\n",
                id = book.id,
                min = min,
                root = root
            )
        })
        .unwrap_or_default();
    format!(
        "  <entry>\n    <title>{title}</title>\n    <id>urn:booklore:book:{id}</id>\n    <updated>2024-01-0{min}T00:00:00Z</updated>\n    <author><name>{author}</name></author>\n    <dc:language>en</dc:language>\n    <summary type=\"html\">{summary}</summary>\n    <link href=\"{root}/{id}/download?fileId={id}\" rel=\"http://opds-spec.org/acquisition\" type=\"application/epub+zip\" title=\"EPUB\"/>\n{cover}  </entry>",
        id = book.id,
        title = escape(book.title),
        author = escape(book.author),
        summary = escape(book.summary),
        min = min,
        root = root,
    )
}

/// A deterministic JPEG cover of the requested source size: a gradient keyed by `seed`,
/// so tests get the same pixels for the same book id.
pub fn cover_bytes(w: u32, h: u32, seed: u32) -> Vec<u8> {
    // JPEG cannot carry the alpha channel, so build an Rgb8 buffer.
    let mut img: image::ImageBuffer<image::Rgb<u8>, Vec<u8>> = image::ImageBuffer::new(w, h);
    for (x, y, pixel) in img.enumerate_pixels_mut() {
        let r = ((x + seed * 17) % 256) as u8;
        let g = ((y + seed * 29) % 256) as u8;
        let b = ((x * y + seed) % 256) as u8;
        *pixel = image::Rgb([r, g, b]);
    }
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Jpeg)
        .expect("encoding the mock cover as JPEG");
    out.into_inner()
}

// ---------------------------------------------------------------------------
// Sample EPUB (stored, uncompressed zip built by hand)
// ---------------------------------------------------------------------------

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB6_63B6
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

pub fn sample_epub() -> Vec<u8> {
    let files: Vec<(&str, &[u8])> = vec![
        ("mimetype", b"application/epub+zip"),
        ("META-INF/container.xml", b"<?xml version=\"1.0\"?><container version=\"1.0\"><rootfiles><rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/></rootfiles></container>"),
        ("OEBPS/content.opf", b"<?xml version=\"1.0\"?><package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\"><metadata><dc:title xmlns:dc=\"http://purl.org/dc/terms/\">Sample</dc:title></metadata><manifest><item id=\"x\" href=\"content.xhtml\" media-type=\"application/xhtml+xml\"/></manifest><spine><itemref idref=\"x\"/></spine></package>"),
        ("OEBPS/content.xhtml", b"<?xml version=\"1.0\"?><html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>Sample</title></head><body><h1>Sample book</h1><p>xtesync fixture text.</p></body></html>"),
    ];
    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    for (name, data) in &files {
        let local_offset = out.len() as u32;
        let crc = crc32(data);
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // method: stored
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);

        central.extend_from_slice(b"PK\x01\x02");
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&local_offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let cd_offset = out.len() as u32;
    out.extend_from_slice(&central);
    let cd_size = central.len() as u32;
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}
