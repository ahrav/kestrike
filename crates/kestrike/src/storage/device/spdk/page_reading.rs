//! The lines of one reading of a volume's statistics page, as the raw volume case writes them into its
//! samples file: one writer for the case and for a lab owner's ask. The module compiles for tests and under
//! the lab cfg alone, since outside the cases its one caller is a lab build of the owner binary. What the
//! ask reads of the driver compiles in every build, as the driver does: the member of the statistics
//! handle's published state that states a list read, its two writes in the driver and its reader
//! ([`StatisticsHandle::listing`]). The driver writes that member only on the path of a request for the
//! statistics page, which a serving owner makes about once a second, where a list read it took takes the
//! handle's mutex once more.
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

/// How long a reading of the raw volume case may take from its request, in microseconds, before it is
/// written as one that did not return. The bound is judged at the clock's read behind each service call of
/// the driver, ahead of what the driver has published by then, and cuts no call short. It stands far below
/// the driver's own threshold for a slow admin command. The ask holds its readings to a bound of its own,
/// [`ASK_BOUND_US`].
pub const BOUND_US: u64 = 1_000_000;

/// How long a reading of the [`Ask`] may take from its request, in microseconds, before it is written as
/// one that did not return: three times the raw volume case's bound, judged as that bound is. A serving
/// owner requests the same page by itself, and the hardware cases' cell states that an `io2` volume ends
/// a page at the later of its ask and 990 ms behind the last page's end and that an `st1` volume ends one
/// in 1,000 ms, each read on one volume. Such a hold can stand twice ahead of the ask's own page, once
/// for a command of the owner's that was out at the request and once for the ask's command behind it. The
/// bound allows for the two and for a third second that no run has shown: no case runs an owner on a
/// device. The bound promises no answer inside the word's wait: a request that the ask takes later than
/// four seconds behind the word's start has less than three seconds before the ask's end at two seconds
/// behind the deadline (TWO-SECONDS of [`Ask`]), and where its answer has not left by then it ends there
/// with none.
const ASK_BOUND_US: u64 = 3 * BOUND_US;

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

/// The reason of a reading of the raw volume case that the case did not read inside [`BOUND_US`] of its
/// request, which read `asked_us`.
pub fn unanswered(asked_us: u64) -> String {
    late(asked_us, BOUND_US)
}

/// The reason of a reading that was not read inside `bound_us` of its request, which read `asked_us`: a
/// clock's read behind a service call stood that far behind the request, whether or not the driver had
/// published the reading by then. One sentence for the raw volume case under its bound and for the ask
/// under its own.
fn late(asked_us: u64, bound_us: u64) -> String {
    format!("the reading asked at {asked_us} did not return inside {bound_us} microseconds")
}

