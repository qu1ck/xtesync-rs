//! Mock Crosspoint device and mock OPDS server: test fixtures, `--smoke`, and the mock bins.
//!
//! Both servers are built on hyper (HTTP/1.1, `hyper_util` auto builder) so the
//! client code under test sees a real HTTP/1.1 connection.

pub mod device;
pub mod fixtures;
pub mod opds;

pub use device::{MockDevice, mock_bind, start_mock_device};
pub use fixtures::{cover_bytes, rich_epub, rich_epub_files, sample_epub, zip_store};
pub use opds::{BOOKS, Book, MockOpds, MockOpdsConfig, SHELVES, opds_base_url, start_mock_opds};

use bytes::Bytes;
use http::{Response, StatusCode};
use http_body_util::Full;

/// One query parameter from a URL query string.
fn query_pair(query: &str, key: &str) -> Option<String> {
    url::form_urlencoded::parse(query.as_bytes())
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.to_string())
}

/// A `text/plain` reply with the given status and body.
fn text_resp(code: StatusCode, body: impl Into<String>) -> Response<Full<Bytes>> {
    let mut resp = Response::new(Full::new(Bytes::from(body.into())));
    resp.headers_mut()
        .insert("content-type", "text/plain".parse().unwrap());
    *resp.status_mut() = code;
    resp
}
