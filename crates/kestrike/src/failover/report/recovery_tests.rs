//! The report tests cover refusals returned by `Restart::run` and `Takeover::run` and refusals constructed from check
//! variants.

use super::*;
use crate::failover::admission::AdmissionError;
use crate::failover::report::tests::bare;
use crate::failover::report::{RecordedRole, VolumeEntry};
use crate::failover::restart::tests::{self as restart_tests, Card, sample, shard_record};
use crate::failover::restart::{Driver, Failed, Local};
use crate::failover::retire::{Target, Trigger};
use crate::failover::takeover::tests::{
    self as takeover_tests, a_holds_c_registered, c_host, c_pair, stored_c, takeover_of, with_c,
};
use crate::net::ownership::session_of;
use crate::storage::SessionRefusal;
use crate::storage::store::Refusal;
use crate::storage::store::sim::Arm;
use crate::storage::store_tests::client;

/// The entry `recovery` fills encodes and decodes to itself, so the field rules accept it.
#[track_caller]
fn round_trips(recovery: Recovery) {
    let entry = VolumeEntry {
        recovery,
        ..bare("vol-0123456789abcdef0", RecordedRole::Owner)
    };
    assert_eq!(
        VolumeEntry::decode(&entry.encode().unwrap()),
        Ok(entry),
        "{recovery:?}"
    );
}

fn reported_refusal(kind: RecoveryKind, refusal: RecoveryRefusal) -> Recovery {
    let mut status = RecoveryStatus::NO_ATTEMPT;
    status.start(kind, 100);
    status.refuse(refusal);
    let recovery = status.recovery(150);
    round_trips(recovery);
    recovery
}

/// `name` treats the first word of a check's or label's `Debug` text as the variant name.
fn name(value: &dyn core::fmt::Debug) -> String {
    let text = format!("{value:?}");
    text.split(|c: char| !c.is_alphanumeric())
        .next()
        .unwrap()
        .to_owned()
}

/// A takeover whose compare-and-swap reply is lost, whether or not the write committed, reads the takeover check,
/// the unknown store class and the same-host restart its `Takeover::next` names, and the reply authorized no device
/// command. The acknowledged twin reads a completed takeover with no check, next step or store class.
#[test]
fn a_takeover_write_with_a_lost_reply_shows_unknown_and_restart() {
    let faults = crate::storage::store_tests::UNKNOWN.map(Some);
    for fault in faults.into_iter().chain([None]) {
        let lost = fault.is_some();
        let store = restart_tests::store(takeover_tests::shard_record(), with_c());
        takeover_tests::fence_owner(&store);
        let path = takeover_of(&store, c_host());
        if let Some(fault) = fault {
            for arm in [Arm::Pass, Arm::Pass, fault] {
                store.schedule(arm);
            }
        }
        let mut card = takeover_tests::Card::new(c_pair(), &a_holds_c_registered());
        let mut status = RecoveryStatus::NO_ATTEMPT;
        status.start(RecoveryKind::Takeover, 10);
        match path.run(&mut client(&store), &stored_c(), &mut card) {
            Ok(_) => status.complete(),
            Err(refused) => {
                assert!(matches!(path.next(&refused), takeover::Next::Restart(_)));
                status.refuse(RecoveryRefusal::from(&refused));
            }
        }
        let recovery = status.recovery(25);
        round_trips(recovery);
        let (outcome, check, next, store_class) = if lost {
            assert!(
                card.log.is_empty(),
                "the lost reply authorized {:?}",
                card.log
            );
            (
                RecoveryOutcome::Refused,
                Some(RecoveryCheck::TakeOver),
                Some(RecoveryNext::Restart),
                Some(StoreClass::Unknown),
            )
        } else {
            (RecoveryOutcome::Completed, None, None, None)
        };
        assert_eq!(
            recovery,
            Recovery {
                kind: Some(RecoveryKind::Takeover),
                outcome: Some(outcome),
                check,
                next,
                store: store_class,
                attempts: Some(1),
                age_us: Some(15),
            },
            "{fault:?}"
        );
    }
}

/// A takeover of a stale nomination refuses before its compare-and-swap and stops.
#[test]
fn a_stale_takeover_stops() {
    let store = restart_tests::store(takeover_tests::shard_record(), with_c());
    let stale = Target {
        attempts: takeover_tests::shard_record().attempts - 1,
        ..Target::of(&takeover_tests::shard_record())
    };
    let path = takeover_tests::takeover(stale, c_host());
    let mut card = takeover_tests::Card::new(c_pair(), &a_holds_c_registered());
    let refused = path
        .run(&mut client(&store), &stored_c(), &mut card)
        .unwrap_err();
    let recovery = reported_refusal(RecoveryKind::Takeover, RecoveryRefusal::from(&refused));
    assert_eq!(
        (recovery.check, recovery.next, recovery.store),
        (Some(RecoveryCheck::Stale), Some(RecoveryNext::Stop), None)
    );
}

/// A replay and a refusal naming a recovery tenure read `Restart`, as `Takeover::next` returns the restart for them,
/// and a refusal before the compare-and-swap reads `Stop`. A refusal of the last read's record over a successor
/// rule reads `Hold` at the own tenure, as `Takeover::next` returns it, with the store class `successor`, for
/// every rule: the sequence kept the record its own write committed, and the host's next start is held by it.
///
/// A mapping that reads every refusal with a recovery tenure as `Restart` fails each row of the hold. One that
/// holds only over the rules that no first read of a restart judges fails the tenure's, the namespace's and the
/// identity's rows.
#[test]
fn takeover_next_steps_follow_the_restart_rule() {
    use crate::failover::records::SuccessorRule as Rule;
    let target = Target::of(&takeover_tests::shard_record());
    let path = takeover_tests::takeover(target, c_host());
    let judged = [
        (Rule::Ancestry, RecoveryNext::Hold),
        (Rule::Checkpoint, RecoveryNext::Hold),
        (Rule::Pages, RecoveryNext::Hold),
        (Rule::PageCap, RecoveryNext::Hold),
        (Rule::Tenure, RecoveryNext::Hold),
        (Rule::Namespace, RecoveryNext::Hold),
        (Rule::Identity, RecoveryNext::Hold),
    ];
    for (rule, expected) in judged {
        let refused = takeover::Refused {
            check: takeover::Check::Records(StoreError::Successor(rule)),
            recovery: Some(target),
        };
        let reported = reported_refusal(RecoveryKind::Takeover, RecoveryRefusal::from(&refused));
        assert_eq!(
            (reported.next, reported.store),
            (Some(expected), Some(StoreClass::Successor)),
            "{rule:?}"
        );
        let held = matches!(path.next(&refused), takeover::Next::Hold(own) if own == target);
        assert_eq!(held, expected == RecoveryNext::Hold, "{rule:?}");
        let restarts = matches!(path.next(&refused), takeover::Next::Restart(_));
        assert_eq!(restarts, expected == RecoveryNext::Restart, "{rule:?}");
    }
    let rows = [
        (takeover::Check::Restart, None, RecoveryNext::Restart),
        (
            takeover::Check::Records(StoreError::Unavailable),
            None,
            RecoveryNext::Stop,
        ),
        (
            takeover::Check::Records(StoreError::Unavailable),
            Some(target),
            RecoveryNext::Restart,
        ),
        (takeover::Check::Stale, None, RecoveryNext::Stop),
    ];
    for (check, recovery, expected) in rows {
        let refused = takeover::Refused { check, recovery };
        let reported = reported_refusal(RecoveryKind::Takeover, RecoveryRefusal::from(&refused));
        assert_eq!(reported.next, Some(expected), "{refused:?}");
        assert_eq!(
            matches!(path.next(&refused), takeover::Next::Restart(_)),
            expected == RecoveryNext::Restart,
            "{refused:?}"
        );
    }
}

