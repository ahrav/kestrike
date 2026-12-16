//! The supervisor's policy for the owner incarnations of one volume, as a pure core. One [`Core`] a volume decides
//! every start, backoff, hand-over and stop of that volume's incarnations from the [`Event`]s its caller gives it,
//! and answers each event with at most one [`Output`] for the caller to carry out. The core reads no clock, starts
//! no process and holds no thread: every time is a count of microseconds of the host's `CLOCK_BOOTTIME` that the
//! caller passes in, so the process that supervises an owner and a simulation that steps one drive the same value.
//!
//! The caller's side of the protocol:
//!
//! - [`Event::Tick`] with its clock's reading once at its own start, and again when the time of an
//!   [`Output::Wake`] has come, at once where that time has already passed. A first tick that reads zero on a
//!   core built with no last incarnation starts nothing and asks for no wake, so a caller whose clock can read
//!   zero ticks again until a start answers.
//! - [`Event::Status`] for each status its child publishes, every one of them ahead of that child's end.
//! - One end for each [`Output::Start`], once that child has ended, given to the core through
//!   [`Unpublished::end`] with the clock's reading the caller takes once it has read that end. The end does not
//!   say which child ended, so the core takes it for the running child's: a caller reads each end from that
//!   child's own descriptor and sends it once. A start the caller could not carry out is answered with an end at
//!   that time, under the label that start carried and with no status, so the volume's last exit label stands
//!   for the start behind it.
//! - [`Event::Published`] with the cell's answer to each [`Output::Publish`], once and ahead of any event but a
//!   stop request. An answer names its hand-over by the incarnation and not the try within it, so a second answer
//!   to one try is read as the answer to the next. The keeper hands a status out for every publish of the core it
//!   gives each end to; a publish whose status [`Unpublished::status`] does not hand out is answered as a refused
//!   try.
//! - [`Event::Stop`] when it is asked to stop.
//!
//! The core is total: an event that is out of place in a state changes nothing and has no output.
//!
//! The core reads two fields of a status, its incarnation and its phase, and holds no status. [`Unpublished`] is
//! where a caller holds one: it gives each end to the core, keeps the final status the ended child returned
//! unpublished where the core takes that end as in place, and hands the status out for an [`Output::Publish`] that
//! names the same incarnation and for no other. Every value of the protocol is then a few words that a step
//! copies: the core allocates nothing.
//!
//! Invariants:
//!
//! - TABLE: the transition table, `TABLE`, lists what the core does for every pair of state and event, and
//!   [`Core::step`] acts only through it, so the core holds no transition the table lacks.
//! - ONE-AT-A-TIME: the core starts an incarnation only from [`State::Idle`] and [`State::Backoff`], so never while
//!   one runs and never while a hand-over is pending (STARTING-ORDER of [`super`]).
//! - NEXT-INCARNATION: a start carries [`Incarnation::next`] of the last incarnation the core assigned and the
//!   tick's time. The last incarnation lives in memory alone; a core built with none still orders its starts after
//!   an earlier supervisor's of the same boot, as [`Incarnation::next`] states.
//! - BACKOFF-FIRST: every start but the first follows a backoff of at least [`Terms::backoff_us`], which a policy
//!   holds above zero, counted from the reading the child's end carries, or from the tick that started the child
//!   where that reading is earlier; the core corrects no other reading. The backoff doubles with each consecutive
//!   incarnation that ended without publishing `Serving`, up to [`Terms::cap_us`], and no count of ends stops
//!   the restarts: the tick at a backoff's end starts the next incarnation. The clock's range does stop them: a
//!   backoff whose end lies past `u64::MAX` never ends, and [`Incarnation::next`] assigns nothing after
//!   `u64::MAX`.
//! - HAND-OVER-FIRST: the unpublished final status of an ended incarnation is tried at most [`Terms::tries`]
//!   times, and the tries end, published or abandoned, before the next start.
//! - STOP-IS-FINAL: after a stop request the core starts nothing. It forwards the request to a running child and
//!   exits at that child's end, with no publish try of the final status that child returned, or exits at once
//!   when no child runs, abandoning a pending hand-over. The caller that takes the exit ends the holder of the
//!   volume's status cell, so no status waits for a reader.
//! - EVERY-END-RESTARTS: every end of a child starts a backoff, whatever its exit label: a stop the child took by
//!   itself, a held end, a fault and a death by signal alike. Only a stop request ends the core.
//! - STALE-DROPPED: a status of an incarnation other than the running one changes nothing, an unpublished final
//!   status of another incarnation is not handed over, and an answer to a publish try that is not pending is
//!   ignored. The incarnation is the token that tells a late event.
//! - GRACE-SUM: a [`Policy`] exists only for terms whose run-behind bound, cap and start bound sum to at most
//!   [`RESTART_GRACE_US`], or beside a [`Wait`] that names the wait past the grace and its effect (HOST-HEALTH of
//!   [`super::agent`]). The sum bounds the time from an ended incarnation's last status to its successor's first
//!   for one restart: a successor that the caller starts and that reaches its first status, behind an end the
//!   caller read as the child ended, a hand-over it closed inside the backoff and a tick at the wake. The core
//!   starts at the first tick at or past the backoff's end and behind the hand-over's close, while
//!   [`Incarnation::next`] assigns an incarnation, so an end read late, a hand-over that outlasts the backoff and
//!   a late tick add their time, which the caller bounds, and each start that reaches no status adds its own run
//!   and one more backoff.

