//! The generator's pause: a shape that gives it candidate slots lets a
//! fault phase's operations take effect at several instants, and no listed
//! profile gives it one.
//!
//! A pause is a workload candidate that issues no operation. From the turn
//! that applies it the fault phase offers no generated operation and no
//! further pause until the clock moves, so the events due later run before
//! the phase's next operation, as a client's think time lets its earlier
//! requests run on before its next one. A pause spends none of the phase's
//! budget, and a paused generator with nothing due offers its operations
//! again.

use std::cell::RefCell;
use std::sync::OnceLock;

use crate::sim::choice::{Candidate, Chooser, Domain};
use crate::sim::trace::Event;
use crate::sim::turn::{End, Hook, Turn};

use super::order_tests::{FOREIGN, LIMITS, control};
use super::tests::profile_at;
use super::{CANCEL, Failure, GET, NO_EFFECT, PAUSE, PROFILES, Ran, Shape, run};

/// The pause's candidate slots in the pausing controls.
const SLOTS: u8 = 4;

/// The ordering control of `depth` with the pause in [`SLOTS`] slots.
fn pausing(depth: u8) -> &'static Shape {
    static SHAPES: OnceLock<[Shape; 3]> = OnceLock::new();
    let shapes = SHAPES.get_or_init(|| {
        [1, 2, 3].map(|depth| Shape {
            pauses: SLOTS,
            ..*control(depth)
        })
    });
    &shapes[usize::from(depth) - 1]
}

/// A hook that keeps the run's tape and watches the generator's
/// candidates: whether a set offered one while a pause held, and the
/// instants at which generated operations ran.
#[derive(Default)]
struct Watch {
    /// A pause ran and the clock has not moved since.
    held: bool,
    /// A runnable set offered a pause while a pause held.
    offered_held: bool,
    /// A generated operation ran at the instant of the pause before it.
    ran_held: bool,
    /// A runnable set offered a pause.
    offered_pause: bool,
    pauses: u64,
    /// Generated operations selected, applied or refused.
    operations: u64,
    /// Instants at which a generated operation was selected.
    instants: u64,
    last: Option<u64>,
    tape: Vec<u8>,
}

/// Whether `candidate` is the generator's: an operation or a pause.
fn generated(candidate: &Candidate) -> bool {
    candidate.0[0] == Domain::Workload as u8 && candidate.0[1] >= GET
}

impl Hook for Watch {
    fn begin(&mut self, _record: &[u8], choices: &[u8]) {
        self.tape.extend_from_slice(choices);
    }

    fn clock(&mut self, choices: &[u8], _now: u64, _events: &[Event]) {
        self.tape.extend_from_slice(choices);
        self.held = false;
    }

    fn turn(&mut self, choices: &[u8], turn: &Turn, _events: &[Event]) {
        self.tape.extend_from_slice(choices);
        let code = turn.event.0[1];
        if !generated(&turn.event) {
            return;
        }
        if code == PAUSE {
            self.pauses += 1;
            self.held = true;
        } else {
            assert!((GET..=CANCEL).contains(&code), "workload code {code}");
            self.ran_held |= self.held;
            self.operations += 1;
            if self.last != Some(turn.now) {
                self.instants += 1;
                self.last = Some(turn.now);
            }
        }
    }

    fn select(&mut self, runnable: &[Candidate], _chooser: &RefCell<Chooser>) {
        let pause = |candidate: &Candidate| generated(candidate) && candidate.0[1] == PAUSE;
        self.offered_pause |= runnable.iter().any(pause);
        self.offered_held |= self.held && runnable.iter().any(pause);
    }

    fn end(&mut self, choices: &[u8]) {
        self.tape.extend_from_slice(choices);
    }
}

/// Runs `shape` from `root` within the raised limits, watched.
fn watched(shape: &'static Shape, root: u64) -> (Ran, Watch) {
    let profile = profile_at(shape, root);
    let chooser = profile.recorder(&super::sites());
    let mut watch = Watch::default();
    let ran = run(chooser, &profile, shape, LIMITS, &mut watch);
    (ran, watch)
}

