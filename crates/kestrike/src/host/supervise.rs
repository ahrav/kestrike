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
//!   [`Unpublished::end`] with the incarnation that start carried and the clock's reading the caller takes once
//!   it has read that end. The core takes an end only where it names the child its state holds: an end that
//!   names another incarnation, the end of an earlier child sent again behind the next start among them,
//!   changes nothing. That the child an end names has ended is the caller's word: a caller reads each end from
//!   that child's own descriptor. A start the caller could not carry out is answered with the end of that
//!   start's incarnation at that time, under the label that start carried and with no status, so the volume's
//!   last exit label stands for the start behind it.
//! - [`Event::Published`] with the cell's answer to each [`Output::Publish`], once and ahead of any event but a
//!   stop request. An answer names its hand-over by the incarnation and not the try within it, so a second answer
//!   to one try is read as the answer to the next. The keeper hands a status out for every publish of the core it
//!   gives each end to; a publish whose status [`Unpublished::status`] does not hand out is answered as a refused
//!   try.
//! - [`Event::Stop`] when it is asked to stop.
//!
//! The core is total: an event that is out of place in a state changes nothing and has no output.
//!
//! The core reads two facts of a status: its incarnation and whether it shows a served tenure
//! ([`Status::served`]). [`Unpublished`] is
//! where a caller holds one: it gives each end to the core, keeps the final status the ended child returned
//! unpublished where the end names the child the core's state holds, and hands the status out for an
//! [`Output::Publish`] that names the same incarnation and for no other. Every value of the protocol is then a
//! few words that a step copies: the core allocates nothing.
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
//! - BACKOFF-FIRST: each restart follows a backoff: zero after a planned end of a child that ran
//!   [`ROLL_LEAST_US`] or longer, where the tick at that end's reading starts the next incarnation, and at least
//!   [`Terms::backoff_us`], which a policy holds above zero, after any other end. The backoff counts from the
//!   reading the child's end carries, or from the tick that started the child
//!   where that reading is earlier; the core corrects no other reading. No count of ends stops
//!   the restarts: the tick at a backoff's end starts the next incarnation. The clock's range does stop them: a
//!   backoff whose end lies past `u64::MAX` never ends, and [`Incarnation::next`] assigns nothing after
//!   `u64::MAX`. `Core::end` sets the streak to zero for a planned end, for the end of an incarnation that published a
//!   status for which [`Status::served`] holds, or when `held` is true.
//! - HAND-OVER-FIRST: the unpublished final status of an ended incarnation is tried at most [`Terms::tries`]
//!   times, and the tries end, published or abandoned, before the next start.
//! - STOP-IS-FINAL: after a stop request the core starts nothing. It forwards the request to a running child and
//!   exits at that child's end, with no publish try of the final status that child returned, or exits at once
//!   when no child runs, abandoning a pending hand-over. The caller that takes the exit ends the holder of the
//!   volume's status cell, so no status waits for a reader.
//! - EVERY-END-RESTARTS: the end of the running child starts a backoff, whatever its exit label: a stop the
//!   child took by itself, a held end, a planned end, a fault and a death by signal alike. Only a stop request
//!   ends the core.
//! - STALE-DROPPED: a status of an incarnation other than the running one changes nothing, and neither does an
//!   end that names another incarnation than the child the state holds, running or stopping; an unpublished
//!   final status of another incarnation than the ended one is not handed over, and an answer to a publish try
//!   that is not pending is ignored. The incarnation is the token that tells a late event.
//! - GRACE-SUM: a [`Policy`] exists only for terms whose run-behind bound, cap and start bound sum to at most
//!   [`RESTART_GRACE_US`], or beside a [`Wait`] that names the wait past the grace and its effect (HOST-HEALTH of
//!   [`super::agent`]). The sum bounds the host agent's count of silence across one restart, which HOST-HEALTH
//!   takes from receipt to receipt: from the agent's last receipt, at or before the child's end, of a status of
//!   the ended incarnation that renewed the agent's silence clock, to the agent's receipt of the successor's
//!   first status. The run-behind bound
//!   covers the time from the earlier receipt to the child's end, the backoff the time from the end to the tick
//!   that the [`Output::Start`] answers, and the start bound the time from that tick's reading, which the core
//!   keeps as the child's start, to the later receipt, the caller's launch of the child included. A status the
//!   child published that was replaced untaken in the cell, or that the agent dropped, moves no receipt, so
//!   the run-behind bound counts from the last status that renewed the agent's silence clock. A second
//!   `Starting` status of an incarnation, such as the final status of an early end, keeps the silence clock of
//!   the first. A status of the ended incarnation that the agent receives after the end and that renews the
//!   agent's silence clock starts the agent's count again
//!   at that receipt, which shortens the silence the agent reads from then on and leaves the bound's interval
//!   as it was. The final status of a hold on a `collided` or `metadata-failed` load latches at the agent and
//!   leaves the agent's count as it stood. The run-behind bound covers ends whose silence the agent counts. The
//!   agent exempts a `Parked`
//!   or `Closing` row only while its receipt is fresh, and reads a held end as a hold.
//!   The sum holds for one restart: a
//!   successor that the caller starts and that reaches its first status, behind an end the caller read as the
//!   child ended, a hand-over it closed inside the backoff and a tick at the wake. The core starts at the first
//!   tick at or past the backoff's end and behind the hand-over's close, while [`Incarnation::next`] assigns
//!   an incarnation, so an end read late, a hand-over that outlasts the backoff and a late tick add their
//!   time, which the caller bounds, and each start that reaches no status adds its own run and one more
//!   backoff.