use super::agent::RESTART_GRACE_US;
use super::link::{Incarnation, Status};
use crate::failover::report::{Ended, Phase};

/// A first backoff of 1 s.
pub const BACKOFF_US: u64 = 1_000_000;
/// A backoff cap of 8 s.
pub const BACKOFF_CAP_US: u64 = 8_000_000;
/// Three publish tries a hand-over.
pub const PUBLISH_TRIES: u32 = 3;

/// The values a [`Policy`] is built from. Every time is in microseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Terms {
    /// The first backoff, which is also the backoff after an incarnation that published `Serving`.
    pub backoff_us: u64,
    /// The longest backoff.
    pub cap_us: u64,
    /// The longest time an incarnation runs behind the last status it published.
    pub run_behind_us: u64,
    /// The longest time from a successor's start to its first status at the host agent.
    pub start_us: u64,
    /// The publish tries of one hand-over.
    pub tries: u32,
}

impl Terms {
    /// The longest time from an ended incarnation's last status to its successor's first, for one restart under
    /// the caller's conditions that GRACE-SUM states: the run-behind bound, the cap and the start bound together,
    /// and `None` where the sum passes `u64::MAX`.
    pub const fn sum_us(&self) -> Option<u64> {
        match self.run_behind_us.checked_add(self.cap_us) {
            Some(behind) => behind.checked_add(self.start_us),
            None => None,
        }
    }
}

/// The wait past the restart grace that a policy names, and the effect its deployment accepts. HOST-HEALTH of
/// [`super::agent`] states when the host agent reads an owner silent past the grace and what a silent owner
/// costs the host's health.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wait {
    /// The wait that puts the sum of the three bounds past the grace.
    pub name: &'static str,
    /// What the agent then reads and what the deployment accepts of it.
    pub effect: &'static str,
}

/// Why [`Policy::new`] refused its terms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicyError {
    /// The first backoff is zero, which would restart with no wait.
    ZeroBackoff,
    /// The cap is below the first backoff.
    CapBelowBackoff,
    /// The hand-over has no publish try, which would abandon every final status untried.
    NoTry,
    /// A wait given beside the terms has an empty name or effect, whatever their sum.
    Unnamed,
    /// The run-behind bound, the cap and the start bound sum past [`RESTART_GRACE_US`], or past `u64::MAX`, and
    /// the policy names no wait.
    PastGrace,
}

/// The supervisor's restart policy: terms that [`Policy::new`] accepted, and the wait they name where their sum
/// passes the restart grace (GRACE-SUM).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    terms: Terms,
    wait: Option<Wait>,
}

impl Policy {
    /// The policy of `terms`. It names `wait` where the terms' sum passes the restart grace; a wait given beside a
    /// sum inside the grace is held to its texts and then dropped.
    ///
    /// # Errors
    ///
    /// The first of these that applies: [`PolicyError::ZeroBackoff`], [`PolicyError::CapBelowBackoff`],
    /// [`PolicyError::NoTry`], [`PolicyError::Unnamed`] for a wait with an empty text, and
    /// [`PolicyError::PastGrace`] for a sum above [`RESTART_GRACE_US`] with no wait. A sum at the grace is inside
    /// it.
    pub const fn new(terms: Terms, wait: Option<Wait>) -> Result<Self, PolicyError> {
        if terms.backoff_us == 0 {
            return Err(PolicyError::ZeroBackoff);
        }
        if terms.cap_us < terms.backoff_us {
            return Err(PolicyError::CapBelowBackoff);
        }
        if terms.tries == 0 {
            return Err(PolicyError::NoTry);
        }
        let inside = matches!(terms.sum_us(), Some(sum_us) if sum_us <= RESTART_GRACE_US);
        match wait {
            Some(wait) if wait.name.is_empty() || wait.effect.is_empty() => {
                Err(PolicyError::Unnamed)
            }
            None if !inside => Err(PolicyError::PastGrace),
            Some(_) if inside => Ok(Self { terms, wait: None }),
            Some(_) | None => Ok(Self { terms, wait }),
        }
    }

