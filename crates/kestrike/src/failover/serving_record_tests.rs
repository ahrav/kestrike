//! A record-basis crossing drops the issued window and blocks admission until a naming read.

use crate::failover::bounds::Bounds;
use crate::failover::evidence::Pair;
use crate::failover::evidence_tests::pair;
use crate::failover::serving::{
    Cause, Denial, Effect, Event, Machine, MetadataKind, Operation, Outcome, OwnReport, Readiness,
    Reason, Rejection, State, Token,
};
use crate::storage::volume_fixture::{BUFFER, device_with};
use crate::storage::{Basis, Disk, Fenced, next_session};

const DELTA: u64 = 100;
const SENT: u64 = 30;

fn own() -> Pair {
    pair(2, 4, 2)
}

fn bounds() -> Bounds {
    Bounds::new(4, 2, DELTA, 10, 20, 5).unwrap()
}

fn record() -> Fenced {
    let (disk, control) = device_with(7, BUFFER);
    control.state_single_reach(own(), crate::failover::records::Reach::Instance);
    let reach = disk
        .single_reach()
        .expect("premise: the disk states single reach");
    Fenced::single_reach(&reach, own()).expect("premise: the statement names own()")
}

fn issued() -> (Machine, Token) {
    let machine = Machine::issued(bounds(), &next_session(), own());
    let token = machine.token().expect("an issued machine holds its token");
    assert_eq!(window(&machine), (Some(0), Some(DELTA), None), "premise");
    (machine, token)
}

fn recovering(fenced: &Fenced) -> (Machine, Token) {
    let (mut machine, token) = issued();
    assert_eq!(
        machine.cross_boundary(fenced),
        Outcome::Moved {
            to: State::Recovering,
            effect: Effect::None
        },
        "premise: the fencing boundary enters Recovering"
    );
    (machine, token)
}

fn serving(fenced: &Fenced) -> (Machine, Token) {
    let (mut machine, token) = recovering(fenced);
    machine.step(Event::Readiness(Readiness::ReadReady { token }));
    assert_eq!(machine.state(), State::Serving, "premise: read readiness");
    (machine, token)
}

fn window(machine: &Machine) -> (Option<u64>, Option<u64>, Option<u64>) {
    (
        machine.window_start(),
        machine.window_end(),
        machine.expired_at(),
    )
}

fn root(machine: &Machine, token: Token, now: u64) -> Outcome {
    machine.clone().step(Event::Metadata {
        token,
        now,
        kind: MetadataKind::CheckpointRoot,
    })
}

#[unit_fixture]
fn denied(denial: Denial) -> Outcome {
    Outcome::Rejected(Rejection::AuthorityDenied(denial))
}

fn renewed(state: State, until: u64) -> Outcome {
    Outcome::Moved {
        to: state,
        effect: Effect::Renew { until },
    }
}

#[unit_fixture]
fn own_report(submitted_at: u64) -> Event {
    Event::OwnHolder(OwnReport {
        pair: own(),
        lineage: 1,
        submitted_at,
        certified_at: submitted_at,
    })
}

#[test]
fn a_record_basis_crossing_drops_the_issued_window_and_admits_nothing_before_a_naming_read() {
    assert_eq!(issued().0.basis(), None, "no basis before the crossing");
    let (machine, token) = recovering(&record());
    assert_eq!(machine.basis(), Some(Basis::Record));
    assert_eq!(window(&machine), (None, None, None));
    for now in [0, SENT, DELTA - 1] {
        assert_eq!(
            root(&machine, token, now),
            denied(Denial::WindowExpired),
            "no window from the crossing to the first naming answer, at {now}"
        );
    }
    let (report, token) = recovering(&Fenced::assumed_for(own()));
    assert_eq!(report.basis(), Some(Basis::Report));
    assert_eq!(
        window(&report),
        (Some(0), Some(DELTA), None),
        "a Report-basis crossing keeps the gate's window"
    );
    assert_eq!(root(&report, token, 0), Outcome::Admitted(token));
}