use super::agent::RESTART_GRACE_US;
use super::link::{Incarnation, Status};
use super::plan::ROLL_LEAST_US;
use super::time_namespace;
use crate::failover::report::Ended;

/// A first backoff of 1 s.
pub const BACKOFF_US: u64 = 1_000_000;
/// A backoff cap of 8 s.
pub const BACKOFF_CAP_US: u64 = 8_000_000;
/// Three publish tries a hand-over.
pub const PUBLISH_TRIES: u32 = 3;

/// The environment name under which a launch gives its child the start's `spaced` bit.
pub const SPACED_NAME: &str = "KESTRIKE_OWNER_SPACED";

/// `launch` encodes `spaced` as `"1"` for `true` and `"0"` for `false`.
pub(crate) const SPACED_WORDS: [&str; 2] = ["1", "0"];

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Faulted(bool);

impl Faulted {
    pub const LATCHED: Self = Self(true);

    #[must_use]
    pub fn behind(
        self,
        (label, planned): (Option<Ended>, bool),
        served: bool,
        keeps: bool,
    ) -> Self {
        Self(label == Some(Ended::Rerun) && !planned && served || self.0 && keeps)
    }

    pub fn shown(self, label: Option<Ended>) -> Option<Ended> {
        match label {
            None | Some(Ended::Rerun) if self.0 => Some(Ended::Fault),
            label => label,
        }
    }
}

pub fn spaced_of(word: Option<&std::ffi::OsStr>) -> bool {
    word.is_some_and(|word| word == SPACED_WORDS[0])
}

/// The values a [`Policy`] is built from. Every time is in microseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Terms {
    /// The backoff for a streak of zero or one ([`Policy::backoff_us`]).
    pub backoff_us: u64,
    /// The longest backoff.
    pub cap_us: u64,
    /// The longest time, over each end whose silence the agent counts, from the agent's last receipt at or
    /// before the end of a status of the ended incarnation that renewed the agent's silence clock to that end.
    /// The agent reads a held end as a hold. Only statuses that renew the agent's silence clock qualify as
    /// receipts (GRACE-SUM).
    pub run_behind_us: u64,
    /// The longest time from the reading of the tick that an [`Output::Start`] answers to the host agent's
    /// receipt of that incarnation's first status, the caller's launch of the child included.
    pub start_us: u64,
    /// The publish tries of one hand-over.
    pub tries: u32,
}

