//! The fill span of a tenure, behind its hit span: the tape's steady rows at their times, each get that misses answered by
//! a fill, between two samples of the suffix log.
//!
//! Invariants:
//!
//! - BEHIND-THE-HITS: the span starts with what the hit span handed over, so that span's samples, counts and end stand
//!   ahead of the first fill, and nothing of this span changes them.
//! - OPENED-LOG: the span opens only while the report's last captures follow one another, and behind a sample that read the
//!   tenure's own log open at that instant. A pass starts only once the duties read their open as done, and the first Publish
//!   of a cold tenure sets that open back. So the second capture shows that they read it done over a record that names the
//!   tenure's checkpoint.
//! - RECORDED-OR-VOID: a log opens once and stays required from then on. So behind the opening sample the owner acknowledges
//!   no fill that the log did not record. A fill that it refuses, or that fails while it waits for room in the log, voids
//!   the span.
//! - SAMPLED-OUTSIDE: the opening sample stands ahead of the reading at which the span begins, and the closing one behind
//!   the end of its last request. So neither lies inside a request's time.
//! - OWN-FILE: the span has a samples file of its own, in the form of the hit span's. It holds the misses beside the fills,
//!   since the judge's reader takes no fill of a get that the file does not hold.
//! - OWN-FIGURES: a figure that the span states was read between the two events that its name promises, both of them the
//!   span's own. So a span that never opened states no flight, no report ahead of its opening and no movement of the log.
//!   Three things are carried over from ahead of the span and named so: the load, the duties' counts of the whole tenure,
//!   and the capture that the report named last.
//! - ROW-ASKS: the row stands by the evidence that its conditions name and by no other. Where a reading of it is missing, or
//!   contradicts another, the row is held back.

use serde_json::{Value, json};

use super::super::cell::ops::{Op, Outcome};
use super::super::cell::owner::Cut;
use super::super::cell::samples::{Samples, unwritten};
use super::super::cell::tape::Header;
use super::super::cell::timed::{Row, Sample as Timed};
use super::super::gated::owner::BOUNDS;
use super::super::io2::tenure::Counted;
use super::client::Objects;
use super::front::Front;
use super::hit::unplayed;
use super::log::{Moved, Sample, Sampling, TURNS, compared, gate};
use super::passes::{Flight, Passes, Requests};
use super::rows::{FILL, id};
use super::span::{Load, PHASE, Spanned};
use super::tenure::{Turn, VIEW_US};

/// The Publishes that a span asks inside it, at the least.
const ADOPTED: u64 = 2;

/// Where the span stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// No sample that opens the span was read yet.
    Waits,
    Plays,
    /// The span closed, and its bound waits for the next naming.
    Closed,
    Over,
}

/// The rows of a fill span and what its client asks them by.
#[derive(Clone, Copy)]
pub(super) struct Filling<'r> {
    /// The tape's steady rows, by [`steady`](super::span::steady).
    pub(super) rows: &'r [Row],
    /// The loaded keys, the first ones of the tape's key range.
    pub(super) population: u64,
    pub(super) objects: Objects<'r>,
    /// The most requests that stand at once.
    pub(super) flights: usize,
}

pub(super) struct FillSpan<'r> {
    filling: Filling<'r>,
    stage: Stage,
    front: Front<'r>,
    passes: Passes,
    samples: Samples,
    session: u64,
    opening: Sampling,
    closing: Sampling,
    counts: Counted,
    loaded: u64,
    opened_us: Option<u64>,
    /// The owner's report as [`Spanned::reported`] holds it.
    reported: [Value; 2],
    /// The tenure's load, which stands ahead of the hit span.
    load: Option<Load>,
    cut: Option<Cut>,
}

/// One fill span as it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Filled {
    pub(super) span: Spanned,
    /// The tenure's session.
    pub(super) session: u64,
    pub(super) opening: Sampling,
    pub(super) closing: Sampling,
    /// The gets of a loaded key that missed, of those that the samples file holds.
    pub(super) loaded: u64,
    /// The reading at which the span opened, directly behind the sample that read the log open.
    pub(super) opened_us: Option<u64>,
}