/// Restart refusals read the next step their refusal names: an unavailable record read stops with the unavailable
/// class, exhausted counters request the flip, a failed ready wait holds, and a bump with a lost reply holds with
/// the unknown class.
#[test]
fn restart_refusals_read_their_check_store_class_and_next_step() {
    type Setup = fn(&crate::storage::store::sim::Shared, &mut Card);
    type Row = (
        &'static str,
        u32,
        Setup,
        RecoveryCheck,
        RecoveryNext,
        Option<StoreClass>,
    );
    let rows: [Row; 4] = [
        (
            "unavailable read",
            4,
            |store, _| store.schedule(Arm::Unavailable),
            RecoveryCheck::Records,
            RecoveryNext::Stop,
            Some(StoreClass::Unavailable),
        ),
        (
            "exhausted",
            crate::failover::records::ATTEMPTS_MAX,
            |_, _| {},
            RecoveryCheck::Exhausted,
            RecoveryNext::Flip,
            None,
        ),
        (
            "ready",
            4,
            |_, card| card.stop_at = Some(1),
            RecoveryCheck::Ready,
            RecoveryNext::Hold,
            None,
        ),
        (
            "lost bump reply",
            4,
            |store, _| {
                // The volume read, the shard read and the volume reread after Report #1 precede the bump.
                for arm in [
                    Arm::Pass,
                    Arm::Pass,
                    Arm::Pass,
                    Arm::Timeout { commit: false },
                ] {
                    store.schedule(arm);
                }
            },
            RecoveryCheck::Bump,
            RecoveryNext::Hold,
            Some(StoreClass::Unknown),
        ),
    ];
    for (row, attempts, setup, check, next, store_class) in rows {
        let store = restart_tests::store(shard_record(attempts), restart_tests::volume_record());
        let mut card = Card::new();
        setup(&store, &mut card);
        let refused = restart_tests::restart()
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap_err();
        let recovery = reported_refusal(RecoveryKind::Restart, RecoveryRefusal::from(&refused));
        assert_eq!(
            (recovery.check, recovery.next, recovery.store),
            (Some(check), Some(next), store_class),
            "{row}: {refused:?}"
        );
    }
    let target = Target::of(&shard_record(4));
    for (local, flip, next) in [
        (Local::Retained, Some(target), RecoveryNext::Flip),
        (Local::Absent, None, RecoveryNext::Stop),
    ] {
        let refused = restart::Refused {
            check: restart::Check::Local(local),
            flip,
            recovery: None,
        };
        let recovery = reported_refusal(RecoveryKind::Restart, RecoveryRefusal::from(&refused));
        assert_eq!(
            (recovery.check, recovery.next),
            (Some(RecoveryCheck::Local), Some(next)),
            "{refused:?}"
        );
    }
    let store = restart_tests::store(shard_record(4), restart_tests::volume_record());
    let mut status = RecoveryStatus::NO_ATTEMPT;
    status.start(RecoveryKind::Restart, 10);
    restart_tests::restart()
        .run(&mut client(&store), &sample(), &mut Card::new())
        .unwrap();
    status.complete();
    let completed = status.recovery(30);
    round_trips(completed);
    assert_eq!(
        completed,
        Recovery {
            kind: Some(RecoveryKind::Restart),
            outcome: Some(RecoveryOutcome::Completed),
            attempts: Some(1),
            age_us: Some(20),
            ..Recovery::UNAVAILABLE
        }
    );
}

