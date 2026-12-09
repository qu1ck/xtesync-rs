//! The event and message builders the dispatch and the batches share: the feed
//! event, the freshest-request record, and the batch summary lines.

use crate::app::messages::Ev;
use crate::device::DeviceClient;
use crate::http::LastRequest;
use crate::opds::OpdsClient;

/// Builds `Ev::Feed` from a fetched feed: its URL, paging links, and the advertised totals.
pub(super) fn feed_event(title: String, url: &url::Url, feed: crate::opds::Feed) -> Ev {
    let next = feed.page_link("next").map(|l| l.href.clone());
    let prev = feed.page_link("prev").map(|l| l.href.clone());
    let total = feed.total;
    let per_page = feed.per_page;
    Ev::Feed {
        title,
        url: url.as_str().to_string(),
        books: feed.entries,
        next,
        prev,
        total,
        per_page,
    }
}

/// The fresher of the two clients' last-request records, when this command made one. The
/// record's completion time is compared with `started`, so a command that sent no request
/// (staging scans, `ApplyConfig`) never reports the previous command's URL.
pub(super) fn freshest(
    opds: Option<&OpdsClient>,
    device: Option<&DeviceClient>,
    started: std::time::Instant,
) -> Option<LastRequest> {
    let opds = opds.and_then(OpdsClient::last);
    let device = device.and_then(DeviceClient::last);
    let best = match (opds, device) {
        (Some(a), Some(b)) => Some(if a.at > b.at { a } else { b }),
        (a, b) => a.or(b),
    };
    best.filter(|r| r.at > started)
}

/// A batch's per-book lines in one string: at most three of them, then a
/// `+N more` count. A notification listing every book of a long batch would be
/// a wall of text; the summary's own counts already carry the result.
pub(super) fn join_books(items: &[String], sep: &str) -> String {
    const MAX_LISTED: usize = 3;
    if items.len() <= MAX_LISTED {
        return items.join(sep);
    }
    format!(
        "{} +{} more",
        items[..MAX_LISTED].join(sep),
        items.len() - MAX_LISTED
    )
}

/// The batch summary shared by the download and upload commands: all ok → `ok(n)`,
/// all failed → the joined failures, partial → `"{n} {word}, {f} failed: …"`.
/// Book lists are abbreviated by [`join_books`].
pub(super) fn batch_msg(
    done: &[String],
    fails: &[String],
    word: &str,
    ok: impl Fn(usize) -> String,
) -> String {
    match (done.len(), fails.len()) {
        (n, 0) => ok(n),
        (0, _) => join_books(fails, "; "),
        (n, f) => format!("{n} {word}, {f} failed: {}", join_books(fails, "; ")),
    }
}

/// The summary of a cancelled batch: how many books were done, plus whatever
/// failed along the way. Mirrors the conversion cancel line.
pub(super) fn cancelled_msg(word: &str, done: &[String], fails: &[String]) -> String {
    let mut msg = format!("{word} cancelled, {} books done", done.len());
    if !fails.is_empty() {
        msg.push_str(&format!(
            "; {} failed: {}",
            fails.len(),
            join_books(fails, "; ")
        ));
    }
    msg
}
