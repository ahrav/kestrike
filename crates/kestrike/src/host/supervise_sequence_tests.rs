//! Generated runs of the supervisor core against a reference model. Each seed draws at most 64 events, in and out
//! of place, with clock readings on, before and behind a backoff's end and at times backward. After every step the
//! judge of `supervise_rules` passes the event and its output, and the core's output and state equal the model's.
//! Half the seeds build the core with no last incarnation. Beside the runs stand the scripted cases of rules 1, 2
//! and 4 and the controls that run the planted cores over the same seeds.

use super::table_tests::{
    Plant, Run, S, end, inc, judged, policy, published, start, started, tick, wake,
};
use super::{Carry, Core, EVENTS, Event, Output, STATES, State, Terms};
use crate::failover::report::{Ended, Phase};
use crate::host::link::Incarnation;
use crate::host::supervise_rules::{LABELS, PHASES};
use crate::storage::seeded::SplitMix64;

/// The seeds of the generated runs.
const SEEDS: u64 = 4_096;
/// The most events one run draws.
const EVENTS_MAX: u64 = 64;

/// How far the stop request of a run has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    Unasked,
    Forwarded,
    Done,
}

/// The reference model: the supervision as separate facts, each changed by the event that changes it. The model
/// takes the events in the order of their kinds, where the core takes them by its table of states, counts the
/// tries a hand-over made, where the core counts those left, and doubles the backoff in a loop.
struct Model {
    terms: Terms,
    last: Option<Incarnation>,
    failures: u32,
    ended: Option<Ended>,
    /// The running incarnation, the time of its start and whether it served.
    child: Option<(Incarnation, u64, bool)>,
    /// The incarnation of the unpublished final status and the tries it has had.
    handing: Option<(Incarnation, u32)>,
    /// Behind an end, the time the next start is due: `Some(None)` for a time past the clock's last reading.
    due: Option<Option<u64>>,
    stop: Stop,
    sent: bool,
    unknown: bool,
}

impl Model {
    fn new(last: Option<Incarnation>) -> Self {
        Self {
            terms: policy().terms(),
            last,
            failures: 0,
            ended: None,
            child: None,
            handing: None,
            due: None,
            stop: Stop::Unasked,
            sent: false,
            unknown: true,
        }
    }

    /// The wake of the standing backoff, if its end is a reading of the clock.
    fn wake(&self) -> Option<Output> {
        let at_us = self.due??;
        Some(Output::Wake { at_us })
    }