/// When a fresh refusal requests a flip, the report names the flip as the next step. Without a flip, a refusal of
/// `Restart` or one after the acknowledged bump names the same-host restart, and each refusal before the bump names
/// a stop. `Superseded` names a stop too, directly and under a failed retention: its Confirm reread showed
/// the shard record naming another tenure or active volume, so the next start runs no same-host restart of this
/// volume. A coverage page fenced by a later tenure's activated session shows the same and names a stop, while a
/// fence above the own session that no tenure can activate (an exhausted generation, a candidate epoch) is page
/// damage and keeps the restart, as a malformed page does. A retention failure after a lost bump reply reports its
/// own label, its original's unknown class and its flip request. A page cap that the record checks refuse ahead of
/// the bump reads the label of the fence's refusal of it with a stop, where the fence's refusal behind the bump
/// reads the same-host restart.
#[test]
fn fresh_refusals_read_their_check_store_class_and_next_step() {
    let after_bump = [
        "HostId",
        "Register",
        "Acquire",
        "Report",
        "NotSole",
        "Write",
        "Read",
        "Activation",
        "Confirm",
        "Named",
        "Fencing",
        "Fence",
        "UnresolvedPage",
        "Retention",
    ];
    let target = Target::of(&shard_record(0));
    for (check, _) in fresh_checks(DIRECT[0], TERMINAL[0]) {
        let variant = name(&check);
        let expected = if variant == "Restart" || after_bump.contains(&variant.as_str()) {
            RecoveryNext::Restart
        } else {
            RecoveryNext::Stop
        };
        for (flip, next) in [(None, expected), (Some(target), RecoveryNext::Flip)] {
            let recovery = reported_refusal(
                RecoveryKind::Fresh,
                RecoveryRefusal::from(&fresh::Refused {
                    check: check.clone(),
                    flip,
                }),
            );
            assert_eq!(recovery.next, Some(next), "{check:?} {flip:?}");
            assert_eq!(name(&recovery.check.unwrap()), variant, "{flip:?}");
        }
    }
    let unreleased = |original| fresh::Refused {
        check: fresh::Check::Retention {
            original: Box::new(original),
            error: AdmissionError::Record,
        },
        flip: None,
    };
    let generation = shard_record(0).generation.get() as u32;
    let fenced = |fence| fresh::Check::Fence(Withdraw::NewerFence { page: 0, fence });
    let successor = fenced(session_of(generation, 200));
    let damaged = [
        fenced(u64::MAX),
        fenced(session_of(u32::MAX, 2)),
        fenced(session_of(generation, 3)),
    ];
    let mut rows = vec![
        (fresh::Check::Superseded, RecoveryNext::Stop),
        (successor.clone(), RecoveryNext::Stop),
        (
            fresh::Check::Fence(Withdraw::Malformed { page: 0 }),
            RecoveryNext::Restart,
        ),
    ];
    rows.extend(damaged.map(|check| (check, RecoveryNext::Restart)));
    for (original, next) in rows {
        let label = RecoveryCheck::from(&original);
        let wrapped = unreleased(original.clone());
        let nested = unreleased(wrapped.check.clone());
        let bare = fresh::Refused {
            check: original,
            flip: None,
        };
        for (refused, check) in [
            (bare, label),
            (wrapped, RecoveryCheck::Retention),
            (nested, RecoveryCheck::Retention),
        ] {
            let recovery = reported_refusal(RecoveryKind::Fresh, RecoveryRefusal::from(&refused));
            assert_eq!(
                (recovery.check, recovery.next, recovery.store),
                (Some(check), Some(next), None),
                "{refused:?}"
            );
        }
    }
    let flipped = reported_refusal(
        RecoveryKind::Fresh,
        RecoveryRefusal::from(&fresh::Refused {
            check: successor,
            flip: Some(target),
        }),
    );
    assert_eq!(flipped.next, Some(RecoveryNext::Flip));
    let retained = fresh::Refused {
        check: fresh::Check::Retention {
            original: Box::new(fresh::Check::Bump(StoreError::Unknown)),
            error: AdmissionError::Record,
        },
        flip: Some(target),
    };
    let recovery = reported_refusal(RecoveryKind::Fresh, RecoveryRefusal::from(&retained));
    assert_eq!(
        (recovery.check, recovery.next, recovery.store),
        (
            Some(RecoveryCheck::Retention),
            Some(RecoveryNext::Flip),
            Some(StoreClass::Unknown)
        )
    );
    let constructed = fresh::Refused {
        check: fresh::Check::Retention {
            original: Box::new(fresh::Check::Bump(StoreError::Refused(Refusal::Condition))),
            error: AdmissionError::Record,
        },
        flip: None,
    };
    let recovery = reported_refusal(RecoveryKind::Fresh, RecoveryRefusal::from(&constructed));
    assert_eq!(
        (recovery.check, recovery.next, recovery.store),
        (
            Some(RecoveryCheck::Retention),
            Some(RecoveryNext::Stop),
            Some(StoreClass::Refused)
        )
    );
    let page_cap = crate::storage::page_coverage::FencingRefusal::PageCap;
    for (check, next) in [
        (fresh::Check::PageCap, RecoveryNext::Stop),
        (fresh::Check::Fencing(page_cap), RecoveryNext::Restart),
    ] {
        let refused = fresh::Refused { check, flip: None };
        let recovery = reported_refusal(RecoveryKind::Fresh, RecoveryRefusal::from(&refused));
        assert_eq!(
            (recovery.check, recovery.next, recovery.store),
            (Some(RecoveryCheck::Fencing), Some(next), None),
            "{refused:?}"
        );
    }
}

/// The initial status contains only an attempt count of zero. Each `start` increments the count until it reaches
/// `u32::MAX` and replaces the last attempt; `complete` and `refuse` change only a running attempt; and an age read
/// before the start is absent.
#[test]
fn the_status_counts_attempts_and_keeps_the_last_outcome() {
    let target = Target::of(&shard_record(0));
    let bump = RecoveryRefusal::from(&fresh::Refused {
        check: fresh::Check::Bump(StoreError::Unknown),
        flip: Some(target),
    });
    let stale = RecoveryRefusal::from(&takeover::Refused {
        check: takeover::Check::Stale,
        recovery: None,
    });
    let mut status = RecoveryStatus::NO_ATTEMPT;
    status.complete();
    status.refuse(bump);
    assert_eq!(status, RecoveryStatus::NO_ATTEMPT);
    let idle = status.recovery(5);
    assert_eq!(
        idle,
        Recovery {
            attempts: Some(0),
            ..Recovery::UNAVAILABLE
        }
    );
    round_trips(idle);
    status.start(RecoveryKind::Restart, 10);
    let running = status.recovery(12);
    let early = status.recovery(9);
    assert_eq!(
        (running.kind, running.outcome, running.age_us),
        (
            Some(RecoveryKind::Restart),
            Some(RecoveryOutcome::Running),
            Some(2)
        )
    );
    assert_eq!(
        early,
        Recovery {
            age_us: None,
            ..running
        }
    );
    round_trips(running);
    round_trips(early);
    status.complete();
    status.refuse(bump);
    let completed = status.recovery(30);
    assert_eq!(
        completed,
        Recovery {
            outcome: Some(RecoveryOutcome::Completed),
            age_us: Some(20),
            ..running
        }
    );
    round_trips(completed);
    status.start(RecoveryKind::Fresh, 40);
    status.refuse(bump);
    let refused = status.recovery(50);
    status.complete();
    status.refuse(stale);
    assert_eq!(status.recovery(50), refused);
    assert_eq!(
        refused,
        Recovery {
            kind: Some(RecoveryKind::Fresh),
            outcome: Some(RecoveryOutcome::Refused),
            check: Some(RecoveryCheck::Bump),
            next: Some(RecoveryNext::Flip),
            store: Some(StoreClass::Unknown),
            attempts: Some(2),
            age_us: Some(10),
        }
    );
    round_trips(refused);
    status.start(RecoveryKind::Takeover, 60);
    status.start(RecoveryKind::Restart, 70);
    let replaced = status.recovery(75);
    assert_eq!(
        replaced,
        Recovery {
            kind: Some(RecoveryKind::Restart),
            outcome: Some(RecoveryOutcome::Running),
            attempts: Some(4),
            age_us: Some(5),
            ..Recovery::UNAVAILABLE
        }
    );
    round_trips(replaced);
    let mut full = RecoveryStatus {
        attempts: u32::MAX,
        last: None,
        fell_back: None,
        dropped: None,
        refusals: 0,
        barrier: None,
    };
    full.start(RecoveryKind::Takeover, 0);
    let saturated = full.recovery(0);
    assert_eq!(
        saturated,
        Recovery {
            kind: Some(RecoveryKind::Takeover),
            outcome: Some(RecoveryOutcome::Running),
            attempts: Some(u32::MAX),
            age_us: Some(0),
            ..Recovery::UNAVAILABLE
        }
    );
    round_trips(saturated);
}