    pub const fn terms(&self) -> Terms {
        self.terms
    }

    /// The wait the policy names: one exactly where [`Terms::sum_us`] passes the restart grace.
    pub const fn wait(&self) -> Option<Wait> {
        self.wait
    }

    /// The backoff after the end that leaves `streak` consecutive incarnations ended without `Serving`: the first
    /// backoff for a streak of zero or one, doubled for each further end and held at the cap. The result lies in
    /// `backoff_us..=cap_us`, so it is above zero.
    pub fn backoff_us(&self, streak: u32) -> u64 {
        let Terms {
            backoff_us, cap_us, ..
        } = self.terms;
        let doublings = streak.saturating_sub(1);
        // `backoff_us << doublings` keeps every bit exactly while the shift is at most the leading zeros, and a
        // value that would pass `u64::MAX` is past any cap.
        if doublings > backoff_us.leading_zeros() {
            cap_us
        } else {
            (backoff_us << doublings).min(cap_us)
        }
    }
}

/// Where one volume's supervision stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Nothing ran yet.
    Idle,
    /// An incarnation runs.
    Running {
        incarnation: Incarnation,
        /// The time of the tick that started it.
        started_us: u64,
        /// Whether it has published a `Serving` status.
        served: bool,
    },
    /// The ended incarnation's unpublished final status has one publish try with the caller.
    HandingOver {
        /// The incarnation the unpublished status carries, which is the ended one's.
        incarnation: Incarnation,
        /// The tries left behind the one with the caller.
        tries_left: u32,
        /// The end of the backoff that follows the hand-over, as [`State::Backoff`] holds it.
        until_us: Option<u64>,
    },
    /// No incarnation runs and the next one waits.
    Backoff {
        /// The time the backoff ends: the child's end, or the tick that started the child where the end reads
        /// earlier, plus [`Policy::backoff_us`], and `None` where that passes `u64::MAX`, a backoff no reading of
        /// the clock ends.
        until_us: Option<u64>,
    },
    /// A stop was requested while an incarnation runs, and was forwarded to it.
    Stopping,
    /// The supervision is over.
    Stopped,
}

impl State {
    /// The state's row of [`TABLE`].
    const fn row(&self) -> usize {
        match self {
            Self::Idle => IDLE,
            Self::Running { .. } => RUNNING,
            Self::HandingOver { .. } => HANDING_OVER,
            Self::Backoff { .. } => BACKOFF,
            Self::Stopping => STOPPING,
            Self::Stopped => STOPPED,
        }
    }
}

/// What the caller tells the core.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// The caller's clock reads `now_us`.
    Tick { now_us: u64 },
    /// The child published a status of `incarnation` in `phase`; [`Event::status`] builds it.
    Status {
        incarnation: Incarnation,
        phase: Phase,
    },
    /// The child ended, and the caller's clock read `now_us` once it had read that end; [`Unpublished::end`]
    /// builds it.
    End {
        now_us: u64,
        /// The label of the child's exit, and `None` for a death by signal. An end that answers a start the
        /// caller could not carry out carries the label that start carried.
        label: Option<Ended>,
        /// The incarnation of the final status the child returned unpublished, if it returned one.
        unpublished: Option<Incarnation>,
    },
    /// The cell's answer to the publish try of the status of `incarnation`: whether it took the status.
    Published {
        incarnation: Incarnation,
        accepted: bool,
    },
    /// The caller was asked to stop.
    Stop,
}

impl Event {
    /// The event of a status the child published: the two fields the core reads of it.
    #[must_use = "the core learns of the status from the event"]
    pub const fn status(status: &Status) -> Self {
        Self::Status {
            incarnation: status.incarnation,
            phase: status.phase,
        }
    }

    /// The event's column of [`TABLE`].
    const fn column(&self) -> usize {
        match self {
            Self::Tick { .. } => TICK,
            Self::Status { .. } => STATUS,
            Self::End { .. } => END,
            Self::Published { .. } => PUBLISHED,
            Self::Stop => STOP,
        }
    }
}