    fn step(&mut self, event: Event) -> Option<Output> {
        if self.stop == Stop::Done {
            return None;
        }
        match event {
            Event::Stop if self.stop == Stop::Forwarded => None,
            Event::Stop if self.child.is_some() => {
                self.stop = Stop::Forwarded;
                Some(Output::Forward)
            }
            Event::Stop => {
                self.stop = Stop::Done;
                Some(Output::Exit)
            }
            Event::Status {
                incarnation,
                served: serves,
            } => {
                if let Some((running, _, served)) = &mut self.child
                    && *running == incarnation
                    && serves
                {
                    *served = true;
                    (self.sent, self.unknown) = (false, false);
                }
                None
            }
            Event::End {
                incarnation: ended,
                now_us,
                label,
                planned,
                unpublished,
            } => {
                // An end that names another incarnation than the child's is not that child's and leaves it.
                let (incarnation, started_us, served) =
                    self.child.take_if(|child| child.0 == ended)?;
                if self.stop == Stop::Forwarded {
                    self.stop = Stop::Done;
                    return Some(Output::Exit);
                }
                let past_the_grace = now_us > started_us && now_us - started_us > 60 * S;
                let cleared = served || planned || past_the_grace;
                let first_move = matches!(label, Some(Ended::RoleChanged))
                    && !matches!(self.ended, Some(Ended::RoleChanged));
                self.failures = match (cleared, first_move) {
                    (true, _) => 0,
                    (false, true) => self.failures,
                    (false, false) => self.failures + 1,
                };
                match label {
                    Some(Ended::RoleChanged) => (self.sent, self.unknown) = (false, false),
                    Some(Ended::Takeover) => (self.sent, self.unknown) = (true, false),
                    None | Some(Ended::Rerun) if !self.sent && !served => self.unknown = true,
                    _ => {}
                }
                self.ended = match label {
                    None | Some(Ended::Rerun) if self.sent => Some(Ended::Takeover),
                    _ => label,
                };
                let mut wait_us = self.terms.backoff_us;
                for _ in 1..self.failures {
                    wait_us = (wait_us * 2).min(self.terms.cap_us);
                }
                if planned && now_us >= started_us && now_us - started_us >= 50 * S {
                    wait_us = 0;
                }
                // An end that reads earlier than its child's start counts from the start.
                let ended_us = if now_us < started_us {
                    started_us
                } else {
                    now_us
                };
                self.due = Some(ended_us.checked_add(wait_us));
                if unpublished == Some(incarnation) {
                    self.handing = Some((incarnation, 1));
                    return Some(Output::Publish { incarnation });
                }
                self.wake()
            }
            Event::Published {
                incarnation,
                accepted,
            } => {
                let (pending, tried) = self.handing.as_mut()?;
                if *pending != incarnation {
                    return None;
                }
                if !accepted && *tried < self.terms.tries {
                    *tried += 1;
                    return Some(Output::Publish { incarnation });
                }
                self.handing = None;
                self.wake()
            }
            Event::Tick { now_us } => {
                if self.child.is_some() || self.handing.is_some() {
                    return None;
                }
                match self.due {
                    Some(None) => return None,
                    Some(Some(due_us)) if now_us < due_us => return self.wake(),
                    Some(Some(_)) | None => {}
                }
                // The clock's reading, or the number after the last incarnation where that is greater.
                let after = match self.last {
                    Some(last) => last.get().checked_add(1)?,
                    None => 0,
                };
                let incarnation = Incarnation::new(now_us.max(after))?;
                self.last = Some(incarnation);
                self.child = Some((incarnation, now_us, false));
                self.due = None;
                Some(Output::Start {
                    incarnation,
                    ended: self.ended,
                    unsettled: self.sent || self.unknown,
                })
            }
        }
    }

    /// The state a core that agrees with the model stands in. A stop request stands forwarded only while the
    /// child it was forwarded to runs, since that child's end exits.
    fn state(&self) -> State {
        match (self.stop, self.child, self.handing, self.due) {
            (Stop::Done, ..) => State::Stopped,
            (Stop::Forwarded, Some((incarnation, ..)), ..) => State::Stopping { incarnation },
            // The model forwards a stop request only to a child and exits at that child's end.
            (Stop::Forwarded, None, ..) => {
                unreachable!("a stop request stands forwarded only while its child runs")
            }
            (Stop::Unasked, Some((incarnation, started_us, served)), ..) => State::Running {
                incarnation,
                started_us,
                served,
            },
            (Stop::Unasked, None, Some((incarnation, tried)), due) => State::HandingOver {
                incarnation,
                tries_left: self.terms.tries - tried,
                until_us: due.flatten(),
            },
            (Stop::Unasked, None, None, Some(until_us)) => State::Backoff { until_us },
            (Stop::Unasked, None, None, None) => State::Idle,
        }
    }

    fn agrees(&self, core: &Core) -> bool {
        *core.state() == self.state()
            && core.last() == self.last
            && core.streak() == self.failures
            && core.ended() == self.ended
    }