#[test]
fn each_check_variant_reads_the_label_of_its_name() {
    let mut labels = Vec::new();
    for (direct, terminal) in DIRECT.into_iter().zip(TERMINAL) {
        let carriers = [
            census(
                restart_checks(direct, terminal),
                |check| {
                    RecoveryRefusal::from(&restart::Refused {
                        check: check.clone(),
                        flip: None,
                        recovery: None,
                    })
                },
                |check| RecoveryCheck::from(check),
                &mut labels,
            ),
            census(
                takeover_checks(direct, terminal),
                |check| {
                    RecoveryRefusal::from(&takeover::Refused {
                        check: check.clone(),
                        recovery: None,
                    })
                },
                |check| RecoveryCheck::from(check),
                &mut labels,
            ),
            census(
                fresh_checks(direct, terminal),
                |check| {
                    RecoveryRefusal::from(&fresh::Refused {
                        check: check.clone(),
                        flip: None,
                    })
                },
                |check| RecoveryCheck::from(check),
                &mut labels,
            ),
        ];
        assert_eq!(carriers, [4, 3, 6], "rows carrying a store error");
    }
    for (check, _) in crate::failover::single_reach::tests::single_exit_samples() {
        let refused = crate::failover::single_reach::Refused {
            check,
            recovery: None,
        };
        labels.push(RecoveryRefusal::of_single_reach(&refused, RecoveryNext::Stop).check);
    }
    for label in super::super::CHECKS {
        assert!(labels.contains(label), "{label:?} has no producing check");
    }
    // One value of the driver check reads a label of its own in the restart and in the takeover, and the other
    // values read `Driver`.
    for (driver, label) in [
        (Driver::GeometryMismatch, RecoveryCheck::GeometryMismatch),
        (Driver::LiveQueues, RecoveryCheck::Driver),
        (Driver::KernelBinding, RecoveryCheck::Driver),
        (Driver::StaleRecord, RecoveryCheck::Driver),
    ] {
        let read = [
            RecoveryCheck::from(&restart::Check::Driver(driver)),
            RecoveryCheck::from(&takeover::Check::Driver(driver)),
        ];
        assert_eq!(read, [label; 2], "{driver:?}");
    }
    // The `Reach` of the restart and of the fresh first acquisition reads `Records` and carries no store class.
    let reach = crate::failover::records::Reach::Instance;
    let of_restart = restart::Refused {
        check: restart::Check::Reach(reach),
        flip: None,
        recovery: None,
    };
    let of_fresh = fresh::Refused {
        check: fresh::Check::Reach(reach),
        flip: None,
    };
    let labels = [
        RecoveryCheck::from(&of_restart.check),
        RecoveryCheck::from(&of_fresh.check),
    ];
    assert_eq!(labels, [RecoveryCheck::Records; 2]);
    for refusal in [
        RecoveryRefusal::from(&of_restart),
        RecoveryRefusal::from(&of_fresh),
    ] {
        assert_eq!(
            (refusal.check, refusal.store),
            (RecoveryCheck::Records, None)
        );
    }
    let past = crate::failover::restart::tests::past_limit(2);
    let past_limits = [
        RecoveryRefusal::from(&restart::Refused {
            check: restart::Check::PastLimit(past),
            flip: None,
            recovery: None,
        }),
        RecoveryRefusal::from(&takeover::Refused {
            check: takeover::Check::PastLimit(past),
            recovery: None,
        }),
        RecoveryRefusal::from(&fresh::Refused {
            check: fresh::Check::PastLimit(past),
            flip: None,
        }),
    ];
    for refusal in past_limits {
        assert_eq!(
            (refusal.check, refusal.next, refusal.store),
            (RecoveryCheck::Records, RecoveryNext::Stop, None),
            "a record past the last LSN reads records and stops"
        );
    }
    let unvetted = RecoveryRefusal::from(&takeover::Refused {
        check: takeover::Check::Unvetted("the caller's reason".to_owned()),
        recovery: None,
    });
    assert_eq!(
        (unvetted.check, unvetted.next, unvetted.store),
        (RecoveryCheck::Records, RecoveryNext::Stop, None),
        "a takeover whose vetting step refused its records reads as a record of another reach does"
    );
}

fn census<C: core::fmt::Debug>(
    rows: Vec<(C, Option<StoreClass>)>,
    refusal: impl Fn(&C) -> RecoveryRefusal,
    label: impl Fn(&C) -> RecoveryCheck,
    labels: &mut Vec<RecoveryCheck>,
) -> usize {
    let mut carriers = 0;
    for (check, class) in rows {
        let converted = refusal(&check);
        assert_eq!(name(&converted.check), name(&check), "{check:?}");
        assert_eq!(name(&label(&check)), name(&check), "{check:?}");
        assert_eq!(converted.store, class, "{check:?}");
        carriers += usize::from(class.is_some());
        labels.push(converted.check);
    }
    carriers
}

type Carried = (StoreError, StoreClass);

const DIRECT: [Carried; 2] = [
    (StoreError::Unavailable, StoreClass::Unavailable),
    (StoreError::Unknown, StoreClass::Unknown),
];

const TERMINAL: [Carried; 2] = [
    (
        StoreError::Codec(crate::failover::records::CodecError::Length),
        StoreClass::Codec,
    ),
    (StoreError::Refused(Refusal::Denied), StoreClass::Refused),
];

