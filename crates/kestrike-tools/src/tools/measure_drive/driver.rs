//! The run: the header, the load phase, the steady phase with the read-back behind it, the
//! saturation phase and the last line, on one client through the client interface alone.
//!
//! The sample clock is the client's monotonic clock less its reading as the driver starts. A
//! request's `start_us` is read ahead of the call the client answers `admitted`, and its `end_us`
//! behind the `poll` call that handed its decision over. In the steady phase `attempted_us` is
//! read ahead of a request's first call; in the closed loops it is the request's `start_us`. The
//! content of a fill is generated once, ahead of the stamps of its first call, and kept with the
//! fill until the client admits it, so a call offered again generates nothing and neither a
//! fill's `attempted_us` nor its `start_us` stands ahead of the generation of its own content. A
//! steady fill's `intended_us` is its GET's, so the fill's interval from its intended time does
//! hold that generation. A row's `order` is its call's token, which counts the calls of the run
//! that the client admitted ahead of it, a read-back's among them; its `in_flight` is the count
//! of requests its loop held in flight directly behind its admission, itself among them; and
//! its `engine_us` is the instant the client reported for the engine's admission, less the
//! sample clock's zero, where the client reported one. What the driver does between two turns, the
//! generation of a fill's content, the comparison of a hit and, in the load, the forming of a line
//! of its progress with the hand-over of that line, delays the next turn, so it
//! stands inside the span of every request in flight across it and inside the phase's span. A
//! call that waits for admission across that work is offered again behind it, so the work stands
//! ahead of its start as well. A steady request that comes due while a pass generates a fill's
//! content is first offered in that pass, behind its other offers and ahead of the turn, so its
//! first offer stands behind that generation and behind no turn; one that comes due while a
//! turn's hits are compared is first offered in the pass behind that turn. The
//! driver holds the content of every fill that waits for admission, at the most one object of the
//! largest class for each miss of the steady phase, and one spare buffer beside them, which it
//! releases behind the steady phase. A hit is
//! compared in the run's one comparison buffer, which holds no fill's content. The rows of a
//! phase are written when it closes, in the tape's order. A phase's begin is read ahead of its
//! first turn and its end where the decisions of its last turn have been taken, the comparison of
//! that turn's hits among them; every line of the phase is written behind that, and so is every
//! pass over its rows, so no span holds a write of the samples file. The client's counters are
//! asked at each phase's two bounds, the read-back's among them, ahead of the reading of the
//! begin and behind the reading of the end, and stand in the phase's opening and closing line,
//! with the count of the poll's turns at that bound where the client's answer at that bound
//! gives one: the driver's own count of its calls of [`Client::poll`] where the answer states
//! the driver's thread, and the count of the client's runtime where it states a thread of that
//! runtime and the runtime gives a count. A line holds no such count where the answer states
//! neither thread or the runtime gives none. Behind the count a line states the two times of
//! a runtime's thread that the answer gives, its CPU time and, on a closing line, its longest
//! turn; the driver reads no clock for either.
//! The read-back writes those two lines and no row between them. For the saturation alone the
//! driver also asks the client for a reading of the volume's statistics page at each bound:
//! the open ahead of the ask of the counters that stands ahead of the begin, and the close
//! behind the ask that stands behind the end, so no span holds either. It writes each
//! answer's lines as given, outside the phase's two lines, and no line for a client that
//! answers none.
//!
//! At a hit whose bytes differ from its key's content, and at a read-back that is no hit, the
//! driver stops. It takes the other decisions of that turn, whose requests ended with it, writes
//! the opening line and the rows of the open phase that have ended, then the failed line of the
//! turn's stop, and no closing line. The turn's stop is the first such decision of the turn, but
//! that a read-back that missed, was refused or failed yields to every other stop of its turn,
//! in whichever order the client hands the two over: a read-back whose bytes differ shows wrong
//! content, which a read-back that only was not served does not. A request that stops the run
//! gets no row.
//!
//! The load stops the same way at a fill that ends refused or failed past the load's allowance.
//! The driver counts, ahead of the load, the fills the tape plans for each body size, and in the
//! load the fills of each size that end refused or failed; an answer of `busy` is no such end.
//! Of each [`LOAD_PLANNED_A_FAILURE`] fills planned for a size one may end so, and the fill that
//! takes a size's count past that share stops the run: the failed line names the load, that
//! fill's key and how it ended, and the run takes no steady phase.
//!
//! Behind each [`LOAD_PROGRESS_FILLS`] fills of the load that have ended the driver forms one
//! line for standard error: the count of the fills that have ended, the fills the tape plans and
//! those that ended refused or failed. The thread that calls the driver never writes one. Ahead
//! of the sample clock's zero it tries to duplicate standard error's descriptor and to start a
//! thread of the run's own, the writer of [`Progress`]. In the load it forms each line that is
//! due and, where a writer stands, hands the line to it, and the writer writes the lines in
//! their order to its duplicate. So the load makes no call on that sink and waits for no lock
//! that the writer holds across a write, and a standard error that takes no byte holds the
//! writer and never the load. A run with no writer writes no line: a tape that plans fewer
//! fills than one line's count starts none, and a run whose duplicate or whose thread is
//! refused forms each due line and misses it. A line that the sink does not take, by a write
//! that fails or by a sink that took no byte until the process ended, is a missed diagnostic:
//! the result of a line's write reaches no row, no line of the samples file and no result of
//! the run. A signal that a write raises is no such result: its action is the process's and
//! can end or stop the run, as the words of [`drive`] state. A run that has a writer, and
//! that a failure of its header did not end, makes one wait of [`PROGRESS_END`] for the
//! writer's loop of writes to finish and returns then: the wait stands behind the last
//! explicit output operation on the samples file that was attempted, and a line that is not
//! written by its end is missed, unless the sink takes it while the process still lives.
//! Where that operation failed, the run returns its error, and what the file's writer still
//! holds can reach the file where that writer is dropped, behind the wait.
//!
//! The saturation admits at most [`SATURATION_ROWS_MAX`] requests, whatever their outcome, since
//! the run holds a row for each of them until the phase closes. Where its span is still open as
//! the loop asks for the request behind that many, the loop is given none: it takes the
//! decisions of the requests it had admitted, and the run stops with [`Stop::Budget`]. The file
//! holds the opening line and a row for each of those requests, and neither the phase's closing
//! line nor a last line.
//!
//! Ahead of each turn the driver asks its client whether something asks the run to stop. At a
//! name it takes no further turn and the run stops with [`Stop::Asked`]: the file holds the
//! open phase's opening line and a row for each of its requests that had ended, and neither
//! that phase's closing line nor a last line. A request in flight at that stop gets no row,
//! and a read-back writes no row, so a stop in the read-back leaves its opening line last.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;
use std::fs::File;
use std::io::{self, Write};
use std::mem;
use std::os::fd::AsFd;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use super::client::{Admission, Bound, Client, Counters, Decided, Decision, Poll};
use super::content;
use super::samples::{Cause, Op, Outcome, Patches, Phase, Row, Samples};
use super::tape::{Request, Tape};