#[test]
fn a_naming_read_opens_the_window_from_its_send_time_in_recovering_and_serving() {
    for (mut machine, token) in [recovering(&record()), serving(&record())] {
        let state = machine.state();
        assert_eq!(
            machine.step(Event::Refresh { at: SENT }),
            renewed(state, SENT + DELTA)
        );
        assert_eq!(window(&machine), (Some(SENT), Some(SENT + DELTA), None));
        assert_eq!(machine.state(), state, "a renewal moves no state");
        assert_eq!(
            root(&machine, token, SENT - 1),
            denied(Denial::WindowNotStarted)
        );
        assert_eq!(root(&machine, token, SENT), Outcome::Admitted(token));
        assert_eq!(
            root(&machine, token, SENT + DELTA - 1),
            Outcome::Admitted(token)
        );
        assert_eq!(
            root(&machine, token, SENT + DELTA),
            denied(Denial::WindowExpired),
            "the window is half open at sent_at + delta"
        );
    }
    let (mut machine, token) = serving(&record());
    machine.step(Event::Refresh { at: SENT });
    for operation in [Operation::Get, Operation::Read] {
        assert_eq!(machine.admit_at(operation, token, SENT), Ok(token));
        assert_eq!(
            machine.admit_at(operation, token, SENT + DELTA),
            Err(Denial::WindowExpired),
            "{operation:?}"
        );
    }
}

#[test]
fn a_naming_read_renews_by_the_later_start_and_the_later_end() {
    let (mut machine, _) = serving(&record());
    machine.step(Event::Refresh { at: SENT + 20 });
    assert_eq!(
        machine.step(Event::Refresh { at: SENT }),
        renewed(State::Serving, SENT + 20 + DELTA),
        "a read sent earlier and answered later keeps the later end"
    );
    assert_eq!(
        window(&machine),
        (Some(SENT + 20), Some(SENT + 20 + DELTA), None),
        "and the later start"
    );
    assert_eq!(
        machine.step(Event::Refresh { at: SENT + 50 }),
        renewed(State::Serving, SENT + 50 + DELTA)
    );
    assert_eq!(
        window(&machine),
        (Some(SENT + 50), Some(SENT + 50 + DELTA), None)
    );
}

#[test]
fn a_naming_read_sent_at_or_before_the_last_close_renews_nothing() {
    let (mut machine, token) = serving(&record());
    machine.step(Event::Refresh { at: 10 });
    assert_eq!(
        machine.step(Event::ReadFailed { sent_at: SENT }),
        Outcome::Stayed(Reason::WindowClosed)
    );
    for at in [10, SENT - 1, SENT] {
        assert_eq!(
            machine.step(Event::Refresh { at }),
            Outcome::Stayed(Reason::BeforeExpiry),
            "a read sent at {at}"
        );
        assert_eq!(window(&machine), (Some(10), Some(SENT), Some(SENT)));
    }
    assert_eq!(root(&machine, token, SENT), denied(Denial::WindowExpired));
    assert_eq!(
        machine.step(Event::Refresh { at: SENT + 1 }),
        renewed(State::Serving, SENT + 1 + DELTA),
        "a retry sent after the close renews from its own send time"
    );
    assert_eq!(root(&machine, token, SENT + 1), Outcome::Admitted(token));
    let fault = SENT + 60;
    assert_eq!(
        machine.step(Event::Expire { now: fault }),
        Outcome::Stayed(Reason::WindowClosed),
        "a clock fault or a detected suspend closes through the expiry step"
    );
    assert_eq!(
        machine.step(Event::Refresh { at: fault }),
        Outcome::Stayed(Reason::BeforeExpiry)
    );
    assert_eq!(root(&machine, token, fault), denied(Denial::WindowExpired));
    assert_eq!(
        machine.step(Event::Refresh { at: fault + 1 }),
        renewed(State::Serving, fault + 1 + DELTA),
        "a read sent after the resume renews"
    );
}

#[test]
fn a_failed_read_closes_the_window_at_its_send_time_and_keeps_the_state() {
    let (mut machine, token) = serving(&record());
    machine.step(Event::Refresh { at: 10 });
    assert_eq!(
        machine.step(Event::ReadFailed { sent_at: SENT }),
        Outcome::Stayed(Reason::WindowClosed)
    );
    assert_eq!(window(&machine), (Some(10), Some(SENT), Some(SENT)));
    assert_eq!(
        (machine.state(), machine.token(), machine.cause()),
        (State::Serving, Some(token), None)
    );
    assert_eq!(
        machine.admit_at(Operation::Read, token, SENT - 1),
        Ok(token)
    );
    assert_eq!(
        machine.admit_at(Operation::Read, token, SENT),
        Err(Denial::WindowExpired)
    );
    let (mut recovering, token) = recovering(&record());
    assert_eq!(
        recovering.step(Event::ReadFailed { sent_at: 5 }),
        Outcome::Stayed(Reason::WindowClosed),
        "a failure before any naming answer records its close"
    );
    assert_eq!(window(&recovering), (None, None, Some(5)));
    assert_eq!(
        recovering.step(Event::Refresh { at: 5 }),
        Outcome::Stayed(Reason::BeforeExpiry)
    );
    recovering.step(Event::Refresh { at: 6 });
    assert_eq!(root(&recovering, token, 6), Outcome::Admitted(token));
}

