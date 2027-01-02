//! The supervisor core's transition table, cell by cell: every pair of state and event steps a stated core to a
//! stated core with a stated output, and each row names the arm [`TABLE`] lists for its pair. Beside the table
//! stand the scripted cases of rules 3, 5 and 6 under the judge of [`rules`], and the planted cores the controls
//! of every supervisor case step.

use super::{
    Arm, BACKOFF_CAP_US, BACKOFF_US, Carry, Core, EVENTS, Event, Output, PUBLISH_TRIES, Policy,
    STATES, State, TABLE, Terms,
};
use crate::failover::records::VolumeId;
use crate::failover::report::{Ended, Phase};
use crate::host::link::{Incarnation, Status};
use crate::host::supervise_rules::{self as rules, Judge, LABELS, PHASES};
use crate::host::time_namespace::{PROC_TIME_INIT_INO, Refused, Source};
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration};

/// One second.
pub(super) const S: u64 = 1_000_000;

/// The policy of the cases: the working values, under terms whose sum stands at the restart grace.
pub(super) fn policy() -> Policy {
    let terms = Terms {
        backoff_us: BACKOFF_US,
        cap_us: BACKOFF_CAP_US,
        run_behind_us: 12 * S,
        start_us: 40 * S,
        tries: PUBLISH_TRIES,
    };
    Policy::new(terms, None).unwrap()
}

pub(super) fn inc(value: u64) -> Incarnation {
    Incarnation::new(value).unwrap()
}

/// A defect a control plants in the core.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Plant {
    /// Starts the next incarnation at once on a child's end.
    NoBackoff,
    /// Starts an incarnation on a tick while one runs.
    SecondChild,
    /// Gives a restart the last incarnation again.
    SameIncarnation,
    /// Starts an incarnation on a tick with a hand-over pending.
    OverHandOver,
    /// Sends the status out again behind the last refused try, where the core abandons the hand-over.
    Unbounded,
    /// Drops a stop request that arrives in a backoff.
    DeafInBackoff,
    /// Exits when a child ends with the label of a stop.
    QuitsOnStoppedEnd,
    /// Idles with no backoff behind a death by signal.
    IdleAfterSignal,
    /// Keeps the backoff at its first value however many incarnations end without `Serving`.
    FlatBackoff,
    /// Takes an end that names another incarnation for the end of the child the state holds.
    AnyEnd,
    /// Steps under the working terms whatever terms its policy holds.
    WorkingTerms,
    DropsTakeover,
    HidesHold,
    /// Every planned end gets zero backoff.
    EveryPlannedAtOnce,
}

/// A core as a case steps it: sound, or with one planted defect.
pub(super) struct Subject {
    pub(super) core: Core,
    pub(super) plant: Option<Plant>,
}

impl Subject {
    /// Steps the core, or does what the plant does in the core's place for the pair the plant names. A plant of
    /// a child's end acts on the end that names the running child alone, so an end of another incarnation meets
    /// the core as it is; `AnyEnd` is the plant that reads no incarnation, and `WorkingTerms` steps every pair
    /// under the working policy.
    pub(super) fn step(&mut self, event: Event) -> Option<Output> {
        let own = matches!(
            (self.core.state, event),
            (State::Running { incarnation: running, .. }, Event::End { incarnation, .. })
                if running == incarnation
        );
        match (self.plant, self.core.state, event) {
            (Some(Plant::NoBackoff), _, Event::End { now_us, .. }) if own => {
                let _ = self.core.step(event);
                self.core.state = State::Idle;
                self.core.step(Event::Tick { now_us })
            }
            (Some(Plant::SecondChild), State::Running { .. }, Event::Tick { .. })
            | (Some(Plant::OverHandOver), State::HandingOver { .. }, Event::Tick { .. }) => {
                self.core.state = State::Idle;
                self.core.step(event)
            }
            (Some(Plant::SameIncarnation), State::Backoff { .. }, Event::Tick { now_us }) => {
                let last = self.core.last;
                let output = self.core.step(event);
                let (
                    Some(Output::Start {
                        ended, unsettled, ..
                    }),
                    Some(incarnation),
                ) = (output, last)
                else {
                    return output;
                };
                self.core.last = last;
                self.core.state = State::Running {
                    incarnation,
                    started_us: now_us,
                    served: false,
                };
                Some(Output::Start {
                    incarnation,
                    ended,
                    unsettled,
                })
            }
            (
                Some(Plant::Unbounded),
                State::HandingOver {
                    incarnation: pending,
                    tries_left: 0,
                    ..
                },
                Event::Published {
                    incarnation,
                    accepted: false,
                },
            ) if pending == incarnation => Some(Output::Publish { incarnation }),
            (Some(Plant::DeafInBackoff), State::Backoff { .. }, Event::Stop) => None,
            (
                Some(Plant::QuitsOnStoppedEnd),
                _,
                Event::End {
                    label: Some(Ended::Stopped),
                    ..
                },
            ) if own => {
                self.core.state = State::Stopped;
                Some(Output::Exit)
            }
            (Some(Plant::IdleAfterSignal), _, Event::End { label: None, .. }) if own => {
                self.core.state = State::Idle;
                None
            }
            (Some(Plant::DropsTakeover), _, Event::End { label, .. })
                if own && self.core.carry == Carry::Takeover =>
            {
                let output = self.core.step(event);
                if label != Some(Ended::Takeover) {
                    (self.core.carry, self.core.ended) = (Carry::Unknown, label);
                }
                output
            }
            (
                Some(Plant::HidesHold),
                _,
                Event::End {
                    label: Some(Ended::Held),
                    ..
                },
            ) if own && self.core.carry == Carry::Takeover => {
                let output = self.core.step(event);
                self.core.ended = Some(Ended::Takeover);
                output
            }
            (Some(Plant::FlatBackoff), _, Event::End { .. }) if own => {
                self.core.streak = 0;
                self.core.step(event)
            }
            (
                Some(Plant::EveryPlannedAtOnce),
                State::Running { started_us, .. },
                Event::End {
                    now_us,
                    planned: true,
                    ..
                },
            ) if own => {
                let output = self.core.step(event);
                let planted = Some(now_us.max(started_us));
                match &mut self.core.state {
                    State::Backoff { until_us } => {
                        *until_us = planted;
                        planted.map(|at_us| Output::Wake { at_us })
                    }
                    State::HandingOver { until_us, .. } => {
                        *until_us = planted;
                        output
                    }
                    _ => output,
                }
            }
            (
                Some(Plant::AnyEnd),
                State::Running { incarnation, .. } | State::Stopping { incarnation },
                Event::End {
                    now_us,
                    label,
                    planned,
                    unpublished,
                    ..
                },
            ) => self.core.step(Event::End {
                incarnation,
                now_us,
                label,
                planned,
                unpublished,
            }),
            (Some(Plant::WorkingTerms), ..) => {
                let kept = self.core.policy;
                self.core.policy = policy();
                let output = self.core.step(event);
                self.core.policy = kept;
                output
            }
            _ => self.core.step(event),
        }
    }
}

/// A core, sound or planted, under the judge: every step is judged before its output is returned.
pub(super) struct Run {
    pub(super) subject: Subject,
    judge: Judge,
}

impl Run {
    /// A run from an idle core built behind `last`.
    pub(super) fn new(plant: Option<Plant>, last: Option<Incarnation>) -> Self {
        Self::under(policy(), plant, last)
    }

    /// A run from an idle core of `policy` built behind `last`, under the judge of that policy.
    pub(super) fn under(policy: Policy, plant: Option<Plant>, last: Option<Incarnation>) -> Self {
        let core = Core::new(policy, last, &Source::INITIAL).unwrap();
        Self {
            subject: Subject { core, plant },
            judge: Judge::new(&policy, last),
        }
    }

    /// Steps the core and judges the step.
    ///
    /// # Errors
    ///
    /// The rule the step breaks.
    pub(super) fn step(&mut self, event: Event) -> Result<Option<Output>, &'static str> {
        let output = self.subject.step(event);
        self.judge.judge(event, output)?;
        Ok(output)
    }
}

/// Steps a core built from `last` through `script` under the judge.
///
/// # Errors
///
/// The rule the first judged pair breaks.
pub(super) fn judged(
    plant: Option<Plant>,
    last: Option<Incarnation>,
    script: &[Event],
) -> Result<(), &'static str> {
    let mut run = Run::new(plant, last);
    script
        .iter()
        .try_for_each(|event| run.step(*event).map(drop))
}

/// The text of a failing row that holds none of the six rules.
const CELL: &str = "the cell reads as the table states";

/// One step the table states: `from` takes `event`, becomes `to` and answers `output`.
struct Row {
    name: &'static str,
    /// The rule the row holds, which a core that fails the row is reported under.
    rule: &'static str,
    /// The arm [`TABLE`] lists for the row's state and event.
    arm: Arm,
    from: Core,
    event: Event,
    to: Core,
    output: Option<Output>,
}

/// A core of the cases' policy in `state`, with `last` as its last incarnation.
fn core(state: State, last: u64, streak: u32, ended: Option<Ended>) -> Core {
    Core {
        policy: policy(),
        state,
        last: Incarnation::new(last),
        streak,
        ended,
        carry: Carry::Unknown,
    }
}

