//! The run: the header, the load phase, the steady phase with the read-back behind it, the
//! saturation phase and the last line, on one client through the client interface alone.
//!
//! The sample clock is the client's monotonic clock less its reading as the driver starts. A
//! request's `start_us` is read ahead of the call the client answers `admitted`, and its `end_us`
//! behind the `poll` call that handed its decision over. In the steady phase `attempted_us` is
//! read ahead of a request's first call; in the closed loops it is the request's `start_us`. The
//! rows of a phase are written when it closes, in the tape's order.
//!
//! At a hit whose bytes differ from its key's content, and at a read-back that is no hit, the
//! driver stops. It takes the other decisions of that turn, whose requests ended with it, writes
//! the rows of the open phase that have ended, then the failed line of the first such decision,
//! and no closing line. A request that stops the run gets no row.

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;
use std::io::{self, Write};
use std::mem;

use super::client::{Admission, Client, Decided, Decision};
use super::content;
use super::samples::{Cause, Op, Outcome, Phase, Row, Samples};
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
    /// The client handed over a decision that its interface rules out. The samples file ends with
    /// neither last line.
    Client(&'static str),
    /// The samples file took no further byte.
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
                write!(
                    f,
                    "the run stopped in {phase} at the GET of key {key}: {cause:?}"
                )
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

/// One admitted request: row `at` of its phase, with its stamps on the sample clock.
pub(super) struct Flight<'t> {
    pub(super) at: usize,
    pub(super) op: Op,
    pub(super) request: &'t Request,
    pub(super) intended_us: u64,
    pub(super) attempted_us: u64,
    pub(super) start_us: u64,
}

/// The requests in flight by their tokens.
pub(super) type Flights<'t> = BTreeMap<u64, Flight<'t>>;

/// What the phases of one run share: the client, the samples file, the sample clock's zero, the
/// next token, the buffer of a turn's decisions and the buffer of a key's content.
pub(super) struct Run<'a, C, W> {
    client: &'a mut C,
    samples: Samples<W>,
    zero_us: u64,
    tokens: u64,
    decided: Vec<Decided>,
    content: Vec<u8>,
    /// The key and the length whose content the buffer holds: an offer and a comparison that
    /// name them generate nothing, as a PUT offered again behind a `busy` answer does.
    held: Option<(u64, usize)>,
}