/// What the core asks of its caller. An event has at most one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    /// Start an incarnation numbered `incarnation`, whose statuses carry `ended`.
    Start {
        incarnation: Incarnation,
        /// The exit label of the volume's last end, and `None` for a first start and behind a death by signal.
        /// Behind a start the caller could not carry out, which it answers with an end under the label that
        /// start carried, it is that label again.
        ended: Option<Ended>,
    },
    /// Make one try to publish into the volume's cell the final status that the child of `incarnation` returned
    /// unpublished, which [`Unpublished::status`] hands out, and answer with [`Event::Published`].
    Publish { incarnation: Incarnation },
    /// Send [`Event::Tick`] once the clock reads `at_us`. The time is counted as [`State::Backoff`] states, from
    /// the child's end or from the tick that started the child where the end reads earlier, so behind a late end
    /// or a hand-over that closed late it can lie at or behind the caller's clock; the tick is then due at once.
    Wake { at_us: u64 },
    /// Forward the stop request to the running child.
    Forward,
    /// Exit: the volume's supervision is over.
    Exit,
}

/// The final status the last ended child returned unpublished, kept for the core's caller. A caller gives each
/// end of a child to its core through [`Unpublished::end`] and takes the status of each [`Output::Publish`] from
/// [`Unpublished::status`], so the rule that a publish try carries the status of the incarnation its output
/// names, and no other, has one body for every caller. One keeper serves one core, and so one volume: the end of
/// another volume's child must not reach it, and nothing in the keeper refuses one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Unpublished(Option<Box<Status>>);

impl Unpublished {
    /// A keeper that holds no status.
    pub const fn new() -> Self {
        Self(None)
    }

    /// Gives `core` the end of its child at `now_us` under `label` and returns the core's answer. Where the end
    /// is in place in the core's state, the keeper takes the final status the child returned unpublished, or
    /// none, in place of the one it held. An end that is out of place changes nothing: the core keeps its state,
    /// the keeper keeps the status it held, which a pending hand-over still publishes, and the status given with
    /// that end is dropped.
    #[must_use = "the output is the only word of what the caller is to do"]
    pub fn end(
        &mut self,
        core: &mut Core,
        now_us: u64,
        label: Option<Ended>,
        unpublished: Option<Box<Status>>,
    ) -> Option<Output> {
        let event = Event::End {
            now_us,
            label,
            unpublished: unpublished.as_deref().map(|status| status.incarnation),
        };
        if core.takes(&event) {
            self.0 = unpublished;
        }
        core.step(event)
    }

    /// The status to publish for an [`Output::Publish`] that names `incarnation`: the kept status where it
    /// carries that incarnation, and `None` where the keeper holds another incarnation's status or none, which
    /// no publish of the core this keeper gives each end to names. A caller answers a `None` as a refused try,
    /// [`Event::Published`] with `accepted` false.
    pub fn status(&self, incarnation: Incarnation) -> Option<&Status> {
        self.0
            .as_deref()
            .filter(|status| status.incarnation == incarnation)
    }
}

/// What one cell of [`TABLE`] does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Arm {
    /// Nothing: the state stands and no output follows. An event out of place in its state lands here.
    Keep,
    /// A tick with no incarnation running: start the next one once it is due.
    Start,
    /// A status while an incarnation runs: note a `Serving` status of that incarnation.
    Note,
    /// The running child's end: open the hand-over of its final status, or the backoff.
    End,
    /// The answer to a publish try: close the hand-over, or try again.
    Settle,
    /// A stop request while an incarnation runs: forward it.
    Forward,
    /// The stop request's end: exit.
    Quit,
}

/// The states [`TABLE`] has a row for.
const STATES: usize = 6;
/// The events [`TABLE`] has a column for.
const EVENTS: usize = 5;

const IDLE: usize = 0;
const RUNNING: usize = 1;
const HANDING_OVER: usize = 2;
const BACKOFF: usize = 3;
const STOPPING: usize = 4;
const STOPPED: usize = 5;

const TICK: usize = 0;
const STATUS: usize = 1;
const END: usize = 2;
const PUBLISHED: usize = 3;
const STOP: usize = 4;