fn restart_checks(
    (store, class): Carried,
    (fence, fenced): Carried,
) -> Vec<(restart::Check, Option<StoreClass>)> {
    use crate::storage::page_coverage::FencingRefusal;
    let failed = Failed(None);
    vec![
        (restart::Check::Records(store), Some(class)),
        (restart::Check::Deposed, None),
        (restart::Check::RecordedHolder, None),
        (restart::Check::Unheld, None),
        (restart::Check::Unfenced, None),
        (restart::Check::Fresh, None),
        (restart::Check::Volume(Trigger::Activation), None),
        (
            restart::Check::Exhausted(SessionRefusal::AttemptsExhausted),
            None,
        ),
        (restart::Check::SuffixOnly, None),
        (restart::Check::Named, None),
        (restart::Check::Local(Local::Absent), None),
        (restart::Check::Driver(Driver::LiveQueues), None),
        (restart::Check::Ready(failed), None),
        (restart::Check::HostId(failed), None),
        (restart::Check::FirstReport(failed), None),
        (
            restart::Check::NotHolding(crate::failover::evidence::NotSole::Excess),
            None,
        ),
        (restart::Check::Unobserved, None),
        (restart::Check::Bump(store), Some(class)),
        (restart::Check::Preempt(failed), None),
        (restart::Check::SecondReport(failed), None),
        (
            restart::Check::NotSole(crate::failover::evidence::NotSole::Excess),
            None,
        ),
        (restart::Check::Confirm(store), Some(class)),
        (
            restart::Check::Coverage(FenceRefused::Fence(Withdraw::Store(fence))),
            Some(fenced),
        ),
        (
            restart::Check::Coverage(FenceRefused::Fence(Withdraw::Malformed { page: 0 })),
            None,
        ),
        (
            restart::Check::Coverage(FenceRefused::Fence(Withdraw::Placement { page: 0 })),
            None,
        ),
        (
            restart::Check::Coverage(FenceRefused::Fencing(FencingRefusal::Shard)),
            None,
        ),
        (
            restart::Check::Coverage(FenceRefused::Unresolved { page: 0 }),
            None,
        ),
    ]
}

fn takeover_checks(
    (store, class): Carried,
    (fence, fenced): Carried,
) -> Vec<(takeover::Check, Option<StoreClass>)> {
    let failed = Failed(None);
    vec![
        (takeover::Check::Records(store), Some(class)),
        (takeover::Check::Stale, None),
        (takeover::Check::Restart, None),
        (
            takeover::Check::Exhausted(SessionRefusal::AttemptsExhausted),
            None,
        ),
        (takeover::Check::Volume(Trigger::Activation), None),
        (takeover::Check::Predecessor, None),
        (takeover::Check::Unfenced, None),
        (takeover::Check::Local(Local::Absent), None),
        (takeover::Check::TakeOver(store), Some(class)),
        (takeover::Check::Driver(Driver::LiveQueues), None),
        (takeover::Check::Ready(failed), None),
        (takeover::Check::HostId(failed), None),
        (takeover::Check::FirstReport(failed), None),
        (
            takeover::Check::Unparsed(crate::failover::evidence::NotSole::Excess),
            None,
        ),
        (
            takeover::Check::Holder(crate::storage::HolderRefusal::Unresolved),
            None,
        ),
        (takeover::Check::Register(failed), None),
        (takeover::Check::Preempt(failed), None),
        (takeover::Check::SecondReport(failed), None),
        (
            takeover::Check::NotSole(crate::failover::evidence::NotSole::Excess),
            None,
        ),
        (
            takeover::Check::SecondUnparsed(crate::failover::evidence::NotSole::Excess),
            None,
        ),
        (takeover::Check::Superseded, None),
        (
            takeover::Check::Coverage(FenceRefused::Fence(Withdraw::Store(fence))),
            Some(fenced),
        ),
        (
            takeover::Check::Coverage(FenceRefused::Fence(Withdraw::NewerFence {
                page: 0,
                fence: 9,
            })),
            None,
        ),
        (
            takeover::Check::Coverage(FenceRefused::Unresolved { page: 0 }),
            None,
        ),
        (takeover::Check::SuffixOnly, None),
        (takeover::Check::Named, None),
    ]
}

fn fresh_checks(
    (store, class): Carried,
    (fence, fenced): Carried,
) -> Vec<(fresh::Check, Option<StoreClass>)> {
    let failed = Failed(None);
    let admission = AdmissionError::Record;
    vec![
        (fresh::Check::Records(store), Some(class)),
        (fresh::Check::Unobserved, None),
        (fresh::Check::Deposed, None),
        (fresh::Check::Restart, None),
        (fresh::Check::Volume(Trigger::Activation), None),
        (fresh::Check::Origin, None),
        (
            fresh::Check::Exhausted(SessionRefusal::AttemptsExhausted),
            None,
        ),
        (fresh::Check::Persist(admission), None),
        (fresh::Check::EnrollWrite(store), Some(class)),
        (
            fresh::Check::EnrollRefused(crate::failover::records::Enrollment::Unattached),
            None,
        ),
        (fresh::Check::Bump(store), Some(class)),
        (fresh::Check::Local(Local::Absent), None),
        (fresh::Check::HostId(failed), None),
        (fresh::Check::Register(failed), None),
        (fresh::Check::Acquire(failed), None),
        (fresh::Check::Report(failed), None),
        (
            fresh::Check::NotSole(crate::failover::evidence::NotSole::Excess),
            None,
        ),
        (fresh::Check::Write(failed), None),
        (fresh::Check::Read(failed), None),
        (
            fresh::Check::Activation(crate::storage::activation::Fault::Damaged(
                crate::storage::activation::Damage::Torn,
            )),
            None,
        ),
        (fresh::Check::Confirm(store), Some(class)),
        (fresh::Check::Superseded, None),
        (fresh::Check::Named, None),
        (
            fresh::Check::Fencing(crate::storage::page_coverage::FencingRefusal::Shard),
            None,
        ),
        (fresh::Check::Fence(Withdraw::Store(fence)), Some(fenced)),
        (fresh::Check::Fence(Withdraw::NoPage { page: 0 }), None),
        (fresh::Check::Fence(Withdraw::Malformed { page: 0 }), None),
        (fresh::Check::Fence(Withdraw::Placement { page: 0 }), None),
        (fresh::Check::Fence(Withdraw::Unpaired), None),
        (fresh::Check::UnresolvedPage { page: 0 }, None),
        (
            fresh::Check::Retention {
                original: Box::new(fresh::Check::Confirm(store)),
                error: admission,
            },
            Some(class),
        ),
    ]
}

