//! The conversion batch: one queued book per command turn, `optimize()` on a
//! blocking thread so neither the command loop nor the GUI does the pipeline
//! work, and the batch's closing `Ev::Converted`.

use std::sync::atomic::Ordering;

use crate::app::messages::{Cmd, Ev};
use crate::config::Config;

use super::staging::staged_stem;
use super::{RunCtx, WorkerState};

/// Convert one queued book: `optimize` runs on a blocking thread, so neither the
/// command loop nor the GUI thread does the pipeline work, and the driver's
/// progress hook sends `Ev::ConversionProgress` from inside the book. When more
/// books remain the worker queues `Cmd::ConvertStep` to itself; the last book
/// answers with `Ev::Converted`.
pub(super) async fn convert_book(
    cfg: &Config,
    state: &mut WorkerState,
    ctx: &mut RunCtx<'_>,
) -> Ev {
    // Pick up a cancel the UI sent while this book was queued (the worker queued
    // `ConvertStep` first, so it reaches the channel ahead of `CancelConvert`);
    // any other command goes back into the channel for the command loop.
    while let Ok(c) = ctx.rx.try_recv() {
        match c {
            Cmd::CancelConvert => {
                state.convert_cancelled = true;
                state.convert_cancel.store(true, Ordering::Relaxed);
            }
            other => {
                let _ = ctx.cmd_tx.send(other);
            }
        }
    }
    if state.convert_cancelled {
        let n = state.convert_reports.len();
        return convert_done(state, format!("conversion cancelled, {n} books done"));
    }
    let idx = state.convert_pos;
    let total = state.convert_queue.len();
    let name = state.convert_queue[idx].clone();
    let stem = staged_stem(&name);
    let dir = cfg.staging_dir();
    let opt = cfg.optimize.clone();
    let input = dir.join(&name);
    let out_path = dir.join(format!("{stem}.opt.epub"));
    let staged_input = input.clone();
    let ev_tx = ctx.tx.clone();
    let book = (idx + 1, total);
    let book_name = stem.clone();
    let cancel = state.convert_cancel.clone();
    let mut handle = tokio::task::spawn_blocking(move || {
        crate::epub::optimize(
            &input,
            &out_path,
            &opt,
            book,
            Some(&move |step, desc| {
                if cancel.load(Ordering::Relaxed) {
                    return false;
                }
                let fraction = (book.0 - 1) as f32 + step as f32 / 20.0;
                let _ = ev_tx.blocking_send(Ev::ConversionProgress {
                    text: format!(
                        "Book {}/{} [{}], step {}/20: {desc}",
                        book.0, book.1, book_name, step
                    ),
                    fraction: fraction / book.1 as f32,
                });
                true
            }),
        )
    });
    // The command loop is blocked here while a book runs, so drain `rx` in the
    // select: a `CancelConvert` from the UI lands mid-book and the `optimize()`
    // step callback sees the flag at the next step boundary.
    let report = loop {
        tokio::select! {
            r = &mut handle => break r,
            c = ctx.rx.recv() => {
                match c {
                    Some(Cmd::CancelConvert) => {
                        state.convert_cancelled = true;
                        state.convert_cancel.store(true, Ordering::Relaxed);
                    }
                    Some(other) => {
                        let _ = ctx.cmd_tx.send(other);
                    }
                    None => {
                        break handle.await;
                    }
                }
            }
        }
    };
    if state.convert_cancel.load(Ordering::Relaxed) {
        // The pipeline stopped at a step boundary before packaging; the book is
        // not converted, the batch ends with the reports done so far.
        state.convert_cancelled = true;
        let n = state.convert_reports.len();
        return convert_done(state, format!("conversion cancelled, {n} books done"));
    }
    let r = match report {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => crate::epub::BookReport {
            error: e.to_string(),
            ..Default::default()
        },
        Err(e) => crate::epub::BookReport {
            error: format!("conversion job crashed: {e}"),
            ..Default::default()
        },
    };
    if r.success {
        // The optimized file replaces the original in staging.
        let _ = std::fs::remove_file(&staged_input);
    }
    state.convert_reports.push((name, r));
    if idx + 1 < total {
        let _ = ctx.cmd_tx.send(Cmd::ConvertStep);
        Ev::Info(format!("converted book {}/{} [{}]", idx + 1, total, stem))
    } else {
        convert_done(state, "all books converted".to_string())
    }
}

/// Close the conversion batch: the reports of the books done so far travel as
/// `Ev::Converted`; the queue resets so the next ConvertStaged starts fresh.
pub(super) fn convert_done(state: &mut WorkerState, msg: String) -> Ev {
    state.convert_queue.clear();
    state.convert_pos = 0;
    let reports = state.convert_reports.clone();
    Ev::Converted { reports, msg }
}
