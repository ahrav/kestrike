//! The keeper of an ended child's unpublished final status, [`Unpublished`], beside a core: which ends it takes
//! a status at, and for which incarnation it hands a status out.

use super::table_tests::{S, end, inc, policy, published, start, tick, wake};
use super::{Core, Event, Output, State, Unpublished};
use crate::failover::records::VolumeId;
use crate::failover::report::{Ended, Phase};
use crate::host::link::Status;
use crate::host::time_namespace::Source;
use crate::net::ownership::Shard;

/// The final status of incarnation `of`, held, with a payload no rebuilt status carries: counts above zero and
/// the label of its own exit, a held end.
fn held(of: u64) -> Box<Status> {
    let volume = VolumeId::new("vol-1").unwrap();
    let run = (41, inc(of));
    Box::new(Status {
        io: 7,
        completions: 5,
        pending: 3,
        ended: Some(Ended::Held),
        ..Status::idle(Shard::new(1).unwrap(), volume, run, Phase::Held)
    })
}

fn publish(of: u64) -> Option<Output> {
    Some(Output::Publish {
        incarnation: inc(of),
    })
}

/// A keeper holds nothing before any end. It gives the end of a child that returned its final status
/// unpublished to the core as the event of that child's incarnation, that time, that label and the status's
/// incarnation, and then hands the status out for that incarnation and for no other.
#[test]
fn a_publish_for_the_kept_incarnation_gets_the_status_and_one_for_another_gets_none() {
    let mut core = Core::new(policy(), None, &Source::INITIAL).unwrap();
    let mut keeper = Unpublished::new();
    assert_eq!(keeper.status(inc(7)), None);
    assert_eq!(core.step(tick(7)), start(7, None));
    let label = Some(Ended::Held);
    let mut stated = core.clone();
    assert_eq!(stated.step(end(7, 5 * S, label, Some(7))), publish(7));
    assert_eq!(
        keeper.end(&mut core, inc(7), 5 * S, label, Some(held(7))),
        publish(7)
    );
    assert_eq!(core, stated);
    assert_eq!(keeper.status(inc(7)), Some(&*held(7)));
    assert_eq!(keeper.status(inc(6)), None);
    assert_eq!(keeper.status(inc(8)), None);
    // Handing the status out keeps it for the next try.
    assert_eq!(keeper.status(inc(7)), Some(&*held(7)));
}

/// The end of the next child replaces what the keeper held: the earlier incarnation's status is gone and the
/// later one's is handed out, with its own counts. That end's label is the one given with the end, a fault,
/// and not the `ended` its status carries, so the restart behind the hand-over carries the fault.
#[test]
fn a_new_end_replaces_the_kept_status() {
    let mut core = Core::new(policy(), None, &Source::INITIAL).unwrap();
    let mut keeper = Unpublished::new();
    assert_eq!(core.step(tick(7)), start(7, None));
    let label = Some(Ended::Held);
    assert_eq!(
        keeper.end(&mut core, inc(7), 5 * S, label, Some(held(7))),
        publish(7)
    );
    assert_eq!(core.step(published(7, true)), wake(6 * S));
    assert_eq!(core.step(tick(6 * S)), start(6 * S, label));
    let later = Box::new(Status {
        io: 19,
        completions: 17,
        pending: 0,
        ..*held(6 * S)
    });
    let fault = Some(Ended::Fault);
    assert_eq!(
        keeper.end(&mut core, inc(6 * S), 9 * S, fault, Some(later.clone())),
        publish(6 * S)
    );
    assert_eq!(keeper.status(inc(7)), None);
    assert_eq!(keeper.status(inc(6 * S)), Some(&*later));
    assert_eq!(core.step(published(6 * S, true)), wake(11 * S));
    assert_eq!(core.step(tick(11 * S)), start(11 * S, fault));
}