/// What a fill span left.
pub(super) struct FillLeft {
    pub(super) span: Filled,
    pub(super) samples: Samples,
    /// The capture that the owner's report named last.
    pub(super) used: u32,
}

impl<'r> FillSpan<'r> {
    /// A span that waits for the hit span's end. Its samples file opens with `header` and the run's name, and holds at most
    /// `limit` bytes.
    ///
    /// # Errors
    ///
    /// The cut of a header line that the file does not take.
    pub(super) fn new(
        filling: Filling<'r>,
        (header, run, limit): (&Header, &str, u64),
    ) -> Result<Self, Cut> {
        let mut samples = Samples::bounded(limit);
        samples.header(header, run)?;
        Ok(Self {
            stage: Stage::Waits,
            front: Front::load(&[], filling.objects, filling.flights),
            filling,
            passes: Passes::default(),
            samples,
            session: 0,
            opening: Sampling::default(),
            closing: Sampling::default(),
            counts: Counted::default(),
            loaded: 0,
            opened_us: None,
            reported: [Value::Null, Value::Null],
            load: None,
            cut: None,
        })
    }

    /// Takes the reads of the hit span's passes and what that span states of the load, in the call that ended it.
    pub(super) fn behind(&mut self, passes: Passes, load: Option<Load>) {
        (self.passes, self.load) = (passes, load);
    }

    /// One call of the watch, as [`HitSpan::turn`](super::hit::HitSpan::turn) takes it.
    pub(super) fn turn(
        &mut self,
        turn: &Turn<'_, '_>,
        clock: &mut dyn FnMut() -> Option<u64>,
    ) -> bool {
        if self.stage == Stage::Over {
            return true;
        }
        if let Err(cut) = self.stepped(turn, clock) {
            self.cut = Some(cut);
            self.stage = Stage::Over;
        }
        let over = self.stage == Stage::Over;
        if over {
            self.reported[1] = (turn.reported)();
        }
        over
    }

    fn stepped(
        &mut self,
        turn: &Turn<'_, '_>,
        clock: &mut dyn FnMut() -> Option<u64>,
    ) -> Result<(), Cut> {
        let (samples, loaded) = (&mut self.samples, &mut self.loaded);
        let population = self.filling.population;
        let mut take = |sample: Timed| {
            let missed = sample.op == Op::Get && sample.outcome == Outcome::Miss;
            let counts = missed && sample.key < population;
            samples.take(sample)?;
            *loaded += u64::from(counts);
            Ok(())
        };
        // A front whose rows have ended turns the client alone, which keeps its session.
        let ended = (self.front).step(&mut turn.client.borrow_mut(), clock, &mut take);
        if self.stage == Stage::Plays {
            self.counts = self.front.counts();
        }
        let ended = ended?;
        if !turn.behind {
            return Ok(());
        }
        let follows = self.passes.follows();
        let sampled = match self.stage {
            Stage::Waits if follows => self.opening.turn(Sample::read(turn.storage)),
            Stage::Plays if ended => self.closing.turn(Sample::read(turn.storage)),
            _ => false,
        };
        // A span that opens in this call begins at the clock's next reading, and the report is read ahead of it.
        let reported = (self.stage == Stage::Waits && sampled).then(|| (turn.reported)());
        let at_us = clock().ok_or_else(|| Cut::new("clock"))?;
        self.passes.turn(at_us, turn);
        self.passes.awaited(turn.storage);
        self.stage = match self.stage {
            Stage::Waits if sampled => match self.opening.sample() {
                None => Stage::Over,
                Some(sample) if sample.opens(turn.session) && self.passes.follows() => {
                    self.opened(turn.session)?;
                    self.reported[0] = reported.into();
                    Stage::Plays
                }
                Some(_) => {
                    self.opening = Sampling::default();
                    Stage::Waits
                }
            },
            Stage::Plays if sampled => {
                self.samples.end(self.passes.close())?;
                Stage::Closed
            }
            Stage::Closed if self.passes.whole() => {
                unplayed(&mut self.samples, at_us)?;
                Stage::Over
            }
            stage => stage,
        };
        Ok(())
    }