impl Terms {
    /// The longest time from the host agent's last receipt, at or before an ended incarnation's end, of a status
    /// of that incarnation that renewed the agent's silence clock to the agent's receipt of the successor's
    /// first status, for one restart behind an end inside
    /// the run-behind bound and under the caller's conditions that GRACE-SUM states: the run-behind bound, the
    /// cap and the start bound together, and `None` where the sum passes `u64::MAX`.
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

    /// The backoff after the end that leaves the streak at `streak`: the first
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
        /// True when the running incarnation has published a status for which [`Status::served`] holds.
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
        /// the clock ends. A planned end incurs the first backoff only if the child ran for less than
        /// [`ROLL_LEAST_US`].
        until_us: Option<u64>,
    },
    /// A stop was requested while `incarnation` runs, and was forwarded to it.
    Stopping { incarnation: Incarnation },
    /// The supervision is over.
    Stopped,
}

impl State {
    /// The incarnation of the child the state holds: the running one, and the one a stop request was forwarded
    /// to. An end is in place exactly where it names this incarnation.
    const fn child(&self) -> Option<Incarnation> {
        match *self {
            Self::Running { incarnation, .. } | Self::Stopping { incarnation } => Some(incarnation),
            Self::Idle | Self::HandingOver { .. } | Self::Backoff { .. } | Self::Stopped => None,
        }
    }

    /// The state's row of [`TABLE`].
    const fn row(&self) -> usize {
        match self {
            Self::Idle => IDLE,
            Self::Running { .. } => RUNNING,
            Self::HandingOver { .. } => HANDING_OVER,
            Self::Backoff { .. } => BACKOFF,
            Self::Stopping { .. } => STOPPING,
            Self::Stopped => STOPPED,
        }
    }
}

/// What the caller tells the core.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// The caller's clock reads `now_us`.
    Tick { now_us: u64 },
    /// The child published a status of `incarnation`, and `served` is [`Status::served`] of that status.
    /// [`Event::status`] constructs the `Status` event.
    Status {
        incarnation: Incarnation,
        served: bool,
    },
    /// The child started as `incarnation` ended, and the caller's clock read `now_us` once it had read that
    /// end; [`Unpublished::end`] builds it.
    End {
        /// The incarnation the ended child's [`Output::Start`] carried.
        incarnation: Incarnation,
        now_us: u64,
        /// The label of the child's exit, and `None` for a death by signal. An end that answers a start the
        /// caller could not carry out carries the label that start carried.
        label: Option<Ended>,
        /// A planned end resets the streak even when the incarnation has yet to publish `Serving`.
        planned: bool,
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
            served: status.served(),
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
    /// Start an incarnation numbered `incarnation`. `ended` is for that incarnation to report as
    /// [`Status::ended`] in the statuses it publishes while it runs. Its final status is what its last turn
    /// left: a held status, the status of an end ahead of serving (EARLY-END in [`recover`](mod@super::recover)) or
    /// one that [`Status::parked`] builds, each of which carries the label of the exit it was handed over under,
    /// or an ordinary sample of a serving tenure such as a `Serving` or a `Withdrawn` one, whose `ended` is still
    /// the label this start carried. A final status that a bring-up handed over keeps its label where the
    /// custody's release behind the hand-over unwinds and ends the child `Rerun(Unwound)` (`Announce::ended` in
    /// `incarnation`). The keeper hands each over unchanged, and the label of the child's exit is the
    /// one its end carries.
    Start {
        incarnation: Incarnation,
        /// Behind a start the caller could not carry out, which it answers with an end under the label that
        /// start carried, it is that label again.
        ended: Option<Ended>,
        unsettled: bool,
    },
    /// Make one try to publish into the volume's cell the final status that the child of `incarnation` returned
    /// unpublished, which [`Unpublished::status`] hands out, and answer with [`Event::Published`].
    Publish { incarnation: Incarnation },
    /// Send [`Event::Tick`] once the clock reads `at_us`, the end of the backoff ([`State::Backoff`]). A wake
    /// answers the end that starts a backoff, the close of a hand-over and a tick short of the backoff's end,
    /// each with that time; a backoff whose end passes `u64::MAX` has none. The time counts from the reading
    /// the child's end carried, or from the tick that started the child where that reading is earlier. The
    /// tick is due at once where `at_us` is not ahead of the caller's clock: behind an end the caller gave at
    /// least the backoff later than the reading or the tick that time counts from, and behind a hand-over that
    /// closed at or past the backoff's end.
    Wake { at_us: u64 },
    /// Forward the stop request to the running child.
    Forward,
    /// Exit: the volume's supervision is over.
    Exit,
}