/// The transition table: the arm of every pair of state and event, a row a state ([`State::row`]) and a column an
/// event ([`Event::column`]), each in declaration order.
#[rustfmt::skip]
const TABLE: [[Arm; EVENTS]; STATES] = {
    use Arm::{End, Forward, Keep, Note, Quit, Settle, Start};
    [
        // Tick, Status, End, Published, Stop
        [Start, Keep, Keep, Keep,   Quit],    // Idle
        [Keep,  Note, End,  Keep,   Forward], // Running
        [Keep,  Keep, Keep, Settle, Quit],    // HandingOver
        [Start, Keep, Keep, Keep,   Quit],    // Backoff
        [Keep,  Keep, Quit, Keep,   Keep],    // Stopping
        [Keep,  Keep, Keep, Keep,   Keep],    // Stopped
    ]
};

// Each arm that reads a state's fields stands only in that state's row, and each that reads an event's fields
// only in that event's column, so the branch an arm keeps for any other state or event is never taken. The
// forwarded stop stands only where a child runs.
const _: () = {
    let mut row = 0;
    while row < STATES {
        let mut column = 0;
        while column < EVENTS {
            assert!(match TABLE[row][column] {
                Arm::Keep | Arm::Quit => true,
                Arm::Start => column == TICK && (row == IDLE || row == BACKOFF),
                Arm::Note => column == STATUS && row == RUNNING,
                Arm::End => column == END && row == RUNNING,
                Arm::Settle => column == PUBLISHED && row == HANDING_OVER,
                Arm::Forward => column == STOP && row == RUNNING,
            });
            column += 1;
        }
        row += 1;
    }
};

/// The supervision of one volume's owner incarnations: the state, and beside it the last incarnation the core
/// assigned, the count of consecutive incarnations that ended without publishing `Serving`, and the exit label
/// of the last end. One core serves one volume: it tells statuses and ends apart by their incarnation alone, so
/// a status or an end of another volume's incarnation must not reach it, and nothing in the core refuses one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Core {
    policy: Policy,
    state: State,
    last: Option<Incarnation>,
    streak: u32,
    ended: Option<Ended>,
}

impl Core {
    /// An idle core under `policy`. `last` is the last incarnation its caller knows it assigned to the volume in
    /// this boot, and `None` for a caller that holds none, a supervisor that just started among them.
    pub const fn new(policy: Policy, last: Option<Incarnation>) -> Self {
        Self {
            policy,
            state: State::Idle,
            last,
            streak: 0,
            ended: None,
        }
    }

    pub const fn state(&self) -> &State {
        &self.state
    }

    /// The last incarnation the core assigned, or the one it was built with.
    pub const fn last(&self) -> Option<Incarnation> {
        self.last
    }

    /// The count of consecutive incarnations that ended without publishing `Serving`.
    pub const fn streak(&self) -> u32 {
        self.streak
    }

    /// The exit label of the last end that started a backoff, and `None` before any such end and behind a death
    /// by signal. The end that answers a start the caller could not carry out carries the label that start
    /// carried, so that label stands behind it.
    pub const fn ended(&self) -> Option<Ended> {
        self.ended
    }

    /// Whether `event` is in place in the core's state: whether the transition table lists for the pair an arm
    /// other than the one that keeps the state. A step of an event that is out of place changes nothing.
    const fn takes(&self, event: &Event) -> bool {
        !matches!(TABLE[self.state.row()][event.column()], Arm::Keep)
    }

    /// Takes one event and returns what the caller does for it. The arm is the one the transition table lists
    /// for the state and the event (TABLE).
    #[must_use = "the output is the only word of what the caller is to do"]
    pub fn step(&mut self, event: Event) -> Option<Output> {
        match (TABLE[self.state.row()][event.column()], event) {
            (Arm::Start, Event::Tick { now_us }) => self.start(now_us),
            (Arm::Note, Event::Status { incarnation, phase }) => {
                self.note(incarnation, phase);
                None
            }
            (
                Arm::End,
                Event::End {
                    now_us,
                    label,
                    unpublished,
                },
            ) => self.end(now_us, label, unpublished),
            (
                Arm::Settle,
                Event::Published {
                    incarnation,
                    accepted,
                },
            ) => self.settle(incarnation, accepted),
            (Arm::Forward, _) => {
                self.state = State::Stopping;
                Some(Output::Forward)
            }
            (Arm::Quit, _) => {
                self.state = State::Stopped;
                Some(Output::Exit)
            }
            // `Keep`, and an arm beside an event it does not read, which the table's placement check excludes.
            (Arm::Keep | Arm::Start | Arm::Note | Arm::End | Arm::Settle, _) => None,
        }
    }