/// The load's allowance, a working value: of each 1,000 fills the tape plans for one body size,
/// one may end refused or failed. A size whose failures, times this, pass its planned fills
/// stops the run, so one failure among 1,000 planned fills is taken and one among 999 is not.
pub(super) const LOAD_PLANNED_A_FAILURE: u64 = 1_000;

/// The fills of the load that end between two lines of its progress on standard error.
pub(super) const LOAD_PROGRESS_FILLS: u64 = 1 << 16;

/// The timeout of the one wait that a run makes at its end for the writer of the load's
/// progress, a working value. The wait is a best effort and promises no line: the second is a
/// chance for the writer to drain the lines it was handed, and no rule makes it long enough.
/// A sink that takes each line as it comes need not have every line inside it either, since
/// the writer need not be run in that time, and a write that a sink holds can end later, fail
/// later or end with the process. The wait's wall time can pass this value where the waiting
/// thread is not run.
const PROGRESS_END: Duration = Duration::from_secs(1);

/// The saturation's row budget, a working value: the most requests the saturation admits, each
/// of which the run holds as one row until the phase closes. It is the most samples the reader
/// of a driver's file counts in one latency row. Over a span of `saturation_s` seconds it takes
/// `2^25 / saturation_s` admissions a second on average: 559,240 a second over 60 seconds, a
/// request each 57 microseconds in each of 32 slots.
pub(super) const SATURATION_ROWS_MAX: u64 = 1 << 25;

