//! The lines of one reading of a volume's statistics page, as the raw volume case writes them into its
//! samples file: one writer for the case and for a lab owner's ask. The module compiles for tests and under
//! the lab cfg alone, since outside the cases its one caller is a lab build of the owner binary.
//!
//! A reading that returned a page is three lines ([`paged`]): the counters with the clock at the request and
//! at the return and the reading's sequence number, then the bins of the read histogram and of the write
//! histogram. A reading that gave no page is one line ([`pageless`]): its state, one word of the closed set
//! `unanswered`, `out-of-sequence`, `unasked`, `lost` and `failed`, and its reason in words. A reader tells
//! the states by that member and by no word of the reason, and no reason holds a character that a JSON text
//! escapes.
//!
//! [`Ask`] takes such a reading for a request of the page exchange (`bind::supervise::page`) on the serving
//! thread of a lab owner, one step a turn, and states its own invariants.

use super::statistics::{
    EbsStatistics, Reading, StatisticsError, StatisticsFailure, StatisticsHandle, StatisticsReceipt,
};
use crate::bind::supervise::page::{AHEAD_US, BEHIND_US, Edge, Request};

/// How long a reading may take from its request, in microseconds, before it is written as one that did not
/// return. The bound is judged at the clock's read behind each service call of the driver and cuts no call
/// short. It stands far below the driver's own threshold for a slow admin command.
pub const BOUND_US: u64 = 1_000_000;

/// The one line of a reading that gave no page, `at` a span's `open` or `close`, with its `state`, one
/// word of the closed set the module's text gives, and its reason in words. A reason holds no character a
/// JSON text escapes.
pub fn pageless(at: &str, state: &str, reason: &str) -> String {
    format!("{{\"page\":\"{at}\",\"state\":\"{state}\",\"failed\":\"{reason}\"}}\n")
}

/// The state of a reading the driver published with no page, and why it holds none, in words: `lost`
/// where the driver's reason is its lost device, and `failed` for every other failure.
pub fn unread(failure: StatisticsFailure) -> (&'static str, String) {
    let reason = match failure {
        StatisticsFailure::Refused(code) => {
            format!("the driver's submit of the page command was refused with the code {code}")
        }
        StatisticsFailure::Status(word) => {
            format!("the page command completed with the status word {word:#06x}")
        }
        StatisticsFailure::Parse(StatisticsError::Magic(magic)) => {
            format!("the page opens with {magic:#010x} and not with the statistics page's magic")
        }
        StatisticsFailure::Parse(StatisticsError::Bins(bins)) => {
            format!("a histogram of the page names {bins} bins, more than a page holds")
        }
        StatisticsFailure::DeviceGone(None) => "the driver's device is gone".to_owned(),
        StatisticsFailure::DeviceGone(Some(code)) => {
            format!("the driver's device is gone with the code {code}")
        }
    };
    let state = match failure {
        StatisticsFailure::DeviceGone(_) => "lost",
        _ => "failed",
    };
    (state, reason)
}

/// The three lines of a reading that returned `page`, `at` a span's `open` or `close`: the counters with
/// the clock at the request and at the return and the reading's sequence number, reads and writes apart,
/// then the bins of the read histogram and of the write histogram. The page's queue length is a state of
/// the moment and is written nowhere.
pub fn paged(
    at: &str,
    (asked_us, returned_us, sequence): (u64, u64, u64),
    page: &EbsStatistics,
) -> String {
    let mut lines = format!(
        "{{\"page\":\"{at}\",\"asked_us\":{asked_us},\"returned_us\":{returned_us},\"sequence\":{sequence},\"read\":{{\"ops\":{},\"bytes\":{},\"time_us\":{}}},\"write\":{{\"ops\":{},\"bytes\":{},\"time_us\":{}}},\"exceeded\":{{\"volume_iops_us\":{},\"volume_throughput_us\":{},\"instance_iops_us\":{},\"instance_throughput_us\":{}}}}}\n",
        page.read_ops,
        page.read_bytes,
        page.read_time_us,
        page.write_ops,
        page.write_bytes,
        page.write_time_us,
        page.volume_exceeded_iops_us,
        page.volume_exceeded_throughput_us,
        page.instance_exceeded_iops_us,
        page.instance_exceeded_throughput_us,
    );
    let histograms = [
        ("page_read_latency", page.read_latency.bins()),
        ("page_write_latency", page.write_latency.bins()),
    ];
    for (name, bins) in histograms {
        let bins: Vec<String> = bins
            .iter()
            .map(|bin| format!("[{},{},{}]", bin.lower_us, bin.upper_us, bin.count))
            .collect();
        lines.push_str(&format!("{{\"{name}\":[{}]}}\n", bins.join(",")));
    }
    lines
}

