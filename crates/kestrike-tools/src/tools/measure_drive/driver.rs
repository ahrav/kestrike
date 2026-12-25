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
//! generation of a fill's content and the comparison of a hit, delays the next turn, so it
//! stands inside the span of every request in flight across it and inside the phase's span. The
//! driver holds the content of every fill that waits for admission, at the most one object of the
//! largest class for each miss of the steady phase, and one spare buffer beside them. A hit is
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
//! neither thread or the runtime gives none.
//! The read-back writes those two lines and no row between them.
//!
//! At a hit whose bytes differ from its key's content, and at a read-back that is no hit, the
//! driver stops. It takes the other decisions of that turn, whose requests ended with it, writes
//! the opening line and the rows of the open phase that have ended, then the failed line of the
//! first such decision, and no closing line. A request that stops the run gets no row.

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;
use std::io::{self, Write};
use std::mem;

use super::client::{Admission, Bound, Client, Counters, Decided, Decision, Poll};
use super::content;
use super::samples::{Cause, Op, Outcome, Patches, Phase, Row, Samples};
use super::tape::{Request, Tape};

/// Why the driver stopped ahead of the closing line.
#[derive(Debug)]
pub enum Stop {
    /// A hit differed from its key's content, or a read-back was no hit. The samples file ends
    /// with the failed line that holds these values.
    Failed {
        phase: Phase,
        key: u64,
        cause: Cause,
    },
    /// The client handed over a decision that its interface rules out, or its clock leaves no
    /// room for a phase: the phase's last intended send, or the end of the saturation's span, is
    /// a time the sample clock cannot read. The samples file ends with neither last line.
    Client(&'static str),
    /// The samples file did not take every byte: a write of a line failed, a flush did, or the
    /// writer refused the header or a phase's opening or closing line, which hold the client's
    /// names, as longer than the reader of the file takes, ahead of any byte of that line. The
    /// writer flushes the lines ahead of a line it refuses, and where that flush fails its
    /// error stands here in the refusal's place. The flush behind the last line leaves a file
    /// that may hold that line and still be short on disk. The flush behind a stop on the
    /// client's interface leaves a file with neither last line, and the run ends with this
    /// stop in that one's place.
    Write(io::Error),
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
                let phase = phase.word();
                let (why, offset) = cause.words();
                write!(
                    f,
                    "the run stopped in {phase} at the GET of key {key}: {why}"
                )?;
                offset.map_or(Ok(()), |offset| write!(f, " at offset {offset}"))
            }
            Stop::Client(what) => write!(f, "the client broke its interface: {what}"),
            Stop::Write(error) => write!(f, "the samples file is not written whole: {error}"),
        }
    }
}

impl Error for Stop {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Stop::Write(error) => Some(error),
            Stop::Failed { .. } | Stop::Client(_) => None,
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

/// What the phases of one run share: the client, the samples file, the sample clock's zero, the
/// next token, the count of the client's turns, the buffer of a turn's decisions and the
/// buffers of content.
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
    /// run keeps this one buffer beside the fills that wait for admission.
    spare: Vec<u8>,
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

    /// Runs one client turn of `phase`, reads the sample clock behind it as the end of every
    /// request the turn decided, and takes each decision in the turn's order. Returns the rows
    /// whose GETs missed in the steady phase, the one phase that answers a miss.
    ///
    /// # Errors
    ///
    /// The first stop of [`Run::settle`] among the turn's decisions, behind the turn's other
    /// decisions.
    pub(super) fn turn(
        &mut self,
        phase: Phase,
        flights: &mut Flights<'_>,
        rows: &mut Vec<Option<Row>>,
    ) -> Result<Vec<usize>, Stop> {
        let mut decided = mem::take(&mut self.decided);
        self.client.poll(&mut decided);
        self.turns += 1;
        let end_us = self.now();
        let (mut missed, mut stopped) = (Vec::new(), Ok(()));
        for one in decided.drain(..) {
            match self.settle(phase, flights, one, end_us, rows) {
                Ok((at, Outcome::Miss)) if phase == Phase::Steady => missed.push(at),
                Ok(_) => {}
                Err(stop) => stopped = stopped.and(Err(stop)),
            }
        }
        self.decided = decided;
        stopped.map(|()| missed)
    }