    /// Draws the next event of a run and moves its clock. Two readings in eight stand at the due time or one
    /// microsecond short of it, one a microsecond past it, one goes backward and one stands still. An event's
    /// incarnation is the running or the pending one three times in four where there is one, and otherwise any
    /// incarnation of the first 20 s, which can be that one again.
    fn draw(&self, rng: &mut SplitMix64, now_us: &mut u64) -> Event {
        *now_us = match (rng.below(8), self.due.flatten()) {
            (0, _) => *now_us,
            (1, Some(due_us)) => due_us,
            (2, Some(due_us)) => due_us.saturating_sub(1),
            (3, Some(due_us)) => due_us.saturating_add(1),
            (4, _) => now_us.saturating_sub(rng.below(2 * S)),
            _ => now_us.saturating_add(rng.below(3 * S)),
        };
        let running = self.child.map(|(incarnation, ..)| incarnation);
        let pending = self.handing.map(|(incarnation, _)| incarnation);
        match rng.below(40) {
            0..16 => tick(*now_us),
            16..22 => Event::Status {
                incarnation: named(rng, running),
                served: PHASES[rng.below(PHASES.len() as u64) as usize] == Phase::Serving,
            },
            22..30 => {
                let label = LABELS[rng.below(LABELS.len() as u64) as usize];
                let of = named(rng, running).get();
                let unpublished = (rng.below(2) == 0).then(|| named(rng, running).get());
                let planned = rng.below(4) == 0;
                if planned && rng.below(2) == 0 {
                    *now_us = now_us.saturating_add(48 * S + rng.below(4 * S));
                }
                Event::End {
                    incarnation: inc(of),
                    now_us: *now_us,
                    label,
                    planned,
                    unpublished: unpublished.map(inc),
                }
            }
            30..39 => published(named(rng, pending).get(), rng.below(3) == 0),
            _ => Event::Stop,
        }
    }
}

/// `live` three times in four where there is one, and otherwise any incarnation of the first 20 s.
fn named(rng: &mut SplitMix64, live: Option<Incarnation>) -> Incarnation {
    match live {
        Some(live) if rng.below(4) > 0 => live,
        Some(_) | None => inc(1 + rng.below(20 * S)),
    }
}

/// The text of a run whose core departs from the model with no rule broken.
const MODEL: &str = "the core agrees with its reference model";

/// A core, sound or planted, under the judge and beside the reference model.
struct Modelled {
    run: Run,
    model: Model,
}

impl Modelled {
    /// A run from an idle core built behind `last`.
    fn new(plant: Option<Plant>, last: Option<Incarnation>) -> Self {
        Self {
            run: Run::new(plant, last),
            model: Model::new(last),
        }
    }

    fn core(&self) -> &Core {
        &self.run.subject.core
    }

    /// Steps the core under the judge and compares the core's output and state with the model's.
    ///
    /// # Errors
    ///
    /// The rule the step breaks, or [`MODEL`] for a step the judge passes and the model answers otherwise.
    fn step(&mut self, event: Event) -> Result<Option<Output>, &'static str> {
        let output = self.run.step(event)?;
        if output != self.model.step(event) || !self.model.agrees(self.core()) {
            return Err(MODEL);
        }
        Ok(output)
    }
}

/// What the runs of one call reached: each pair of state and event a step met, the counts of the steps
/// the rules turn on, and the counts of the readings and of the cores the runs are stated to draw.
#[derive(Default)]
struct Reached {
    pairs: [[bool; EVENTS]; STATES],
    restarts: u32,
    published: u32,
    abandoned: u32,
    exits: u32,
    /// The ticks in a backoff that read one microsecond short of its end, its end and one microsecond past it.
    around_the_end: [u32; 3],
    /// The ends of the running child that read earlier than the tick that started it.
    backdated: u32,
    /// The planned ends of a running child that had published no `Serving` status.
    planned: u32,
    rolled: [u32; 2],
    moved: u32,
    /// The runs whose core was built behind a last incarnation.
    behind_a_last: u32,
    kept: u32,
    settled: u32,
    unknown: u32,
}