fn carrying(core: Core, carry: Carry) -> Core {
    Core { carry, ..core }
}

fn running(served: bool) -> State {
    State::Running {
        incarnation: inc(7),
        started_us: 60 * S,
        served,
    }
}

/// The hand-over of incarnation 7's final status, with `tries_left` tries behind the one out.
fn handing(tries_left: u32, until_us: Option<u64>) -> State {
    State::HandingOver {
        incarnation: inc(7),
        tries_left,
        until_us,
    }
}

/// A stop request forwarded to incarnation 7.
fn stopping() -> State {
    State::Stopping {
        incarnation: inc(7),
    }
}

pub(super) fn tick(now_us: u64) -> Event {
    Event::Tick { now_us }
}

/// The end at `now_us` of the child started as incarnation `of`, which returned the final status of incarnation
/// `unpublished`, if any.
pub(super) fn end(of: u64, now_us: u64, label: Option<Ended>, unpublished: Option<u64>) -> Event {
    Event::End {
        incarnation: inc(of),
        now_us,
        label,
        planned: false,
        unpublished: unpublished.map(inc),
    }
}

pub(super) fn planned_end(of: u64, now_us: u64) -> Event {
    Event::End {
        incarnation: inc(of),
        now_us,
        label: Some(Ended::Rerun),
        planned: true,
        unpublished: None,
    }
}

pub(super) fn published(of: u64, accepted: bool) -> Event {
    Event::Published {
        incarnation: inc(of),
        accepted,
    }
}

fn serving(of: u64) -> Event {
    Event::Status {
        incarnation: inc(of),
        served: true,
    }
}

pub(super) fn start(incarnation: u64, ended: Option<Ended>) -> Option<Output> {
    started(incarnation, ended, true)
}

pub(super) fn started(incarnation: u64, ended: Option<Ended>, unsettled: bool) -> Option<Output> {
    Some(Output::Start {
        incarnation: inc(incarnation),
        ended,
        unsettled,
    })
}

pub(super) fn wake(at_us: u64) -> Option<Output> {
    Some(Output::Wake { at_us })
}