/// The end of a child that returned no unpublished status opens no hand-over and leaves the keeper with
/// none, the status of an earlier end included. The restart behind it carries that end's label.
#[test]
fn an_end_with_no_status_leaves_none() {
    let mut core = Core::new(policy(), None, &Source::INITIAL).unwrap();
    let mut keeper = Unpublished::new();
    assert_eq!(core.step(tick(7)), start(7, None));
    let held_end = Some(Ended::Held);
    assert_eq!(
        keeper.end(&mut core, inc(7), 5 * S, held_end, Some(held(7))),
        publish(7)
    );
    assert_eq!(core.step(published(7, true)), wake(6 * S));
    assert_eq!(core.step(tick(6 * S)), start(6 * S, held_end));
    let label = Some(Ended::Stopped);
    assert_eq!(
        keeper.end(&mut core, inc(6 * S), 9 * S, label, None),
        wake(11 * S)
    );
    assert_eq!(keeper.status(inc(7)), None);
    assert_eq!(keeper, Unpublished::new());
    assert_eq!(core.step(tick(11 * S)), start(11 * S, label));
}

/// An end that arrives out of place while a hand-over is pending, one with no status and one with another
/// incarnation's, leaves the core and the kept status as they were: the next try and the try the cell accepts
/// still carry the ended child's status, and the restart follows the close. An end out of place in the backoff
/// behind the close leaves both as they were as well.
#[test]
fn an_end_out_of_place_during_a_hand_over_leaves_the_kept_status_and_the_hand_over() {
    let mut core = Core::new(policy(), None, &Source::INITIAL).unwrap();
    let mut keeper = Unpublished::new();
    assert_eq!(core.step(tick(3 * S)), start(3 * S, None));
    let label = Some(Ended::Held);
    assert_eq!(
        keeper.end(&mut core, inc(3 * S), 5 * S, label, Some(held(3 * S))),
        publish(3 * S)
    );
    let pending = core.clone();
    assert_eq!(
        keeper.end(&mut core, inc(3 * S), 5 * S + 1, None, None),
        None
    );
    let fault = Some(Ended::Fault);
    assert_eq!(
        keeper.end(&mut core, inc(9 * S), 5 * S + 2, fault, Some(held(9 * S))),
        None
    );
    assert_eq!(core, pending);
    assert_eq!(keeper.status(inc(3 * S)), Some(&*held(3 * S)));
    assert_eq!(keeper.status(inc(9 * S)), None);
    assert_eq!(core.step(published(3 * S, false)), publish(3 * S));
    assert_eq!(keeper.status(inc(3 * S)), Some(&*held(3 * S)));
    assert_eq!(core.step(published(3 * S, true)), wake(6 * S));
    let closed = core.clone();
    assert_eq!(
        keeper.end(&mut core, inc(3 * S), 5 * S + 3, None, None),
        None
    );
    assert_eq!(core, closed);
    assert_eq!(keeper.status(inc(3 * S)), Some(&*held(3 * S)));
    assert_eq!(core.step(tick(6 * S)), start(6 * S, label));
}

/// The end of an earlier incarnation, given again while the next child runs, leaves the core and the keeper
/// as they were, with no status, with a third incarnation's and with the running child's own: the keeper
/// reads the ended child from the end and not from the status given with it. The child runs on, and its own
/// end hands over its own status.
#[test]
fn an_end_of_another_incarnation_while_a_child_runs_leaves_the_child_and_the_kept_status() {
    let mut core = Core::new(policy(), None, &Source::INITIAL).unwrap();
    let mut keeper = Unpublished::new();
    assert_eq!(core.step(tick(3 * S)), start(3 * S, None));
    let label = Some(Ended::Held);
    assert_eq!(
        keeper.end(&mut core, inc(3 * S), 5 * S, label, Some(held(3 * S))),
        publish(3 * S)
    );
    assert_eq!(core.step(published(3 * S, true)), wake(6 * S));
    assert_eq!(core.step(tick(6 * S)), start(6 * S, label));
    let (running, kept) = (core.clone(), keeper.clone());
    assert_eq!(keeper.end(&mut core, inc(3 * S), 7 * S, None, None), None);
    for of in [9 * S, 6 * S] {
        assert_eq!(
            keeper.end(&mut core, inc(3 * S), 7 * S, label, Some(held(of))),
            None,
            "with the status of {of}"
        );
        assert_eq!(
            (&core, &keeper),
            (&running, &kept),
            "with the status of {of}"
        );
    }
    assert_eq!(keeper.status(inc(3 * S)), Some(&*held(3 * S)));
    assert_eq!(keeper.status(inc(6 * S)), None);
    assert_eq!(
        keeper.end(&mut core, inc(6 * S), 8 * S, label, Some(held(6 * S))),
        publish(6 * S)
    );
    assert_eq!(keeper.status(inc(6 * S)), Some(&*held(6 * S)));
    assert_eq!(keeper.status(inc(3 * S)), None);
}

