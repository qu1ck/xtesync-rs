//! HTTP plumbing shared by both clients: the last-request log the worker reports to
//! the UI, and the send-and-record helper.

use anyhow::Context as _;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// One finished request: verb, URL, response code, and the time it completed, so the
/// worker can tell the OPDS and device records apart.
#[derive(Debug, Clone)]
pub struct LastRequest {
    pub method: String,
    pub url: String,
    pub status: u16,
    pub at: Instant,
}

/// The record, shared: clones of a client share one slot, so cover jobs spawned on the
/// runtime pool report into the same slot the worker reads.
#[derive(Clone, Default)]
pub struct LastLog(Arc<Mutex<Option<LastRequest>>>);

impl LastLog {
    pub fn record(&self, method: &str, url: &str, status: u16) {
        *self.0.lock().expect("last request lock") = Some(LastRequest {
            method: method.to_string(),
            url: url.to_string(),
            status,
            at: Instant::now(),
        });
    }

    /// The last recorded request, if any request has been made.
    pub fn last(&self) -> Option<LastRequest> {
        self.0.lock().expect("last request lock").clone()
    }
}

/// Sends a pre-built request and records verb, URL and response code in the log.
/// A non-2xx status is returned, not turned into an error: each caller adds its own
/// context (OPDS names the 401 credential case, the device client echoes the body).
/// `detail` (e.g. `path=/Books`) is appended to the send-failure context so the
/// message names the file or folder the request was about.
pub async fn send_and_record(
    log: &LastLog,
    req: reqwest::RequestBuilder,
    method: &str,
    url: &str,
    detail: &str,
) -> anyhow::Result<reqwest::Response> {
    let label = if detail.is_empty() {
        format!("{method} {url}")
    } else {
        format!("{method} {url} {detail}")
    };
    let resp = req.send().await.with_context(|| label)?;
    log.record(method, url, resp.status().as_u16());
    Ok(resp)
}
