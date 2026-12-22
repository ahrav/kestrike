//! The attach gate counts as running while the readiness word reads `Detached` after an attach
//! set its authority field, a standby whose gate never starts included. While it runs, a new
//! fill refuses `Bootstrapping`, except that a withdrawn authority refuses `Withdrawn` and a
//! word that moved to `Withheld` or `Closed` during the gate refuses `Closed`. A `Detached`
//! word no attach published to admits the fill.
//!
//! The word alone. `readiness_tests::an_attached_word_at_detached_refuses_fills_until_its_gate`
//! publishes each authority state to a fresh word and reads the running gate and the refusal, and
//! reads the word no authority was published to. This module adds a fresh word under `Recovering`
//! that `Withdraw` or `Close` then moved: it refuses `Closed` and counts no gate.
//!
//! One attached volume before its gate. Every scene first reads the word of its storage, which
//! no attach published to, and takes one reservation, which the storage grants. It then attaches
//! a volume through the reserving gate fixture, whose driver delivers no reservation completion,
//! so the gate cannot pass, reads the word again and asks the storage for the same reservation:
//!
//! - Waiting: the fixture authority holds its token before the fencing boundary. The gate's
//!   Register is outstanding, the word reads `Detached` and the reservation refuses
//!   `Bootstrapping`.
//!
//! - Serving: the serving machine crosses the boundary and reaches `Serving` before the first
//!   tick, and the volume publishes it. The gate submits nothing, the word still reads
//!   `Detached` and the reservation still refuses `Bootstrapping`.
//!
//! - Standby: the authority holds no token, so the gate never starts; the reservation refuses
//!   `Bootstrapping`.
//!
//! - `Storage::withdraw` or `Volume::close` during the gate: the word reads `Withheld` or
//!   `Closed` and the reservation refuses `Closed`.
//!
//! Each test reads its observations into a value, lets the volume go, and then asserts premises
//! before conclusions. The control of the premise on the reservation before the attach changes
//! one scene's record to a refused reservation and requires `premises` to fail there.

use std::cell::Cell;
use std::rc::Rc;

use super::super::ReserveError;
use super::super::budget::WorkBudget;
use super::super::device::sim::QuiesceMode;
use super::super::readiness::{Event as WordEvent, State, Word};
use super::super::test_platform::TestPlatform;
use super::ServingAuthority;
use super::authority_tests::Clock;
use super::gate_fixture::{arena, attach_reserving, medium, storage, ticks};
use crate::failover::serving::{Event, Readiness, State as Serving};

/// One reading of a readiness word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Reading {
    /// The readiness the word holds.
    state: State,
    /// Whether the word counts an attached volume's gate as running.
    gate_runs: bool,
    /// The refusal a new fill takes from the word; `None` admits it.
    refusal: Option<ReserveError>,
}

fn read(word: &Word) -> Reading {
    let (state, gate_runs) = word.state_and_attach_gate();
    Reading {
        state,
        gate_runs,
        refusal: word.fill_refusal(),
    }
}

#[unit_fixture]
/// The reading of a `Detached` word whose attach gate runs and whose fills refuse `refusal`.
fn gated(refusal: ReserveError) -> Reading {
    Reading {
        state: State::Detached,
        gate_runs: true,
        refusal: Some(refusal),
    }
}

/// The reading of a `Detached` word no attach published to.
const UNATTACHED: Reading = Reading {
    state: State::Detached,
    gate_runs: false,
    refusal: None,
};

/// The refusal one reservation of a 100-byte body takes from `storage`; `None` when the storage grants it.
fn reservation(storage: &super::super::Storage<TestPlatform>) -> Option<ReserveError> {
    let mut budget = WorkBudget::new(1 << 20);
    storage.reserve(Some(0), Some(100), &mut budget).err()
}

/// What a scene does to its attached volume before the gate can pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scene {
    /// The fixture authority waits for the gate's first completion.
    Waiting,
    /// The serving machine reaches `Serving` and the volume publishes it.
    Serving,
    /// The authority holds no token, so the gate never starts.
    Standby,
    /// `Storage::withdraw` lands while the gate's first command is outstanding.
    Withdrawn,
    /// `Volume::close` lands while the gate's first command is outstanding.
    Closed,
}

/// What a scene leaves.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    /// The word of the storage before the attach.
    before: Reading,
    /// The refusal one reservation takes from the storage before the attach; `None` when the storage grants it.
    unattached: Option<ReserveError>,
    /// The serving machine's state at the end.
    authority: Serving,
    /// The readiness the volume reports at the end.
    readiness: State,
    /// The word of the storage at the end.
    word: Reading,
    /// The refusal one reservation takes from the storage at the end.
    reservation: Option<ReserveError>,
    /// The reservation commands the gate submitted.
    gate_commands: usize,
    /// The medium commands the device took and the medium admissions the volume granted.
    medium: usize,
}