/// A restart whose lineage arm completes reads `kind = lineage`, `outcome = completed` for its one attempt, whose
/// start the transition keeps. A restart whose arm fails a step reads `check = recorded-holder`, `next = hold`; the
/// attempt reads `kind = lineage` when the step was one of the arm's device commands, its Register, its preempt or
/// its Report #2, or its refusal of a full registrant table before the bump, and stays a restart for a failed reread, a superseded tenure and an observed Report #2 refusal. `lineage` leaves a takeover attempt and an ended attempt as they were.
#[test]
fn a_restart_through_its_lineage_arm_reads_lineage_and_a_failed_arm_step_reads_recorded_holder() {
    use crate::failover::evidence::NotSole;
    use crate::failover::restart::Lineage;
    let store = restart_tests::store(shard_record(5), restart_tests::with_standby());
    let mut card = Card::new();
    card.entries = vec![restart_tests::holder(restart_tests::standby_pair(), 2)];
    let mut status = RecoveryStatus::NO_ATTEMPT;
    status.start(RecoveryKind::Restart, 100);
    let restarted = restart_tests::restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap();
    if restarted.lineage() {
        status.lineage();
    }
    status.complete();
    let recovery = status.recovery(130);
    assert_eq!(
        recovery,
        Recovery {
            kind: Some(RecoveryKind::Lineage),
            outcome: Some(RecoveryOutcome::Completed),
            attempts: Some(1),
            age_us: Some(30),
            ..Recovery::UNAVAILABLE
        }
    );
    round_trips(recovery);

    let unavailable = Some(StoreClass::Unavailable);
    for (step, store) in [
        (Lineage::Register(Failed(None)), None),
        (Lineage::Full, None),
        (Lineage::Superseded, None),
        (Lineage::Reread(StoreError::Unavailable), unavailable),
        (Lineage::Preempt(Failed(None)), None),
        (
            Lineage::Confirm(Box::new(restart::Check::SecondReport(Failed(None)))),
            None,
        ),
        (
            Lineage::Confirm(Box::new(restart::Check::NotSole(
                crate::failover::evidence::NotSole::ForeignHolder,
            ))),
            None,
        ),
        (
            Lineage::Confirm(Box::new(restart::Check::NotSole(
                crate::failover::evidence::NotSole::Unreadable,
            ))),
            None,
        ),
        (
            Lineage::Confirm(Box::new(restart::Check::Records(StoreError::Unavailable))),
            unavailable,
        ),
    ]
    .into_iter()
    .chain(
        [
            NotSole::Excess,
            NotSole::ReservationType,
            NotSole::DuplicateOwnRecord,
            NotSole::ForeignRegistrant,
            NotSole::NotHolder,
        ]
        .map(|refusal| {
            (
                Lineage::Confirm(Box::new(restart::Check::NotSole(refusal))),
                None,
            )
        }),
    ) {
        let refused = restart::Refused {
            check: restart::Check::Lineage(step.clone()),
            flip: None,
            recovery: Some(Target::of(&shard_record(6))),
        };
        let recovery = reported_refusal(RecoveryKind::Restart, RecoveryRefusal::from(&refused));
        // A Report #2 refused as unreadable shows no holder, as a failed Report #2 command does; each other refusal
        // of a Report #2 rests on what the Report shows.
        let device = matches!(
            &step,
            Lineage::Register(_) | Lineage::Preempt(_) | Lineage::Full
        ) || matches!(&step, Lineage::Confirm(check) if matches!(
            **check,
            restart::Check::SecondReport(_)
                | restart::Check::NotSole(crate::failover::evidence::NotSole::Unreadable)
        ));
        let kind = match device {
            true => RecoveryKind::Lineage,
            false => RecoveryKind::Restart,
        };
        assert_eq!(
            (
                recovery.kind,
                recovery.outcome,
                recovery.check,
                recovery.next,
                recovery.store
            ),
            (
                Some(kind),
                Some(RecoveryOutcome::Refused),
                Some(RecoveryCheck::RecordedHolder),
                Some(RecoveryNext::Hold),
                store
            ),
            "{step:?}"
        );
    }

    let mut status = RecoveryStatus::NO_ATTEMPT;
    status.start(RecoveryKind::Takeover, 0);
    status.lineage();
    assert_eq!(status.recovery(0).kind, Some(RecoveryKind::Takeover));
    status.start(RecoveryKind::Restart, 0);
    status.complete();
    status.lineage();
    assert_eq!(status.recovery(0).kind, Some(RecoveryKind::Restart));
}

#[test]
fn each_single_reach_check_reports_its_label_and_store_class() {
    use crate::failover::single_reach::tests::{VARIANTS, single_exit_samples, variant};
    use crate::failover::single_reach::{Refused, SingleReachCheck as C};
    let mut seen = std::collections::BTreeSet::new();
    for (check, _) in single_exit_samples() {
        let (label, store) = match &check {
            C::Records(_) => (RecoveryCheck::Records, Some(StoreClass::Unavailable)),
            C::Deposed => (RecoveryCheck::Deposed, None),
            C::Reach(_) | C::PastLimit(_) => (RecoveryCheck::Records, None),
            C::Window(_) => (RecoveryCheck::Window, None),
            C::Fresh => (RecoveryCheck::Fresh, None),
            C::Restart => (RecoveryCheck::Restart, None),
            C::Volume(_) | C::AttachPending => (RecoveryCheck::Volume, None),
            C::Exhausted(_) => (RecoveryCheck::Exhausted, None),
            C::SuffixOnly => (RecoveryCheck::SuffixOnly, None),
            C::Origin => (RecoveryCheck::Origin, None),
            C::Local(_) => (RecoveryCheck::Local, None),
            C::Persist(_) => (RecoveryCheck::Persist, None),
            C::EnrollRefused(_) => (RecoveryCheck::EnrollRefused, None),
            C::EnrollWrite(_) => (RecoveryCheck::EnrollWrite, Some(StoreClass::Unknown)),
            // One value of the driver check has a label of its own; an attach error outside the driver type, as
            // the samples' `Attach` rows carry, reads `driver` with the other driver values.
            C::Driver(Driver::GeometryMismatch) => (RecoveryCheck::GeometryMismatch, None),
            C::Driver(_) | C::Attach(_) | C::Statement(_) | C::Mapped(_) | C::Unsupplied => {
                (RecoveryCheck::Driver, None)
            }
            C::Ready(_) | C::Mint => (RecoveryCheck::Ready, None),
            C::Bump(_) => (RecoveryCheck::Bump, Some(StoreClass::Unknown)),
            C::Confirm(_) => (RecoveryCheck::Confirm, Some(StoreClass::Unknown)),
            C::Reread(_) => (RecoveryCheck::Confirm, Some(StoreClass::Unavailable)),
            C::Superseded => (RecoveryCheck::Superseded, None),
            C::Named | C::Unconfirmed => (RecoveryCheck::Named, None),
            C::Coverage(_) => (RecoveryCheck::Coverage, None),
            C::Hold(_) => (RecoveryCheck::Hold, None),
            C::Release(_) => (RecoveryCheck::Release, None),
        };
        let refused = Refused {
            check: check.clone(),
            recovery: None,
        };
        let refusal = RecoveryRefusal::of_single_reach(&refused, RecoveryNext::Stop);
        assert_eq!((refusal.check, refusal.store), (label, store), "{check:?}");
        seen.insert(variant(&check));
    }
    assert_eq!(
        seen,
        (0..VARIANTS).collect(),
        "the samples hold every variant of SingleReachCheck"
    );
}