    /// Starts the next incarnation on the first tick of an idle core and on a tick at or past a backoff's end
    /// (BACKOFF-FIRST), numbered [`Incarnation::next`] of the last one and the tick (NEXT-INCARNATION). An earlier
    /// tick answers with the backoff's end again. A tick for which [`Incarnation::next`] assigns nothing, a
    /// reading of zero with no last incarnation or a last incarnation of `u64::MAX`, starts nothing.
    fn start(&mut self, now_us: u64) -> Option<Output> {
        match self.state {
            State::Idle => {}
            State::Backoff {
                until_us: Some(until_us),
            } if now_us >= until_us => {}
            State::Backoff { until_us } => return until_us.map(|at_us| Output::Wake { at_us }),
            // The table's placement check keeps this arm out of these states' rows.
            State::Running { .. }
            | State::HandingOver { .. }
            | State::Stopping
            | State::Stopped => return None,
        }
        let incarnation = Incarnation::next(self.last, now_us)?;
        self.last = Some(incarnation);
        self.state = State::Running {
            incarnation,
            started_us: now_us,
            served: false,
        };
        Some(Output::Start {
            incarnation,
            ended: self.ended,
        })
    }

    /// Notes that the running incarnation published `Serving`. A status of any other incarnation is a late one
    /// (STALE-DROPPED).
    fn note(&mut self, incarnation: Incarnation, phase: Phase) {
        if let State::Running {
            incarnation: running,
            served,
            ..
        } = &mut self.state
            && *running == incarnation
        {
            *served |= match phase {
                Phase::Serving => true,
                Phase::Starting
                | Phase::Recovering
                | Phase::Held
                | Phase::Standby
                | Phase::Withdrawn
                | Phase::Closing
                | Phase::Parked => false,
            };
        }
    }

    /// Ends the running incarnation: records its exit label, resets the streak behind an incarnation that
    /// published `Serving` and counts any other, and sets the backoff's end from the end's time, or from the
    /// tick that started the incarnation where the end reads earlier (EVERY-END-RESTARTS, BACKOFF-FIRST). A final
    /// status the child returned unpublished gets its first publish try (HAND-OVER-FIRST); one that carries
    /// another incarnation is not handed over (STALE-DROPPED).
    fn end(
        &mut self,
        now_us: u64,
        label: Option<Ended>,
        unpublished: Option<Incarnation>,
    ) -> Option<Output> {
        let State::Running {
            incarnation,
            started_us,
            served,
        } = self.state
        else {
            // The table's placement check keeps this arm in the row of a running incarnation.
            return None;
        };
        self.streak = if served {
            0
        } else {
            self.streak.saturating_add(1)
        };
        self.ended = label;
        let until_us = now_us
            .max(started_us)
            .checked_add(self.policy.backoff_us(self.streak));
        if unpublished != Some(incarnation) {
            return self.back_off(until_us);
        }
        self.state = State::HandingOver {
            incarnation,
            // A policy holds one publish try or more (`PolicyError::NoTry`), and this output is the first.
            tries_left: self.policy.terms.tries - 1,
            until_us,
        };
        Some(Output::Publish { incarnation })
    }

    /// Closes the hand-over on an accepted try and on the last refused one, and asks for the next try
    /// otherwise (HAND-OVER-FIRST). An answer that names another incarnation than the pending status's is not
    /// this hand-over's (STALE-DROPPED).
    fn settle(&mut self, incarnation: Incarnation, accepted: bool) -> Option<Output> {
        let State::HandingOver {
            incarnation: pending,
            tries_left,
            until_us,
        } = &mut self.state
        else {
            // The table's placement check keeps this arm in the row of a hand-over.
            return None;
        };
        if *pending != incarnation {
            return None;
        }
        if !accepted && *tries_left > 0 {
            *tries_left -= 1;
            return Some(Output::Publish { incarnation });
        }
        let until_us = *until_us;
        self.back_off(until_us)
    }

    /// Enters the backoff that ends at `until_us` and asks for the tick that ends it.
    fn back_off(&mut self, until_us: Option<u64>) -> Option<Output> {
        self.state = State::Backoff { until_us };
        until_us.map(|at_us| Output::Wake { at_us })
    }
}

#[cfg(test)]
#[path = "supervise_grace_tests.rs"]
mod grace_tests;
#[cfg(test)]
#[path = "supervise_keeper_tests.rs"]
mod keeper_tests;
#[cfg(test)]
#[path = "supervise_sequence_tests.rs"]
mod sequence_tests;
#[cfg(test)]
#[path = "supervise_table_tests.rs"]
mod table_tests;