/// Why the driver stopped ahead of the closing line.
#[derive(Debug)]
pub enum Stop {
    /// A hit differed from its key's content, a read-back was no hit, or a fill of the load
    /// ended refused or failed past the load's allowance. The samples file ends with the failed
    /// line that holds these values.
    Failed {
        phase: Phase,
        key: u64,
        cause: Cause,
    },
    /// The client handed over a decision that its interface rules out, or its clock leaves no
    /// room for a phase: the phase's last intended send, or the end of the saturation's span, is
    /// a time the sample clock cannot read. The samples file ends with neither last line.
    Client(&'static str),
    /// The saturation's span was still open where the phase had admitted this many requests,
    /// its row budget. The samples file holds a row for each of them and ends with neither
    /// last line.
    Budget(u64),
    /// The client named what asks the run to stop, in its answer ahead of a turn, which the
    /// driver then did not take. The samples file holds the open phase's opening line and a
    /// row for each of its requests that had ended, and ends with neither last line. Where
    /// the open phase is the read-back, which writes no row, it ends with that opening line.
    Asked(&'static str),
    /// The samples file did not take every byte: a write of a line failed, a flush did, or the
    /// writer refused the header or a phase's opening or closing line, which hold the client's
    /// names, as longer than the reader of the file takes, ahead of any byte of that line. The
    /// writer flushes the lines ahead of a line it refuses, and where that flush fails its
    /// error stands here in the refusal's place. The flush behind the last line leaves a file
    /// that may hold that line and still be short on disk. The flush behind a stop on the
    /// client's interface, at the saturation's budget or at the client's word of a stop leaves
    /// a file with neither last line, and the run ends with this stop in that one's place.
    Write(io::Error),
}

impl Stop {
    /// Whether the stop is a read-back that missed, was refused or failed: a read-back that
    /// was not served, and no hit of other bytes. It yields to every other stop of its turn.
    pub(super) fn unserved(&self) -> bool {
        matches!(
            self,
            Stop::Failed {
                phase: Phase::ReadBack,
                cause: Cause::Miss | Cause::Refused | Cause::Error,
                ..
            }
        )
    }
}

impl From<io::Error> for Stop {
    fn from(error: io::Error) -> Self {
        Stop::Write(error)
    }
}

impl fmt::Display for Stop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Stop::Failed { phase, key, cause } => {
                let (why, offset) = cause.words();
                let call = match phase {
                    Phase::Load => "fill",
                    Phase::Steady | Phase::ReadBack | Phase::Saturation => "GET",
                };
                let phase = phase.word();
                write!(
                    f,
                    "the run stopped in {phase} at the {call} of key {key}: {why}"
                )?;
                offset.map_or(Ok(()), |offset| write!(f, " at offset {offset}"))
            }
            Stop::Client(what) => write!(f, "the client broke its interface: {what}"),
            Stop::Budget(rows) => write!(
                f,
                "the run stopped in saturation: the phase admitted {rows} requests, its row \
                 budget, with its span still open"
            ),
            Stop::Asked(what) => write!(f, "the run was asked to stop: {what}"),
            Stop::Write(error) => write!(f, "the samples file is not written whole: {error}"),
        }
    }
}

impl Error for Stop {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Stop::Write(error) => Some(error),
            Stop::Failed { .. } | Stop::Client(_) | Stop::Budget(_) | Stop::Asked(_) => None,
        }
    }
}

/// One admitted request: row `at` of its phase, with its stamps on the sample clock and the
/// count of requests its loop held in flight directly behind its admission, itself among them.
pub(super) struct Flight<'t> {
    pub(super) at: usize,
    pub(super) op: Op,
    pub(super) request: &'t Request,
    pub(super) intended_us: u64,
    pub(super) attempted_us: u64,
    pub(super) start_us: u64,
    pub(super) in_flight: u64,
}

/// The requests in flight by their tokens.
pub(super) type Flights<'t> = BTreeMap<u64, Flight<'t>>;

/// A fill with its content, the metadata's bytes ahead of the body's. The bytes stay with the
/// request they were generated for, from the generation until the client admits the PUT, so no
/// offer pairs a request with another's content. Both fields are private: a sibling file reads
/// the request and sets neither.
pub(super) struct Fill<'t> {
    request: &'t Request,
    content: Vec<u8>,
}

impl<'t> Fill<'t> {
    /// The request the fill's content was generated for.
    pub(super) fn request(&self) -> &'t Request {
        self.request
    }
}

/// The fills of one body size as the load counts them: those the tape plans and those that
/// ended refused or failed.
#[derive(Default)]
struct Size {
    planned: u64,
    failed: u64,
}

/// The fills of the load as the run counts them: its sizes by their body bytes, and the count
/// of the fills that have ended.
pub(super) struct Load {
    sizes: BTreeMap<usize, Size>,
    ended: u64,
}

impl Load {
    /// The count of a load that has not started: the fills `planned` holds, by body size.
    pub(super) fn planned(planned: &[Request]) -> Load {
        let mut sizes: BTreeMap<usize, Size> = BTreeMap::new();
        for request in planned {
            sizes.entry(request.body()).or_default().planned += 1;
        }
        Load { sizes, ended: 0 }
    }

    /// Counts one fill of `size` body bytes that ended, with `cause` where it ended refused or
    /// failed. Returns the cause where the fill took its size's failures past the load's
    /// allowance. A size the tape plans no fill for has no allowance.
    pub(super) fn ended(&mut self, size: usize, cause: Option<Cause>) -> Option<Cause> {
        self.ended += 1;
        let cause = cause?;
        let size = self.sizes.entry(size).or_default();
        size.failed += 1;
        (size.failed * LOAD_PLANNED_A_FAILURE > size.planned).then_some(cause)
    }

    /// The line of the load's progress, where the count of the fills that have ended calls for
    /// one: that count, the fills the tape plans and the fills that ended refused or failed,
    /// each over every size. The run asks once behind each fill it has counted with
    /// [`Load::ended`], so each count that calls for a line gives one.
    pub(super) fn progress(&self) -> Option<String> {
        self.ended.is_multiple_of(LOAD_PROGRESS_FILLS).then(|| {
            let sum = |count: fn(&Size) -> u64| self.sizes.values().map(count).sum::<u64>();
            let (ended, planned) = (self.ended, sum(|size| size.planned));
            let failed = sum(|size| size.failed);
            format!("load: {ended} of {planned} fills ended, {failed} refused or failed\n")
        })
    }
}