/// A row whose step moves the core.
fn row(
    name: &'static str,
    (rule, arm): (&'static str, Arm),
    (from, event): (Core, Event),
    (to, output): (Core, Option<Output>),
) -> Row {
    Row {
        name,
        rule,
        arm,
        from,
        event,
        to,
        output,
    }
}

/// A row whose step leaves the core as it was.
fn stay(
    name: &'static str,
    (rule, arm): (&'static str, Arm),
    (from, event): (Core, Event),
    output: Option<Output>,
) -> Row {
    row(name, (rule, arm), (from.clone(), event), (from, output))
}

/// The backoff's end in the rows of a hand-over and of a backoff: one second behind an end at 100 s.
const U: u64 = 101 * S;

/// The rows of an idle core and of a running incarnation.
fn early_rows() -> Vec<Row> {
    let held = Some(Ended::Held);
    let begun = |incarnation, started_us| State::Running {
        incarnation: inc(incarnation),
        started_us,
        served: false,
    };
    let idle = || core(State::Idle, 0, 0, None);
    let runs = || core(running(false), 7, 0, None);
    let backoff = |until_us| State::Backoff { until_us };
    let mut rows = vec![
        row(
            "the first tick starts the first incarnation at the clock's reading",
            (rules::INCREASE, Arm::Start),
            (idle(), tick(5 * S)),
            (
                core(begun(5 * S, 5 * S), 5 * S, 0, None),
                start(5 * S, None),
            ),
        ),
        row(
            "a first start behind a last incarnation ahead of the clock takes the one after it",
            (rules::INCREASE, Arm::Start),
            (core(State::Idle, 9 * S, 0, None), tick(5 * S)),
            (
                core(begun(9 * S + 1, 5 * S), 9 * S + 1, 0, None),
                start(9 * S + 1, None),
            ),
        ),
        stay(
            "a reading of zero with no last incarnation starts nothing",
            (rules::INCREASE, Arm::Start),
            (idle(), tick(0)),
            None,
        ),
        stay(
            "a status with no incarnation running is dropped",
            (CELL, Arm::Keep),
            (idle(), serving(7)),
            None,
        ),
        stay(
            "an end with no incarnation running is dropped",
            (CELL, Arm::Keep),
            (idle(), end(7, 5 * S, held, Some(7))),
            None,
        ),
        stay(
            "an answer with no hand-over pending is ignored",
            (CELL, Arm::Keep),
            (idle(), published(7, true)),
            None,
        ),
        row(
            "a stop request with nothing running exits",
            (rules::STOP, Arm::Quit),
            (idle(), Event::Stop),
            (core(State::Stopped, 0, 0, None), Some(Output::Exit)),
        ),
        stay(
            "a tick while an incarnation runs starts nothing",
            (rules::ONE_AT_A_TIME, Arm::Keep),
            (runs(), tick(900 * S)),
            None,
        ),
        row(
            "a Serving status of the running incarnation is noted",
            (CELL, Arm::Note),
            (core(running(false), 7, 3, held), serving(7)),
            (
                carrying(core(running(true), 7, 3, held), Carry::Settled),
                None,
            ),
        ),
        stay(
            "a Serving status of an earlier incarnation is dropped",
            (CELL, Arm::Note),
            (runs(), serving(6)),
            None,
        ),
        stay(
            "a Serving status of a later incarnation is dropped",
            (CELL, Arm::Note),
            (runs(), serving(8)),
            None,
        ),
    ];
    let quiet = Event::Status {
        incarnation: inc(7),
        served: false,
    };
    rows.push(row(
        "a status of the running incarnation that shows no served tenure changes nothing",
        (CELL, Arm::Note),
        (runs(), quiet),
        (carrying(runs(), Carry::Unknown), None),
    ));
    let served = || carrying(core(running(true), 7, 0, None), Carry::Settled);
    rows.push(row(
        "a status that shows no served tenure behind one that shows it leaves the incarnation served",
        (CELL, Arm::Note),
        (served(), quiet),
        (carrying(served(), Carry::Settled), None),
    ));
    // The streak before the end, whether the incarnation served, the streak behind the end and its backoff in
    // seconds.
    let waits = [
        (0, false, 1, 1),
        (1, false, 2, 2),
        (2, false, 3, 4),
        (3, false, 4, 8),
        (4, false, 5, 8),
        (u32::MAX, false, u32::MAX, 8),
        (5, true, 0, 1),
        (0, true, 0, 1),
    ];
    rows.extend(waits.map(|(before, served, after, wait)| {
        let (fault, until_us) = (Some(Ended::Fault), 100 * S + wait * S);
        row(
            "an end backs off the first value, doubled for each end without Serving up to the cap",
            (rules::BACKOFF, Arm::End),
            (
                core(running(served), 7, before, held),
                end(7, 100 * S, fault, None),
            ),
            (
                core(backoff(Some(until_us)), 7, after, fault),
                wake(until_us),
            ),
        )
    }));
    let planned = [(0, false), (3, false), (u32::MAX, false), (5, true)];
    rows.extend(planned.map(|(streak_before, served)| {
        let rerun = Some(Ended::Rerun);
        row(
            "a planned end resets the streak and backs off the first value",
            (rules::BACKOFF, Arm::End),
            (
                core(running(served), 7, streak_before, held),
                planned_end(7, 100 * S),
            ),
            (core(backoff(Some(U)), 7, 0, rerun), wake(U)),
        )
    }));
    let rolls = [50 * S, 50 * S + 1, 0];
    rows.extend(rolls.map(|started_us| {
        let rerun = Some(Ended::Rerun);
        row(
            "a planned end backs off the first value behind a run of 50 s or longer as behind a shorter one",
            (rules::BACKOFF, Arm::End),
            (
                core(begun(7, started_us), 7, 3, held),
                planned_end(7, 100 * S),
            ),
            (core(backoff(Some(U)), 7, 0, rerun), wake(U)),
        )
    }));
    let changed = Some(Ended::RoleChanged);
    let moves = [(0, 1), (1, 1), (3, 4), (u32::MAX, 8)];
    rows.extend(moves.map(|(streak, wait)| {
        let until_us = 100 * S + wait * S;
        let moved = core(backoff(Some(until_us)), 7, streak, changed);
        row(
            "an end that changes the role behind an end under another label leaves the streak as it stood",
            (rules::BACKOFF, Arm::End),
            (
                core(running(false), 7, streak, held),
                end(7, 100 * S, changed, None),
            ),
            (carrying(moved, Carry::Settled), wake(until_us)),
        )
    }));
    rows.extend([
        row(
            "an end that changes the role right behind another such end counts in the streak",
            (rules::BACKOFF, Arm::End),
            (
                core(running(false), 7, 3, changed),
                end(7, 100 * S, changed, None),
            ),
            (
                carrying(core(backoff(Some(108 * S)), 7, 4, changed), Carry::Settled),
                wake(108 * S),
            ),
        ),
        row(
            "the end of a run one microsecond past the restart grace resets the streak",
            (rules::BACKOFF, Arm::End),
            (
                core(begun(7, 40 * S - 1), 7, 3, held),
                end(7, 100 * S, Some(Ended::Fault), None),
            ),
            (core(backoff(Some(U)), 7, 0, Some(Ended::Fault)), wake(U)),
        ),
        row(
            "the end of a run at the restart grace counts in the streak",
            (rules::BACKOFF, Arm::End),
            (
                core(begun(7, 40 * S), 7, 3, held),
                end(7, 100 * S, Some(Ended::Fault), None),
            ),
            (
                core(backoff(Some(108 * S)), 7, 4, Some(Ended::Fault)),
                wake(108 * S),
            ),
        ),
    ]);
    rows.extend(LABELS.map(|label| {
        let streak = u32::from(label != changed);
        row(
            "an end under any exit label, and by a signal, starts a backoff",
            (rules::RESTART, Arm::End),
            (runs(), end(7, 100 * S, label, None)),
            (
                carrying(core(backoff(Some(U)), 7, streak, label), carried(label)),
                wake(U),
            ),
        )
    }));
    rows.extend([
        row(
            "an end with an unpublished final status sends it out for its first try",
            (rules::HAND_OVER, Arm::End),
            (runs(), end(7, 100 * S, held, Some(7))),
            (
                core(handing(PUBLISH_TRIES - 1, Some(U)), 7, 1, held),
                Some(Output::Publish {
                    incarnation: inc(7),
                }),
            ),
        ),
        row(
            "an unpublished final status of an earlier incarnation is not handed over",
            (CELL, Arm::End),
            (runs(), end(7, 100 * S, held, Some(6))),
            (core(backoff(Some(U)), 7, 1, held), wake(U)),
        ),
        row(
            "an unpublished final status of a later incarnation is not handed over",
            (CELL, Arm::End),
            (runs(), end(7, 100 * S, held, Some(8))),
            (core(backoff(Some(U)), 7, 1, held), wake(U)),
        ),
        row(
            "a backoff that ends at the clock's last reading has its wake",
            (rules::BACKOFF, Arm::End),
            (
                core(begun(7, u64::MAX - 2 * S), 7, 0, None),
                end(7, u64::MAX - S, held, None),
            ),
            (core(backoff(Some(u64::MAX)), 7, 1, held), wake(u64::MAX)),
        ),
        row(
            "a backoff whose end passes the clock's last reading never ends",
            (rules::BACKOFF, Arm::End),
            (
                core(begun(7, u64::MAX - 2 * S), 7, 0, None),
                end(7, u64::MAX - S + 1, held, None),
            ),
            (core(backoff(None), 7, 1, held), None),
        ),
        row(
            "an end that reads earlier than its child's start backs off from the start",
            (rules::BACKOFF, Arm::End),
            (core(begun(7, 7), 7, 0, None), end(7, 3, held, None)),
            (core(backoff(Some(7 + S)), 7, 1, held), wake(7 + S)),
        ),
        stay(
            "the end of an earlier incarnation, sent again while the next one runs, is dropped",
            (rules::ONE_AT_A_TIME, Arm::End),
            (runs(), end(6, 100 * S, held, Some(6))),
            None,
        ),
        stay(
            "an end that names a later incarnation than the running one is dropped",
            (rules::ONE_AT_A_TIME, Arm::End),
            (runs(), end(8, 100 * S, held, Some(7))),
            None,
        ),
        stay(
            "an answer while an incarnation runs is ignored",
            (CELL, Arm::Keep),
            (runs(), published(7, true)),
            None,
        ),
        row(
            "a stop request is forwarded to the running incarnation",
            (rules::STOP, Arm::Forward),
            (core(running(true), 7, 2, held), Event::Stop),
            (core(stopping(), 7, 2, held), Some(Output::Forward)),
        ),
    ]);
    rows
}

/// The rows of a hand-over and of a backoff.
fn waiting_rows() -> Vec<Row> {
    let held = Some(Ended::Held);
    let begun = |incarnation, started_us| State::Running {
        incarnation: inc(incarnation),
        started_us,
        served: false,
    };
    let backoff = |until_us| State::Backoff { until_us };
    let hands = || core(handing(2, Some(U)), 7, 1, held);
    let waits = || core(backoff(Some(U)), 7, 1, held);
    let again = Some(Output::Publish {
        incarnation: inc(7),
    });
    let mut rows = vec![
        stay(
            "a tick past the backoff's end starts nothing while the hand-over is pending",
            (rules::HAND_OVER, Arm::Keep),
            (hands(), tick(U + S)),
            None,
        ),
        stay(
            "a status during a hand-over is dropped",
            (CELL, Arm::Keep),
            (hands(), serving(7)),
            None,
        ),
        stay(
            "an end during a hand-over is dropped",
            (CELL, Arm::Keep),
            (hands(), end(7, U, None, Some(7))),
            None,
        ),
        row(
            "an accepted try closes the hand-over into the backoff",
            (rules::HAND_OVER, Arm::Settle),
            (hands(), published(7, true)),
            (waits(), wake(U)),
        ),
        row(
            "a refused try with tries left sends the status out again",
            (rules::TRIES, Arm::Settle),
            (hands(), published(7, false)),
            (core(handing(1, Some(U)), 7, 1, held), again),
        ),
        row(
            "a refused try with one try left sends the status out again and leaves none",
            (rules::EACH_TRY, Arm::Settle),
            (core(handing(1, Some(U)), 7, 1, held), published(7, false)),
            (core(handing(0, Some(U)), 7, 1, held), again),
        ),
        row(
            "the last refused try abandons the hand-over into the backoff",
            (rules::TRIES, Arm::Settle),
            (core(handing(0, Some(U)), 7, 1, held), published(7, false)),
            (waits(), wake(U)),
        ),
        row(
            "a hand-over that closes into an endless backoff has no wake",
            (rules::HAND_OVER, Arm::Settle),
            (core(handing(2, None), 7, 1, held), published(7, true)),
            (core(backoff(None), 7, 1, held), None),
        ),
        row(
            "a stop request abandons a pending hand-over and exits",
            (rules::STOP, Arm::Quit),
            (hands(), Event::Stop),
            (core(State::Stopped, 7, 1, held), Some(Output::Exit)),
        ),
        stay(
            "a tick short of the backoff's end answers with the end again",
            (rules::BACKOFF, Arm::Start),
            (waits(), tick(U - 1)),
            wake(U),
        ),
        row(
            "the tick at the backoff's end starts the next incarnation under the last exit label",
            (rules::BACKOFF, Arm::Start),
            (waits(), tick(U)),
            (core(begun(U, U), U, 1, held), start(U, held)),
        ),
        row(
            "a restart behind a last incarnation ahead of the clock takes the one after it",
            (rules::INCREASE, Arm::Start),
            (core(backoff(Some(U)), U + 100, 1, None), tick(U + 5)),
            (
                core(begun(U + 101, U + 5), U + 101, 1, None),
                start(U + 101, None),
            ),
        ),
        row(
            "no count of ends without Serving stops the restarts",
            (rules::BACKOFF, Arm::Start),
            (core(backoff(Some(U)), 7, u32::MAX, held), tick(U)),
            (core(begun(U, U), U, u32::MAX, held), start(U, held)),
        ),
        stay(
            "an endless backoff starts nothing at the clock's last reading",
            (rules::BACKOFF, Arm::Start),
            (core(backoff(None), 7, 1, held), tick(u64::MAX)),
            None,
        ),
        row(
            "the tick at the clock's last reading ends a backoff that ends there",
            (rules::BACKOFF, Arm::Start),
            (core(backoff(Some(u64::MAX)), 7, 1, held), tick(u64::MAX)),
            (
                core(begun(u64::MAX, u64::MAX), u64::MAX, 1, held),
                start(u64::MAX, held),
            ),
        ),
        stay(
            "a tick one microsecond short of a backoff that ends at the clock's last reading answers with the end",
            (rules::BACKOFF, Arm::Start),
            (
                core(backoff(Some(u64::MAX)), 7, 1, held),
                tick(u64::MAX - 1),
            ),
            wake(u64::MAX),
        ),
        stay(
            "a last incarnation of u64::MAX has no successor",
            (rules::INCREASE, Arm::Start),
            (core(backoff(Some(U)), u64::MAX, 1, held), tick(U)),
            None,
        ),
        stay(
            "a status in a backoff is dropped",
            (CELL, Arm::Keep),
            (waits(), serving(7)),
            None,
        ),
        stay(
            "an end in a backoff is dropped",
            (CELL, Arm::Keep),
            (waits(), end(7, U, None, Some(7))),
            None,
        ),
        stay(
            "an answer in a backoff is ignored",
            (CELL, Arm::Keep),
            (waits(), published(7, false)),
            None,
        ),
        row(
            "a stop request in a backoff exits",
            (rules::STOP, Arm::Quit),
            (waits(), Event::Stop),
            (core(State::Stopped, 7, 1, held), Some(Output::Exit)),
        ),
    ];
    // An answer for an earlier and for a later incarnation than the pending status's, each accepted and refused,
    // while tries are left.
    let foreign = [(6, true), (6, false), (8, true), (8, false)];
    rows.extend(foreign.map(|(of, accepted)| {
        stay(
            "an answer that names another incarnation than the pending status's is ignored",
            (CELL, Arm::Settle),
            (hands(), published(of, accepted)),
            None,
        )
    }));
    rows
}

/// The rows behind a stop request.
fn stopped_rows() -> Vec<Row> {
    let held = Some(Ended::Held);
    let stops = || core(stopping(), 7, 1, held);
    let stopped = || core(State::Stopped, 7, 1, held);
    let mut rows = vec![
        stay(
            "a tick behind a forwarded stop request starts nothing",
            (rules::STOP, Arm::Keep),
            (stops(), tick(900 * S)),
            None,
        ),
        stay(
            "a status behind a forwarded stop request is dropped",
            (CELL, Arm::Keep),
            (stops(), serving(7)),
            None,
        ),
        stay(
            "an end that names an earlier incarnation than the stopped child's is dropped",
            (CELL, Arm::End),
            (stops(), end(6, 200 * S, Some(Ended::Stopped), Some(6))),
            None,
        ),
        stay(
            "an end that names a later incarnation than the stopped child's is dropped",
            (CELL, Arm::End),
            (stops(), end(8, 200 * S, Some(Ended::Stopped), Some(7))),
            None,
        ),
        stay(
            "an answer behind a forwarded stop request is ignored",
            (CELL, Arm::Keep),
            (stops(), published(7, true)),
            None,
        ),
        stay(
            "a second stop request is not forwarded again",
            (CELL, Arm::Keep),
            (stops(), Event::Stop),
            None,
        ),
        stay(
            "a tick behind the exit starts nothing",
            (rules::STOP, Arm::Keep),
            (stopped(), tick(900 * S)),
            None,
        ),
        stay(
            "a status behind the exit is dropped",
            (CELL, Arm::Keep),
            (stopped(), serving(7)),
            None,
        ),
        stay(
            "an end behind the exit is dropped",
            (CELL, Arm::Keep),
            (stopped(), end(7, 200 * S, None, Some(7))),
            None,
        ),
        stay(
            "an answer behind the exit is ignored",
            (CELL, Arm::Keep),
            (stopped(), published(7, true)),
            None,
        ),
        stay(
            "a stop request behind the exit has no second exit",
            (CELL, Arm::Keep),
            (stopped(), Event::Stop),
            None,
        ),
    ];
    rows.extend(LABELS.map(|label| {
        row(
            "the stopped child's end under any exit label, and by a signal, exits and abandons its final status",
            (rules::STOP, Arm::End),
            (stops(), end(7, 200 * S, label, Some(7))),
            (stopped(), Some(Output::Exit)),
        )
    }));
    rows
}

fn carried(label: Option<Ended>) -> Carry {
    match label {
        Some(Ended::RoleChanged) => Carry::Settled,
        Some(Ended::Takeover) => Carry::Takeover,
        _ => Carry::Unknown,
    }
}

fn carry_rows() -> Vec<Row> {
    let (taken, changed) = (Some(Ended::Takeover), Some(Ended::RoleChanged));
    let (held, fault, rerun) = (Some(Ended::Held), Some(Ended::Fault), Some(Ended::Rerun));
    let ran = |served, ended, carry| carrying(core(running(served), 7, 0, ended), carry);
    let backed = |streak, ended, carry| {
        let state = State::Backoff { until_us: Some(U) };
        carrying(core(state, 7, streak, ended), carry)
    };
    let ends = |label| end(7, 100 * S, label, None);
    let begun = |ended, carry| {
        let state = State::Running {
            incarnation: inc(U),
            started_us: U,
            served: false,
        };
        carrying(core(state, U, 1, ended), carry)
    };
    let rule = (CELL, Arm::End);
    vec![
        row(
            "an end takeover is kept as the label of the starts behind it",
            rule,
            (ran(false, None, Carry::Settled), ends(taken)),
            (backed(1, taken, Carry::Takeover), wake(U)),
        ),
        row(
            "a fault end under a kept takeover carries its own label and leaves the takeover kept",
            rule,
            (ran(false, taken, Carry::Takeover), ends(fault)),
            (backed(1, fault, Carry::Takeover), wake(U)),
        ),
        row(
            "a held end under a kept takeover carries its own label and leaves the takeover kept",
            rule,
            (ran(false, taken, Carry::Takeover), ends(held)),
            (backed(1, held, Carry::Takeover), wake(U)),
        ),
        row(
            "an end rerun behind a held end under a kept takeover hands the takeover on again",
            rule,
            (ran(false, held, Carry::Takeover), ends(rerun)),
            (backed(1, taken, Carry::Takeover), wake(U)),
        ),
        row(
            "an end with no label behind a fault end under a kept takeover hands the takeover on again",
            rule,
            (ran(false, fault, Carry::Takeover), ends(None)),
            (backed(1, taken, Carry::Takeover), wake(U)),
        ),
        row(
            "an end with no label under a kept takeover keeps the label",
            rule,
            (ran(false, taken, Carry::Takeover), ends(None)),
            (backed(1, taken, Carry::Takeover), wake(U)),
        ),
        row(
            "an end rerun of a run that served under a kept takeover keeps the label",
            rule,
            (ran(true, taken, Carry::Takeover), ends(rerun)),
            (backed(0, taken, Carry::Takeover), wake(U)),
        ),
        row(
            "an end role-changed settles a kept takeover",
            rule,
            (ran(false, taken, Carry::Takeover), ends(changed)),
            (backed(0, changed, Carry::Settled), wake(U)),
        ),
        row(
            "an end with no label of a run that showed no Serving status is a takeover of unknown outcome",
            rule,
            (ran(false, held, Carry::Settled), ends(None)),
            (backed(1, None, Carry::Unknown), wake(U)),
        ),
        row(
            "an end rerun of a run that showed no Serving status is a takeover of unknown outcome",
            rule,
            (ran(false, held, Carry::Settled), ends(rerun)),
            (backed(1, rerun, Carry::Unknown), wake(U)),
        ),
        row(
            "an end with no label of a run that served leaves the state settled",
            rule,
            (ran(true, held, Carry::Settled), ends(None)),
            (backed(0, None, Carry::Settled), wake(U)),
        ),
        row(
            "an end rerun of a run that served leaves the state settled",
            rule,
            (ran(true, held, Carry::Settled), ends(rerun)),
            (backed(0, rerun, Carry::Settled), wake(U)),
        ),
        row(
            "an end that names an exit of its own leaves the state settled",
            rule,
            (ran(false, changed, Carry::Settled), ends(fault)),
            (backed(1, fault, Carry::Settled), wake(U)),
        ),
        row(
            "an end of another kind leaves a takeover of unknown outcome standing",
            rule,
            (ran(false, None, Carry::Unknown), ends(held)),
            (backed(1, held, Carry::Unknown), wake(U)),
        ),
        row(
            "a start behind a kept takeover carries the label and tells the run it is unsettled",
            (CELL, Arm::Start),
            (backed(1, taken, Carry::Takeover), tick(U)),
            (begun(taken, Carry::Takeover), started(U, taken, true)),
        ),
        row(
            "a start behind a held end under a kept takeover carries held and tells the run it is unsettled",
            (CELL, Arm::Start),
            (backed(1, held, Carry::Takeover), tick(U)),
            (begun(held, Carry::Takeover), started(U, held, true)),
        ),
        row(
            "a start behind a takeover of unknown outcome tells the run it is unsettled",
            (CELL, Arm::Start),
            (backed(1, held, Carry::Unknown), tick(U)),
            (begun(held, Carry::Unknown), started(U, held, true)),
        ),
        row(
            "a start in the settled state tells the run so",
            (CELL, Arm::Start),
            (backed(1, changed, Carry::Settled), tick(U)),
            (begun(changed, Carry::Settled), started(U, changed, false)),
        ),
    ]
}

fn rows() -> Vec<Row> {
    let mut rows = early_rows();
    rows.extend(waiting_rows());
    rows.extend(stopped_rows());
    rows.extend(carry_rows());
    rows
}

/// Whether `row`'s core, sound or under `plant`, answers the row's event with its output and becomes its core.
fn holds(row: &Row, plant: Option<Plant>) -> bool {
    let core = row.from.clone();
    let mut subject = Subject { core, plant };
    subject.step(row.event) == row.output && subject.core == row.to
}

/// The table over a core under `plant`.
///
/// # Errors
///
/// The rule of the first row the core departs from.
fn table(plant: Option<Plant>) -> Result<(), &'static str> {
    rows()
        .iter()
        .try_for_each(|row| holds(row, plant).then_some(()).ok_or(row.rule))
}

/// TABLE: each row steps to its stated core and output, each row's arm is the one the table lists for its
/// state and event, and the rows leave no pair of state and event out.
#[test]
fn every_pair_of_state_and_event_steps_as_the_table_states() {
    let mut seen = [[false; EVENTS]; STATES];
    for row in rows() {
        let (state, event) = (row.from.state.row(), row.event.column());
        assert_eq!(TABLE[state][event], row.arm, "{}", row.name);
        let mut core = row.from.clone();
        assert_eq!(core.step(row.event), row.output, "{}", row.name);
        assert_eq!(core, row.to, "{}", row.name);
        seen[state][event] = true;
    }
    assert_eq!(
        seen, [[true; EVENTS]; STATES],
        "a pair of state and event has no row"
    );
    assert_eq!(table(None), Ok(()));
}

/// Rule 3 over a thousand ends in a row: each restart answers the tick at its backoff's end and no earlier
/// one, the backoff runs 1, 2, 4, 8 s and stays at 8 s however many incarnations end without `Serving`, and an
/// incarnation that served returns it to 1 s. The judge passes every step. The ends are a thousand faults and
/// then a thousand holds, the label of a start that its device step refused: a hold is followed by the next
/// start as a fault is, and no count of holds ends the starts.
#[test]
fn every_start_but_the_first_follows_a_backoff_above_zero_and_no_count_ends_the_retries() {
    for label in [Ended::Fault, Ended::Held] {
        let mut run = Run::new(None, None);
        let mut now_us = 3 * S;
        assert_eq!(run.step(tick(now_us)), Ok(start(now_us, None)));
        let mut streak = 0u32;
        let mut settled = false;
        for round in 1..=1_000u64 {
            let serves = round % 100 == 0;
            if serves {
                assert_eq!(run.step(serving(now_us)), Ok(None));
            }
            streak = if serves { 0 } else { streak + 1 };
            let wait_us = [S, S, 2 * S, 4 * S, 8 * S][streak.min(4) as usize];
            let (child, ended_us, ended) = (now_us, now_us + 7, Some(label));
            now_us = ended_us + wait_us;
            assert_eq!(
                run.step(end(child, ended_us, ended, None)),
                Ok(wake(now_us))
            );
            assert_eq!(run.step(tick(now_us - 1)), Ok(wake(now_us)));
            settled |= serves;
            assert_eq!(
                run.step(tick(now_us)),
                Ok(started(now_us, ended, !settled)),
                "{label:?}, round {round}"
            );
        }
    }
}

/// Control of rule 3 and of the table: the planted core `NoBackoff` starts the next incarnation in its answer
/// to the child's end. The table's first row of a child's end fails, and the judge refuses the start that
/// answers no tick, behind a fault and behind a planned end of a run of 50 s alike.
#[test]
fn control_a_core_that_starts_at_once_on_a_child_s_end_fails_the_backoff_rule() {
    let plant = Some(Plant::NoBackoff);
    assert_eq!(
        table(plant),
        Err("a backoff above zero precedes each start")
    );
    let script = [tick(3 * S), end(3 * S, 5 * S, Some(Ended::Fault), None)];
    assert_eq!(
        judged(plant, None, &script),
        Err("a backoff above zero precedes each start")
    );
    assert_eq!(judged(None, None, &script), Ok(()));
    let rolled = [tick(3 * S), planned_end(3 * S, 53 * S)];
    assert_eq!(
        judged(plant, None, &rolled),
        Err("a backoff above zero precedes each start")
    );
    assert_eq!(judged(None, None, &rolled), Ok(()));
}

/// Rule 5: a stop request asked while nothing ran, while an incarnation runs, during a hand-over and in a
/// backoff is followed by no start, whatever ticks, ends and answers come behind it, and by one exit: at once
/// where no child runs, and at the child's end where one does.
#[test]
fn no_start_follows_a_stop_request() {
    let held = Some(Ended::Held);
    let prefixes: [&[Event]; 4] = [
        &[],
        &[tick(3 * S)],
        &[tick(3 * S), end(3 * S, 5 * S, held, Some(3 * S))],
        &[tick(3 * S), end(3 * S, 5 * S, None, None)],
    ];
    let behind = [
        tick(900 * S),
        end(3 * S, 901 * S, Some(Ended::Stopped), Some(3 * S)),
        published(3 * S, false),
        tick(u64::MAX),
        Event::Stop,
    ];
    for prefix in prefixes {
        let mut run = Run::new(None, None);
        for event in prefix {
            assert!(run.step(*event).is_ok(), "{event:?}");
        }
        let mut outputs = Vec::new();
        for event in [Event::Stop].into_iter().chain(behind) {
            let output = run.step(event);
            assert!(output.is_ok(), "{event:?}");
            outputs.extend(output.ok().flatten());
        }
        let expected = match prefix.len() {
            1 => vec![Output::Forward, Output::Exit],
            _ => vec![Output::Exit],
        };
        assert_eq!(outputs, expected, "{prefix:?}");
        assert_eq!(run.subject.core.state, State::Stopped, "{prefix:?}");
    }
}

/// Control of rule 5: the planted core `DeafInBackoff` drops a stop request that arrives in a backoff, so a
/// tick past the backoff's end starts an incarnation behind the request, which the judge refuses.
#[test]
fn control_a_core_that_drops_a_stop_request_in_a_backoff_fails_no_start_after_a_stop_request() {
    let script = [
        tick(3 * S),
        end(3 * S, 5 * S, None, None),
        Event::Stop,
        tick(900 * S),
    ];
    assert_eq!(
        judged(Some(Plant::DeafInBackoff), None, &script),
        Err("no start after a stop request")
    );
    assert_eq!(judged(None, None, &script), Ok(()));
}

/// Rule 6: a child's end under each of the exit labels, the label of a stop and of a held end among
/// them, and by a signal is answered with a wake one first backoff past the end, leaves the core in a backoff,
/// and the tick at the wake restarts the volume under that label. No end exits.
#[test]
fn every_end_of_a_child_starts_a_backoff_and_only_a_stop_request_ends_the_core() {
    for label in LABELS {
        let mut run = Run::new(None, None);
        assert_eq!(run.step(tick(3 * S)), Ok(start(3 * S, None)));
        assert_eq!(
            run.step(end(3 * S, 5 * S, label, None)),
            Ok(wake(6 * S)),
            "{label:?}"
        );
        let unsettled = label != Some(Ended::RoleChanged);
        assert_eq!(
            run.step(tick(6 * S)),
            Ok(started(6 * S, label, unsettled)),
            "{label:?}"
        );
        assert_eq!(run.subject.core.state.row(), running(false).row());
    }
}

/// Control of rule 6, the exit: the planted core `QuitsOnStoppedEnd` exits when its child ends with the label
/// of a stop, with no stop request, and the judge refuses the exit.
#[test]
fn control_a_core_that_exits_on_a_stopped_child_s_end_fails_only_a_stop_request_ends_the_core() {
    let stopped = [tick(3 * S), end(3 * S, 5 * S, Some(Ended::Stopped), None)];
    assert_eq!(
        judged(Some(Plant::QuitsOnStoppedEnd), None, &stopped),
        Err("only a stop request ends the core")
    );
    assert_eq!(judged(None, None, &stopped), Ok(()));
}

/// Control of rule 6, the backoff: the planted core `IdleAfterSignal` answers a death by signal with nothing
/// and idles, and the judge refuses the end that no backoff follows.
#[test]
fn control_a_core_that_idles_behind_a_death_by_signal_fails_every_end_starts_a_backoff() {
    let signalled = [tick(3 * S), end(3 * S, 5 * S, None, None)];
    assert_eq!(
        judged(Some(Plant::IdleAfterSignal), None, &signalled),
        Err("every end of a child starts a backoff")
    );
    assert_eq!(judged(None, None, &signalled), Ok(()));
}

/// Control of the end's token: the planted core `AnyEnd` takes an end that names another incarnation for the
/// end of the child its state holds. The table's row of an earlier incarnation's end fails. In a run where the
/// first incarnation's end comes again while the second runs, that core backs off behind it and starts a third
/// incarnation beside the second, and the judge refuses that start.
#[test]
fn control_a_core_that_takes_another_incarnation_s_end_fails_one_at_a_time() {
    let plant = Some(Plant::AnyEnd);
    assert_eq!(table(plant), Err("one incarnation of a volume at a time"));
    let fault = Some(Ended::Fault);
    let script = [
        tick(3 * S),
        end(3 * S, 4 * S, fault, None),
        tick(5 * S),
        end(3 * S, 6 * S, fault, None),
        tick(8 * S),
    ];
    assert_eq!(
        judged(plant, None, &script),
        Err("one incarnation of a volume at a time")
    );
    assert_eq!(judged(None, None, &script), Ok(()));
}

/// Judges `pairs`, each an event with the output a stepper answered it with, as a run from a core built with
/// no last incarnation.
///
/// # Errors
///
/// The rule the first judged pair breaks.
fn refused(pairs: &[(Event, Option<Output>)]) -> Result<(), &'static str> {
    let mut judge = Judge::new(&policy(), None);
    pairs
        .iter()
        .try_for_each(|(event, output)| judge.judge(*event, *output))
}