/// Runs every seed's events through a core under `plant`, the judge and the model.
///
/// # Errors
///
/// The rule the first judged step breaks, or [`MODEL`] for a step the judge passes and the model answers
/// otherwise, with the seed and the step.
fn runs(plant: Option<Plant>) -> Result<Reached, (&'static str, u64, u64)> {
    let mut reached = Reached::default();
    for seed in 0..SEEDS {
        let mut rng = SplitMix64::new(seed);
        // Odd seeds build the core behind a last incarnation, at or ahead of the clock's first readings.
        let last = (seed % 2 == 1).then(|| inc(1 + rng.below(10 * S)));
        reached.behind_a_last += u32::from(last.is_some());
        let mut run = Modelled::new(plant, last);
        let mut now_us = rng.below(3 * S);
        let mut ended_with = None;
        for at in 0..1 + rng.below(EVENTS_MAX) {
            let due_us = run.model.due.flatten();
            let event = run.model.draw(&mut rng, &mut now_us);
            let before = run.core().state;
            reached.pairs[before.row()][event.column()] = true;
            reached.backdated += u32::from(matches!(
                (before, event),
                (
                    State::Running { incarnation: running, started_us, .. },
                    Event::End { incarnation, now_us, .. },
                ) if running == incarnation && now_us < started_us
            ));
            reached.planned += u32::from(matches!(
                (before, event),
                (
                    State::Running { incarnation: running, served: false, .. },
                    Event::End { incarnation, planned: true, .. },
                ) if running == incarnation
            ));
            if let (
                State::Running {
                    incarnation: running,
                    started_us,
                    ..
                },
                Event::End {
                    incarnation,
                    now_us,
                    planned: true,
                    ..
                },
            ) = (before, event)
                && running == incarnation
            {
                let ran_us = now_us.saturating_sub(started_us);
                reached.rolled[0] += u32::from(ran_us >= 50 * S);
                reached.rolled[1] += u32::from(ran_us < 50 * S);
            }
            let first = run.core().ended() != Some(Ended::RoleChanged);
            reached.moved += u32::from(matches!(
                (before, event),
                (
                    State::Running { incarnation: running, started_us, served: false },
                    Event::End {
                        incarnation,
                        now_us,
                        label: Some(Ended::RoleChanged),
                        planned: false,
                        ..
                    },
                ) if running == incarnation && first && now_us.saturating_sub(started_us) <= 60 * S
            ));
            if let (State::Backoff { .. }, Event::Tick { now_us }, Some(due_us)) =
                (before, event, due_us)
            {
                let around = [due_us.checked_sub(1), Some(due_us), due_us.checked_add(1)];
                for (count, reading) in reached.around_the_end.iter_mut().zip(around) {
                    *count += u32::from(reading == Some(now_us));
                }
            }
            let carried = run.core().carry();
            let output = run.step(event).map_err(|rule| (rule, seed, at))?;
            if let (
                State::Running {
                    incarnation: running,
                    ..
                },
                Event::End {
                    incarnation, label, ..
                },
            ) = (before, event)
                && running == incarnation
            {
                ended_with = Some(label);
                let moved = (carried, run.core().carry()) == (Carry::Settled, Carry::Unknown);
                reached.unknown += u32::from(moved);
            }
            if let Some(Output::Start {
                ended, unsettled, ..
            }) = output
            {
                let taken = Some(Ended::Takeover);
                reached.kept +=
                    u32::from(ended == taken && ended_with.is_some_and(|label| label != taken));
                reached.settled += u32::from(!unsettled);
            }
            let closed = matches!(before, State::HandingOver { .. })
                && matches!(run.core().state, State::Backoff { .. });
            let accepted = matches!(event, Event::Published { accepted: true, .. });
            reached.published += u32::from(closed && accepted);
            reached.abandoned += u32::from(closed && !accepted);
            let started = matches!(output, Some(Output::Start { .. }));
            reached.restarts += u32::from(started && matches!(before, State::Backoff { .. }));
            reached.exits += u32::from(output == Some(Output::Exit));
        }
    }
    Ok(reached)
}