    /// Opens the span at the last reading of the passes, and the file's phase of it behind an empty one of the load.
    fn opened(&mut self, session: u64) -> Result<(), Cut> {
        let begin_us = self.passes.open(Requests::Fills).map_err(Cut::new)?;
        self.samples.begin("load", begin_us, None)?;
        self.samples.end(begin_us)?;
        self.samples.begin(PHASE, begin_us, None)?;
        let Filling {
            rows,
            objects,
            flights,
            ..
        } = self.filling;
        self.front = Front::tape((rows, begin_us), objects, flights);
        (self.session, self.opened_us) = (session, Some(begin_us));
        Ok(())
    }

    /// What the span leaves, over or not. A cut leaves its phase open behind the rows that the span took ahead of it. The
    /// reads of the passes still hold the span that handed them over where this one never opened, so its share is none.
    pub(super) fn left(mut self) -> FillLeft {
        let cut = match self.stage {
            Stage::Over => self.cut,
            stage => Some(Cut::new(format!(
                "the tenure ended while the fill span {stage:?}"
            ))),
        };
        let written = self.samples.rows();
        let cut = match cut {
            Some(cut) => Some(unwritten(cut, written)),
            None => written.err(),
        };
        FillLeft {
            span: Filled {
                span: Spanned {
                    row: FILL,
                    flight: match self.opened_us {
                        Some(_) => self.passes.flight(),
                        None => Err("the fill span did not open".to_owned()),
                    },
                    counts: self.counts,
                    cut,
                    reported: self.reported,
                    load: self.load,
                },
                session: self.session,
                opening: self.opening,
                closing: self.closing,
                loaded: self.loaded,
                opened_us: self.opened_us,
            },
            samples: self.samples,
            used: self.passes.named(),
        }
    }
}

/// A sample as a line or `RECORD` states it.
fn stated(sample: &Sample) -> Value {
    json!({
        "session": sample.recorded.session,
        "start": sample.recorded.start,
        "certified": sample.recorded.certified,
        "reserved": sample.recorded.end,
        "head": sample.head,
        "durable": sample.durable,
        "open": sample.open,
    })
}

fn moved(moved: &Moved) -> Value {
    json!({
        "certified": moved.certified,
        "reserved": moved.reserved,
        "head": moved.head,
        "durable": moved.durable,
    })
}

/// The working values of the tenure's log, which each run of the row states alike: the log's bounds, the period of its
/// steps and the later turns of a sample.
pub(super) fn working() -> Value {
    let limits = BOUNDS.limits;
    json!({
        "flush_ns": limits.flush_ns,
        "queue_blocks": limits.queue_blocks,
        "oldest_ns": limits.oldest_ns,
        "uncertified": limits.uncertified,
        "step": BOUNDS.step,
        "margin": BOUNDS.margin,
        "step_period_us": VIEW_US,
        "sample_turns": TURNS,
    })
}

impl Filled {
    fn sampled(&self) -> (Option<Sample>, Option<Sample>) {
        (self.opening.sample(), self.closing.sample())
    }