fn observe(scene: Scene) -> Seen {
    let arena = arena();
    let storage = storage();
    let before = read(&storage.readiness);
    let unattached = reservation(&storage);
    let authority = match scene {
        Scene::Standby => ServingAuthority::fixture_standby(),
        Scene::Waiting | Scene::Serving | Scene::Withdrawn | Scene::Closed => {
            ServingAuthority::fixture()
        }
    };
    let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
    registry.borrow_mut().budget = Some(0);
    if scene == Scene::Serving {
        volume.set_serving_clock(Box::new(Clock(Rc::new(Cell::new(1)))));
        let token = volume.serving_token().expect("the fixture holds a token");
        let machine = &mut volume.authority.machine;
        machine.cross_boundary(&crate::storage::Fenced::assumed());
        machine.step(Event::Readiness(Readiness::ReadReady { token }));
        volume.authority_effects();
    }
    ticks(&mut volume, &control, 8);
    match scene {
        Scene::Waiting | Scene::Serving | Scene::Standby => {}
        Scene::Withdrawn => {
            let _ = storage.withdraw();
        }
        Scene::Closed => {
            control.set_quiesce(QuiesceMode::Reset);
            let _ = volume.close();
        }
    }
    ticks(&mut volume, &control, 8);
    let seen = Seen {
        before,
        unattached,
        authority: volume.authority_state(),
        readiness: volume.readiness(),
        word: read(&storage.readiness),
        reservation: reservation(&storage),
        gate_commands: registry.borrow().log.len(),
        medium: medium(&control) + registry.borrow().admissions.len(),
    };
    drop(volume);
    seen
}

#[unit_fixture]
/// The premises every scene shares: the storage was unattached before the attach and granted the reservation then, and the gate has not passed, so no medium command and no medium admission exists.
fn premises(scene: Scene, seen: &Seen, authority: Serving, gate_commands: usize) {
    assert_eq!(
        seen.before, UNATTACHED,
        "premise, {scene:?}: the storage's word is unattached before the attach"
    );
    assert_eq!(
        seen.unattached, None,
        "premise, {scene:?}: the storage grants the reservation before the attach"
    );
    assert_eq!(
        seen.authority, authority,
        "premise, {scene:?}: the serving machine's state"
    );
    assert_eq!(
        seen.gate_commands, gate_commands,
        "premise, {scene:?}: the reservation commands the gate submitted"
    );
    assert_eq!(
        seen.medium, 0,
        "premise, {scene:?}: the gate has not passed, so the device took no medium command"
    );
}

#[test]
fn a_detached_word_under_recovering_that_a_withdraw_or_close_moved_refuses_fills_closed() {
    let ended = [WordEvent::Withdraw, WordEvent::Close].map(|event| {
        let word = Word::default();
        word.set_authority(Serving::Recovering, 1);
        let moved = word.apply(event);
        (event, moved, read(&word))
    });
    for (event, moved, after) in ended {
        let state = match event {
            WordEvent::Withdraw => State::Withheld,
            _ => State::Closed,
        };
        assert_eq!(
            moved,
            Ok(state),
            "premise, {event:?}: the event moves the Detached word"
        );
        assert_eq!(
            after,
            Reading {
                state,
                gate_runs: false,
                refusal: Some(ReserveError::Closed),
            },
            "{event:?}: a word that left Detached during the gate refuses fills Closed and counts no gate"
        );
    }
}

#[test]
fn an_attached_volume_waiting_at_detached_for_its_gate_refuses_reservations_bootstrapping() {
    let waiting = observe(Scene::Waiting);
    let serving = observe(Scene::Serving);
    let standby = observe(Scene::Standby);
    premises(Scene::Waiting, &waiting, Serving::PreBoundary, 1);
    premises(Scene::Serving, &serving, Serving::Serving, 0);
    premises(Scene::Standby, &standby, Serving::PreBoundary, 0);
    for (scene, seen) in [
        (Scene::Waiting, &waiting),
        (Scene::Serving, &serving),
        (Scene::Standby, &standby),
    ] {
        assert_eq!(
            seen.readiness,
            State::Detached,
            "{scene:?}: an attached volume whose gate has not passed reads Detached"
        );
        assert_eq!(
            seen.word,
            gated(ReserveError::Bootstrapping),
            "{scene:?}: the attached storage's word counts the gate as running and refuses fills Bootstrapping"
        );
        assert_eq!(
            seen.reservation,
            Some(ReserveError::Bootstrapping),
            "{scene:?}: a reservation on the attached storage refuses Bootstrapping before the gate passes"
        );
    }
}

#[test]
fn a_withdrawal_or_close_during_the_gate_refuses_reservations_closed() {
    let withdrawn = observe(Scene::Withdrawn);
    let closed = observe(Scene::Closed);
    premises(Scene::Withdrawn, &withdrawn, Serving::PreBoundary, 1);
    premises(Scene::Closed, &closed, Serving::PreBoundary, 1);
    for (scene, seen, state) in [
        (Scene::Withdrawn, &withdrawn, State::Withheld),
        (Scene::Closed, &closed, State::Closed),
    ] {
        assert_eq!(
            seen.readiness, state,
            "premise, {scene:?}: the word left Detached during the gate"
        );
        assert_eq!(
            seen.word,
            Reading {
                state,
                gate_runs: false,
                refusal: Some(ReserveError::Closed),
            },
            "{scene:?}: a word that left Detached during the gate refuses fills Closed and counts no gate"
        );
        assert_eq!(
            seen.reservation,
            Some(ReserveError::Closed),
            "{scene:?}: a reservation on the storage refuses Closed after the word left Detached"
        );
    }
}

/// The control of the premise that the unattached storage grants the reservation: a scene's record that holds
/// a refusal there fails `premises` at that premise.
#[test]
#[should_panic(expected = "the storage grants the reservation before the attach")]
fn a_scene_whose_storage_refused_the_reservation_before_the_attach_fails_its_premises() {
    let mut waiting = observe(Scene::Waiting);
    waiting.unattached = Some(ReserveError::Bootstrapping);
    premises(Scene::Waiting, &waiting, Serving::PreBoundary, 1);
}