/// No listed profile gives the pause a slot, and a run of a shape with
/// none offers no pause: the control of depth 3 from root 2 shows one
/// such run, which ends done.
#[test]
fn no_listed_profile_offers_a_pause() {
    for shape in &PROFILES {
        assert_eq!(shape.pauses, 0, "{}", shape.name);
    }
    let (ran, watch) = watched(control(3), 2);
    assert_eq!(ran.report.end, End::Done);
    assert!(!watch.offered_pause);
    assert_eq!(watch.pauses, 0);
}

/// From each of eight roots a pausing control ends done, and in it: a
/// pause ran; no generated operation ran and no second pause was offered
/// between a pause and the clock's next move; and the phases issued their
/// whole budget, 3 phases of 24 operations, so a pause spent none of it.
/// The same roots under the listed control issue those 72 operations at 3
/// instants or fewer, one a phase, and the pausing control at more.
#[test]
fn a_pause_holds_the_generator_until_the_clock_moves_and_spends_no_budget() {
    let shape = pausing(3);
    assert_eq!((shape.phases, shape.phase_ops), (3, 24));
    for root in 0..8 {
        let (ran, watch) = watched(shape, root);
        assert_eq!(ran.report.end, End::Done, "root {root}");
        assert!(watch.pauses > 0, "root {root}");
        assert!(!watch.ran_held, "root {root}");
        assert!(!watch.offered_held, "root {root}");
        assert_eq!(watch.operations, 72, "root {root}");
        let (listed, bursts) = watched(control(3), root);
        assert_eq!(listed.report.end, End::Done, "root {root}");
        assert_eq!(bursts.operations, 72, "root {root}");
        assert!(bursts.instants <= 3, "root {root}: {}", bursts.instants);
        assert!(watch.instants > 3, "root {root}: {}", watch.instants);
    }
}

/// From root 2 the depth-3 control ends with no effect as listed, and with
/// the pause in four slots the same root's run forms the premise and is
/// caught. The caught run's tape replays under the pausing control to the
/// same failure in as many turns: a selected pause is a recorded decision.
#[test]
fn the_depth_3_control_is_idle_as_listed_and_caught_once_the_generator_pauses() {
    let (idle, _) = watched(control(3), 2);
    assert_eq!(idle.failure, Some(Failure::Unsuccessful(NO_EFFECT)));
    let (caught, watch) = watched(pausing(3), 2);
    assert_eq!(caught.failure, Some(FOREIGN));
    let profile = profile_at(pausing(3), 2);
    let length = watch.tape.len();
    let chooser = Chooser::replay(&super::sites(), watch.tape);
    let replay = run(chooser, &profile, pausing(3), LIMITS, &mut ());
    assert_eq!(replay.draws.borrow().recorded().len(), length);
    assert_eq!(replay.failure, Some(FOREIGN));
    assert_eq!(replay.report.turn_count, caught.report.turn_count);
}

/// A pausing shape's configuration record is the listed shape's with the
/// slot count behind it, so two runs that differ in their pauses differ in
/// their records. Each record ends with the 24 bytes of the limits.
#[test]
fn a_pausing_shape_records_its_slots_behind_the_listed_record() {
    let (listed, _) = watched(control(3), 2);
    let (pausing, _) = watched(pausing(3), 2);
    let (listed, pausing) = (listed.report.record, pausing.report.record);
    assert_eq!(pausing.len(), listed.len() + 1);
    let (tail, limits) = listed.split_at(listed.len() - 24);
    let (head, end) = pausing.split_at(pausing.len() - 25);
    assert_eq!(end[0], SLOTS);
    assert_eq!(&end[1..], limits);
    // The configuration's length stands ahead of it and counts the slot
    // byte; the 32 bytes ahead of the slot byte are the listed record's.
    assert_eq!(&head[head.len() - 32..], &tail[tail.len() - 32..]);
}