    /// The differences of the span's log, or the gate's word. A span that never opened holds no log to its gate.
    fn worked(&self) -> Result<Moved, &'static str> {
        let moved = gate(self.session, self.sampled())?;
        self.opened_us.map(|_| moved).ok_or("unopened")
    }

    /// The flight where it measures the gaps of a span of fills. Such a span asks no witness, so a flight that holds one's
    /// answers is another span's.
    fn measured(&self) -> Option<&Flight> {
        let flight = self.span.flight.as_ref().ok();
        flight.filter(|flight| flight.idle.is_some() && flight.shown.is_none())
    }

    /// The word of why the span prints no line whatever the judge says: a word of [`Spanned::withheld`], or one of the fill
    /// row's own. They are `log`, the gate or a span that never opened; `loaded`, a loaded key that missed; and `adopted`,
    /// fewer than [`ADOPTED`] Publishes inside the span. `passes` holds here for a flight that measured no gaps as well. The
    /// gate stands ahead of the reads of the passes, since a sample that no turn read opens no span that they could bound.
    pub(super) fn withheld(&self) -> Option<&'static str> {
        let (word, flight) = (self.span.withheld(), self.measured());
        match (word, flight) {
            (Some("cut" | "load"), _) => word,
            _ if self.opened_us.is_none() => Some("log"),
            (Some("requests"), _) => word,
            _ if self.worked().is_err() => Some("log"),
            (_, None) => Some("passes"),
            (Some(_), _) => word,
            _ if self.loaded > 0 => Some("loaded"),
            (None, Some(flight)) => (flight.adopted < ADOPTED).then_some("adopted"),
        }
    }

    /// The lines that the span prints of `judged`: those of [`Spanned::lines`], and behind them one line with the log's
    /// differences and its two samples, in blocks.
    ///
    /// # Errors
    ///
    /// The word of [`withheld`](Self::withheld), or `judge` where the judge printed no line of the row or more than one.
    pub(super) fn lines(&self, kind: &str, judged: &[String]) -> Result<[String; 3], &'static str> {
        if let Some(word) = self.withheld() {
            return Err(word);
        }
        let [row, beside] = self.span.lines(kind, judged)?;
        let sample = |sampling: &Sampling| sampling.sample().as_ref().map(stated);
        let log = json!({
            "target": id(kind, self.span.row),
            "moved": moved(&self.worked()?),
            "opening": sample(&self.opening),
            "closing": sample(&self.closing),
        });
        Ok([row, beside, format!("LOG {log}")])
    }

    /// The span's member of `RECORD`: that of [`Spanned::json`] with the fill row's own disposition, and beside it the gets
    /// of loaded keys that missed and the log: the gate's word, both samples and the turns that each was tried again at. The
    /// four differences stand there where the span opened and both samples are readings of its one log.
    ///
    /// The members that say whether the row was printed, and what was relayed of the judge's text, follow
    /// [`lines`](Self::lines), so none of them states a line beside a word that holds the row back.
    pub(super) fn json(
        &self,
        kind: &str,
        samples_sha256: Option<&str>,
        judged: Option<&Result<Vec<String>, String>>,
    ) -> Value {
        let mut span = self.span.json(kind, samples_sha256, judged);
        let given = judged.and_then(|judged| judged.as_ref().ok());
        let printed = self.lines(kind, given.map_or(&[], Vec::as_slice));
        let (worked, flight) = (self.worked(), self.span.flight.as_ref());
        span["printed"] = printed.is_ok().into();
        span["judge_measure"] = printed.is_ok().then_some(self.span.row).into();
        span["relayed"] = (printed.as_ref().ok())
            .map(|[line, ..]| line.as_str())
            .into();
        span["withheld"] = printed.as_ref().err().copied().into();
        match printed {
            Err("log") => span["why"] = worked.err().into(),
            Err("loaded") => span["why"] = "a loaded key missed".into(),
            Err("adopted") => span["why"] = "fewer than two Publishes were adopted".into(),
            Err("passes") if flight.is_ok() => {
                span["why"] = "the flight is no measure of the span's own gaps".into();
            }
            _ => {}
        }
        let differences = compared(self.session, self.sampled());
        let differences = differences.ok().filter(|_| self.opened_us.is_some());
        let sample = |sampling: &Sampling| sampling.sample().as_ref().map(stated);
        span["loaded_missed"] = self.loaded.into();
        span["log"] = json!({
            "gate": worked.err().unwrap_or("passed"),
            "moved": differences.as_ref().map(moved),
            "opening": sample(&self.opening),
            "closing": sample(&self.closing),
            "opening_held": self.opening.held,
            "closing_held": self.closing.held,
            "opened_us": self.opened_us,
        });
        span
    }
}