#[test]
fn a_failed_read_sent_at_or_before_the_window_start_changes_nothing() {
    let (mut machine, token) = serving(&record());
    machine.step(Event::Refresh { at: SENT });
    for sent_at in [SENT - 20, SENT] {
        assert_eq!(
            machine.step(Event::ReadFailed { sent_at }),
            Outcome::Stayed(Reason::Availability),
            "a later-sent read already renewed the window past a failure sent at {sent_at}"
        );
        assert_eq!(window(&machine), (Some(SENT), Some(SENT + DELTA), None));
    }
    assert_eq!(
        machine.admit_at(Operation::Read, token, SENT + DELTA - 1),
        Ok(token)
    );
    assert_eq!(
        machine.step(Event::ReadFailed { sent_at: SENT + 1 }),
        Outcome::Stayed(Reason::WindowClosed)
    );
    assert_eq!(
        window(&machine),
        (Some(SENT), Some(SENT + 1), Some(SENT + 1))
    );
}

#[test]
fn an_own_holder_report_is_rejected_and_moves_no_bound() {
    for (mut machine, _) in [recovering(&record()), serving(&record())] {
        let state = machine.state();
        machine.step(Event::Refresh { at: SENT });
        let before = window(&machine);
        assert_eq!(
            machine.step(own_report(SENT + 10)),
            Outcome::Rejected(Rejection::Unsupported { state })
        );
        assert_eq!(window(&machine), before, "{state:?}");
        assert_eq!(machine.state(), state);
    }
}

#[test]
fn reads_leave_the_window_of_a_machine_before_its_boundary_or_after_its_withdrawal_or_close() {
    let gated = Machine::gated(bounds(), &next_session(), own());
    let (mut withdrawn, token) = serving(&record());
    withdrawn.step(Event::Refresh { at: 10 });
    withdrawn.step(Event::Withdraw(Cause::Flipped));
    let (mut closed, _) = serving(&record());
    closed.step(Event::Refresh { at: 10 });
    closed.step(Event::Close);
    for mut machine in [gated, withdrawn, closed] {
        let (state, before) = (machine.state(), window(&machine));
        for event in [
            Event::Refresh { at: SENT },
            Event::ReadFailed { sent_at: SENT + 1 },
            Event::Refresh { at: SENT + 2 },
        ] {
            assert_eq!(
                machine.step(event),
                Outcome::Stayed(Reason::Availability),
                "{state:?}: {event:?}"
            );
            assert_eq!((machine.state(), window(&machine)), (state, before));
        }
        assert_eq!(
            machine.admit_at(Operation::Read, token, SENT + 2),
            Err(Denial::NotServing(state)),
            "no later read reopens a {state:?} machine"
        );
    }
}

#[test]
fn both_read_events_update_the_withhold_alike_on_either_basis() {
    let (mut record, _) = serving(&record());
    let (mut report, _) = serving(&Fenced::assumed_for(own()));
    for event in [
        Event::ReadFailed { sent_at: 10 },
        Event::Refresh { at: 5 },
        Event::ReadFailed { sent_at: 20 },
        Event::Refresh { at: SENT },
    ] {
        record.step(event);
        report.step(event);
        assert_eq!(record.withhold(), report.withhold(), "{event:?}");
    }
    assert_eq!(record.withhold().refreshed_at(), Some(SENT));
    assert_eq!(record.withhold().failed_at(), None);
}

#[test]
fn a_report_basis_window_keeps_both_bounds_across_refresh_and_read_failed() {
    let report = Fenced::assumed_for(own());
    for (mut machine, token) in [recovering(&report), serving(&report)] {
        let state = machine.state();
        assert_eq!(machine.step(own_report(10)), renewed(state, 10 + DELTA));
        let before = window(&machine);
        assert_eq!(before, (Some(10), Some(10 + DELTA), None));
        for event in [
            Event::Refresh { at: SENT },
            Event::ReadFailed { sent_at: SENT + 10 },
            Event::Refresh { at: SENT + 20 },
        ] {
            assert_eq!(
                machine.step(event),
                Outcome::Stayed(Reason::Availability),
                "{state:?}: {event:?}"
            );
            assert_eq!(window(&machine), before, "{state:?}: {event:?}");
        }
        assert_eq!(
            root(&machine, token, 10 + DELTA - 1),
            Outcome::Admitted(token)
        );
        assert_eq!(
            root(&machine, token, SENT + 20 + DELTA - 1),
            denied(Denial::WindowExpired),
            "a read event extends no Report-basis window in {state:?}"
        );
    }
}