/// The reason of a reading that the driver published as number `sequence`, above the number `before` read
/// ahead of the request, and that is not taken as the request's own: for the raw volume case every newer
/// number but the next, whatever its receipt reads, and for the ask every publication above the number
/// kept that its rule of the receipt neither passes over nor takes (RAW-ORDER of [`Ask`]).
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
/// The reason of a `close` whose run is not the one run the ask keeps, the run of the last `open` it
/// answered: a run with no answered `open`, and the run of an earlier `open` behind a later one.
const UNOPENED: &str =
    "the request's run is not the run of the last open reading this owner answered";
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
/// turns of its serving loop. A step waits in no loop. Its one service call is the driver's own poll and
/// can last as long as the device takes to answer the commands of a notice that is due, and the bound of
/// three seconds and the end at two seconds behind the deadline are judged at the clock reading behind
/// that call. The ask reads the driver's latest publication behind its own service call and at no other
/// place, so a page's line states the clock at which the ask read the page, which can stand behind the
/// call of the owner's own turn that published it. The step that takes a request reads the clock twice
/// ahead of its request, makes one service call of the driver and reads the clock once behind it; where
/// it takes the request behind an ask that ended with no answer it makes two service calls, the first for
/// its look at that ask's command. Every later step of the request makes one service call and reads the
/// clock once behind it. One further read stands against the first of these sentences: where the ask
/// refuses an `open`, it reads the handle as it stands, with no service call, to tell the two states of
/// REFUSED-OPEN-UNANSWERED, and takes no answer from that read.
///
/// Invariants the ask keeps:
///
/// - IDLE-CALLS-NOTHING: a step with no request open and none handed over calls neither the driver nor the
///   clock.
/// - REFUSED-AHEAD-OF-THE-DRIVER: a request whose deadline has passed or stands more than [`AHEAD_US`]
///   ahead at the ask's first reading of the clock, one for which that reading gives none, and a `close`
///   whose run is not the run of the last `open` this ask answered, are each answered `unasked` with no
///   call of the driver. The ask keeps one run, the last `open` it answered, so the `close` of an earlier
///   run is refused though its `open` was answered. The rule holds a run's two readings to one ask, so to
///   one clock and one run of the driver. A request for which the clock's second reading, the stamp of
///   the request, gives none is answered `unasked` as well: with no call where no earlier ask stands
///   silent, and behind the one call of ONE-COMMAND where one does. One exception stands against these
///   sentences: an `open` among those requests gets no answer in the two states of
///   REFUSED-OPEN-UNANSWERED.
/// - ONE-COMMAND: behind an ask that ended with no answer, the next request makes one service call and is
///   answered `unasked` while that ask's receipt reads open, so the ask never requests a page beside a
///   page command of its own that has not ended. Where the receipt reads ended the ask takes the request
///   in the same step. An `open` that is refused so gets no answer (REFUSED-OPEN-UNANSWERED). The ask
///   forgets that receipt only where it takes a request: a request that it refuses, by the
///   standing command or by the request's stamp, leaves the receipt as the one that the next request to
///   pass the checks ahead of the look looks at, by one service call. That call is the driver's own poll:
///   behind a refusal for the stamp it can submit a page command that another holder's request had
///   waiting, as the first look can.
/// - RAW-ORDER: behind its request the ask judges each step's reading in the order of the raw volume
///   case's reading, the bound first and then the driver's latest publication, which it reads behind its
///   own service call and by its own receipt. A reading at or past the ask's bound ([`ASK_BOUND_US`]) is
///   `unanswered`, whatever the driver has published by then. A publication under the next number that
///   leaves the ask's receipt open is another asker's, the page of a command that was out at the request:
///   it is none, and the ask goes on. The latest publication that the ask reads with its receipt ended,
///   under the next number or the one behind it, is taken as the ask's own, and its outcome is the
///   answer. That is the publication that ended the receipt, or a later outcome where one was published
///   ahead of the ask's read. The owner's turn services the driver ahead of the hook, so where the
///   owner's call publishes the ask's page and the hook's own call then publishes a further outcome
///   inside that call, as the refused submit of a page command for a request that was pending does, the
///   ask answers that later outcome, or reads `out-of-sequence` where it bears a third number. The driver
///   publishes a page only with the receipt of the consumption whose command read it, and a receipt never
///   stands below one published before it, so the command of a page that the ask reads with its receipt
///   ended was submitted behind the ask's request: no page of a command that was submitted ahead of the
///   request is answered. Every other publication above the number kept is `out-of-sequence`: one under a
///   third number or a later one, whatever the receipt reads, and one under the second number that leaves
///   the receipt open. One that bears the number kept ahead of the request, or the number 0, which the
///   driver gives no publication, is none. The ask keeps the first judgment it reaches, and a step whose
///   clock gives no reading is judged `failed` ahead of the bound. The raw case reads its receipt too: it
///   takes a publication under the next number only with its receipt ended, and it refuses every newer
///   number but the next, whatever the receipt reads, where the ask takes the second number with its
///   receipt ended. The raw case is the one asker of its driver and holds each reading to its own bound
///   ([`BOUND_US`]). It differs beside that as well: it makes its service calls in one loop, inside one
///   reading, and returns at its judgment, with its command possibly outstanding, and its `unanswered`
///   line also states the failure the driver published where the call across the bound latched the
///   device's loss. The ask judges one reading a step, writes the sentence of its bound alone, and holds
///   its answer by ENDED-AND-TAKEN.
/// - ENDED-AND-TAKEN: an answer leaves only once the request's own receipt reads ended and the driver
///   states no read of the Changed Namespace List outstanding. The driver submits that read behind the
///   published outcome of a page request: behind a page command that ended, whatever the command's
///   outcome, and on an instance's own drive with no page command ahead of it. It skips the read where
///   it left running by then, at a loss, and once the device refused the list. The read's submit can be
///   refused, which states no read and turns the driver gone only where the refusal says so, and its
///   completion can be taken inside the call that submitted it; otherwise a later service call takes it.
///   So an answered ask leaves no command of its own for a later turn to poll. A page command whose own
///   submit was refused leaves no such read and is answered by the step that reads it. Behind a
///   publication of the driver's loss no service call polls the admin queue, so the answer of a `close`
///   waits for no list read there, one that the driver abandoned at the loss among them.
/// - NO-OPEN-AT-A-LOSS: an `open` is never answered from a driver whose latest publication is the loss of
///   its device. The step that reads such a publication ends the ask with no answer and keeps its receipt
///   as the silent one of ONE-COMMAND. Behind a loss the driver's teardown polls the admin queue that the
///   ask's command was left on, so that command can still be run inside the span the `open` stands at,
///   and the word's caller is owed another status than 0 where that cannot be excluded. An `open` that the
///   ask refuses there ends with no answer as well (REFUSED-OPEN-UNANSWERED). A `close` there leaves with
///   its judgment, `lost` where that is the driver's publication of the loss.
/// - REFUSED-OPEN-UNANSWERED: an `open` that the ask refuses ends with no answer in two states, whichever
///   check refused it, and the step makes no further service call: where the driver's latest publication
///   is the loss of its device, and where no request was taken since an ask that ended with no answer and
///   that ask's receipt reads open or the driver states a list read outstanding. The word's caller reads
///   an `unasked` line at status 0 as an `open` that left nothing under way. The line speaks of the ask's
///   own requests: a page command of the serving owner's own can stand behind it as behind any answer,
///   one that the call of the refused request's own look submitted among them. In the second state a later
///   service call can still poll the earlier ask's page command, which the refused `open`'s own look can
///   have submitted, or a list read, inside the span; in the first the driver serves nothing, and its
///   teardown can still poll a command that an earlier ask left on the admin queue. The ask reads both
///   states from the handle as it stands at the refusal. The run it keeps stays the run of the last `open`
///   it answered: an `open` that ends so is not kept as opened. The handle does not say whose page a list
///   read stands behind: while an ask stands silent, a list read behind another asker's page withholds
///   the answer as well. A driver that lost its device with no request pending publishes no loss: with no
///   ask silent neither state holds, and a refused `open` is answered `unasked` until a service call that
///   finds a request waiting publishes the loss, the call of a request that the ask takes or a call that
///   serves another holder's request. Every other refused request
///   is answered `unasked`, and so is each refused `close`: a refusal of a `close` gets the same line in
///   every state, and which refusal a `close` meets follows the history, as the run kept does.
/// - TWO-SECONDS: where ENDED-AND-TAKEN has not come at a clock reading more than [`BEHIND_US`] behind the
///   request's deadline, the ask ends with no answer and makes no further service call for the request.
///   A step whose clock gives no reading judges no such end.
#[derive(Debug)]
pub struct Ask {
    handle: StatisticsHandle,
    open: Option<Asked>,
    /// The receipt of the last ask that ended with no answer (ONE-COMMAND). The ask holds it until it
    /// takes a request behind it.
    silent: Option<StatisticsReceipt>,
    /// The run of the last `open` this ask answered, the one run it keeps (REFUSED-AHEAD-OF-THE-DRIVER).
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
                // The `unasked` line tells the word's caller that nothing stands behind its `open`, so a
                // refused `open` gets no line where that is untrue (REFUSED-OPEN-UNANSWERED).
                Err(_) if request.edge == Edge::Open && self.unbacked() => {
                    return Step::Unanswered;
                }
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
        // The receipt is read ahead of the latest reading, so the reading judged is never older than the
        // publication that ended a receipt read ended. A publication between the two reads makes the
        // reading later: beside a receipt read open the judgment takes it for another asker's under the
        // next number and refuses it beyond that, and beside one read ended it is the later outcome of
        // RAW-ORDER.
        let ended = self.handle.ended(asked.own);
        let latest = self.handle.latest();
        if asked.lines.is_none() {
            asked.lines = asked.judged(now_us, ended, latest);
        }
        let gone = lost(latest);
        // An `open` is never answered from a driver whose latest publication is the loss of its device
        // (NO-OPEN-AT-A-LOSS).
        if gone && asked.edge == Edge::Open {
            self.silent = Some(asked.own);
            return Step::Unanswered;
        }
        // Behind a publication of the loss no service call polls the admin queue, so no list read holds
        // the answer of a `close` there (ENDED-AND-TAKEN).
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
    /// The reason of a request that is answered `unasked`. The `open` of REFUSED-OPEN-UNANSWERED is
    /// refused with such a reason and gets no line.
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
        }
        let before = self.handle.latest().map_or(0, |reading| reading.sequence);
        let asked_us = clock().ok_or(CLOCKLESS)?;
        self.silent = None;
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

    /// Whether an `open` that the ask refuses ends with no answer (REFUSED-OPEN-UNANSWERED): the driver's
    /// latest publication is the loss of its device, or no request was taken since an ask that ended with
    /// no answer and that ask's receipt reads open or the driver states a list read outstanding. The ask
    /// reads both from the handle as it stands, with no service call.
    fn unbacked(&self) -> bool {
        lost(self.handle.latest())
            || self
                .silent
                .is_some_and(|earlier| !self.handle.ended(earlier) || self.handle.listing())
    }

    /// The answer `lines` to a request of `run` at `edge`, which is kept as the run's `open` where it
    /// answers one. The run is kept at the step that gives the answer. Whether the owner's helper then
    /// writes that answer, and whether the word receives it, is not the ask's to see, so the run of an
    /// `open` can be kept though its word got no line.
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
        if now_us.saturating_sub(self.asked_us) >= ASK_BOUND_US {
            let reason = late(self.asked_us, ASK_BOUND_US);
            return Some(pageless(at, "unanswered", &reason));
        }
        // The publications above the number kept, by the number of the latest. One that leaves the receipt
        // open is the page of a command that was out at the request. With the receipt ended, the latest of
        // one or two is taken as the ask's own: the outcome that ended the receipt, or a later one that
        // was published ahead of this read.
        let behind = latest.filter(|reading| reading.sequence > self.before)?;
        match (behind.sequence - self.before, ended) {
            (1, false) => None,
            (1 | 2, true) => Some(match behind.outcome {
                Ok(page) => paged(at, (self.asked_us, now_us, behind.sequence), &page),
                Err(failure) => {
                    let (state, reason) = unread(failure);
                    pageless(at, state, &reason)
                }
            }),
            _ => {
                let reason = out_of_sequence(behind.sequence, self.before);
                Some(pageless(at, "out-of-sequence", &reason))
            }
        }
    }
}

/// Whether `latest`, the driver's latest publication, is the loss of its device.
fn lost(latest: Option<Reading>) -> bool {
    latest.is_some_and(|reading| matches!(reading.outcome, Err(StatisticsFailure::DeviceGone(_))))
}

#[cfg(test)]
#[path = "page_reading_tests.rs"]
mod tests;