/// Control of rule 3's two comparisons of time: the judge refuses a start that answers a tick one microsecond
/// short of the first backoff past the last end, a wake at the end's own time and a wake one microsecond past
/// the cap, and passes the same run with the wake and the start at the first backoff. Behind an end that reads
/// earlier than its child's start it refuses a wake one first backoff past the end's reading and passes the
/// wake one first backoff past the start. It refuses under the same rule a start that answers no tick, here a
/// first start in answer to a status. Behind an end under each exit label and by a signal, planned or not, of
/// a run on either side of 50 s, it refuses a wake at the end's own reading and a start on a tick at that
/// reading, and passes the wake one first backoff past it.
#[test]
fn control_a_start_short_of_the_backoff_and_a_wake_outside_it_fail_the_backoff_rule() {
    let fault = Some(Ended::Fault);
    let begun = (tick(3 * S), start(3 * S, None));
    let ended = end(3 * S, 5 * S, fault, None);
    let due = (tick(6 * S), start(6 * S, fault));
    assert_eq!(refused(&[begun, (ended, wake(6 * S)), due]), Ok(()));
    let early = (tick(6 * S - 1), start(6 * S - 1, fault));
    assert_eq!(
        refused(&[begun, (ended, wake(6 * S)), early]),
        Err("a backoff above zero precedes each start")
    );
    for at_us in [5 * S, 6 * S - 1, 13 * S + 1] {
        assert_eq!(
            refused(&[begun, (ended, wake(at_us))]),
            Err("a backoff above zero precedes each start"),
            "a wake at {at_us}"
        );
    }
    assert_eq!(refused(&[begun, (ended, wake(13 * S))]), Ok(()));
    let backdated = end(3 * S, 2 * S, fault, None);
    assert_eq!(
        refused(&[begun, (backdated, wake(3 * S))]),
        Err("a backoff above zero precedes each start")
    );
    assert_eq!(refused(&[begun, (backdated, wake(4 * S))]), Ok(()));
    let unticked = (serving(3 * S), start(3 * S, None));
    assert_eq!(
        refused(&[unticked]),
        Err("a backoff above zero precedes each start")
    );
    let rerun = Some(Ended::Rerun);
    let rolled = planned_end(3 * S, 53 * S);
    let waited = (rolled, wake(54 * S));
    let due = (tick(54 * S), start(54 * S, rerun));
    assert_eq!(refused(&[begun, waited, due]), Ok(()));
    assert_eq!(refused(&[begun, (rolled, wake(61 * S))]), Ok(()));
    let short = planned_end(3 * S, 53 * S - 1);
    let waited_short = (short, wake(54 * S - 1));
    let due_short = (tick(54 * S - 1), start(54 * S - 1, rerun));
    assert_eq!(refused(&[begun, waited_short, due_short]), Ok(()));
    let unowed = [
        vec![begun, (rolled, wake(53 * S))],
        vec![begun, waited, (tick(53 * S), start(53 * S, rerun))],
        vec![begun, waited, (tick(54 * S - 1), start(54 * S - 1, rerun))],
        vec![begun, (short, wake(53 * S - 1))],
        vec![
            begun,
            waited_short,
            (tick(54 * S - 2), start(54 * S - 2, rerun)),
        ],
        vec![begun, (end(3 * S, 53 * S, fault, None), wake(53 * S))],
        vec![begun, (rolled, wake(61 * S + 1))],
    ];
    for pairs in unowed {
        assert_eq!(
            refused(&pairs),
            Err("a backoff above zero precedes each start"),
            "{pairs:?}"
        );
    }
    for label in LABELS {
        for planned in [false, true] {
            for ran_us in [0, 50 * S - 1, 50 * S, 50 * S + 1, 61 * S] {
                let ended_us = 3 * S + ran_us;
                let ended = Event::End {
                    incarnation: inc(3 * S),
                    now_us: ended_us,
                    label,
                    planned,
                    unpublished: None,
                };
                let waits = (ended, wake(ended_us + S));
                let at_once = (tick(ended_us), start(ended_us, label));
                let kind = format!("{label:?}, planned {planned}, a run of {ran_us} us");
                assert_eq!(refused(&[begun, waits]), Ok(()), "{kind}");
                assert_eq!(
                    refused(&[begun, (ended, wake(ended_us))]),
                    Err("a backoff above zero precedes each start"),
                    "a wake at the end's own reading: {kind}"
                );
                assert_eq!(
                    refused(&[begun, waits, at_once]),
                    Err("a backoff above zero precedes each start"),
                    "a start at the end's own reading: {kind}"
                );
            }
        }
    }
}