/// The way of the load's lines of progress to standard error: a thread of the run's own that
/// writes them, so the thread that runs the load hands each line over and never writes one.
/// `lines` hands a line to the writer, and `ended` disconnects once the writer's loop of writes
/// has finished, which stands ahead of the thread's own end.
struct Progress {
    lines: Sender<String>,
    ended: Receiver<()>,
}

impl Progress {
    /// Duplicates standard error's descriptor and starts the writer on the duplicate, both on
    /// the calling thread. The writer takes the lines in the order [`Progress::line`] was given
    /// them and writes each whole; a write that fails is left at that, and the next line is
    /// tried. Its loop of writes finishes once the run has dropped `lines` and each line handed
    /// over has had its write. It writes to its own duplicate, so it holds no lock of the
    /// standard library's handle while a write waits, and a signal that a write raises takes
    /// the action of the process: the writer sets no action and no mask, and starts with the
    /// mask of the thread that calls this.
    ///
    /// Returns `None` where standard error gives no duplicate or the thread does not start:
    /// the run then has no writer, and each line is a missed diagnostic.
    fn started() -> Option<Progress> {
        let sink = io::stderr().as_fd().try_clone_to_owned().ok()?;
        let (lines, taken) = mpsc::channel::<String>();
        let (end, ended) = mpsc::channel();
        let write = move || {
            let mut sink = File::from(sink);
            for line in taken {
                let _ = sink.write_all(line.as_bytes());
            }
            // The loop of writes has finished: the drop disconnects `ended`, ahead of the
            // thread's own end.
            drop(end);
        };
        let writer = std::thread::Builder::new().name("load-progress".to_owned());
        writer.spawn(write).ok()?;
        Some(Progress { lines, ended })
    }

    /// Hands `line` to the writer and returns at once, whatever the sink does: the channel has
    /// no bound, so the send waits for no room, and the writer is inside a write only behind
    /// its take of a line, so the send meets no lock that a write holds.
    fn line(&self, line: String) {
        let _ = self.lines.send(line);
    }

    /// Closes the hand-over and makes one wait, with [`PROGRESS_END`] as its timeout, for the
    /// writer's loop of writes to finish. The wait is a best effort and ends nothing of the
    /// writer: a write that a sink still holds stays as it is, and it can end later, fail
    /// later with a part of its line written or none, or end with the process.
    fn end(self) {
        drop(self.lines);
        let _ = self.ended.recv_timeout(PROGRESS_END);
    }
}

/// What the phases of one run share: the client, the samples file, the sample clock's zero, the
/// next token, the count of the client's turns, the buffer of a turn's decisions, the
/// buffers of content, the count of the load's fills and the writer of the load's progress.
pub(super) struct Run<'a, C, W> {
    client: &'a mut C,
    samples: Samples<W>,
    zero_us: u64,
    tokens: u64,
    /// The calls of [`Client::poll`] the run has made.
    turns: u64,
    decided: Vec<Decided>,
    /// The content the last hit was compared with, and its key and length: a comparison that
    /// names them generates nothing. No fill's content stands here, so a hit the driver takes
    /// leaves the content of every fill that waits for admission as it is.
    compared: Vec<u8>,
    held: Option<(u64, usize)>,
    /// The buffer of the fill the client admitted last, for the content of the next fill. The
    /// run keeps this one buffer beside the fills that wait for admission, and none behind the
    /// steady phase, the last that generates a fill.
    spare: Vec<u8>,
    load: Load,
    /// The writer of the load's lines of progress, and `None` for a run that has none.
    progress: Option<Progress>,
}

