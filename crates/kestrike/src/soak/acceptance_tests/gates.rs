//! The owner starts a gated native call only if the phase clock reads before the deadline. A due reading
//! parks the owner before the next gated call.

use super::*;
use crate::storage::device::IdentityPart;

const INSIDE: &str = "the stop outlived its deadline inside its unregistration";
const BEHIND: &str = "the stop outlived its deadline at its unregistration";

#[test]
fn an_undo_step_that_returns_at_the_stop_s_deadline_parks_the_owner_ahead_of_the_next_native_step()
{
    child(
        "gates::an_undo_step_that_returns_at_the_stop_s_deadline_parks_the_owner_ahead_of_the_next_native_step",
        || {
            use UndoStep::{Extmem, Spdk, Unmap};
            let rows: [(bool, UndoStep, &str, &[UndoStep]); 5] = [
                (true, Spdk, INSIDE, &[Spdk]),
                (true, Unmap, INSIDE, &[Spdk, Unmap]),
                (true, Extmem, BEHIND, &[Spdk, Unmap, Extmem]),
                (false, Spdk, INSIDE, &[Spdk]),
                (false, Extmem, BEHIND, &[Spdk, Extmem]),
            ];
            let bdfs = [
                "0000:5d:0a.0",
                "0000:5d:0a.1",
                "0000:5d:0a.2",
                "0000:5d:0a.3",
                "0000:5d:0a.4",
                "0000:5d:0a.5",
                "0000:5d:0a.6",
                "0000:5d:0a.7",
                "0000:5d:0b.0",
                "0000:5d:0b.1",
            ];
            let cases = rows
                .into_iter()
                .flat_map(|row| LATENESS.map(|lateness| (row, lateness)));
            assert_eq!(bdfs.len(), rows.len() * LATENESS.len());
            for (bdf, ((mapped, at, why, ran), (how, late))) in bdfs.into_iter().zip(cases) {
                let step = apart(bdf, move |hooks| {
                    let deadlines = hooks.deadlines.clone();
                    hooks.mapped = mapped;
                    hooks.undoing = (
                        at,
                        Box::new(move || clocked(&deadlines, Deadline::Stop, late)),
                    );
                });
                let case = format!("mapped {mapped}, {at:?}, {how}");
                let (log, undone) = parked_undone(&step, bdf, why);
                assert_eq!(undone, ran, "{case}: the undo steps that began");
                assert!(log.contains(&Call::Free), "{case}: {log:?}");
                assert!(!log.contains(&Call::Detach), "{case}: {log:?}");
                assert_eq!(
                    began(&step.deadlines),
                    [Deadline::Attach, Deadline::Stop, Deadline::Teardown],
                    "{case}"
                );
                assert!(
                    clocked(&step.deadlines, Deadline::Teardown, Clocked::running),
                    "{case}: the teardown's deadline keeps running"
                );
                assert_eq!(step.written(), accepted_ebs(bdf), "{case}");
            }
        },
    );
}