/// Over every seed the core keeps the six rules under the judge and agrees with the reference model after each
/// step, from a core with a last incarnation and from one with none. The runs meet every pair of state and
/// event and, hundreds of times each, a restart behind a backoff, a hand-over published, a hand-over abandoned
/// at its last try and an exit. They draw what the module states of them: hundreds of ticks in a backoff at
/// its end, one microsecond short of it and one microsecond past it, hundreds of ends of the running child
/// that read earlier than its start, and a core built behind a last incarnation for half the seeds.
#[test]
fn generated_runs_keep_the_seven_rules_and_agree_with_the_reference_model_at_every_step() {
    let reached = runs(None).unwrap_or_else(|(rule, seed, at)| {
        panic!("seed {seed}, step {at}: {rule}");
    });
    assert_eq!(reached.pairs, [[true; EVENTS]; STATES]);
    let counts = [
        reached.restarts,
        reached.published,
        reached.abandoned,
        reached.exits,
    ];
    assert!(counts.iter().all(|count| *count >= 200), "{counts:?}");
    let [short, on, past] = reached.around_the_end;
    let drawn = [
        short,
        on,
        past,
        reached.backdated,
        reached.planned,
        reached.moved,
        reached.rolled[0],
        reached.rolled[1],
    ];
    assert!(drawn.iter().all(|count| *count >= 200), "{drawn:?}");
    assert_eq!(u64::from(reached.behind_a_last), SEEDS / 2);
    let carries = [reached.kept, reached.settled, reached.unknown];
    let floors = [20, 200, 40];
    assert!(
        carries
            .iter()
            .zip(floors)
            .all(|(count, floor)| *count >= floor),
        "{carries:?}"
    );
}

#[test]
fn control_a_core_that_drops_a_kept_takeover_is_refused_over_the_generated_runs() {
    let refusals = [Err(crate::host::supervise_rules::LABEL), Err(MODEL)];
    let generated = broken(Plant::DropsTakeover);
    assert!(refusals.contains(&generated), "{generated:?}");
}

/// The rule a core under `plant` breaks first over the generated runs.
fn broken(plant: Plant) -> Result<(), &'static str> {
    runs(Some(plant)).map(drop).map_err(|(rule, ..)| rule)
}

/// Rule 1: while an incarnation runs, and while its hand-over is pending, no tick starts another, at the
/// backoff's end and at the clock's last reading alike. The tick behind the hand-over's close starts one.
#[test]
fn no_tick_starts_an_incarnation_while_one_runs_or_its_hand_over_is_pending() {
    let held = Some(Ended::Held);
    let mut run = Run::new(None, None);
    assert_eq!(run.step(tick(3 * S)), Ok(start(3 * S, None)));
    for now_us in [3 * S, 4 * S, 900 * S, u64::MAX] {
        assert_eq!(run.step(tick(now_us)), Ok(None), "running at {now_us}");
    }
    assert_eq!(
        run.step(end(3 * S, 5 * S, held, Some(3 * S))),
        Ok(Some(Output::Publish {
            incarnation: inc(3 * S)
        }))
    );
    for now_us in [6 * S, 900 * S, u64::MAX] {
        assert_eq!(run.step(tick(now_us)), Ok(None), "handing over at {now_us}");
    }
    assert_eq!(run.step(published(3 * S, true)), Ok(wake(6 * S)));
    assert_eq!(run.step(tick(6 * S)), Ok(start(6 * S, held)));
}

/// Control of rule 1: the planted core `SecondChild` starts an incarnation on a tick while one runs, and the
/// judge refuses that start in the generated runs and in a run of two ticks.
#[test]
fn control_a_core_that_starts_beside_a_running_incarnation_fails_one_at_a_time() {
    assert_eq!(
        broken(Plant::SecondChild),
        Err("one incarnation of a volume at a time")
    );
    let script = [tick(3 * S), tick(4 * S)];
    assert_eq!(
        judged(Some(Plant::SecondChild), None, &script),
        Err("one incarnation of a volume at a time")
    );
    assert_eq!(judged(None, None, &script), Ok(()));
}