/// The reason of a reading that the driver had not published at a clock's read [`BOUND_US`] behind its
/// request, which read `asked_us`.
pub fn unanswered(asked_us: u64) -> String {
    format!("the reading asked at {asked_us} did not return inside {BOUND_US} microseconds")
}

/// The reason of a reading that the driver published as number `sequence` where the number read ahead of
/// the request was `before` and the next is another.
pub fn out_of_sequence(sequence: u64, before: u64) -> String {
    format!("the reading came out of sequence, as number {sequence} behind number {before}")
}

/// The reason of a request the ask refused because the owner's clock gave no reading to hold its deadline
/// to or to stamp its request with.
const CLOCKLESS: &str = "the owner's clock gave no reading for the request";
/// The reason of a request whose deadline had passed at the ask's first read of the clock.
const PASSED: &str = "the request's deadline had passed when the owner took it";
/// The reason of a request whose deadline stood more than [`AHEAD_US`] ahead of that read.
const AHEAD: &str =
    "the request's deadline stands more than five seconds ahead of the owner's clock";
/// The reason of a `close` of a run whose `open` this ask did not answer.
const UNOPENED: &str = "this owner answered no open reading of the request's run";
/// The reason of a request behind an ask that ended with no answer and whose receipt still reads open.
const STANDING: &str = "the page command of an earlier request has not ended";
/// The reason of a reading whose return the owner's clock gave no reading for.
const UNSTAMPED: &str = "the owner's clock gave no reading behind the request";

/// What one step of an [`Ask`] left.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// No request is open and none was handed over: the step called nothing.
    Idle,
    /// A request is open and its answer is not due.
    Open,
    /// The request's answer, in the lines of this module.
    Answered(String),
    /// The request ended with no answer, and the ask makes no further service call for it.
    Unanswered,
}

/// The request an [`Ask`] holds open across its steps.
#[derive(Debug)]
struct Asked {
    edge: Edge,
    run: String,
    deadline_us: u64,
    /// The number of the driver's latest reading ahead of the request, 0 where it had none.
    before: u64,
    asked_us: u64,
    own: StatisticsReceipt,
    /// The answer, from the step that judged it until the step it leaves at.
    lines: Option<String>,
}

/// A lab owner's ask for readings of its volume's statistics page, one request at a time, across the
/// turns of its serving loop. A step waits in no loop: it makes one service call of the driver, or two
/// where it first looks at an earlier request's command, reads the clock and returns.
///
/// Invariants the ask keeps:
///
/// - IDLE-CALLS-NOTHING: a step with no request open and none handed over calls neither the driver nor the
///   clock.
/// - REFUSED-AHEAD-OF-THE-DRIVER: a request for which the clock gives no reading, whose deadline has passed
///   or stands more than [`AHEAD_US`] ahead, and a `close` of a run whose `open` this ask did not answer,
///   are each answered `unasked` with no call of the driver. The rule on the close holds a run's two
///   readings to one ask, so to one clock and one run of the driver.
/// - ONE-COMMAND: behind an ask that ended with no answer, the next request makes one service call and is
///   answered `unasked` while that ask's receipt reads open, so the ask never requests a page beside a
///   page command of its own that has not ended.
/// - RAW-ORDER: behind its request the ask judges each step's reading as the raw volume case does: the
///   bound first, then its own receipt, then the next number. A reading that bears the number kept ahead
///   of the request, or the number 0, which the driver gives no publication, is none.
/// - ENDED-AND-TAKEN: an answer leaves only once the request's own receipt reads ended and the driver
///   states no read of the Changed Namespace List outstanding. The driver submits that read behind each
///   page command that ended, whatever its outcome, and a later service call takes it, so an answered
///   ask leaves no command of its own for a later turn to poll. A refused submit leaves no such read and
///   is answered by the step that reads it. A driver whose latest publication is the loss of its device
///   polls nothing more: behind such a publication the answer waits for no list read, one that the
///   driver abandoned at the loss among them.
/// - TWO-SECONDS: where ENDED-AND-TAKEN has not come at a clock reading more than [`BEHIND_US`] behind the
///   request's deadline, the ask ends with no answer and makes no further service call for the request.
///   A step whose clock gives no reading judges no such end.
#[derive(Debug)]
pub struct Ask {
    handle: StatisticsHandle,
    open: Option<Asked>,
    /// The receipt of the last ask that ended with no answer (ONE-COMMAND).
    silent: Option<StatisticsReceipt>,
    /// The run of the last `open` this ask answered (REFUSED-AHEAD-OF-THE-DRIVER).
    opened: Option<String>,
}

impl Ask {
    /// An ask over `handle`, the statistics handle of the driver that `service` of [`step`](Self::step)
    /// advances.
    pub fn new(handle: StatisticsHandle) -> Self {
        Self {
            handle,
            open: None,
            silent: None,
            opened: None,
        }
    }