    /// Takes one decision: removes its flight, judges how the request ended, and sets the
    /// request's row in `rows`, where a row ahead of it that has not ended stays `None`. A hit is
    /// compared with its key's content, lengths included, and its row holds the count of bytes
    /// compared. A read-back writes no row, so it sets none. Returns the row's place and its
    /// outcome.
    ///
    /// # Errors
    ///
    /// `Stop::Failed` for a hit that differs from the content and for a read-back that is no hit,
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
        // A read-back is compared as a hit, so every other end of one stops the run.
        let unread = match outcome {
            Outcome::Hit | Outcome::Acked => None,
            Outcome::Miss => Some(Cause::Miss),
            Outcome::Refused => Some(Cause::Refused),
            Outcome::Error => Some(Cause::Error),
        };
        if phase == Phase::ReadBack {
            return unread.map_or(Ok((flight.at, outcome)), |cause| Err(failed(cause)));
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
    /// with the count of the poll's turns at that bound, as [`Run::poll_turns`] gives it. Returns
    /// what `body` gave with the phase's rows, so a pass over them stands behind the phase's end.
    fn phase<T>(
        &mut self,
        phase: Phase,
        body: impl FnOnce(&mut Self, u64, &mut Vec<Option<Row>>) -> Result<T, Stop>,
    ) -> Result<(T, Vec<Option<Row>>), Stop> {
        let ahead = self.client.bound(phase, Bound::Begin);
        let opens = self.poll_turns(&ahead);
        let begin_us = self.now();
        let mut rows = Vec::new();
        let ended = body(self, begin_us, &mut rows);
        let end_us = self.now();
        let behind = self.client.bound(phase, Bound::End);
        let closes = self.poll_turns(&behind);
        self.samples.begin(phase, begin_us, &ahead, opens)?;
        for row in rows.iter().flatten() {
            self.samples.row(row)?;
        }
        let ended = ended?;
        self.samples.end(phase, end_us, &behind, closes)?;
        Ok((ended, rows))
    }

    /// The count of turns of the thread that turns the client's poll, as the run stands at the
    /// bound of `counters`: the run's own count of its calls of [`Client::poll`] where the
    /// client states the driver's thread, the count of the client's runtime where it states a
    /// thread of that runtime, which is `None` where the runtime gives none, and `None` where
    /// the client states neither thread.
    fn poll_turns(&self, counters: &Counters) -> Option<u64> {
        match counters.poll {
            Poll::Unstated => None,
            Poll::Driver => Some(self.turns),
            Poll::Runtime(turns) => turns,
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

    /// Runs the phases in their order and returns the count of read-backs.
    fn phases(&mut self, tape: &Tape) -> Result<u64, Stop> {
        let slots = tape.plan().concurrency();
        self.phase(Phase::Load, |run, _, rows| {
            run.closed(Phase::Load, slots, |at, _| tape.load().get(at), rows)
        })?;
        let ((), rows) = self.phase(Phase::Steady, |run, begin_us, rows| {
            // The offsets of a tape never fall, so the last request's is the phase's latest.
            let last = tape.steady().last();
            run.room(begin_us, last.map_or(0, |last| last.offset_us))?;
            run.steady(tape.steady(), begin_us, rows)
        })?;
        // The requests whose fills the client acknowledged, in the tape's order: row `2 * i + 1`
        // is the fill of request `i`. The pass over the rows stands behind the phase's end.
        let acked = |(at, row): (usize, &Option<Row>)| {
            let acked = row.as_ref()?.outcome == Outcome::Acked;
            acked.then(|| &tape.steady()[at / 2])
        };
        let acked: Vec<&Request> = rows.iter().enumerate().filter_map(acked).collect();
        drop(rows);
        // A read-back writes no row, so its loop sets none: its two lines stand next to each
        // other, also where no fill was acknowledged.
        let read_back = |at: usize, _| acked.get(at).copied();
        self.phase(Phase::ReadBack, |run, _, rows| {
            run.closed(Phase::ReadBack, slots, read_back, rows)
        })?;
        let span_us = tape.plan().saturation_s() * 1_000_000;
        self.phase(Phase::Saturation, |run, begin_us, rows| {
            run.room(begin_us, span_us)?;
            let saturation = tape.saturation();
            let cycle = |at: usize, now_us: u64| {
                let open = now_us.saturating_sub(begin_us) < span_us;
                open.then(|| &saturation[at % saturation.len()])
            };
            run.closed(Phase::Saturation, slots, cycle, rows)
        })?;
        Ok(acked.len() as u64)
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
    };
    run.samples.header(
        tape.kind(),
        tape.seed(),
        tape.workload_sha256(),
        tape.plan().run(),
        &members,
        zero_unix_us,
    )?;
    let ended = run.phases(tape);
    match &ended {
        Ok(read_back) => run.samples.closed(*read_back)?,
        Err(Stop::Failed { phase, key, cause }) => run.samples.failed(*phase, *key, *cause)?,
        Err(Stop::Client(_)) => run.samples.flush()?,
        Err(Stop::Write(_)) => {}
    }
    ended.map(drop)
}
