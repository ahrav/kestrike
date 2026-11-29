//! `Storage::advance_coverage` in every state of one attach.
//!
//! The `# Errors` sentence of `Storage::advance_coverage`: "`NotReady` before the attached
//! volume's replay began, its attach gate included, and `Closed` once its attempt is withheld or closed, [...]
//! none changes the position."
//!
//! Every run uses the storage of storage/owner_fixture.rs, drives its readiness word through the machine's
//! events as storage/readiness_tests.rs does, and after each advance reads the applied position from the
//! pool's shared journal words.
//!
//! - The first test offers an advance in every state of one attach: while the attach gate runs, in `Loading`,
//!   in `Loaded`, in `Replaying`, in `Live`, and after `Storage::withdraw`. The first three must refuse
//!   `NotReady` with the position at 0, the advances in `Replaying` and `Live` must raise it to 1 and to 2,
//!   and the advance after the withdrawal must refuse `Closed` with the position at 2.
//! - The second test ends the attempt by the readiness `Close` event instead, with storage admission open,
//!   after one refused advance in `Loaded`.
//! - The counterpart runs the scenario's events and offers no advance before replay begins and none after the
//!   attempt ended: every advance it makes is accepted.
//!
//! Each run collects what it saw into plain values, lets the storage go, and the test asserts last.

use std::sync::atomic::Ordering;

use super::coverage::{Advance, CoverageError};
use super::readiness::{Event, State};
use crate::failover::serving::State as Serving;

/// The readiness state an advance was offered in, what it returned and the applied position read after it.
type Step = (State, Result<Advance, CoverageError>, u64);

/// One step of a run.
#[derive(Clone, Copy)]
enum Do {
    /// Publish the recovering authority of an attach whose gate has not passed.
    Gate,
    /// Apply one readiness event, which the machine must accept.
    Apply(Event),
    /// `Storage::withdraw`.
    Withdraw,
    /// Offer an advance to this position.
    Advance(u64),
}

const BEGIN: Event = Event::BeginReplay {
    matches: true,
    rows: 3,
};

/// Runs `script` on one storage. `Err` names a premise that did not form: an event the machine refused, or
/// a storage whose admission closed.
fn run(script: &[Do]) -> Result<Vec<Step>, String> {
    let storage = super::owner_fixture::storage(8);
    let mut steps = Vec::new();
    for step in script {
        match *step {
            Do::Gate => storage.readiness.set_authority(Serving::Recovering, 1),
            Do::Apply(event) => {
                storage
                    .readiness
                    .apply(event)
                    .map_err(|error| format!("{event:?} was refused: {error:?}"))?;
            }
            Do::Withdraw => {
                storage.withdraw();
            }
            Do::Advance(position) => {
                let state = storage.readiness.state();
                let result = storage.advance_coverage(position);
                let applied = storage
                    .pool()
                    .journal_words()
                    .applied
                    .load(Ordering::Acquire);
                steps.push((state, result, applied));
            }
        }
    }
    if storage.is_closed() {
        return Err("storage admission closed during the run".into());
    }
    Ok(steps)
}

#[test]
fn an_advance_before_replay_begins_or_after_a_withdrawal_is_refused_and_moves_no_position() {
    let steps = run(&[
        Do::Gate,
        Do::Advance(1),
        Do::Apply(Event::Attach),
        Do::Advance(1),
        Do::Apply(Event::LoadComplete),
        Do::Advance(1),
        Do::Apply(BEGIN),
        Do::Advance(1),
        Do::Apply(Event::CompleteReplay),
        Do::Advance(2),
        Do::Withdraw,
        Do::Advance(3),
    ]);
    let steps = steps.expect("premise: the readiness machine accepts one attach's events in order");
    assert_eq!(
        steps.iter().map(|step| step.0).collect::<Vec<_>>(),
        [
            State::Detached,
            State::Loading,
            State::Loaded,
            State::Replaying,
            State::Live,
            State::Withheld,
        ],
        "premise: the advances are offered in the six states the scenario names"
    );
    assert_eq!(
        steps[0],
        (State::Detached, Err(CoverageError::NotReady), 0),
        "NotReady while the attach gate runs, and the position is unchanged"
    );
    assert_eq!(
        steps[1],
        (State::Loading, Err(CoverageError::NotReady), 0),
        "NotReady before the attached volume's replay began (Loading), and the position is unchanged"
    );
    assert_eq!(
        steps[2],
        (State::Loaded, Err(CoverageError::NotReady), 0),
        "NotReady before the attached volume's replay began (Loaded), and the position is unchanged"
    );
    assert_eq!(
        steps[3..5],
        [
            (State::Replaying, Ok(Advance::Advanced), 1),
            (State::Live, Ok(Advance::Advanced), 2),
        ],
        "once replay began the advance to 1 raises a position the refused advances left at 0"
    );
    assert_eq!(
        steps[5],
        (State::Withheld, Err(CoverageError::Closed), 2),
        "Closed once the attempt is withheld, and the position is unchanged"
    );
}

#[test]
fn an_advance_after_the_attempt_closed_is_refused_closed_with_admission_open() {
    let steps = run(&[
        Do::Apply(Event::Attach),
        Do::Apply(Event::LoadComplete),
        Do::Advance(4),
        Do::Apply(BEGIN),
        Do::Advance(5),
        Do::Apply(Event::Close),
        Do::Advance(6),
    ]);
    let steps = steps.expect("premise: the events are accepted and storage admission stays open");
    assert_eq!(
        steps[0],
        (State::Loaded, Err(CoverageError::NotReady), 0),
        "NotReady in Loaded, load complete and replay not begun, and the position is unchanged"
    );
    assert_eq!(
        steps[1],
        (State::Replaying, Ok(Advance::Advanced), 5),
        "the first accepted advance finds the position the refused advance left at 0"
    );
    assert_eq!(
        steps[2],
        (State::Closed, Err(CoverageError::Closed), 5),
        "Closed once the attempt is closed, and the position is unchanged"
    );
}

#[test]
fn the_same_attach_with_advances_only_while_replay_runs_accepts_each() {
    let steps = run(&[
        Do::Gate,
        Do::Apply(Event::Attach),
        Do::Apply(Event::LoadComplete),
        Do::Apply(BEGIN),
        Do::Advance(1),
        Do::Apply(Event::CompleteReplay),
        Do::Advance(2),
        Do::Withdraw,
    ]);
    let steps = steps.expect("premise: the readiness machine accepts one attach's events in order");
    assert_eq!(
        steps,
        [
            (State::Replaying, Ok(Advance::Advanced), 1),
            (State::Live, Ok(Advance::Advanced), 2),
        ],
        "between the replay's begin and the attempt's end every advance is accepted"
    );
}