impl<C: Client, W: Write> Run<'_, C, W> {
    pub(super) fn now(&self) -> u64 {
        self.client.now_us().saturating_sub(self.zero_us)
    }

    /// The fill of `request` with its content. A loop generates it once, ahead of the stamps of
    /// the fill's first call, and keeps it until the client admits the fill, so a PUT offered
    /// again behind a `busy` answer generates nothing.
    pub(super) fn fill<'t>(&mut self, request: &'t Request) -> Fill<'t> {
        let mut content = mem::take(&mut self.spare);
        content::fill(
            &mut content,
            request.key,
            request.metadata() + request.body(),
        );
        Fill { request, content }
    }

    /// Offers the GET of `request` once and returns its token where the client admits it.
    pub(super) fn get(&mut self, request: &Request) -> Option<u64> {
        let admission = self.client.get(self.tokens, request.key);
        self.spent(admission)
    }

    /// Offers the PUT of `fill` once. Where the client admits it, returns its token and keeps
    /// the fill's buffer as the run's spare one.
    ///
    /// # Errors
    ///
    /// The fill as it was offered, where the client answered `busy`: the loop keeps it for the
    /// fill's next offer.
    pub(super) fn put<'t>(&mut self, fill: Fill<'t>) -> Result<u64, Fill<'t>> {
        let (metadata, body) = fill.content.split_at(fill.request.metadata());
        let admission = self
            .client
            .put(self.tokens, fill.request.key, metadata, body);
        match self.spent(admission) {
            Some(token) => {
                self.spare = fill.content;
                Ok(token)
            }
            None => Err(fill),
        }
    }

    /// The token of the call the client answered `admission`. A token is spent by the call that
    /// is answered `admitted`, so no two admitted requests of a run share one.
    fn spent(&mut self, admission: Admission) -> Option<u64> {
        (admission == Admission::Admitted).then(|| {
            self.tokens += 1;
            self.tokens - 1
        })
    }

    /// Asks the client whether something asks the run to stop and, where nothing does, runs
    /// one client turn of `phase`, reads the sample clock behind it as the end of every
    /// request the turn decided, and takes each decision in the turn's order. Returns the rows
    /// whose GETs missed in the steady phase, the one phase that answers a miss.
    ///
    /// # Errors
    ///
    /// `Stop::Asked` with the client's name of what asks the run to stop, ahead of the turn,
    /// which is not taken; and the turn's stop, behind the turn's other decisions: the first
    /// stop of [`Run::settle`] among them, but that a read-back that was not served, as
    /// [`Stop::unserved`] reads it, yields to every other stop of the turn, one handed over
    /// behind it among them.
    pub(super) fn turn(
        &mut self,
        phase: Phase,
        flights: &mut Flights<'_>,
        rows: &mut Vec<Option<Row>>,
    ) -> Result<Vec<usize>, Stop> {
        if let Some(what) = self.client.asked_to_stop() {
            return Err(Stop::Asked(what));
        }
        let mut decided = mem::take(&mut self.decided);
        self.client.poll(&mut decided);
        self.turns += 1;
        let end_us = self.now();
        let (mut missed, mut stopped) = (Vec::new(), Ok::<(), Stop>(()));
        for one in decided.drain(..) {
            match self.settle(phase, flights, one, end_us, rows) {
                Ok((at, Outcome::Miss)) if phase == Phase::Steady => missed.push(at),
                Ok(_) => {}
                // The stop the turn keeps stands, but an unserved read-back yields to another.
                Err(stop) => match &stopped {
                    Err(kept) if !kept.unserved() || stop.unserved() => {}
                    _ => stopped = Err(stop),
                },
            }
        }
        self.decided = decided;
        stopped.map(|()| missed)
    }

    /// Takes one decision: removes its flight, judges how the request ended, and sets the
    /// request's row in `rows`, where a row ahead of it that has not ended stays `None`. A hit is
    /// compared with its key's content, lengths included, and its row holds the count of bytes
    /// compared. A read-back writes no row, so it sets none. A fill of the load that ended is
    /// counted, and the line of the load's progress is formed where that count calls for one
    /// and handed to the run's writer where the run has one. Returns the row's place and its
    /// outcome.
    ///
    /// # Errors
    ///
    /// `Stop::Failed` for a hit that differs from the content, for a read-back that is no hit
    /// and for a fill of the load that ends refused or failed past the load's allowance,
    /// and `Stop::Client` for a decision that names no request in flight, that the request's
    /// operation cannot end as, or whose engine's admission stands ahead of the run's start. A
    /// request that stops the run gets no row.
    fn settle(
        &mut self,
        phase: Phase,
        flights: &mut Flights<'_>,
        decided: Decided,
        end_us: u64,
        rows: &mut Vec<Option<Row>>,
    ) -> Result<(usize, Outcome), Stop> {
        let flight = flights.remove(&decided.token);
        let flight = flight.ok_or(Stop::Client("a decision names no request in flight"))?;
        // The engine admits a request of the run behind the run's start, on the client's clock.
        let engine_us = decided.engine_us.map(|engine_us| {
            let behind = engine_us.checked_sub(self.zero_us);
            behind.ok_or(Stop::Client(
                "an engine's admission stands ahead of the run's start",
            ))
        });
        let engine_us = engine_us.transpose()?;
        let (request, key) = (flight.request, flight.request.key);
        let failed = |cause| Stop::Failed { phase, key, cause };
        let (outcome, compared) = match (flight.op, decided.decision) {
            (Op::Get, Decision::Hit { metadata, body }) => {
                let named = (key, request.metadata() + request.body());
                if self.held != Some(named) {
                    content::fill(&mut self.compared, named.0, named.1);
                    self.held = Some(named);
                }
                let split = request.metadata();
                match content::difference(&self.compared, split, &metadata, &body) {
                    None => (Outcome::Hit, Some(self.compared.len() as u64)),
                    Some(offset) => return Err(failed(Cause::Differs(offset))),
                }
            }
            (Op::Get, Decision::Miss) => (Outcome::Miss, None),
            (Op::Fill, Decision::Published) => (Outcome::Acked, None),
            (_, Decision::Refused) => (Outcome::Refused, None),
            (_, Decision::Failed) => (Outcome::Error, None),
            (Op::Get, Decision::Published) => return Err(Stop::Client("a GET ended as published")),
            (Op::Fill, _) => return Err(Stop::Client("a PUT ended as a hit or a miss")),
        };
        // How the request ended, where it ended as neither a hit nor an acknowledged fill.
        let unserved = match outcome {
            Outcome::Hit | Outcome::Acked => None,
            Outcome::Miss => Some(Cause::Miss),
            Outcome::Refused => Some(Cause::Refused),
            Outcome::Error => Some(Cause::Error),
        };
        // A read-back is compared as a hit, so every other end of one stops the run.
        if phase == Phase::ReadBack {
            return unserved.map_or(Ok((flight.at, outcome)), |cause| Err(failed(cause)));
        }
        if phase == Phase::Load {
            let passed = self.load.ended(request.body(), unserved);
            // A run with no writer forms the line and misses it.
            if let (Some(line), Some(progress)) = (self.load.progress(), &self.progress) {
                progress.line(line);
            }
            // A fill that ends refused or failed is a row while its size's allowance holds,
            // and stops the run where it takes the size past it.
            if let Some(cause) = passed {
                return Err(failed(cause));
            }
        }
        if rows.len() <= flight.at {
            rows.resize(flight.at + 1, None);
        }
        rows[flight.at] = Some(Row {
            intended_us: flight.intended_us,
            start_us: flight.start_us,
            end_us,
            op: flight.op,
            key,
            bytes: request.body() as u64,
            outcome,
            compared,
            attempted_us: flight.attempted_us,
            owner: decided.owner,
            order: decided.token,
            in_flight: flight.in_flight,
            engine_us,
        });
        Ok((flight.at, outcome))
    }

    /// Runs `body` with the phase's begin and then writes the phase: its opening line, the rows
    /// `body` set, in their order, and its closing line. Every row of a phase that closes is
    /// written, and where `body` stops the opening line and the rows that ended. The phase's
    /// begin is read ahead of `body` and its end where `body` returns, behind the taking of the
    /// last turn's decisions, and every line of the phase is written behind that, so the span of
    /// a phase holds its turns and none of the time its lines take to write. The client's
    /// counters are asked directly ahead of the reading of the begin and directly behind the
    /// reading of the end, of a phase that stops as well, so neither call stands inside the
    /// span; the opening line holds the first answer and the closing line the second, each
    /// with the count of the poll's turns at that bound, as [`Run::poll_turns`] gives it, and
    /// with the readings of the polling thread that the answer holds: its CPU time on both
    /// lines and its longest turn on the closing line. The
    /// saturation's two readings of the volume's page are asked outside those two calls, as
    /// [`Run::page`] asks them: the open's lines stand directly ahead of the opening line and
    /// the close's directly behind the closing line, and a phase that stopped is asked no
    /// close. Returns the phase's rows, so a pass over them stands behind the phase's end.
    ///
    /// # Errors
    ///
    /// The stop of `body`, behind the opening line and the rows that ended; the stop of
    /// [`Run::page`], at the open ahead of the phase's begin and of every line of the phase,
    /// and at the close in the place of the closing line; and a write that fails.
    fn phase(
        &mut self,
        phase: Phase,
        body: impl FnOnce(&mut Self, u64, &mut Vec<Option<Row>>) -> Result<(), Stop>,
    ) -> Result<Vec<Option<Row>>, Stop> {
        let opened = self.page(phase, Bound::Begin)?;
        let ahead = self.client.bound(phase, Bound::Begin);
        let opens = self.poll_turns(&ahead);
        let begin_us = self.now();
        let mut rows = Vec::new();
        let ended = body(self, begin_us, &mut rows);
        let end_us = self.now();
        let behind = self.client.bound(phase, Bound::End);
        let closes = self.poll_turns(&behind);
        let closed = ended.and_then(|()| self.page(phase, Bound::End));
        self.samples.page(&opened)?;
        self.samples.begin(phase, begin_us, &ahead, opens)?;
        for row in rows.iter().flatten() {
            self.samples.row(row)?;
        }
        let closed = closed?;
        self.samples.end(phase, end_us, &behind, closes)?;
        self.samples.page(&closed)?;
        Ok(rows)
    }

    /// The lines of the client's reading of the volume's statistics page at `bound` of the
    /// saturation, and no line for another phase, which is asked nothing, and for a client
    /// that answers none.
    ///
    /// # Errors
    ///
    /// `Stop::Client` for an answer of no line, of more than three or with a line feed inside
    /// a line.
    fn page(&mut self, phase: Phase, bound: Bound) -> Result<Vec<String>, Stop> {
        let asked = (phase == Phase::Saturation).then(|| self.client.page(bound));
        let Some(lines) = asked.flatten() else {
            return Ok(Vec::new());
        };
        let formed =
            (1..=3).contains(&lines.len()) && !lines.iter().any(|line| line.contains('\n'));
        match formed {
            true => Ok(lines),
            false => Err(Stop::Client(
                "a reading of the volume's page is no one to three lines without a line feed",
            )),
        }
    }

    /// The count of turns of the thread that turns the client's poll, as the run stands at the
    /// bound of `counters`: the run's own count of its calls of [`Client::poll`] where the
    /// client states the driver's thread, the count of the client's runtime where it states a
    /// thread of that runtime, which is `None` where the runtime gives none, and `None` where
    /// the client states neither thread. The driver counts turns and reads no thread's clock:
    /// the CPU time and the longest turn of a runtime's thread stand in the client's answer
    /// and reach the line from there.
    fn poll_turns(&self, counters: &Counters) -> Option<u64> {
        match counters.poll {
            Poll::Unstated => None,
            Poll::Driver => Some(self.turns),
            Poll::Runtime(readings) => readings.turns,
        }
    }

    /// Refuses a phase whose last deadline, `ahead_us` behind its `begin_us`, is a time the
    /// sample clock cannot read. The sample clock ends where the client's clock does, the zero's
    /// reading below the top of its range, so a deadline past that end never comes.
    ///
    /// # Errors
    ///
    /// `Stop::Client`, ahead of the phase's first request.
    fn room(&self, begin_us: u64, ahead_us: u64) -> Result<(), Stop> {
        let last_us = begin_us.checked_add(ahead_us);
        match last_us.is_some_and(|last_us| last_us <= u64::MAX - self.zero_us) {
            true => Ok(()),
            false => Err(Stop::Client("its clock leaves no room for the phase")),
        }
    }

    /// Runs the phases in their order, the saturation under `budget` as the most requests it
    /// admits, and returns the count of read-backs.
    fn phases(&mut self, tape: &Tape, budget: u64) -> Result<u64, Stop> {
        let slots = tape.plan().concurrency();
        self.phase(Phase::Load, |run, _, rows| {
            run.closed(Phase::Load, slots, |at, _| tape.load().get(at), rows)
        })?;
        let rows = self.phase(Phase::Steady, |run, begin_us, rows| {
            // The offsets of a tape never fall, so the last request's is the phase's latest.
            let last = tape.steady().last();
            run.room(begin_us, last.map_or(0, |last| last.offset_us))?;
            run.steady(tape.steady(), begin_us, rows)
        })?;
        // No phase behind the steady one generates a fill.
        self.spare = Vec::new();
        // The requests whose fills the client acknowledged, in the tape's order: row `2 * i + 1`
        // is the fill of request `i`. The pass over the rows stands behind the phase's end.
        let acked = |(at, row): (usize, &Option<Row>)| {
            let acked = row.as_ref()?.outcome == Outcome::Acked;
            acked.then(|| &tape.steady()[at / 2])
        };
        let acked: Vec<&Request> = rows.iter().enumerate().filter_map(acked).collect();
        drop(rows);
        let read = acked.len() as u64;
        // A read-back writes no row, so its loop sets none: its two lines stand next to each
        // other, also where no fill was acknowledged.
        let read_back = |at: usize, _| acked.get(at).copied();
        self.phase(Phase::ReadBack, |run, _, rows| {
            run.closed(Phase::ReadBack, slots, read_back, rows)
        })?;
        drop(acked);
        let span_us = tape.plan().saturation_s() * 1_000_000;
        // Whether the loop asked for the request behind the budget's last while the span was
        // open.
        let spent = Cell::new(false);
        self.phase(Phase::Saturation, |run, begin_us, rows| {
            run.room(begin_us, span_us)?;
            let saturation = tape.saturation();
            let cycle = |at: usize, now_us: u64| {
                let open = now_us.saturating_sub(begin_us) < span_us;
                if open && (at as u64) >= budget {
                    spent.set(true);
                    return None;
                }
                open.then(|| &saturation[at % saturation.len()])
            };
            run.closed(Phase::Saturation, slots, cycle, rows)?;
            match spent.get() {
                true => Err(Stop::Budget(budget)),
                false => Ok(()),
            }
        })?;
        Ok(read)
    }
}