/// Rule 1 over a late end: the end of the first incarnation, sent again while the second runs, changes nothing,
/// with a final status and without one. The second incarnation runs on: no tick starts another beside it, its
/// `Serving` status is noted, and its own end starts the backoff of an incarnation that served. Behind a
/// forwarded stop request the first incarnation's end exits nothing, and the second's own end exits. The judge
/// passes every step and the reference model agrees after each.
#[test]
fn an_end_sent_again_behind_the_next_start_leaves_the_running_incarnation_running() {
    let fault = Some(Ended::Fault);
    let second = State::Running {
        incarnation: inc(5 * S),
        started_us: 5 * S,
        served: false,
    };
    for stops in [false, true] {
        let mut run = Modelled::new(None, None);
        assert_eq!(run.step(tick(3 * S)), Ok(start(3 * S, None)));
        assert_eq!(run.step(end(3 * S, 4 * S, fault, None)), Ok(wake(5 * S)));
        assert_eq!(run.step(tick(5 * S)), Ok(start(5 * S, fault)));
        assert_eq!(run.step(end(3 * S, 6 * S, fault, None)), Ok(None));
        assert_eq!(run.step(end(3 * S, 6 * S, None, Some(3 * S))), Ok(None));
        assert_eq!(run.core().state, second);
        assert_eq!(run.step(tick(900 * S)), Ok(None));
        if stops {
            assert_eq!(run.step(Event::Stop), Ok(Some(Output::Forward)));
            assert_eq!(run.step(end(3 * S, 901 * S, fault, None)), Ok(None));
            let own = end(5 * S, 902 * S, Some(Ended::Stopped), None);
            assert_eq!(run.step(own), Ok(Some(Output::Exit)));
            continue;
        }
        let serving = Event::Status {
            incarnation: inc(5 * S),
            served: true,
        };
        assert_eq!(run.step(serving), Ok(None));
        assert_eq!(
            run.step(end(5 * S, 901 * S, fault, None)),
            Ok(wake(902 * S))
        );
        assert_eq!(run.step(tick(902 * S)), Ok(started(902 * S, fault, false)));
    }
}

/// Control of the reference model's rule for an end: the planted core `AnyEnd` takes the first incarnation's
/// end, sent again while the second runs, for the second's. The judge passes that step, whose wake breaks no
/// rule by itself, and the model, which drops the end, refuses it. Behind a forwarded stop request that core
/// exits at an end that names another incarnation than the stopping child's: the judge, which holds no time
/// for the exit, passes the step and the model refuses it. Where the end that names another incarnation
/// carries the running child's unpublished status, that core answers it with a publish try, which the judge
/// refuses in a run of two events that the sound core passes. Over the generated runs that core is refused
/// under one of the two names, whichever of those ends a seed's draws reach first.
#[test]
fn control_a_core_that_takes_an_end_sent_again_fails_the_reference_model() {
    let fault = Some(Ended::Fault);
    let mut run = Modelled::new(Some(Plant::AnyEnd), None);
    assert_eq!(run.step(tick(3 * S)), Ok(start(3 * S, None)));
    assert_eq!(run.step(end(3 * S, 4 * S, fault, None)), Ok(wake(5 * S)));
    assert_eq!(run.step(tick(5 * S)), Ok(start(5 * S, fault)));
    assert_eq!(
        run.step(end(3 * S, 6 * S, fault, None)),
        Err("the core agrees with its reference model")
    );
    let mut run = Modelled::new(Some(Plant::AnyEnd), None);
    assert_eq!(run.step(tick(3 * S)), Ok(start(3 * S, None)));
    assert_eq!(run.step(Event::Stop), Ok(Some(Output::Forward)));
    assert_eq!(
        run.step(end(2 * S, 4 * S, fault, None)),
        Err("the core agrees with its reference model")
    );
    let beside = [tick(3 * S), end(2 * S, 4 * S, fault, Some(3 * S))];
    assert_eq!(
        judged(Some(Plant::AnyEnd), None, &beside),
        Err("hand-over precedes Starting")
    );
    assert_eq!(judged(None, None, &beside), Ok(()));
    let refusals = [
        Err("hand-over precedes Starting"),
        Err("the core agrees with its reference model"),
    ];
    let generated = broken(Plant::AnyEnd);
    assert!(refusals.contains(&generated), "{generated:?}");
}