/// The running child's own end that carries a status of another incarnation, here a later one, is that
/// child's end all the same: the core takes the event the keeper states, opens no hand-over and backs off, and
/// the keeper gives up the earlier child's status and hands none out for the ended child.
#[test]
fn the_running_child_s_end_with_another_incarnation_s_status_backs_off_and_hands_nothing_over() {
    let mut core = Core::new(policy(), None, &Source::INITIAL).unwrap();
    let mut keeper = Unpublished::new();
    assert_eq!(core.step(tick(3 * S)), start(3 * S, None));
    let label = Some(Ended::Held);
    assert_eq!(
        keeper.end(&mut core, inc(3 * S), 5 * S, label, Some(held(3 * S))),
        publish(3 * S)
    );
    assert_eq!(core.step(published(3 * S, true)), wake(6 * S));
    assert_eq!(core.step(tick(6 * S)), start(6 * S, label));
    let mut stated = core.clone();
    assert_eq!(
        stated.step(end(6 * S, 8 * S, label, Some(9 * S))),
        wake(10 * S)
    );
    assert_eq!(
        keeper.end(&mut core, inc(6 * S), 8 * S, label, Some(held(9 * S))),
        wake(10 * S)
    );
    assert_eq!(core, stated);
    assert_eq!(keeper.status(inc(6 * S)), None);
    assert_eq!(keeper.status(inc(3 * S)), None);
    assert_eq!(core.step(tick(10 * S)), start(10 * S, label));
}

/// Behind a forwarded stop request the keeper takes a status at the stopping child's own end alone. The end of
/// an earlier incarnation, with a third incarnation's status and with the stopping child's own, leaves the
/// core and the keeper as they were. The stopping child's own end exits with no publish try and leaves the
/// keeper with that child's status in place of the earlier one.
#[test]
fn behind_a_forwarded_stop_request_only_the_stopping_child_s_end_replaces_the_kept_status() {
    let mut core = Core::new(policy(), None, &Source::INITIAL).unwrap();
    let mut keeper = Unpublished::new();
    assert_eq!(core.step(tick(3 * S)), start(3 * S, None));
    let label = Some(Ended::Held);
    assert_eq!(
        keeper.end(&mut core, inc(3 * S), 5 * S, label, Some(held(3 * S))),
        publish(3 * S)
    );
    assert_eq!(core.step(published(3 * S, true)), wake(6 * S));
    assert_eq!(core.step(tick(6 * S)), start(6 * S, label));
    assert_eq!(core.step(Event::Stop), Some(Output::Forward));
    let (stopping, kept) = (core.clone(), keeper.clone());
    for of in [9 * S, 6 * S] {
        assert_eq!(
            keeper.end(&mut core, inc(3 * S), 7 * S, label, Some(held(of))),
            None,
            "with the status of {of}"
        );
        assert_eq!(
            (&core, &keeper),
            (&stopping, &kept),
            "with the status of {of}"
        );
    }
    assert_eq!(keeper.status(inc(3 * S)), Some(&*held(3 * S)));
    let stopped = Some(Ended::Stopped);
    assert_eq!(
        keeper.end(&mut core, inc(6 * S), 8 * S, stopped, Some(held(6 * S))),
        Some(Output::Exit)
    );
    assert_eq!(*core.state(), State::Stopped);
    assert_eq!(keeper.status(inc(6 * S)), Some(&*held(6 * S)));
    assert_eq!(keeper.status(inc(3 * S)), None);
}