#[test]
fn a_stop_due_behind_its_teardown_s_arm_parks_the_owner_ahead_of_the_first_undo_step() {
    child(
        "gates::a_stop_due_behind_its_teardown_s_arm_parks_the_owner_ahead_of_the_first_undo_step",
        || {
            let bdfs = ["0000:5d:0c.0", "0000:5d:0c.1"];
            assert_eq!(bdfs.len(), LATENESS.len());
            for (bdf, (how, late)) in bdfs.into_iter().zip(LATENESS) {
                let (phase, teardown) = (
                    Arc::new(Contained::default()),
                    Arc::new(Contained::default()),
                );
                let (containing, tearing) = (phase.clone(), teardown.clone());
                let (holding, held) = std::sync::mpsc::channel();
                let stopping = std::thread::spawn(move || {
                    let setup = recorded_attach(0, Live::Recorded, bdf);
                    let mappings = setup.lock.mappings().unwrap();
                    let provenance = Provenance {
                        instance: &mappings.instance,
                        boot: &mappings.boot,
                    };
                    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
                    let (mut registration, undone) = registration_tests::undoing_behind(
                        &env,
                        &arena,
                        true,
                        (UndoStep::Spdk, Box::new(|| {})),
                    );
                    HELD.set(Some(Box::new(move |why: &str| {
                        holding.send((why.to_owned(), calls(), undone())).unwrap();
                    })));
                    let (attaching, _) = reserved_for(PHASE, containing.clone());
                    let attaching = attaching.begin();
                    let mut claim = None;
                    let within = Within {
                        deadline: &attaching,
                        claim: &mut claim,
                    };
                    let nvme = mappings.nvme.as_ref().unwrap();
                    let (host, lock, limits) = (setup.host(), &setup.lock, limits().unwrap());
                    let disk = attach::<Scripted>(
                        host,
                        lock,
                        &mut registration,
                        provenance,
                        nvme,
                        limits,
                        (within, None),
                    )
                    .unwrap();
                    let (reserved, clock) = reserved_for(PHASE, containing);
                    let deadline = reserved.begin();
                    let (watchdog, _clock) = crate::native::watchdog_tests::scripted(tearing);
                    let arm = move || {
                        late(&clock);
                        Ok(watchdog)
                    };
                    drop(disk.stop(registration, SMOKE.patience, &deadline, arm));
                });
                let (why, log, undone) = held
                    .recv_timeout(SETTLED)
                    .expect("the stop's thread parked in `hold`");
                assert_eq!(why, INSIDE, "{how}");
                assert_eq!(undone, Vec::new(), "{how}: no undo step began");
                assert!(log.contains(&Call::Free), "{how}: {log:?}");
                assert!(!log.contains(&Call::Detach), "{how}: {log:?}");
                let containing = Instant::now();
                while phase.0.load(Ordering::SeqCst) == 0 {
                    assert!(
                        containing.elapsed() < SETTLED,
                        "{how}: the expiry asked for no containment"
                    );
                    std::thread::sleep(Duration::from_millis(1));
                }
                assert_eq!(phase.0.load(Ordering::SeqCst), 1, "{how}");
                assert_eq!(
                    teardown.0.load(Ordering::SeqCst),
                    0,
                    "{how}: the teardown's deadline keeps running"
                );
                assert!(scripted_attached(bdf), "{how}: the address stays attached");
                assert!(!stopping.is_finished(), "{how}: the owner stays parked");
            }
        },
    );
}

/// A stop whose deadline passed ahead of its call starts no disconnect: the watchdog's containment has begun, and
/// the controller takes no new order behind it.
#[test]
fn a_stop_called_at_its_deadline_parks_the_owner_ahead_of_its_disconnect() {
    child(
        "gates::a_stop_called_at_its_deadline_parks_the_owner_ahead_of_its_disconnect",
        || {
            let bdfs = ["0000:5d:14.0", "0000:5d:14.1"];
            assert_eq!(bdfs.len(), LATENESS.len());
            for (bdf, (how, late)) in bdfs.into_iter().zip(LATENESS) {
                let (holding, held) = std::sync::mpsc::channel();
                let stopping = std::thread::spawn(move || {
                    let setup = recorded_attach(0, Live::Recorded, bdf);
                    let mappings = setup.lock.mappings().unwrap();
                    let provenance = Provenance {
                        instance: &mappings.instance,
                        boot: &mappings.boot,
                    };
                    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
                    let (mut registration, _) =
                        registration_tests::registered_counted(&env, &arena);
                    let (attaching, _) = reserved_for(PHASE, Arc::new(Contained::default()));
                    let within = Within {
                        deadline: &attaching.begin(),
                        claim: &mut None,
                    };
                    let disk = attach::<Scripted>(
                        setup.host(),
                        &setup.lock,
                        &mut registration,
                        provenance,
                        mappings.nvme.as_ref().unwrap(),
                        limits().unwrap(),
                        (within, None),
                    )
                    .unwrap();
                    let attached = calls().len();
                    HELD.set(Some(Box::new(move |why: &str| {
                        let ordered = calls().split_off(attached);
                        holding.send((why.to_owned(), ordered)).unwrap();
                    })));
                    let (reserved, clock) = reserved_for(PHASE, Arc::new(Contained::default()));
                    let deadline = reserved.begin();
                    late(&clock);
                    let arm = || panic!("the teardown's deadline began");
                    drop(disk.stop(registration, SMOKE.patience, &deadline, arm));
                });
                let (why, ordered) = held
                    .recv_timeout(SETTLED)
                    .expect("the stop's thread parked in `hold`");
                assert_eq!(ordered, [], "{how}: the calls behind the attach");
                assert_eq!(
                    why, "the stop outlived its deadline ahead of its disable",
                    "{how}"
                );
                assert!(scripted_attached(bdf), "{how}: the address stays attached");
                assert!(!stopping.is_finished(), "{how}: the owner stays parked");
            }
        },
    );
}