/// Control of rule 4's publish window: the judge refuses a publish try that answers neither a refused try nor
/// the running child's end with an unpublished status of that incarnation, and one behind a stop request. The
/// refused tries answer a status of the successor, a tick, an accepted try, an end that returned no status, an
/// end that names another incarnation's status, an end that names another child than the running one beside
/// the running one's status, a stopped child's end and a refused try behind the stop request that abandoned
/// its hand-over, and one names another incarnation than the ended one. The judge passes the hand-over the
/// core makes.
#[test]
fn control_a_publish_try_out_of_its_place_or_for_another_incarnation_fails_the_hand_over_rule() {
    let held = Some(Ended::Held);
    let publish = |of| {
        Some(Output::Publish {
            incarnation: inc(of),
        })
    };
    let begun = (tick(3 * S), start(3 * S, None));
    let ended = end(3 * S, 5 * S, held, Some(3 * S));
    let tried = (ended, publish(3 * S));
    let taken = published(3 * S, true);
    assert_eq!(refused(&[begun, tried, (taken, wake(6 * S))]), Ok(()));
    let successor = Event::Status {
        incarnation: inc(6 * S),
        served: false,
    };
    // An end that returned no status opens no hand-over, so the wake answers it.
    let quiet = (end(3 * S, 5 * S, held, None), wake(6 * S));
    let late = [
        begun,
        quiet,
        (tick(6 * S), start(6 * S, held)),
        (successor, publish(3 * S)),
    ];
    let on_a_tick = [begun, quiet, (tick(5 * S + 1), publish(3 * S))];
    let behind_an_accepted_try = [begun, tried, (taken, publish(3 * S))];
    let with_no_status = [begun, (end(3 * S, 5 * S, held, None), publish(3 * S))];
    let with_another_s_status = [
        begun,
        (end(3 * S, 5 * S, held, Some(2 * S)), publish(3 * S)),
    ];
    let of_another_child = [
        begun,
        (end(2 * S, 5 * S, held, Some(3 * S)), publish(3 * S)),
    ];
    let behind_a_stop = [
        begun,
        (Event::Stop, Some(Output::Forward)),
        (ended, publish(3 * S)),
    ];
    let refused_behind_a_stop = [
        begun,
        tried,
        (Event::Stop, Some(Output::Exit)),
        (published(3 * S, false), publish(3 * S)),
    ];
    let for_another = [begun, (ended, publish(2 * S))];
    let out_of_place: [&[(Event, Option<Output>)]; 9] = [
        &late,
        &on_a_tick,
        &behind_an_accepted_try,
        &with_no_status,
        &with_another_s_status,
        &of_another_child,
        &behind_a_stop,
        &refused_behind_a_stop,
        &for_another,
    ];
    for (index, pairs) in out_of_place.into_iter().enumerate() {
        assert_eq!(
            refused(pairs),
            Err("hand-over precedes Starting"),
            "run {index}"
        );
    }
}