/// The final status the last ended child returned unpublished, kept for the core's caller. A caller gives each
/// end of a child to its core through [`Unpublished::end`] and takes the status of each [`Output::Publish`] from
/// [`Unpublished::status`], so the rule that a publish try carries the status of the incarnation its output
/// names, and no other, has one body for every caller. One keeper serves one core, and so one volume: it tells
/// ends apart by their incarnation alone, as its core does, so the end of another volume's child must not reach
/// it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Unpublished(Option<Box<Status>>);

impl Unpublished {
    /// A keeper that holds no status.
    pub const fn new() -> Self {
        Self(None)
    }

    /// Gives `core` the end, at `now_us` under `label`, of the child it started as `incarnation`, and returns
    /// the core's answer. Where the end names the child the core's state holds, the keeper takes the final
    /// status the child returned unpublished, or none, in place of the one it held. Any other end changes
    /// nothing: the core keeps its state, the keeper keeps the status it held, which a pending hand-over still
    /// publishes, and the status given with that end is dropped.
    #[must_use = "the output is the only word of what the caller is to do"]
    pub fn end(
        &mut self,
        core: &mut Core,
        incarnation: Incarnation,
        now_us: u64,
        label: Option<Ended>,
        unpublished: Option<Box<Status>>,
    ) -> Option<Output> {
        self.give(core, incarnation, now_us, (label, false), unpublished)
    }

    /// Gives `core` an end as [`Unpublished::end`] does and marks it planned.
    #[must_use = "the output is the only word of what the caller is to do"]
    pub fn planned_end(
        &mut self,
        core: &mut Core,
        incarnation: Incarnation,
        now_us: u64,
        label: Option<Ended>,
        unpublished: Option<Box<Status>>,
    ) -> Option<Output> {
        self.give(core, incarnation, now_us, (label, true), unpublished)
    }

    fn give(
        &mut self,
        core: &mut Core,
        incarnation: Incarnation,
        now_us: u64,
        (label, planned): (Option<Ended>, bool),
        unpublished: Option<Box<Status>>,
    ) -> Option<Output> {
        let event = Event::End {
            incarnation,
            now_us,
            label,
            planned,
            unpublished: unpublished.as_deref().map(|status| status.incarnation),
        };
        if core.state.child() == Some(incarnation) {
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
    /// Nothing: the state stands and no output follows. An event of a kind its state has no use for lands
    /// here.
    Keep,
    /// A tick with no incarnation running: start the next one once it is due.
    Start,
    /// Record a status from the running incarnation when [`Status::served`] holds for that status.
    Note,
    /// An end while the state holds a child. The end that names that child takes the exit behind a forwarded
    /// stop request, and otherwise the hand-over of its final status or the backoff. A planned end uses the
    /// first backoff only if the child ran for less than [`ROLL_LEAST_US`], and an end that names
    /// another incarnation changes nothing.
    End,
    /// The answer to a publish try: close the hand-over, or try again.
    Settle,
    /// A stop request while an incarnation runs: forward it.
    Forward,
    /// A stop request while no child runs: exit.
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
        [Keep,  Keep, End,  Keep,   Keep],    // Stopping
        [Keep,  Keep, Keep, Keep,   Keep],    // Stopped
    ]
};

// Each arm stands only in the column of the event it reads and in the rows of the states it acts in: a start
// where no child runs and no hand-over is pending, an end where the state holds a child, a forwarded stop where
// one runs, and the exit a stop request asks for where none does. So the branch an arm keeps for any other state
// or event is never taken.
const _: () = {
    let mut row = 0;
    while row < STATES {
        let mut column = 0;
        while column < EVENTS {
            assert!(match TABLE[row][column] {
                Arm::Keep => true,
                Arm::Start => column == TICK && (row == IDLE || row == BACKOFF),
                Arm::Note => column == STATUS && row == RUNNING,
                Arm::End => column == END && (row == RUNNING || row == STOPPING),
                Arm::Settle => column == PUBLISHED && row == HANDING_OVER,
                Arm::Forward => column == STOP && row == RUNNING,
                Arm::Quit =>
                    column == STOP && (row == IDLE || row == HANDING_OVER || row == BACKOFF),
            });
            column += 1;
        }
        row += 1;
    }
};

/// The supervision of one volume's owner incarnations: the state, and beside it the last incarnation the core
/// assigned, the streak ([`Core::streak`]), and the exit label
/// of the last end. One core serves one volume: it tells statuses and ends apart by their incarnation alone, so
/// a status or an end of another volume's child must not reach it: one that names the incarnation of this
/// volume's child is taken for that child's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Core {
    policy: Policy,
    state: State,
    last: Option<Incarnation>,
    streak: u32,
    ended: Option<Ended>,
    carry: Carry,
}

