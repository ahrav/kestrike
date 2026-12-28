//! [`notes`] states the arrival's form of the volume's open part, for standard error alone: for each body size,
//! how its reads arrived at the volume, how long each form took from its start, and how late the reads started.
//!
//! The part's rows are walked in the file's order, the order they started. The greatest end of the rows before
//! a row is the microsecond at which the last request before it ended, so a row arrives
//!
//! - first, where no row stands before it: its predecessor is unknown;
//! - beside a request in flight, where it starts below that end;
//! - behind a short gap, where it starts fewer than [`IDLE_US`] microseconds at or behind that end, with none
//!   in flight: a row that ended at the microsecond of the start has ended, as the reader counts it;
//! - idle, where it starts [`IDLE_US`] microseconds or more behind that end.
//!
//! Every row of the part is a request in the walk, a write and a row that did not end `ok` among them. The
//! figures are of the reads alone, the rule's hits, by body size, the classes of one body size taken together
//! as a throughput line's bound takes them. A count and a median take the reads that ended `ok`, and the reads
//! that ended otherwise are one count beside them. The idle share is the idle reads over the successful reads
//! whose form is known, the three forms behind a predecessor, where a successful read is a read that ended
//! `ok`: a decimal of three places, rounded down, ahead of the count it is a share of. A median is of a row's
//! end less
//! its start, by nearest rank. The lag is a start less its intended send, at its median, its 99th percentile by
//! nearest rank and its greatest value, over the size's reads of either outcome, as the record's `lag_us` takes
//! a row of either outcome; that member also takes the writes, so it can stand above the greatest lag here.
//!
//! The rule of the four forms, [`form`] with the words of [`FORMS`], and the idle share's print,
//! [`idle_share`], stand here once: the tool `measure-pair` reads the arrivals of a driver's steady hits by
//! the same three, over its own walk of its own rows.
//!
//! Beside is read from requests and not from commands: a row is in flight from its start to its end, also
//! between two of its commands, so a large read counts as holding the volume through its whole span. The held
//! read of a run that held one is no row: it stands in no form, and the first sentence of such a file says
//! that the forms are of the rows alone. So it is with a page command of the case: where the part began
//! behind a reading of the statistics page that did not return or came out of sequence, or behind a look that
//! read `not ended`, as the reader's `unanswered` states it of the part, that command may have stood
//! unanswered beside the part's rows, and the first sentence says that the part may hold a command the rows
//! do not show. A file whose failed page lines hold no `state` is read for its rows: the reader reads no
//! reading from it and states no part of it as begun behind such a reading, also where the run's opening
//! reading did not return. The part's open reading is the run's first page request, and the case asks a
//! page between two parts alone. So where that reading of such a file is a failed line, the first sentence
//! says that the file's failed page lines hold no state and were not read, and that a page command may have
//! stood unanswered beside the part's rows; where it returned a page, no page command was outstanding
//! beside the part's rows, and the sentence names none. In
//! every file the first sentence says what `none in flight` holds: that no sampled request, a row of the
//! part, was in flight. The
//! figures are an observation. They enter no `MEASURE` line and no record, and nothing compares them with
//! another file's.
//!
//! The figures are ranked in lists of 8 bytes for each read's span and 8 for its lag, which can hold up to
//! twice their rows while they grow.

use super::derive::{Roomless, kept, ranked};
use super::raw::Part;
use crate::measure::bounds::{P50, P99};

/// The gap behind the last request in flight from which a read arrives idle, in microseconds.
pub const IDLE_US: u64 = 250;

/// The four forms in the print's order, each in the words of the kind's rule: [`form`] gives an arrival its
/// place among them.
pub(crate) const FORMS: [&str; 4] = [
    "beside a request in flight",
    "behind a gap shorter than 250 microseconds with none in flight",
    "idle behind 250 microseconds or more with none in flight",
    "first or with an unknown predecessor",
];

// The second and the third form state the gap in their words.
const _: () = assert!(IDLE_US == 250);

/// The place in [`FORMS`] of an arrival that starts at `start_us`, where `latest_us` is the greatest end of
/// the requests ahead of it, and `None` where no request stands ahead of it: beside a request in flight
/// where it starts below that end, behind a short gap where it starts at that end or fewer than
/// [`IDLE_US`] microseconds behind it, idle from that gap on, and first where its predecessor is unknown. A
/// request that ended at the microsecond of the start has ended, so that start is a gap of 0 and no
/// arrival beside the request. Which rows are the requests ahead of an arrival is the caller's walk.
pub(crate) fn form(latest_us: Option<u64>, start_us: u64) -> usize {
    match latest_us {
        None => 3,
        Some(end_us) if start_us < end_us => 0,
        Some(end_us) if start_us - end_us < IDLE_US => 1,
        Some(_) => 2,
    }
}

/// The idle share's clause of a print: the share that `idle` arrivals are of the `known` successful reads
/// whose form is known, those that arrived beside a request in flight, behind a short gap or idle, as a
/// decimal of three places, rounded down, ahead of that count, or the words that no form is known. The
/// denominator holds successful reads alone, and what one is stands in each tool's text: in
/// `measure-raw-pair` a read that ended `ok`, in `measure-pair` a GET that hit, which a miss is not.
pub(crate) fn idle_share(idle: usize, known: usize) -> String {
    if known == 0 {
        return "no successful read's form is known, so no idle share is given".to_owned();
    }
    // The product stands in 128 bits, whatever the two counts.
    let thousandths = idle as u128 * 1000 / known as u128;
    format!(
        "idle share {}.{:03} of the {known} successful reads whose form is known",
        thousandths / 1000,
        thousandths % 1000
    )
}