/// Control of rule 4's tries: the judge refuses a wake that answers the end of a child that returned its final
/// status unpublished, where the first try is due, and a wake that answers the first or the second refused try
/// of the policy's three, and passes the wake behind the third refused try.
#[test]
fn control_a_hand_over_abandoned_short_of_its_tries_fails_each_of_its_tries() {
    let publish = Some(Output::Publish {
        incarnation: inc(3 * S),
    });
    let begun = (tick(3 * S), start(3 * S, None));
    let ended = end(3 * S, 5 * S, Some(Ended::Held), Some(3 * S));
    let tried = (ended, publish);
    let again = (published(3 * S, false), publish);
    let abandoned = (published(3 * S, false), wake(6 * S));
    let short: [&[(Event, Option<Output>)]; 3] = [
        &[begun, (ended, wake(6 * S))],
        &[begun, tried, abandoned],
        &[begun, tried, again, abandoned],
    ];
    for (index, pairs) in short.into_iter().enumerate() {
        assert_eq!(
            refused(pairs),
            Err("a hand-over makes each of its tries"),
            "run {index}"
        );
    }
    assert_eq!(refused(&[begun, tried, again, again, abandoned]), Ok(()));
}

/// A start the caller could not carry out is answered with an end under the label that start carried, so the
/// label of the volume's last exit, here a held end, stands for the start behind it, and the end counts as one
/// more without `Serving`.
#[test]
fn an_end_under_the_label_its_start_carried_keeps_the_last_exit_label() {
    let held = Some(Ended::Held);
    let mut run = Run::new(None, None);
    assert_eq!(run.step(tick(3 * S)), Ok(start(3 * S, None)));
    assert_eq!(run.step(end(3 * S, 5 * S, held, None)), Ok(wake(6 * S)));
    let Ok(Some(Output::Start { ended, .. })) = run.step(tick(6 * S)) else {
        panic!("the tick at the backoff's end starts the next incarnation");
    };
    assert_eq!(ended, held);
    assert_eq!(run.step(end(6 * S, 6 * S, ended, None)), Ok(wake(8 * S)));
    assert_eq!(run.step(tick(8 * S)), Ok(start(8 * S, held)));
}