/// Drives `client` through the load, the steady phase with its read-back and the saturation of
/// `tape` under the plan it was read with, and writes the samples file of the run to `out`. The
/// header's members and wall clock are read once, in the calls directly behind the reading that
/// is the sample clock's zero.
///
/// `debug_assertions` is the header's word on the driver's build: whether the crate that
/// compiles this driver was built with debug assertions on. The caller states it at each call:
/// the driver's files name no build configuration and hold no default for it. The command of
/// this crate reads it of the crate's own build; a caller in another crate states the word of
/// the build that compiled the driver, which a profile can set apart from its own.
///
/// `patches` is the header's word on the patch set of the program that runs the driver, stated
/// the same way: `None` where that program linked no native install, and otherwise the two
/// digests of its own install and the owner's pair as the run's order states it. The driver
/// writes the value into the header and reads no fact of a build for it.
///
/// The run takes a client of its own, one that holds no admitted request and no decision to hand
/// over as the run starts: the run's tokens count from 0, so a decision of an earlier run would
/// name a request of this one. A run that closes leaves the client with no request. A run that
/// stops leaves it with the requests admitted and not yet decided at the stop, so the caller ends
/// that client and gives a later run another.
///
/// The driver writes the lines of the load's progress to standard error, one behind each
/// 65,536 fills of the load that have ended, and nothing else there. Where the tape plans that
/// many fills, the calling thread tries, ahead of the load, to duplicate the descriptor and to
/// start a thread that writes the lines to the duplicate. In the load the calling thread forms
/// each line that is due and hands it to that thread where one stands, and never writes one,
/// so no turn of the load waits for standard error. A run with no such thread, whose tape
/// plans fewer fills or whose duplicate or thread is refused, writes no line. A line that
/// standard error does not take is missed: the result of its write is dropped, and reaches no
/// row, no line of `out` and no result of the call. A signal that the write raises is no such
/// result, as the next paragraph states. A call that has such a thread, and that a failure of
/// the header did not end, makes one wait, with a timeout of one second, for that thread's
/// loop of writes to finish, and returns then: the wait stands behind the last explicit
/// output operation on `out` that was attempted. A thread that standard error still holds
/// stays inside its write until the descriptor takes the line, the write fails or the process
/// ends. Where that operation on `out` failed, the call returns its error, and what `out`
/// still holds can be written where `out` is dropped, behind the wait.
///
/// A write of a line can raise a signal: `SIGXFSZ` where standard error is a regular file at
/// the process's file size limit, `SIGTTOU` where it is a terminal that stops the writes of a
/// background process, and `SIGPIPE` where the reader of a pipe or a socket has gone and the
/// process has not set that signal to ignore. The driver sets no action for a signal and no
/// mask, so the signal takes the action of the process: the default action of `SIGXFSZ` and of
/// `SIGPIPE` ends the process and that of `SIGTTOU` stops it, with every thread. The writing
/// thread starts with the signal mask of the thread that calls `drive`. Where the run goes on
/// behind a write that the file size limit turned away or that failed as a broken pipe, that write
/// has returned `EFBIG` or `EPIPE`, and the line is missed. The run goes on so where the signal
/// is ignored for the process, and where a handler of the process takes it and returns, as
/// the handler that the command of this crate sets for `SIGXFSZ` does. A mask that blocks the
/// signal in the thread that calls `drive`, ahead of the call, is the writing thread's mask
/// too: it defers the signal for that thread and takes nothing of it away. Where `SIGTTOU`
/// is ignored for the process or blocked so, the stop does not come. Nothing else follows
/// from it: the terminal can still hold the write or fail it.
///
/// # Errors
///
/// Each [`Stop`] leaves `out` as the variant states, flushed where it takes the bytes.
pub fn drive<C: Client, W: Write>(
    client: &mut C,
    tape: &Tape,
    debug_assertions: bool,
    patches: Option<&Patches>,
    out: W,
) -> Result<(), Stop> {
    drive_within(
        client,
        tape,
        debug_assertions,
        patches,
        out,
        SATURATION_ROWS_MAX,
    )
}