/// `Core` sets `Start::unsettled` to `true` for `Takeover` and `Unknown`, and to `false` for `Settled`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Carry {
    Settled,
    Takeover,
    Unknown,
}

impl Core {
    /// An idle core under `policy`. `last` is the last incarnation its caller knows it assigned to the volume in
    /// this boot, and `None` for a caller that holds none, a supervisor that just started among them.
    pub fn new(
        policy: Policy,
        last: Option<Incarnation>,
        time: &time_namespace::Source<'_>,
    ) -> Result<Self, time_namespace::Refused> {
        time_namespace::check(time)?;
        Ok(Self {
            policy,
            state: State::Idle,
            last,
            streak: 0,
            ended: None,
            carry: Carry::Unknown,
        })
    }

    pub const fn carry(&self) -> Carry {
        self.carry
    }

    pub const fn state(&self) -> &State {
        &self.state
    }

    /// The last incarnation the core assigned, or the one it was built with.
    pub const fn last(&self) -> Option<Incarnation> {
        self.last
    }

    pub const fn streak(&self) -> u32 {
        self.streak
    }

    /// The end that answers a start the caller could not carry out carries the label that start
    /// carried, so that label stands behind it.
    pub const fn ended(&self) -> Option<Ended> {
        self.ended
    }

    /// `spaced` returns `true` for the first start. For later starts, `now_us` must exceed the last incarnation
    /// by at least [`ROLL_LEAST_US`]. Call `spaced` before `step(Event::Tick { now_us })` to compare against the
    /// previous incarnation; a start updates `self.last`.
    pub fn spaced(&self, now_us: u64) -> bool {
        (self.last).is_none_or(|last| now_us.saturating_sub(last.get()) >= ROLL_LEAST_US)
    }