/// The reads of one body size: the spans of those that ended `ok`, by form in the order of [`FORMS`], the count
/// of those that ended otherwise, and the lag of each.
struct Size {
    body: u64,
    spans: [Vec<u64>; 4],
    ended: usize,
    lags: Vec<u64>,
}

/// A figure in microseconds, or `none` where no row gives one.
fn figure(value: Option<u64>) -> String {
    value.map_or("none".to_owned(), |value| format!("{value} us"))
}

/// The sentences of the arrival's form of `open`, the open part of a volume's accepted file, for a workload
/// whose classes hold the body sizes `bodies`: one that says what the figures are, and one for each body size
/// in the order of each size's first class. `held` says that the file's run held one read in flight through
/// the part: that read is no row and stands in no form, so the first sentence then says that the forms are of
/// the rows alone and that none of them says the volume was idle. Where the part's readings state it as
/// `unanswered`, begun while a page command of the case could still be outstanding, the first sentence says
/// the same of that command. `unread` says that the file's failed page lines hold no `state` and that the
/// part's open reading is one of them, as [`Raw::open_unread`](super::raw::Raw::open_unread) states it: the
/// reader read no reading from such a file and states no part of it as `unanswered`, so the first sentence
/// then says that those lines were not read and that a page command may have stood unanswered beside the
/// part's rows.
///
/// # Errors
///
/// [`Roomless`] where a size's list of spans or of lags, which holds a figure for each of its reads and
/// takes its room as it grows by a reservation that can fail, finds no memory for a row's.
///
/// # Panics
///
/// If a row holds a class `bodies` has no entry for, which no file accepted against the workload does.
pub fn notes(
    bodies: &[u64],
    open: &Part,
    held: bool,
    unread: bool,
) -> Result<Vec<String>, Roomless> {
    let mut sizes: Vec<Size> = Vec::new();
    // Each class's place among the distinct body sizes, which stand in the order of each size's first class.
    let mut places = Vec::with_capacity(bodies.len());
    for body in bodies {
        let place = sizes.iter().position(|size| size.body == *body);
        places.push(place.unwrap_or(sizes.len()));
        if place.is_none() {
            sizes.push(Size {
                body: *body,
                spans: Default::default(),
                ended: 0,
                lags: Vec::new(),
            });
        }
    }
    // The greatest end of the rows before the row at hand, and `None` ahead of the first row.
    let mut latest: Option<u64> = None;
    for sample in open.samples() {
        let start_us = sample.start_us();
        let place = form(latest, start_us);
        latest = Some(latest.map_or(sample.end_us(), |end_us| end_us.max(sample.end_us())));
        if sample.above() {
            continue;
        }
        let size = &mut sizes[places[usize::from(sample.class())]];
        kept(&mut size.lags, sample.latency_us() - sample.span_us())?;
        match sample.ok() {
            true => kept(&mut size.spans[place], sample.span_us())?,
            false => size.ended += 1,
        }
    }
    let mut what = "arrival: the volume's open part by body size, an observation that enters no line and no \
                    record: beside is read from requests and not from commands, so a large hit counts as \
                    holding between two of its commands, and none in flight says that no sampled request, a \
                    row of the part, was in flight"
        .to_owned();
    if held {
        what.push_str(
            "; the run held one read in flight through the part, which is no row and stands in no form, so \
             each form is of the rows alone and none says that the volume was idle",
        );
    }
    if open.pages().is_some_and(|pages| pages.unanswered) {
        what.push_str(
            "; the part began behind a reading of the statistics page that did not return or came out of \
             sequence, so one page command may have stood unanswered beside its rows, which is no row and \
             stands in no form: each form is of the rows alone and none says that the volume was idle",
        );
    }
    if unread {
        what.push_str(
            "; the file's failed page lines hold no state and were not read, so a page command may have \
             stood unanswered beside the part's rows, which is no row and stands in no form: each form is \
             of the rows alone and none says that the volume was idle",
        );
    }
    let mut notes = vec![what];
    for mut size in sizes {
        let forms: Vec<String> = FORMS
            .iter()
            .zip(&mut size.spans)
            .map(|(form, spans)| {
                spans.sort_unstable();
                let median = figure(ranked(spans, P50));
                format!("{form} {} hits, median {median}", spans.len())
            })
            .collect();
        let [beside, short, idle, _] = size.spans.each_ref().map(Vec::len);
        let share = idle_share(idle, beside + short + idle);
        size.lags.sort_unstable();
        let lags = [
            ranked(&size.lags, P50),
            ranked(&size.lags, P99),
            size.lags.last().copied(),
        ];
        let [median, p99, greatest] = lags.map(figure);
        notes.push(format!(
            "arrival: {} bytes: {}; {share}; ended otherwise {}; lag of a start behind its intended time, \
             median {median}, p99 {p99}, greatest {greatest}",
            size.body,
            forms.join("; "),
            size.ended
        ));
    }
    Ok(notes)
}

#[cfg(test)]
#[path = "arrival_tests.rs"]
mod tests;