/// [`drive`] with `budget` in the place of [`SATURATION_ROWS_MAX`], the most requests the
/// saturation admits. The load's planned fills are counted, and the start of the writer of the
/// load's progress is tried where the tape plans a line's count of fills, ahead of the reading
/// that is the sample clock's zero.
pub(super) fn drive_within<C: Client, W: Write>(
    client: &mut C,
    tape: &Tape,
    debug_assertions: bool,
    patches: Option<&Patches>,
    out: W,
    budget: u64,
) -> Result<(), Stop> {
    let load = Load::planned(tape.load());
    // A load of fewer fills forms no line.
    let lines = tape.load().len() as u64 >= LOAD_PROGRESS_FILLS;
    let progress = lines.then(Progress::started).flatten();
    let zero_us = client.now_us();
    let (zero_unix_us, members) = (client.unix_us(), client.members());
    let mut run = Run {
        client,
        samples: Samples::new(out, debug_assertions, patches),
        zero_us,
        tokens: 0,
        turns: 0,
        decided: Vec::new(),
        compared: Vec::new(),
        held: None,
        spare: Vec::new(),
        load,
        progress,
    };
    run.samples.header(
        tape.kind(),
        tape.seed(),
        tape.workload_sha256(),
        tape.plan().run(),
        &members,
        zero_unix_us,
    )?;
    let ended = run.phases(tape, budget);
    let last = match &ended {
        Ok(read_back) => run.samples.closed(*read_back),
        Err(Stop::Failed { phase, key, cause }) => run.samples.failed(*phase, *key, *cause),
        Err(Stop::Client(_) | Stop::Budget(_) | Stop::Asked(_)) => run.samples.flush(),
        Err(Stop::Write(_)) => Ok(()),
    };
    // Where the run comes here with a writer, the wait for it stands behind the last explicit
    // output operation on the samples file that was attempted, by a phase or by the match
    // above, which attempts none on `Stop::Write`. It stands ahead of the return of an error
    // of the match.
    if let Some(progress) = run.progress.take() {
        progress.end();
    }
    last?;
    ended.map(drop)
}