/// A restart refused at a check other than a step of the lineage arm reads `kind = restart`. The arm refuses under
/// such a check at its bump, at an attach the volume record ended before the preempt, at a deposition and at the
/// coverage fencing after Report #2, and each reads as it does for a restart that took the self preempt: a refused
/// attempt reads `lineage` for the arm's own hold alone. Every row of `restart_checks` is a check other than `Lineage`,
/// and `Local::Ended`, which no row carries, is the arm's refusal at the ended attach.
#[test]
fn a_restart_refused_at_a_check_that_is_no_lineage_step_keeps_kind_restart() {
    for check in restart_checks(DIRECT[0], TERMINAL[0])
        .into_iter()
        .map(|(check, _)| check)
        .chain([restart::Check::Local(Local::Ended)])
    {
        let refused = restart::Refused {
            check: check.clone(),
            flip: None,
            recovery: None,
        };
        let mut status = RecoveryStatus::NO_ATTEMPT;
        status.start(RecoveryKind::Restart, 0);
        status.refuse(RecoveryRefusal::from(&refused));
        assert_eq!(
            status.recovery(0).kind,
            Some(RecoveryKind::Restart),
            "{check:?}"
        );
    }
}

#[test]
fn a_cold_fallback_record_stands_through_refused_and_completed_attempts_until_an_acknowledged_entry()
 {
    use super::FellBack;
    use crate::failover::report::{Metadata, VolumeEntry};
    use crate::storage::{LoadCause, LoadRefusal};
    let dropped = FellBack {
        refusal: LoadRefusal::OtherEncoding,
        cause: LoadCause::Limit,
    };
    let mut status = RecoveryStatus::NO_ATTEMPT;
    status.start(RecoveryKind::Restart, 0);
    status.complete();
    let tenure = crate::failover::retire::Target::of(&crate::storage::store_tests::record());
    status.fell_back(dropped.refusal, dropped.cause, tenure);
    assert_eq!(status.fallen_back(), Some(dropped));
    status.start(RecoveryKind::Restart, 10);
    status.refuse(RecoveryRefusal {
        check: RecoveryCheck::Bump,
        next: RecoveryNext::Restart,
        store: None,
        lineage: false,
        unsent: false,
    });
    status.start(RecoveryKind::Restart, 20);
    assert_eq!(
        status.fallen_back(),
        Some(dropped),
        "a refused attempt keeps it"
    );
    status.complete();
    status.start(RecoveryKind::Restart, 30);
    assert_eq!(
        status.fallen_back(),
        Some(dropped),
        "a completed attempt with no acknowledged entry keeps it"
    );
    status.complete();
    let attach = Target {
        attempts: tenure.attempts + 1,
        ..tenure
    };
    let reporting = cold_entry(attach, Some(dropped));
    let unobserved = VolumeEntry {
        tenure: reporting.tenure,
        ..VolumeEntry::unobserved(reporting.volume, reporting.shard)
    };
    let unloadable = VolumeEntry {
        metadata: Some(Metadata::Unloadable),
        ..reporting
    };
    let without_cause = VolumeEntry {
        load_cause: None,
        ..reporting
    };
    for silent in [unobserved, unloadable, without_cause] {
        assert_eq!(silent.fell_back(), None, "{silent:?}");
    }
    let another_refusal = FellBack {
        refusal: LoadRefusal::StaleWrite,
        ..dropped
    };
    let another_cause = FellBack {
        cause: LoadCause::Saved,
        ..dropped
    };
    let at_the_drop = tenure;
    let foreign = Target {
        owner: crate::failover::sim::host(u64::MAX),
        ..attach
    };
    let unmatched = [
        ("another refusal", attach, another_refusal),
        ("another cause", attach, another_cause),
        ("an attach at the drop's E", at_the_drop, dropped),
        ("an attach of another owner", foreign, dropped),
    ];
    for (what, attach, reported) in unmatched {
        let carried = sealed(attach, reported);
        let mut unreported = status;
        unreported.acknowledge(&carried);
        unreported.start(RecoveryKind::Restart, 40);
        assert_eq!(unreported.fallen_back(), Some(dropped), "{what}");
    }
    assert_eq!(reporting.fell_back(), Some(dropped));
    status.acknowledge(&sealed(attach, dropped));
    assert_eq!(
        status.fallen_back(),
        Some(dropped),
        "the acknowledged tenure reports it"
    );
    status.start(RecoveryKind::Restart, 40);
    assert_eq!(
        status.fallen_back(),
        None,
        "the start behind the acknowledgment forgets it"
    );
}