/// A child that dies by a signal before its first status ends under no label, so the restart behind it carries
/// none, where the restart behind a start that could not be carried out keeps the label before it.
#[test]
fn a_death_by_signal_before_any_status_leaves_no_exit_label() {
    let held = Some(Ended::Held);
    let mut run = Run::new(None, None);
    assert_eq!(run.step(tick(3 * S)), Ok(start(3 * S, None)));
    assert_eq!(run.step(end(3 * S, 5 * S, held, None)), Ok(wake(6 * S)));
    assert_eq!(run.step(tick(6 * S)), Ok(start(6 * S, held)));
    assert_eq!(run.step(end(6 * S, 7 * S, None, None)), Ok(wake(9 * S)));
    assert_eq!(run.step(tick(9 * S)), Ok(start(9 * S, None)));
    assert_eq!(run.subject.core.ended(), None);
}

/// Rule 3 behind an end that reads earlier than the tick that started its child: the backoff counts from that
/// tick, so a tick at the start's own reading answers with the wake one first backoff past it and the tick at
/// the wake starts the next incarnation. The judge passes every step.
#[test]
fn an_end_that_reads_earlier_than_its_start_backs_off_from_the_start() {
    let mut run = Run::new(None, None);
    assert_eq!(run.step(tick(10 * S)), Ok(start(10 * S, None)));
    assert_eq!(run.step(end(10 * S, 0, None, None)), Ok(wake(11 * S)));
    assert_eq!(run.step(tick(10 * S)), Ok(wake(11 * S)));
    assert_eq!(run.step(tick(11 * S)), Ok(start(11 * S, None)));
}

/// Control of rule 6's clause for a closed hand-over: the judge refuses an accepted answer to the pending try,
/// and a last refused one, that no wake follows, and an end with no status that no wake follows.
#[test]
fn control_a_closed_hand_over_or_an_end_with_no_wake_fails_every_end_starts_a_backoff() {
    let held = Some(Ended::Held);
    let publish = Some(Output::Publish {
        incarnation: inc(3 * S),
    });
    let begun = (tick(3 * S), start(3 * S, None));
    let tried = (end(3 * S, 5 * S, held, Some(3 * S)), publish);
    let accepted = [begun, tried, (published(3 * S, true), None)];
    let abandoned = [
        begun,
        tried,
        (published(3 * S, false), publish),
        (published(3 * S, false), publish),
        (published(3 * S, false), None),
    ];
    let ended = [begun, (end(3 * S, 5 * S, held, None), None)];
    let unanswered: [&[(Event, Option<Output>)]; 3] = [&accepted, &abandoned, &ended];
    for (index, pairs) in unanswered.into_iter().enumerate() {
        assert_eq!(
            refused(pairs),
            Err("every end of a child starts a backoff"),
            "run {index}"
        );
    }
}

/// A hand-over under a policy of one try, the least the constructor admits: the try that answers the end is the
/// only one, and its refusal closes the hand-over into the backoff counted from the end. The judge of that
/// policy passes every step.
#[test]
fn a_hand_over_of_one_try_is_abandoned_at_its_first_refusal() {
    let terms = Terms {
        tries: 1,
        ..policy().terms()
    };
    let policy = Policy::new(terms, None).unwrap();
    let mut core = Core::new(policy, None, &Source::INITIAL).unwrap();
    let mut judge = Judge::new(&policy, None);
    let held = Some(Ended::Held);
    let publish = Some(Output::Publish {
        incarnation: inc(3 * S),
    });
    let script = [
        (tick(3 * S), start(3 * S, None)),
        (end(3 * S, 5 * S, held, Some(3 * S)), publish),
        (published(3 * S, false), wake(6 * S)),
        (tick(6 * S), start(6 * S, held)),
    ];
    for (event, output) in script {
        assert_eq!(core.step(event), output);
        assert_eq!(judge.judge(event, output), Ok(()));
    }
}

/// A first backoff, a cap and the publish tries, with the waits in microseconds a core of those terms backs
/// off behind each of its first ends in a row without `Serving`.
type Stated = (u64, u64, u32, &'static [u64]);

/// The working terms.
const WORKING: Stated = (
    BACKOFF_US,
    BACKOFF_CAP_US,
    PUBLISH_TRIES,
    &[S, 2 * S, 4 * S, 8 * S, 8 * S],
);
/// A first backoff of 300 ms that doubles past the working cap to a cap of 20 s, with five tries.
const WIDE: Stated = (
    300_000,
    20 * S,
    5,
    &[
        300_000,
        600_000,
        1_200_000,
        2_400_000,
        4_800_000,
        9_600_000,
        19_200_000,
        20 * S,
        20 * S,
    ],
);
/// A first backoff that stands at its cap of 9 s, above the working cap, with one try.
const LEVEL: Stated = (9 * S, 9 * S, 1, &[9 * S, 9 * S, 9 * S]);
/// A first backoff of one microsecond under a cap of three, below the working first backoff, with two tries.
const SHORT: Stated = (1, 3, 2, &[1, 2, 3, 3]);

/// Steps a core of `stated`'s terms, sound or under `plant`, under the judge of those terms. Each end in a row
/// without `Serving` is answered with the wake its stated wait past the end, a tick one microsecond short of
/// that wake with the wake again, and the tick at it with the restart. The child behind them publishes
/// `Serving` and returns its final status unpublished; the cell refuses every try, and the wake behind the
/// last refusal stands the first backoff past that child's end.
///
/// # Errors
///
/// The rule the judge names for a step; [`rules::BACKOFF`] for a wake or a restart other than the stated one;
/// [`rules::EACH_TRY`] for an end or a refused try with tries left that no publish try answers.
fn by_its_terms(
    plant: Option<Plant>,
    (backoff_us, cap_us, tries, waits): Stated,
) -> Result<(), &'static str> {
    let terms = Terms {
        backoff_us,
        cap_us,
        run_behind_us: 10 * S,
        start_us: 30 * S,
        tries,
    };
    let mut run = Run::under(Policy::new(terms, None).unwrap(), plant, None);
    let fault = Some(Ended::Fault);
    let holds = |answer, stated, rule| (answer == stated).then_some(()).ok_or(rule);
    let mut now_us = 3 * S;
    holds(
        run.step(tick(now_us))?,
        start(now_us, None),
        rules::INCREASE,
    )?;
    for wait_us in waits {
        let (child, ended_us) = (now_us, now_us + 7);
        now_us = ended_us + wait_us;
        let ended = run.step(end(child, ended_us, fault, None))?;
        holds(ended, wake(now_us), rules::BACKOFF)?;
        holds(run.step(tick(now_us - 1))?, wake(now_us), rules::BACKOFF)?;
        holds(
            run.step(tick(now_us))?,
            start(now_us, fault),
            rules::BACKOFF,
        )?;
    }
    let (child, ended_us) = (now_us, now_us + 7);
    let publish = Some(Output::Publish {
        incarnation: inc(child),
    });
    holds(run.step(serving(child))?, None, CELL)?;
    let mut answer = run.step(end(child, ended_us, fault, Some(child)))?;
    for _ in 0..tries {
        holds(answer, publish, rules::EACH_TRY)?;
        answer = run.step(published(child, false))?;
    }
    holds(answer, wake(ended_us + backoff_us), rules::BACKOFF)
}

/// The core reads its first backoff, its cap and its tries from its policy and holds no working value in their
/// place. Under a backoff that doubles from 300 ms past the working cap to 20 s with five tries, under a first
/// backoff at its cap of 9 s with one try, under a first backoff of one microsecond with a cap of three and
/// two tries, and under the working terms, each end in a row without `Serving` is answered with the stated
/// wake, the tick at that wake restarts and the tick one microsecond short of it does not, the end of a child
/// that published `Serving` returns the backoff to the policy's first value, and a hand-over that the cell
/// refuses makes the policy's tries, no fewer and no more, before that backoff. The judge of each policy
/// passes every step.
#[test]
fn the_core_backs_off_and_hands_over_by_its_policy_s_terms() {
    for stated in [WORKING, WIDE, LEVEL, SHORT] {
        assert_eq!(by_its_terms(None, stated), Ok(()), "{stated:?}");
    }
}