impl<C: Client, W: Write> Run<'_, C, W> {
    pub(super) fn now(&self) -> u64 {
        self.client.now_us().saturating_sub(self.zero_us)
    }

    /// Holds the content of `request` in the buffer, the metadata's bytes ahead of the body's.
    fn hold(&mut self, request: &Request) {
        let named = (request.key, request.metadata + request.body);
        if self.held != Some(named) {
            content::fill(&mut self.content, named.0, named.1);
            self.held = Some(named);
        }
    }

    /// Offers `request` once and returns its token where the client admits it. A token is spent
    /// by the call that is answered `admitted`, so no two admitted requests of a run share one.
    pub(super) fn offer(&mut self, request: &Request, op: Op) -> Option<u64> {
        let token = self.tokens;
        let admission = match op {
            Op::Get => self.client.get(token, request.key),
            Op::Fill => {
                self.hold(request);
                let (metadata, body) = self.content.split_at(request.metadata);
                self.client.put(token, request.key, metadata, body)
            }
        };
        (admission == Admission::Admitted).then(|| {
            self.tokens += 1;
            token
        })
    }

    /// Runs one client turn of `phase`, reads the sample clock behind it as the end of every
    /// request the turn decided, and takes each decision in the turn's order. Returns the rows
    /// whose GETs missed.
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
        let end_us = self.now();
        let (mut missed, mut stopped) = (Vec::new(), Ok(()));
        for one in decided.drain(..) {
            match self.settle(phase, flights, one, end_us, rows) {
                Ok((at, Outcome::Miss)) => missed.push(at),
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
    /// compared. Returns the row's place and its outcome.
    ///
    /// # Errors
    ///
    /// `Stop::Failed` for a hit that differs from the content and for a read-back that is no hit,
    /// and `Stop::Client` for a decision that names no request in flight or that the request's
    /// operation cannot end as. A request that stops the run gets no row.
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
        let (request, key) = (flight.request, flight.request.key);
        let failed = |cause| Stop::Failed { phase, key, cause };
        let (outcome, compared) = match (flight.op, decided.decision) {
            (Op::Get, Decision::Hit { metadata, body }) => {
                self.hold(request);
                let split = request.metadata;
                match content::difference(&self.content, split, &metadata, &body) {
                    None => (Outcome::Hit, Some(self.content.len() as u64)),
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
        if let Some(cause) = unread.filter(|_| phase == Phase::ReadBack) {
            return Err(failed(cause));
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
            bytes: request.body as u64,
            outcome,
            compared,
            attempted_us: flight.attempted_us,
            owner: decided.owner,
        });
        Ok((flight.at, outcome))
    }

    /// Opens `phase`, runs `body` with the phase's begin, and writes the rows `body` set, in
    /// their order: every row of a phase that closes, and the rows that ended where `body` stops.
    /// The phase's end is read where `body` returns, so the span of a phase holds its turns and
    /// none of the time its rows take to write.
    fn phase<T>(
        &mut self,
        phase: Phase,
        body: impl FnOnce(&mut Self, u64, &mut Vec<Option<Row>>) -> Result<T, Stop>,
    ) -> Result<T, Stop> {
        let begin_us = self.now();
        self.samples.begin(phase, begin_us)?;
        let mut rows = Vec::new();
        let ended = body(self, begin_us, &mut rows);
        let end_us = self.now();
        for row in rows.iter().flatten() {
            self.samples.row(row)?;
        }
        let ended = ended?;
        self.samples.end(phase, end_us)?;
        Ok(ended)
    }

    /// Runs the phases in their order and returns the count of read-backs.
    fn phases(&mut self, tape: &Tape) -> Result<u64, Stop> {
        let slots = tape.plan.concurrency;
        self.phase(Phase::Load, |run, _, rows| {
            run.closed(Phase::Load, slots, |at, _| tape.load.get(at), rows)
        })?;
        let acked = self.phase(Phase::Steady, |run, begin_us, rows| {
            run.steady(&tape.steady, begin_us, rows)
        })?;
        // A read-back writes no row, so the rows of its loop are dropped.
        let read_back = |at: usize, _| acked.get(at).copied();
        self.closed(Phase::ReadBack, slots, read_back, &mut Vec::new())?;
        let span_us = tape.plan.saturation_s * 1_000_000;
        self.phase(Phase::Saturation, |run, begin_us, rows| {
            let cycle = |at: usize, now_us: u64| {
                let open = now_us.saturating_sub(begin_us) < span_us;
                open.then(|| &tape.saturation[at % tape.saturation.len()])
            };
            run.closed(Phase::Saturation, slots, cycle, rows)
        })?;
        Ok(acked.len() as u64)
    }
}

/// Drives `client` through the load, the steady phase with its read-back and the saturation of
/// `tape` under the plan it was read with, and writes the samples file of the run to `out`. The
/// header's members and wall clock are read once, at the instant the sample clock reads 0.
///
/// # Errors
///
/// Each [`Stop`] leaves `out` as the variant states, flushed where it takes the bytes.
pub fn drive<C: Client, W: Write>(client: &mut C, tape: &Tape, out: W) -> Result<(), Stop> {
    let zero_us = client.now_us();
    let (zero_unix_us, members) = (client.unix_us(), client.members());
    let mut run = Run {
        client,
        samples: Samples::new(out),
        zero_us,
        tokens: 0,
        decided: Vec::new(),
        content: Vec::new(),
        held: None,
    };
    run.samples.header(
        &tape.kind,
        tape.seed,
        &tape.workload_sha256,
        &tape.plan.run,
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
