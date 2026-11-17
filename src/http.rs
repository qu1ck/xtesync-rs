//! The last HTTP request a client made, shared so the worker can report it to the UI.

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