const CONNECT: &str = "the attach outlived its deadline ahead of its connect";
const QPAIR: &str = "the attach outlived its deadline ahead of its queue pair";
const TIMEOUT: &str = "the attach outlived its deadline ahead of its timeout registration";
const ROLLBACK: &str = "the attach outlived its deadline ahead of its rollback detach";

#[test]
fn a_configuration_call_that_returns_at_the_attach_s_deadline_parks_the_owner_ahead_of_the_next_gated_call()
 {
    child(
        "gates::a_configuration_call_that_returns_at_the_attach_s_deadline_parks_the_owner_ahead_of_the_next_gated_call",
        || {
            let refused = Live::Serial("vol0fedcba9876543210");
            let rows: [(Live, Call, &str, Call); 6] = [
                (Live::Recorded, Call::ConnectOptions, CONNECT, Call::Connect),
                (
                    Live::Recorded,
                    Call::NamespaceFacts,
                    QPAIR,
                    Call::AllocQpair,
                ),
                (
                    Live::Recorded,
                    Call::AllocQpair,
                    TIMEOUT,
                    Call::RegisterTimeout,
                ),
                (refused, Call::Pci, ROLLBACK, Call::Detach),
                (Live::NoQpair, Call::AllocQpair, ROLLBACK, Call::Detach),
                (refused, Call::Registers, ROLLBACK, Call::Detach),
            ];
            let bdfs = [
                "0000:5d:0d.0",
                "0000:5d:0d.1",
                "0000:5d:0d.2",
                "0000:5d:0d.3",
                "0000:5d:0d.4",
                "0000:5d:0d.5",
                "0000:5d:0d.6",
                "0000:5d:0d.7",
                "0000:5d:0f.0",
                "0000:5d:0f.1",
                "0000:5d:0f.2",
                "0000:5d:0f.3",
            ];
            let cases = rows
                .into_iter()
                .flat_map(|row| LATENESS.map(|lateness| (row, lateness)));
            assert_eq!(bdfs.len(), rows.len() * LATENESS.len());
            for (bdf, ((live, inside, why, gated), (how, late))) in bdfs.into_iter().zip(cases) {
                let (pause, paused) = pause();
                let step = apart_live(bdf, live, move |_| Scripted::entering(inside, paused));
                pause.entered();
                clocked(&step.deadlines, Deadline::Attach, late);
                pause.resume();
                let case = format!("{inside:?} ahead of {gated:?}, {how}");
                let log = parked(&step, bdf, why);
                let at = log.iter().position(|call| *call == inside);
                let at = at.unwrap_or_else(|| panic!("{case}: {log:?}"));
                let cached: &[Call] = if inside == Call::Pci {
                    &[Call::ActiveNamespace, Call::Namespace]
                } else {
                    &[]
                };
                let behind = &log[at + 1..];
                assert!(
                    behind.iter().all(|call| cached.contains(call)),
                    "{case}: the scripted calls that began behind the crossing: {behind:?}"
                );
                assert!(!log.contains(&gated), "{case}: {log:?}");
                assert!(!log.contains(&Call::RegisterTimeout), "{case}: {log:?}");
                assert!(!log.contains(&Call::Detach), "{case}: {log:?}");
                assert_eq!(
                    step.written(),
                    "",
                    "{case}: the late attach printed nothing"
                );
                assert_eq!(began(&step.deadlines), [Deadline::Attach], "{case}");
            }
        },
    );
}