/// A cold-fallback record holds the cause `saved` or `limit` alone. A recording of the cause `clock` leaves the
/// status as it stood, with no record where none stood and with the earlier record and its acknowledgment state
/// where one stood, and an open entry that reads the cause `clock` with a class reports no cold fallback. A
/// recorder or a reader that takes every cause fails the first or the last comparison.
#[test]
fn a_cold_fallback_record_holds_saved_or_limit_and_a_clock_cause_records_none() {
    use crate::failover::report::{ClockClass, Metadata};
    let target = Target::of(&shard_record(4));
    let mut status = RecoveryStatus::NO_ATTEMPT;
    status.fell_back(LoadRefusal::Unrestorable, LoadCause::Clock, target);
    assert_eq!(status.fallen_back(), None, "clock records nothing");
    assert_eq!(status, RecoveryStatus::NO_ATTEMPT);
    for cause in [LoadCause::Saved, LoadCause::Limit] {
        let recorded = FellBack {
            refusal: LoadRefusal::StaleWrite,
            cause,
        };
        let mut status = RecoveryStatus::NO_ATTEMPT;
        status.fell_back(recorded.refusal, cause, target);
        assert_eq!(status.fallen_back(), Some(recorded), "{cause:?}");
        let behind = Target {
            attempts: target.attempts + 1,
            ..target
        };
        status.acknowledge(&sealed(behind, recorded));
        let kept = status;
        let later = Target {
            attempts: target.attempts + 2,
            ..target
        };
        status.fell_back(LoadRefusal::Unrestorable, LoadCause::Clock, later);
        assert_eq!(status, kept, "{cause:?}: a clock recording changes nothing");
        assert_eq!(
            status.fallen_back_behind(behind),
            Some(recorded),
            "{cause:?}: the drop target stands"
        );
        status.start(RecoveryKind::Restart, 40);
        assert_eq!(
            status.fallen_back(),
            None,
            "{cause:?}: the acknowledgment stands"
        );
        let open = cold_entry(target, Some(recorded));
        assert_eq!(open.fell_back(), Some(recorded), "{cause:?}");
    }
    let clocked = VolumeEntry {
        tenure: cold_entry(target, None).tenure,
        metadata: Some(Metadata::Open),
        load_refusal: Some(LoadRefusal::Unrestorable),
        load_cause: Some(LoadCause::Clock),
        clock_class: Some(ClockClass::MissingInput),
        ..cold_entry(target, None)
    };
    assert_eq!(clocked.encode().map(|_| ()), Ok(()), "the entry encodes");
    assert_eq!(
        clocked.fell_back(),
        None,
        "an open entry of the cause clock"
    );
}

fn cold_entry(attach: Target, reported: Option<super::FellBack>) -> VolumeEntry {
    use crate::failover::report::Metadata;
    use crate::net::ownership::ActivatedEpoch;
    let epoch = ActivatedEpoch::new(2 * attach.attempts).unwrap();
    let volume = crate::failover::restart::tests::volume_id();
    VolumeEntry {
        tenure: Some((attach.generation, epoch)),
        metadata: Some(Metadata::Open),
        load_refusal: reported.map(|reported| reported.refusal),
        load_cause: reported.map(|reported| reported.cause),
        ..VolumeEntry::unobserved(volume, crate::storage::store_tests::shard())
    }
}

#[track_caller]
fn sealed(attach: Target, reported: super::FellBack) -> crate::failover::report::Carried {
    let entry = cold_entry(attach, Some(reported));
    let carried = crate::failover::report::tests::carried(attach.owner, &[entry]);
    assert_eq!(carried.len(), 1, "the sealed report carries the entry");
    carried[0]
}

fn drops() -> [Target; 4] {
    let first = Target {
        attempts: 2,
        ..Target::of(&crate::storage::store_tests::record())
    };
    [2, 3, 4, 5].map(|attempts| Target { attempts, ..first })
}

#[test]
fn an_acknowledgment_marks_only_the_record_its_own_attach_reads() {
    use super::FellBack;
    use crate::storage::{LoadCause, LoadRefusal};
    let dropped = FellBack {
        refusal: LoadRefusal::OtherEncoding,
        cause: LoadCause::Limit,
    };
    let [first, between, second, behind] = drops();
    let mut status = RecoveryStatus::NO_ATTEMPT;
    status.fell_back(dropped.refusal, dropped.cause, first);
    assert_eq!(status.fallen_back_behind(between), Some(dropped));
    let delayed = sealed(between, dropped);
    status.fell_back(dropped.refusal, dropped.cause, second);
    assert_eq!(status.fallen_back_behind(between), None);
    status.acknowledge(&delayed);
    status.start(RecoveryKind::Restart, 10);
    assert_eq!(
        status.fallen_back(),
        Some(dropped),
        "the second drop's record stands: no entry behind it was acknowledged"
    );
    status.acknowledge(&sealed(behind, dropped));
    assert_eq!(status.fallen_back(), Some(dropped));
    status.start(RecoveryKind::Restart, 20);
    assert_eq!(
        status.fallen_back(),
        None,
        "the start behind the acknowledgment of an entry behind the second drop retires it"
    );
}

#[test]
fn a_later_recorded_drop_replaces_the_cold_fallback_record_and_its_refusing_tenure() {
    use super::FellBack;
    use crate::storage::{LoadCause, LoadRefusal};
    let earlier = FellBack {
        refusal: LoadRefusal::OtherEncoding,
        cause: LoadCause::Limit,
    };
    let later = FellBack {
        refusal: LoadRefusal::StaleWrite,
        cause: LoadCause::Saved,
    };
    let [first, between, second, behind] = drops();
    let mut status = RecoveryStatus::NO_ATTEMPT;
    status.fell_back(earlier.refusal, earlier.cause, first);
    status.fell_back(later.refusal, later.cause, second);
    assert_eq!(status.fallen_back(), Some(later), "the later pair");
    assert_eq!(status.fallen_back_behind(behind), Some(later));
    for attach in [first, between, second] {
        assert_eq!(status.fallen_back_behind(attach), None, "{attach:?}");
    }

    let mut status = RecoveryStatus::NO_ATTEMPT;
    status.fell_back(earlier.refusal, earlier.cause, first);
    let delayed = sealed(between, earlier);
    status.fell_back(earlier.refusal, earlier.cause, second);
    status.acknowledge(&delayed);
    status.start(RecoveryKind::Restart, 10);
    assert_eq!(
        status.fallen_back(),
        Some(earlier),
        "the later record stands through the start behind the earlier attach's acknowledgment"
    );
    assert_eq!(
        status.fallen_back_behind(behind),
        Some(earlier),
        "the later eligible entry reports it"
    );
    status.acknowledge(&sealed(behind, earlier));
    status.start(RecoveryKind::Restart, 20);
    assert_eq!(
        status.fallen_back(),
        None,
        "its own acknowledgment retires it"
    );
}

#[test]
fn a_connect_s_wait_stands_on_the_attempt_that_ran_at_its_answer_until_the_next_start() {
    let mut status = RecoveryStatus::NO_ATTEMPT;
    status.connected(7);
    assert_eq!(status.connect_us(), None, "no attempt runs");
    status.start(RecoveryKind::Restart, 10);
    assert_eq!(status.connect_us(), None);
    status.connected(118_000);
    assert_eq!(status.connect_us(), Some(118_000));
    status.complete();
    status.connected(9);
    assert_eq!(status.connect_us(), Some(118_000), "an ended attempt");
    status.start(RecoveryKind::Fresh, 20);
    assert_eq!(status.connect_us(), None, "the next start");
}
