//! Mock Crosspoint device: the HTTP/1.1 server the device client is tested against,
//! with the discovery responder.

use anyhow::{Context as _, Result};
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
use tokio::net::{TcpListener, UdpSocket};

use crate::device::FileEntry;
use crate::discovery::MOCK_MARKER;
use crate::mock::{query_pair, text_resp};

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
    /// The bound HTTP port, reported after MOCK_MARKER so a non-privileged mock is
    /// reachable through discovery.
    http_port: u16,
    show_hidden: bool,
}

/// Loopback with an ephemeral port: the default bind for tests, `--smoke`, and a
/// mock launched without `--addr`.
pub fn mock_bind() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 0))
}

/// Starts a mock device whose SD card lives in `root`. `http_addr` and `udp_addr`
/// are the real bind addresses; a zero port means the OS picks an ephemeral one.
/// `ws_port` is the websocket upload port the discovery reply advertises. The reply
/// also carries [`MOCK_MARKER`] and the bound HTTP port, so discovery reaches a mock
/// on a non-privileged port; a real device reports no HTTP port and is reached on 80.
pub async fn start_mock_device(
    root: PathBuf,
    hostname: &str,
    show_hidden: bool,
    http_addr: SocketAddr,
    udp_addr: SocketAddr,
    ws_port: u16,
) -> Result<MockDevice> {
    let listener = TcpListener::bind(http_addr)
        .await
        .context("binding mock device HTTP to {http_addr}")?;
    let http_addr = listener.local_addr().context("mock device HTTP addr")?;
    let udp = UdpSocket::bind(udp_addr)
        .await
        .context("binding mock device UDP to {udp_addr}")?;
    let udp_addr = udp.local_addr().context("mock device UDP addr")?;

    let st = DeviceState {
        root,
        hostname: hostname.to_string(),
        ws_port,
        http_port: http_addr.port(),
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
                let reply = format!(
                    "crosspoint (on {});{};{};{}",
                    udp_st.hostname, udp_st.ws_port, MOCK_MARKER, udp_st.http_port
                );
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

fn json_resp(code: StatusCode, value: serde_json::Value) -> Response<Full<Bytes>> {
    let mut resp = Response::new(Full::new(Bytes::from(value.to_string())));
    resp.headers_mut()
        .insert("content-type", "application/json".parse().unwrap());
    *resp.status_mut() = code;
    resp
}