    /// Takes one event and returns what the caller does for it. The arm is the one the transition table lists
    /// for the state and the event (TABLE).
    #[must_use = "the output is the only word of what the caller is to do"]
    pub fn step(&mut self, event: Event) -> Option<Output> {
        match (TABLE[self.state.row()][event.column()], event) {
            (Arm::Start, Event::Tick { now_us }) => self.start(now_us),
            (
                Arm::Note,
                Event::Status {
                    incarnation,
                    served,
                },
            ) => {
                self.note(incarnation, served);
                None
            }
            (
                Arm::End,
                Event::End {
                    incarnation,
                    now_us,
                    label,
                    planned,
                    unpublished,
                },
            ) => self.end(incarnation, now_us, (label, planned), unpublished),
            (
                Arm::Settle,
                Event::Published {
                    incarnation,
                    accepted,
                },
            ) => self.settle(incarnation, accepted),
            (Arm::Forward, _) => self.forward(),
            (Arm::Quit, _) => self.exit(),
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
            | State::Stopping { .. }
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
            unsettled: self.carry != Carry::Settled,
        })
    }

    /// Notes that the running incarnation published a status of a served tenure. The handler drops statuses from
    /// other incarnations as late (STALE-DROPPED).
    fn note(&mut self, incarnation: Incarnation, served: bool) {
        if let State::Running {
            incarnation: running,
            served: noted,
            ..
        } = &mut self.state
            && *running == incarnation
        {
            *noted |= served;
            if served {
                self.carry = Carry::Settled;
            }
        }
    }

    /// Ends the child the state holds, where the end names it; an end that names another incarnation is a late
    /// one (STALE-DROPPED). Behind a forwarded stop request the core exits (STOP-IS-FINAL). Otherwise it records the
    /// exit label and sets the backoff's end from the end's time, or from the tick that started the incarnation where the
    /// end reads earlier (EVERY-END-RESTARTS, BACKOFF-FIRST). A final status the child returned unpublished gets
    /// its first publish try (HAND-OVER-FIRST); one that carries another incarnation is not handed over
    /// (STALE-DROPPED).
    fn end(
        &mut self,
        incarnation: Incarnation,
        now_us: u64,
        (label, planned): (Option<Ended>, bool),
        unpublished: Option<Incarnation>,
    ) -> Option<Output> {
        if self.state.child() != Some(incarnation) {
            return None;
        }
        let (started_us, served) = match self.state {
            State::Running {
                started_us, served, ..
            } => (started_us, served),
            State::Stopping { .. } => return self.exit(),
            // No other state holds a child for an end to name.
            State::Idle | State::HandingOver { .. } | State::Backoff { .. } | State::Stopped => {
                return None;
            }
        };
        let ran_us = now_us.saturating_sub(started_us);
        let held = ran_us > RESTART_GRACE_US;
        let moved = label == Some(Ended::RoleChanged) && self.ended != Some(Ended::RoleChanged);
        self.streak = if served || planned || held {
            0
        } else if moved {
            self.streak
        } else {
            self.streak.saturating_add(1)
        };
        self.carry = match (label, self.carry) {
            (Some(Ended::RoleChanged), _) => Carry::Settled,
            (Some(Ended::Takeover), _) => Carry::Takeover,
            (None | Some(Ended::Rerun), Carry::Settled) if !served => Carry::Unknown,
            (_, carry) => carry,
        };
        self.ended = match (self.carry, label) {
            (Carry::Takeover, None | Some(Ended::Rerun)) => Some(Ended::Takeover),
            _ => label,
        };
        let backoff_us = if planned && ran_us >= ROLL_LEAST_US {
            0
        } else {
            self.policy.backoff_us(self.streak)
        };
        let until_us = now_us.max(started_us).checked_add(backoff_us);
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

    /// Ends the supervision: the exit a stop request asks for, at once where no child runs and at the end of the
    /// child it was forwarded to (STOP-IS-FINAL).
    fn exit(&mut self) -> Option<Output> {
        self.state = State::Stopped;
        Some(Output::Exit)
    }

    /// Forwards a stop request to the running incarnation, whose end the core then waits for (STOP-IS-FINAL).
    fn forward(&mut self) -> Option<Output> {
        let State::Running { incarnation, .. } = self.state else {
            // The table's placement check keeps this arm in the row of a running incarnation.
            return None;
        };
        self.state = State::Stopping { incarnation };
        Some(Output::Forward)
    }
}

#[cfg(test)]
#[path = "supervise_grace_tests.rs"]
mod grace_tests;
#[cfg(test)]
#[path = "supervise_keeper_tests.rs"]
mod keeper_tests;
#[cfg(test)]
#[path = "supervise_planned_tests.rs"]
mod planned_tests;
#[cfg(test)]
#[path = "supervise_sequence_tests.rs"]
mod sequence_tests;
#[cfg(test)]
#[path = "supervise_table_tests.rs"]
mod table_tests;