/// Rule 2: each start carries the clock's reading where that is ahead of the last incarnation and the number
/// after the last incarnation where it is not, from a core with no last incarnation and from one built behind
/// incarnation 50 s, so the incarnations of a run increase.
#[test]
fn each_start_carries_the_next_incarnation_of_the_last_one_and_the_tick() {
    let fault = Some(Ended::Fault);
    // The incarnations of the starts at 3 s, 5 s, 7 s and 60 s.
    let runs = [
        (None, [3 * S, 5 * S, 7 * S, 60 * S]),
        (
            Some(inc(50 * S)),
            [50 * S + 1, 50 * S + 2, 50 * S + 3, 60 * S],
        ),
    ];
    for (last, incarnations) in runs {
        let mut run = Run::new(None, last);
        let [first, second, third, fourth] = incarnations;
        assert_eq!(run.step(tick(3 * S)), Ok(start(first, None)));
        assert_eq!(run.step(end(first, 4 * S, fault, None)), Ok(wake(5 * S)));
        assert_eq!(run.step(tick(5 * S)), Ok(start(second, fault)));
        assert_eq!(run.step(end(second, 5 * S, fault, None)), Ok(wake(7 * S)));
        assert_eq!(run.step(tick(7 * S)), Ok(start(third, fault)));
        assert_eq!(run.step(end(third, 8 * S, fault, None)), Ok(wake(12 * S)));
        assert_eq!(run.step(tick(60 * S)), Ok(start(fourth, fault)));
        assert!(incarnations.is_sorted_by(|a, b| a < b));
    }
}

/// Control of rule 2: the planted core `SameIncarnation` gives a restart the last incarnation again, and the
/// judge refuses that start in the generated runs and in a run of one restart.
#[test]
fn control_a_core_that_returns_the_last_incarnation_fails_incarnations_increase() {
    assert_eq!(broken(Plant::SameIncarnation), Err("incarnations increase"));
    let script = [tick(3 * S), end(3 * S, 4 * S, None, None), tick(5 * S)];
    assert_eq!(
        judged(Some(Plant::SameIncarnation), None, &script),
        Err("incarnations increase")
    );
    assert_eq!(judged(None, None, &script), Ok(()));
}

/// Rule 4: a hand-over sends the final status out at most the policy's three tries, one at a time. The try the
/// cell accepts closes it, and so does the third refused try, each into the backoff counted from the child's
/// end; until then no tick starts the next incarnation, and a late answer behind the close changes nothing.
#[test]
fn a_hand_over_makes_at_most_the_policy_s_tries_and_ends_before_the_next_start() {
    let held = Some(Ended::Held);
    let publish = Some(Output::Publish {
        incarnation: inc(3 * S),
    });
    // The try the cell accepts, and none for a cell that refuses all three.
    for accepts in [Some(1), Some(2), Some(3), None] {
        let mut run = Run::new(None, None);
        assert_eq!(run.step(tick(3 * S)), Ok(start(3 * S, None)));
        assert_eq!(run.step(end(3 * S, 5 * S, held, Some(3 * S))), Ok(publish));
        for attempt in 1..=3 {
            let at = format!("try {attempt} of {accepts:?}");
            assert_eq!(run.step(tick(900 * S)), Ok(None), "{at}");
            let accepted = accepts == Some(attempt);
            let answer = run.step(published(3 * S, accepted));
            if accepted || attempt == 3 {
                assert_eq!(answer, Ok(wake(6 * S)), "{at}");
                break;
            }
            assert_eq!(answer, Ok(publish), "{at}");
        }
        assert_eq!(run.step(published(3 * S, false)), Ok(None));
        assert_eq!(run.step(tick(900 * S)), Ok(start(900 * S, held)));
    }
}