#[test]
fn a_connect_that_returns_behind_the_attach_s_deadline_parks_the_owner_with_or_without_a_controller()
 {
    child(
        "gates::a_connect_that_returns_behind_the_attach_s_deadline_parks_the_owner_with_or_without_a_controller",
        || {
            let rows = [
                (Live::Recorded, "0000:5d:0e.0"),
                (Live::Unconnected, "0000:5d:0e.1"),
            ];
            for (live, bdf) in rows {
                let step = apart_live(bdf, live, move |hooks| {
                    let deadlines = hooks.deadlines.clone();
                    Scripted::on_connect(Box::new(move || {
                        let steps = [12, 24, 36].map(Duration::from_secs);
                        let expired = clocked(&deadlines, Deadline::Attach, |clock| {
                            steps.map(|reading| clock.wake_at(reading))
                        });
                        assert!(steps[1] < PHASE && PHASE < steps[2]);
                        assert_eq!(expired, [false, false, true]);
                    }));
                });
                let log = parked(
                    &step,
                    bdf,
                    "the attach outlived its deadline at its connect",
                );
                assert_eq!(log, [Call::ConnectOptions, Call::Connect], "{bdf}");
                assert_eq!(
                    step.written(),
                    "",
                    "{bdf}: the late connect printed nothing"
                );
                assert_eq!(began(&step.deadlines), [Deadline::Attach], "{bdf}");
            }
        },
    );
}

#[test]
fn a_rollback_whose_disconnect_returns_at_the_attach_s_deadline_parks_the_owner_with_its_stop_unproven()
 {
    child(
        "gates::a_rollback_whose_disconnect_returns_at_the_attach_s_deadline_parks_the_owner_with_its_stop_unproven",
        || {
            let serial = "vol0fedcba9876543210";
            let refusal = SpdkAttachError::Identity(IdentityPart::Serial {
                read: Some(serial.to_owned()),
            });
            let why = format!(
                "attach: {refusal}\nkestrike: the refused attach kept the controller attached with its stop unproven"
            );
            let bdfs = ["0000:5d:10.0", "0000:5d:10.1"];
            assert_eq!(bdfs.len(), LATENESS.len());
            for (bdf, (how, late)) in bdfs.into_iter().zip(LATENESS) {
                let (pause, paused) = pause();
                let step = apart_live(bdf, Live::Serial(serial), move |_| {
                    Scripted::entering(Call::Disconnect, paused);
                });
                pause.entered();
                clocked(&step.deadlines, Deadline::Attach, late);
                pause.resume();
                let log = parked(&step, bdf, &why);
                assert_eq!(
                    log.last(),
                    Some(&Call::Disconnect),
                    "{how}: no native call begins behind the crossing: {log:?}"
                );
                assert_eq!(step.written(), "", "{how}: the late attach printed nothing");
                assert_eq!(began(&step.deadlines), [Deadline::Attach], "{how}");
            }
        },
    );
}

#[test]
fn an_attach_that_succeeds_behind_its_deadline_is_contained_and_ends_the_step_with_the_phase_s_error()
 {
    child(
        "gates::an_attach_that_succeeds_behind_its_deadline_is_contained_and_ends_the_step_with_the_phase_s_error",
        || {
            let bdfs = ["0000:5d:11.0", "0000:5d:11.1"];
            assert_eq!(bdfs.len(), LATENESS.len());
            for (bdf, (how, late)) in bdfs.into_iter().zip(LATENESS) {
                let preclaimed = bdf.ends_with(".1");
                let (pause, paused) = pause();
                let step = apart_live(bdf, Live::Recorded, move |hooks| {
                    hooks.claimed = preclaimed;
                    Scripted::entering(Call::RegisterTimeout, paused);
                });
                pause.entered();
                clocked(&step.deadlines, Deadline::Attach, late);
                pause.resume();
                let (outcome, log, attached, held) = step
                    .ended
                    .recv_timeout(SETTLED)
                    .expect("the step returned behind its late attach");
                assert_eq!(
                    outcome,
                    Err(Unjudged::Error(
                        "attach: the phase outlived its deadline".to_owned()
                    )),
                    "{how}"
                );
                assert_eq!(
                    log.last(),
                    Some(&Call::RegisterTimeout),
                    "{how}: no native call begins behind the crossing: {log:?}"
                );
                assert!(attached, "{how}: the controller stays attached");
                assert_eq!(step.contained(), 1, "{how}: the supervisor contained once");
                assert_eq!(step.written(), "", "{how}: the late attach printed nothing");
                assert_eq!(began(&step.deadlines), [Deadline::Attach], "{how}");
                assert!(
                    held,
                    "{how}: the device lock stays held behind the late attach, read on the step's thread"
                );
                assert!(
                    step.held.try_recv().is_err(),
                    "{how}: the step returned and parked nowhere"
                );
            }
        },
    );
}