    /// One step. `request` is a request handed over at this step, which the ask takes only while none is
    /// open; `service` is one service call of the driver, and `clock` one reading of the boot clock in
    /// microseconds, `None` where it gives none.
    pub fn step(
        &mut self,
        request: Option<&Request>,
        mut service: impl FnMut(),
        mut clock: impl FnMut() -> Option<u64>,
    ) -> Step {
        let mut asked = match (self.open.take(), request) {
            (Some(asked), _) => asked,
            (None, None) => return Step::Idle,
            (None, Some(request)) => match self.taken(request, &mut service, &mut clock) {
                Ok(asked) => asked,
                Err(reason) => {
                    let at = request.edge.word();
                    return self.answered(
                        request.edge,
                        &request.run,
                        pageless(at, "unasked", reason),
                    );
                }
            },
        };
        service();
        let now_us = clock();
        // The receipt is read ahead of the latest reading: a publication between the two reads can only
        // make the number later, which the judgment takes for a publication the ask did not request.
        let ended = self.handle.ended(asked.own);
        let latest = self.handle.latest();
        if asked.lines.is_none() {
            asked.lines = asked.judged(now_us, ended, latest);
        }
        // A driver that published the loss of its device polls nothing more, so no list read holds an
        // answer behind such a publication.
        let gone = latest.is_some_and(|reading| {
            matches!(reading.outcome, Err(StatisticsFailure::DeviceGone(_)))
        });
        if ended
            && (gone || !self.handle.listing())
            && let Some(lines) = asked.lines.take()
        {
            return self.answered(asked.edge, &asked.run, lines);
        }
        if now_us.is_some_and(|now_us| now_us.saturating_sub(asked.deadline_us) > BEHIND_US) {
            self.silent = Some(asked.own);
            return Step::Unanswered;
        }
        self.open = Some(asked);
        Step::Open
    }

    /// Takes `request`: holds it to the clock and to its run, looks at an earlier request's command, and
    /// requests the reading (REFUSED-AHEAD-OF-THE-DRIVER, ONE-COMMAND).
    ///
    /// # Errors
    ///
    /// The reason of a request that is answered `unasked`.
    fn taken(
        &mut self,
        request: &Request,
        mut service: impl FnMut(),
        mut clock: impl FnMut() -> Option<u64>,
    ) -> Result<Asked, &'static str> {
        let now_us = clock().ok_or(CLOCKLESS)?;
        if now_us > request.deadline_us {
            return Err(PASSED);
        }
        if request.deadline_us - now_us > AHEAD_US {
            return Err(AHEAD);
        }
        if request.edge == Edge::Close && self.opened.as_deref() != Some(request.run.as_str()) {
            return Err(UNOPENED);
        }
        if let Some(earlier) = self.silent {
            service();
            if !self.handle.ended(earlier) {
                return Err(STANDING);
            }
            self.silent = None;
        }
        let before = self.handle.latest().map_or(0, |reading| reading.sequence);
        let asked_us = clock().ok_or(CLOCKLESS)?;
        Ok(Asked {
            edge: request.edge,
            run: request.run.clone(),
            deadline_us: request.deadline_us,
            before,
            asked_us,
            own: self.handle.request(),
            lines: None,
        })
    }

    /// The answer `lines` to a request of `run` at `edge`, which is kept as the run's `open` where it
    /// answers one.
    fn answered(&mut self, edge: Edge, run: &str, lines: String) -> Step {
        if edge == Edge::Open {
            self.opened = Some(run.to_owned());
        }
        Step::Answered(lines)
    }
}

impl Asked {
    /// The request's answer as one step reads it (RAW-ORDER), or `None` where the step reads none: `now_us`
    /// is the clock behind the step's service call, `ended` the request's receipt and `latest` the
    /// driver's latest reading, both read behind that call.
    fn judged(&self, now_us: Option<u64>, ended: bool, latest: Option<Reading>) -> Option<String> {
        let at = self.edge.word();
        let Some(now_us) = now_us else {
            return Some(pageless(at, "failed", UNSTAMPED));
        };
        if now_us.saturating_sub(self.asked_us) >= BOUND_US {
            return Some(pageless(at, "unanswered", &unanswered(self.asked_us)));
        }
        // A reading that bears another number than the next shows a publication the ask did not request.
        // Under the next number the reading is the ask's own only where the receipt reads ended.
        let next = self.before + 1;
        let behind = latest.filter(|reading| reading.sequence > self.before)?;
        if behind.sequence != next {
            let reason = out_of_sequence(behind.sequence, self.before);
            return Some(pageless(at, "out-of-sequence", &reason));
        }
        ended.then(|| match behind.outcome {
            Ok(page) => paged(at, (self.asked_us, now_us, next), &page),
            Err(failure) => {
                let (state, reason) = unread(failure);
                pageless(at, state, &reason)
            }
        })
    }
}

#[cfg(test)]
#[path = "page_reading_tests.rs"]
mod tests;