/// Control of rule 4, the order: the planted core `OverHandOver` starts an incarnation on a tick with a
/// publish try unanswered, and the judge refuses that start in the generated runs and in a run of one
/// hand-over.
#[test]
fn control_a_core_that_starts_with_a_hand_over_pending_fails_hand_over_precedes_starting() {
    assert_eq!(
        broken(Plant::OverHandOver),
        Err("hand-over precedes Starting")
    );
    let held = Some(Ended::Held);
    let pending = [
        tick(3 * S),
        end(3 * S, 5 * S, held, Some(3 * S)),
        tick(900 * S),
    ];
    assert_eq!(
        judged(Some(Plant::OverHandOver), None, &pending),
        Err("hand-over precedes Starting")
    );
    assert_eq!(judged(None, None, &pending), Ok(()));
}

/// Control of rule 4, the bound: the planted core `Unbounded` asks for one more try behind the third refused
/// one, where the core abandons the hand-over, and the judge refuses that fourth try in the generated runs and
/// in a run of three refusals.
#[test]
fn control_a_core_that_never_abandons_a_hand_over_fails_publish_tries_are_bounded() {
    assert_eq!(broken(Plant::Unbounded), Err("publish tries are bounded"));
    let refused = [
        tick(3 * S),
        end(3 * S, 5 * S, Some(Ended::Held), Some(3 * S)),
        published(3 * S, false),
        published(3 * S, false),
        published(3 * S, false),
    ];
    assert_eq!(
        judged(Some(Plant::Unbounded), None, &refused),
        Err("publish tries are bounded")
    );
    assert_eq!(judged(None, None, &refused), Ok(()));
}

/// Control of the reference model: the planted core `FlatBackoff` keeps the backoff at its first value at a
/// streak of two. The judge passes it, since its wake lies between the first backoff and the cap, and the
/// model, which doubles the backoff, refuses the step. In a run of two ends that core passes the first end,
/// the restart and the first incarnation's end sent again, which it drops as the sound core does, and is
/// refused at the second end, where it stands in a backoff of 1 s and the sound core answers with one of 2 s.
#[test]
fn control_a_core_whose_backoff_never_doubles_fails_the_reference_model() {
    assert_eq!(
        broken(Plant::FlatBackoff),
        Err("the core agrees with its reference model")
    );
    let fault = Some(Ended::Fault);
    let script = [
        (tick(3 * S), start(3 * S, None)),
        (end(3 * S, 4 * S, fault, None), wake(5 * S)),
        (tick(5 * S), start(5 * S, fault)),
        (end(3 * S, 6 * S, fault, None), None),
    ];
    let second = end(5 * S, 6 * S, fault, None);
    let mut flat = Modelled::new(Some(Plant::FlatBackoff), None);
    let mut sound = Modelled::new(None, None);
    for (event, output) in script {
        assert_eq!(flat.step(event), Ok(output), "{event:?}");
        assert_eq!(sound.step(event), Ok(output), "{event:?}");
    }
    assert_eq!(
        flat.step(second),
        Err("the core agrees with its reference model")
    );
    let until_us = Some(7 * S);
    assert_eq!(flat.core().state, State::Backoff { until_us });
    assert_eq!(sound.step(second), Ok(wake(8 * S)));
}

#[test]
fn control_a_core_that_waits_behind_the_planned_end_of_a_fifty_second_run_fails_the_reference_model()
 {
    assert_eq!(
        broken(Plant::RollWaits),
        Err("the core agrees with its reference model")
    );
    let rerun = Some(Ended::Rerun);
    let rolled = super::table_tests::planned_end(3 * S, 53 * S);
    let mut waits = Modelled::new(Some(Plant::RollWaits), None);
    let mut sound = Modelled::new(None, None);
    let begun = (tick(3 * S), start(3 * S, None));
    assert_eq!(waits.step(begun.0), Ok(begun.1));
    assert_eq!(sound.step(begun.0), Ok(begun.1));
    assert_eq!(waits.step(rolled), Err(MODEL));
    let until_us = Some(54 * S);
    assert_eq!(waits.core().state, State::Backoff { until_us });
    assert_eq!(sound.step(rolled), Ok(wake(53 * S)));
    assert_eq!(sound.step(tick(53 * S)), Ok(start(53 * S, rerun)));
}