/// Control of the policy's terms: the planted core `WorkingTerms` steps under the working terms whatever
/// terms its policy holds. Under the working policy it is the sound core, and the table and the working terms'
/// run pass it. Under each of the other terms its first wake stands one working second past the end, which
/// the stated wake refuses under the wide terms and the judge under the two others. Under the working backoff
/// with five tries it abandons the hand-over at the third refused try, and with two tries it makes a third,
/// and the judge names each; the sound core passes both.
#[test]
fn control_a_core_that_reads_the_working_terms_fails_under_another_policy() {
    let plant = Some(Plant::WorkingTerms);
    assert_eq!(table(plant), Ok(()));
    assert_eq!(by_its_terms(plant, WORKING), Ok(()));
    for stated in [WIDE, LEVEL, SHORT] {
        assert_eq!(
            by_its_terms(plant, stated),
            Err("a backoff above zero precedes each start"),
            "{stated:?}"
        );
    }
    let (backoff_us, cap_us, _, waits) = WORKING;
    let five = (backoff_us, cap_us, 5, waits);
    let two = (backoff_us, cap_us, 2, waits);
    assert_eq!(
        by_its_terms(plant, five),
        Err("a hand-over makes each of its tries")
    );
    assert_eq!(by_its_terms(plant, two), Err("publish tries are bounded"));
    assert_eq!(by_its_terms(None, five), Ok(()));
    assert_eq!(by_its_terms(None, two), Ok(()));
}

/// The caller converts its child's published `Status` into an `Event::Status` for the core.
#[test]
fn the_event_built_from_a_status_carries_its_incarnation_and_whether_it_shows_a_served_tenure() {
    let tenure = (
        ShardGeneration::new(3).unwrap(),
        ActivatedEpoch::new(4).unwrap(),
    );
    for (phase, tenure) in PHASES
        .into_iter()
        .flat_map(|p| [(p, None), (p, Some(tenure))])
    {
        let volume = VolumeId::new("vol-1").unwrap();
        let status = Status {
            tenure,
            ..Status::idle(Shard::new(1).unwrap(), volume, (1, inc(7)), phase)
        };
        let (incarnation, served) = (inc(7), phase == Phase::Serving && tenure.is_some());
        let event = Event::Status {
            incarnation,
            served,
        };
        assert_eq!(Event::status(&status), event, "{phase:?} {tenure:?}");
    }
}

#[test]
fn an_incarnation_whose_serving_status_names_no_tenure_counts_in_the_streak() {
    let volume = VolumeId::new("vol-1").unwrap();
    let waits = |tenure| {
        let core = Core::new(policy(), None, &Source::INITIAL).unwrap();
        let (mut core, mut now, mut waits) = (core, S, Vec::new());
        for _ in 0..3 {
            let Some(Output::Start { incarnation, .. }) = core.step(tick(now)) else {
                panic!("a tick with no child running starts one");
            };
            let shard = Shard::new(1).unwrap();
            let status = Status {
                tenure,
                ..Status::idle(shard, volume, (1, incarnation), Phase::Serving)
            };
            assert_eq!(core.step(Event::status(&status)), None);
            let ended = Event::End {
                incarnation,
                now_us: now,
                label: Some(Ended::Fault),
                planned: false,
                unpublished: None,
            };
            let Some(Output::Wake { at_us }) = core.step(ended) else {
                panic!("an end of the running child starts a backoff");
            };
            waits.push(at_us - now);
            now = at_us;
        }
        waits
    };
    assert_eq!(
        waits(None),
        [BACKOFF_US, 2 * BACKOFF_US, 4 * BACKOFF_US],
        "the backoff doubles behind each incarnation whose Serving status names no tenure"
    );
    let tenure = (
        ShardGeneration::new(3).unwrap(),
        ActivatedEpoch::new(4).unwrap(),
    );
    assert_eq!(
        waits(Some(tenure)),
        [BACKOFF_US; 3],
        "a served tenure sets the streak back"
    );
}

#[test]
fn a_core_in_the_initial_time_namespace_numbers_its_first_start_from_its_tick() {
    for time in [Source::INITIAL, Source::SINGLE] {
        let mut core = Core::new(policy(), None, &time).unwrap();
        assert_eq!(core.step(tick(3 * S)), start(3 * S, None));
    }
}

#[test]
fn a_core_in_another_time_namespace_is_refused_with_the_inode_it_read() {
    let other = PROC_TIME_INIT_INO + 1;
    let built = Core::new(policy(), Some(inc(S)), &Source::reading(other));
    assert_eq!(built, Err(Refused::Other { inode: other }));
}

#[test]
fn a_core_whose_time_namespace_is_unread_is_refused_with_the_error_s_kind() {
    let kind = std::io::ErrorKind::PermissionDenied;
    let built = Core::new(policy(), None, &Source::unreadable(kind));
    assert_eq!(built, Err(Refused::Unverified { kind }));
}

#[test]
fn control_a_core_that_drops_a_kept_takeover_fails_the_label_rule() {
    let rerun = Some(Ended::Rerun);
    let script = [
        tick(3 * S),
        end(3 * S, 5 * S, Some(Ended::Takeover), None),
        tick(6 * S),
        end(6 * S, 8 * S, rerun, None),
        tick(10 * S),
    ];
    assert_eq!(
        judged(Some(Plant::DropsTakeover), None, &script),
        Err(rules::LABEL)
    );
    assert_eq!(judged(None, None, &script), Ok(()));
    let mut run = Run::new(None, None);
    let answers: Vec<_> = script.iter().map(|event| run.step(*event)).collect();
    let taken = Some(Ended::Takeover);
    assert_eq!(answers[2], Ok(started(6 * S, taken, true)));
    assert_eq!(answers[4], Ok(started(10 * S, taken, true)));
}

#[test]
fn an_end_with_no_label_or_the_label_rerun_of_a_run_that_showed_no_serving_unsettles_the_next_start()
 {
    let (changed, rerun) = (Some(Ended::RoleChanged), Some(Ended::Rerun));
    let rows = [
        (None, false, true),
        (rerun, false, true),
        (None, true, false),
        (rerun, true, false),
        (Some(Ended::Held), false, false),
        (Some(Ended::Fault), false, false),
    ];
    for (label, serves, unsettled) in rows {
        let mut run = Run::new(None, None);
        assert_eq!(run.step(tick(3 * S)), Ok(started(3 * S, None, true)));
        assert_eq!(run.step(end(3 * S, 5 * S, changed, None)), Ok(wake(6 * S)));
        assert_eq!(run.step(tick(6 * S)), Ok(started(6 * S, changed, false)));
        if serves {
            assert_eq!(run.step(serving(6 * S)), Ok(None));
        }
        assert_eq!(run.step(end(6 * S, 8 * S, label, None)), Ok(wake(9 * S)));
        let next = run.step(tick(9 * S));
        let named = format!("{label:?}, serving {serves}");
        assert_eq!(next, Ok(started(9 * S, label, unsettled)), "{named}");
    }
}

#[test]
fn an_end_that_names_an_exit_of_its_own_under_a_kept_takeover_labels_one_start_and_the_takeover_stays()
 {
    let taken = Some(Ended::Takeover);
    let own = [
        Ended::Fault,
        Ended::Held,
        Ended::Stopped,
        Ended::Deposed,
        Ended::Retire,
        Ended::Refused,
        Ended::Retired,
    ];
    for label in own.map(Some) {
        for silent in [None, Some(Ended::Rerun)] {
            let mut run = Run::new(None, None);
            assert_eq!(run.step(tick(3 * S)), Ok(started(3 * S, None, true)));
            assert_eq!(run.step(end(3 * S, 5 * S, taken, None)), Ok(wake(6 * S)));
            assert_eq!(run.step(tick(6 * S)), Ok(started(6 * S, taken, true)));
            assert_eq!(run.step(end(6 * S, 8 * S, label, None)), Ok(wake(10 * S)));
            let behind = run.step(tick(10 * S));
            assert_eq!(behind, Ok(started(10 * S, label, true)), "{label:?}");
            let last = run.step(end(10 * S, 12 * S, silent, None));
            assert_eq!(last, Ok(wake(16 * S)), "{label:?} {silent:?}");
            let again = run.step(tick(16 * S));
            let named = format!("{label:?} {silent:?}");
            assert_eq!(again, Ok(started(16 * S, taken, true)), "{named}");
        }
    }
}

#[test]
fn a_held_end_under_a_kept_takeover_labels_the_start_behind_it_and_the_takeover_labels_the_next() {
    let (taken, held, rerun) = (Some(Ended::Takeover), Some(Ended::Held), Some(Ended::Rerun));
    let opening = [
        tick(3 * S),
        end(3 * S, 5 * S, taken, None),
        tick(6 * S),
        end(6 * S, 8 * S, held, None),
        tick(10 * S),
    ];
    for serves in [false, true] {
        let mut run = Run::new(None, None);
        let answers: Vec<_> = opening.iter().map(|event| run.step(*event)).collect();
        assert_eq!(answers[2], Ok(started(6 * S, taken, true)));
        assert_eq!(answers[4], Ok(started(10 * S, held, true)));
        if serves {
            assert_eq!(run.step(serving(10 * S)), Ok(None));
        }
        // Streak 3 backs off 4 s; an end behind `Phase::Serving` backs off 1 s.
        let (at_us, next) = match serves {
            false => (16 * S, started(16 * S, taken, true)),
            true => (13 * S, started(13 * S, rerun, false)),
        };
        assert_eq!(run.step(end(10 * S, 12 * S, rerun, None)), Ok(wake(at_us)));
        assert_eq!(run.step(tick(at_us)), Ok(next), "serves {serves}");
    }
    assert_eq!(
        judged(Some(Plant::HidesHold), None, &opening),
        Err(rules::LABEL)
    );
}
