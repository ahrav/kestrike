use std::sync::Arc;
use std::time::Duration;

use super::super::acceptance::assume_supplies;
use super::attach_tests::{CONFIG, recorded_owner_attach};
use super::connect::{
    HELD, admit_fresh, attach_or_hold, connect_fresh, connect_restart, connect_single_fresh,
    connect_single_restart,
};
use super::connect_tests::{PARKED_FOR, bound, isolated};
use super::disk::{HostIdFailure, ROLLBACK_FREED, SpdkAttachError, SpdkConfig, SpdkDisk, attached};
use super::disk_tests::{Answer, Call, SCRIPT, Script, Scripted, calls, live_rings, ready_masks};
use super::reach_tests::{KINDS, released, relocked};
use super::stop_tests::unproven_registers;
use crate::bind::authority_tests::{Placement, Setup};
use crate::bind::{DeviceKind, OwnerLock};
use crate::failover::records::Reach;
use crate::failover::restart::LocalSource;
use crate::native::{
    ArenaRegistration, Environment, Kept, RegistrationStep, Watchdog, registration_tests,
};
use crate::storage::ReservationLimits;
use crate::storage::device::{Live, recorded_attach};

const READS: usize = 4096;

fn brief() -> SpdkConfig {
    SpdkConfig {
        timeout_admin_us: 1,
        slice: None,
        ..CONFIG
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Left {
    refusal: Option<SpdkAttachError>,
    rollback: Vec<Call>,
    named: bool,
    read: Vec<(u32, u32)>,
    leases: u32,
    attached: bool,
    lock: Result<(), std::io::ErrorKind>,
    freed: usize,
    undo: Option<RegistrationStep>,
}

impl Left {
    fn released(refusal: SpdkAttachError, read: Vec<(u32, u32)>) -> Self {
        Self {
            refusal: Some(refusal),
            rollback: stopped(read.len(), true),
            named: true,
            read,
            leases: 0,
            attached: false,
            lock: Ok(()),
            freed: 1,
            undo: None,
        }
    }

    fn kept(refusal: SpdkAttachError, read: Vec<(u32, u32)>, detached: bool) -> Self {
        Self {
            refusal: Some(refusal),
            rollback: stopped(read.len(), detached),
            named: true,
            read,
            leases: 1,
            attached: true,
            lock: Err(std::io::ErrorKind::WouldBlock),
            freed: 0,
            undo: Some(RegistrationStep::DeviceStop),
        }
    }
}

fn stopped(polls: usize, detached: bool) -> Vec<Call> {
    let polled = std::iter::repeat_n([Call::Admin, Call::Registers], polls).flatten();
    std::iter::once(Call::Disconnect)
        .chain(polled)
        .chain(detached.then_some(Call::Detach))
        .collect()
}

fn refused(row: usize, bdf: &str, config: SpdkConfig, plant: impl FnOnce(&mut Script)) -> Left {
    refused_through(row, bdf, config, plant, None)
}

fn refused_through(
    row: usize,
    bdf: &str,
    config: SpdkConfig,
    plant: impl FnOnce(&mut Script),
    connecting: Option<Box<dyn FnOnce()>>,
) -> Left {
    let setup = recorded_attach(row, Live::Recorded, bdf);
    let kind = setup.lock.mappings().unwrap().nvme.unwrap().kind;
    let _selected = (kind != DeviceKind::Ebs).then(|| super::super::acceptance::assume_label(kind));
    SCRIPT.with_borrow_mut(plant);
    if let Some(hook) = connecting {
        Scripted::on_connect(hook);
    }
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let (before, freed) = (registration.devices(), ROLLBACK_FREED.get());
    let refusal = SpdkDisk::<Scripted>::attach_restart(
        setup.host(),
        &setup.lock,
        &mut registration,
        config,
        crate::failover::assignment_tests::record(),
        ReservationLimits::new(2, 2, 10, 10).unwrap(),
    )
    .err();
    let log = calls();
    let rolling = |call: &Call| matches!(call, Call::Disconnect | Call::Detach);
    let from = log.iter().position(rolling).unwrap_or(log.len());
    let (named, read) = SCRIPT.with_borrow(|script| {
        let controller = script.connected_ctrlr;
        let named = script.handles[from..]
            .iter()
            .all(|handle| Some(*handle) == controller);
        let read = script
            .answers
            .iter()
            .filter_map(|&(at, answer)| match answer {
                Answer::Registers(cc, csts) if at >= from => Some((cc, csts)),
                _ => None,
            })
            .collect();
        (named, read)
    });
    let watchdog = Watchdog::arm(
        Duration::from_secs(60),
        Arc::new(registration_tests::Recorder::new()),
    )
    .unwrap();
    // A row whose address stays attached expects the lock held, so its read asks once. A row whose address was let
    // go expects the lock free right behind its release, so its read asks again while the kernel ends the lock.
    let attached = attached().contains(bdf);
    let lock = if attached {
        relocked(&setup, bdf)
    } else {
        released(&setup, bdf)
    };
    Left {
        refusal,
        rollback: log[from..].to_vec(),
        named,
        read,
        leases: registration.devices() - before,
        attached,
        lock,
        freed: ROLLBACK_FREED.get() - freed,
        undo: registration
            .unregister(&watchdog)
            .err()
            .map(|retained| retained.error.step),
    }
}

fn uncaptured(script: &mut Script) {
    script.namespace_data = None;
}

fn enabled(pair: (u32, u32)) -> impl FnOnce(&mut Script) {
    move |script| {
        uncaptured(script);
        script.registers.extend(std::iter::repeat_n(pair, READS));
    }
}

fn unproven(left: &Left, pair: (u32, u32)) -> Vec<(u32, u32)> {
    vec![pair; left.read.len().max(1)]
}

fn reads_left() -> usize {
    SCRIPT.with_borrow(|script| script.registers.len())
}

#[test]
fn a_refused_attach_detaches_once_behind_the_register_read_that_proves_its_disable() {
    for (index, (row, kind)) in KINDS.into_iter().enumerate() {
        let left = refused(row, &format!("0000:5c:10.{index}"), CONFIG, uncaptured);
        assert_eq!(
            left,
            Left::released(SpdkAttachError::Capture, vec![(0, 0)]),
            "{kind:?}"
        );
    }
}

#[test]
fn a_rollback_whose_registers_prove_no_disable_makes_no_detach_and_keeps_everything() {
    let (en, rdy) = ready_masks();
    let pairs = unproven_registers()
        .into_iter()
        .chain([(en, rdy), (u32::MAX, u32::MAX)]);
    for (index, (pair, (row, kind))) in pairs.zip(KINDS.into_iter().cycle()).enumerate() {
        let left = refused(row, &format!("0000:5c:11.{index}"), brief(), enabled(pair));
        assert!(
            SCRIPT.with_borrow(|script| script.detach.is_empty()),
            "premise: a detach would answer 0"
        );
        let read = unproven(&left, pair);
        assert_eq!(
            left,
            Left::kept(SpdkAttachError::Capture, read, false),
            "{kind:?} {pair:x?}"
        );
        assert!(reads_left() > 0, "premise: every read answered {pair:x?}");
    }
}

#[test]
fn a_detach_refused_behind_the_proven_disable_keeps_everything() {
    let left = refused(0, "0000:5c:12.0", CONFIG, |script| {
        uncaptured(script);
        script.detach.push_back(-libc::ENOMEM);
    });
    assert_eq!(
        left,
        Left::kept(SpdkAttachError::Capture, vec![(0, 0)], true)
    );
}

#[test]
fn a_disable_the_registers_prove_late_detaches_behind_the_proving_read() {
    let (en, rdy) = ready_masks();
    let late = [(en, rdy), (0, rdy), (u32::MAX, u32::MAX)];
    let left = refused(0, "0000:5c:13.0", CONFIG, |script| {
        uncaptured(script);
        script.registers.extend(late);
    });
    let read = late.into_iter().chain([(0, 0)]).collect();
    assert_eq!(left, Left::released(SpdkAttachError::Capture, read));
}

#[test]
fn a_refused_disconnect_proves_nothing_and_the_registers_decide() {
    let pair = ready_masks();
    let left = refused(0, "0000:5c:14.0", brief(), |script| {
        enabled(pair)(script);
        script.disconnect.push_back(-libc::ENXIO);
    });
    let read = unproven(&left, pair);
    assert_eq!(left, Left::kept(SpdkAttachError::Capture, read, false));
    assert!(reads_left() > 0, "premise: every read answered {pair:x?}");

    let left = refused(0, "0000:5c:14.1", CONFIG, |script| {
        uncaptured(script);
        script.disconnect.push_back(-libc::ENXIO);
    });
    assert_eq!(left, Left::released(SpdkAttachError::Capture, vec![(0, 0)]));
}

#[test]
fn an_outstanding_host_identifier_request_stays_allocated_through_the_rollback() {
    let unconfirmed = SpdkAttachError::HostIdUnconfirmed(HostIdFailure::Timeout);
    let owed = || SCRIPT.with_borrow(|script| script.features.len());
    let held = |script: &mut Script| script.feature_held = true;

    let inside = std::rc::Rc::new(std::cell::Cell::new(None));
    let seen = std::rc::Rc::clone(&inside);
    let freed = ROLLBACK_FREED.get();
    let left = refused(0, "0000:5c:15.0", brief(), |script| {
        held(script);
        script.detaching = Some(Box::new(move || {
            let owed = SCRIPT.with_borrow(|script| script.features.len());
            seen.set(Some((owed, ROLLBACK_FREED.get() - freed)));
        }));
    });
    assert_eq!(left, Left::released(unconfirmed.clone(), vec![(0, 0)]));
    assert_eq!(
        (inside.get(), owed()),
        (Some((1, 0)), 0),
        "the detach is entered with the callback owed and the request allocated, and runs the callback"
    );

    let pair = ready_masks();
    let left = refused(0, "0000:5c:15.1", brief(), |script| {
        held(script);
        script.registers.extend(std::iter::repeat_n(pair, READS));
    });
    let read = unproven(&left, pair);
    assert_eq!(left, Left::kept(unconfirmed, read, false));
    assert!(reads_left() > 0, "premise: every read answered {pair:x?}");
    assert_eq!(owed(), 1, "the native layer still owes the callback");
}

type Plant = fn(&mut Script);

#[test]
fn a_refused_queue_pair_s_ring_is_freed_behind_the_rollback_s_detach_alone() {
    let rows: [(SpdkConfig, Plant, usize); 3] = [
        (CONFIG, |_| {}, 0),
        (
            brief(),
            |script| {
                let enabled = std::iter::repeat_n(ready_masks(), READS);
                script.registers.extend(enabled);
            },
            1,
        ),
        (CONFIG, |script| script.detach.push_back(-libc::ENOMEM), 1),
    ];
    for (index, (config, plant, kept)) in rows.into_iter().enumerate() {
        let held = live_rings();
        let (row, _) = KINDS
            .into_iter()
            .find(|&(_, kind)| kind == DeviceKind::Nvme)
            .unwrap();
        let left = refused(row, &format!("0000:5c:17.{index}"), config, |script| {
            script.no_qpair = true;
            plant(script);
        });
        let refusal = left.refusal.as_ref();
        assert!(
            matches!(refusal, Some(SpdkAttachError::Qpair(_))),
            "{index}: {refusal:?}"
        );
        assert_eq!(live_rings() - held, kept, "row {index}");
        assert_eq!(
            left.freed,
            1 - kept,
            "row {index}: the request and the ring go together"
        );
    }
}

fn limits() -> ReservationLimits {
    crate::storage::gate_fixture::limits()
}

type Connect = fn(&str, &mut ArenaRegistration<'_>, fn(&mut Script));

thread_local! {
    /// The state directory whose owner lock this thread's connect is lent.
    static LENT: std::cell::RefCell<std::path::PathBuf> = const { std::cell::RefCell::new(std::path::PathBuf::new()) };
}

fn lent(setup: Setup) -> Setup {
    LENT.set(setup.state.clone());
    setup
}

fn unstopped(script: &mut Script) {
    enabled(ready_masks())(script);
}

fn unconnected(script: &mut Script) {
    script.controller = None;
}

fn kept_unconnected(script: &mut Script) {
    script.controller = None;
    script.keeps = true;
}

fn fresh(bdf: &str, registration: &mut ArenaRegistration<'_>, plant: fn(&mut Script)) {
    let setup = lent(bound(bdf));
    SCRIPT.with_borrow_mut(|script| script.registers.clear());
    SCRIPT.with_borrow_mut(plant);
    let (host, lock) = (setup.host(), &setup.lock);
    drop(connect_fresh::<Scripted>(
        host,
        lock,
        &Placement,
        registration,
        brief(),
        limits(),
    ));
}

fn restart(bdf: &str, registration: &mut ArenaRegistration<'_>, plant: fn(&mut Script)) {
    let setup = lent(bound(bdf));
    SCRIPT.with_borrow_mut(|script| script.registers.clear());
    SCRIPT.with_borrow_mut(plant);
    let (host, lock) = (setup.host(), &setup.lock);
    let record = lock.local().unwrap();
    drop(connect_restart::<Scripted>(
        host,
        lock,
        registration,
        brief(),
        record,
        limits(),
    ));
}

fn single_restart(bdf: &str, registration: &mut ArenaRegistration<'_>, plant: fn(&mut Script)) {
    let setup = lent(recorded_attach(1, Live::Recorded, bdf));
    let _assumed = assume_supplies(DeviceKind::Nvme);
    SCRIPT.with_borrow_mut(plant);
    let entry = setup.lock.mappings().unwrap().nvme.unwrap();
    let held = (
        crate::failover::assignment_tests::record(),
        Reach::Instance,
        &entry,
    );
    let (host, lock) = (setup.host(), &setup.lock);
    drop(connect_single_restart::<Scripted>(
        host,
        lock,
        registration,
        brief(),
        held,
        limits(),
    ));
}

fn single_fresh(bdf: &str, registration: &mut ArenaRegistration<'_>, plant: fn(&mut Script)) {
    let setup = lent(recorded_owner_attach(3, bdf));
    let _assumed = assume_supplies(DeviceKind::Hdd);
    SCRIPT.with_borrow_mut(plant);
    let (host, lock) = (setup.host(), &setup.lock);
    let admitted = admit_fresh(host, lock, &Placement, brief(), Reach::Attached).unwrap();
    drop(connect_single_fresh::<Scripted>(
        host,
        lock,
        &Placement,
        registration,
        admitted,
        Reach::Attached,
        limits(),
    ));
}

#[derive(Debug, PartialEq, Eq)]
enum Ended {
    Parked {
        why: String,
        disconnects: usize,
        detaches: usize,
    },
    Returned,
}

/// How each connect ended under `plant`. A parked one sends its word from inside the park, which alone shows no
/// park: [`PARKED_FOR`] behind the words each such thread still runs and its caller's owner lock is refused.
fn ended_under(device: u8, plant: fn(&mut Script)) -> Vec<(String, Ended)> {
    let rows: [Connect; 4] = [fresh, restart, single_restart, single_fresh];
    let connects: Vec<_> = (0..)
        .zip(rows)
        .map(|(function, connect)| {
            let bdf = format!("0000:5c:{device:02x}.{function}");
            let address = bdf.clone();
            let (ending, ended) = std::sync::mpsc::channel();
            let worker = std::thread::spawn(move || {
                let parking = ending.clone();
                HELD.set(Some(Box::new(move |why: &str| {
                    let count = |call| calls().iter().filter(|&&made| made == call).count();
                    let parked = Ended::Parked {
                        why: why.to_owned(),
                        disconnects: count(Call::Disconnect),
                        detaches: count(Call::Detach),
                    };
                    parking.send((parked, LENT.take())).unwrap();
                })));
                let (env, arena) = (
                    Environment::detached(),
                    crate::storage::gate_fixture::arena(),
                );
                let mut registration = registration_tests::registered(&env, &arena);
                connect(&address, &mut registration, plant);
                ending.send((Ended::Returned, LENT.take())).unwrap();
            });
            (bdf, worker, ended)
        })
        .collect();
    let ended: Vec<_> = connects
        .into_iter()
        .map(|(bdf, worker, ended)| {
            let ended = ended.recv_timeout(Duration::from_secs(30));
            let (ended, state) = ended.unwrap_or_else(|error| panic!("{bdf}: {error}"));
            (bdf, worker, ended, state)
        })
        .collect();
    std::thread::sleep(PARKED_FOR);
    ended
        .into_iter()
        .map(|(bdf, worker, ended, state)| {
            if ended != Ended::Returned {
                assert!(!worker.is_finished(), "{bdf}: the park ended");
                let lock = OwnerLock::acquire_unswept(&state).map(drop);
                let refused = lock.map_err(|error| error.kind());
                let held = Err(std::io::ErrorKind::WouldBlock);
                assert_eq!(refused, held, "{bdf}: the caller's lock went back");
            }
            (bdf, ended)
        })
        .collect()
}

fn parked_unproven(refusal: &SpdkAttachError, disconnects: usize) -> Ended {
    Ended::Parked {
        why: format!(
            "attach: {refusal}\nkestrike: the refused attach kept the controller attached with its stop unproven"
        ),
        disconnects,
        detaches: 0,
    }
}

#[test]
fn each_connect_parks_behind_a_rollback_whose_stop_stays_unproven_and_names_it() {
    isolated(
        "storage::device::spdk::rollback_tests::each_connect_parks_behind_a_rollback_whose_stop_stays_unproven_and_names_it",
        || {
            for (bdf, ended) in ended_under(0x16, unstopped) {
                assert_eq!(
                    ended,
                    parked_unproven(&SpdkAttachError::Capture, 1),
                    "{bdf}"
                );
                assert!(attached().contains(&bdf), "{bdf}");
            }
        },
    );
}

const RUNBOOK: &str = "../../docs/runbooks/failover/RB-bind-volume.md";

#[test]
fn the_bind_runbook_quotes_each_notice_of_a_kept_controller_as_the_park_writes_it() {
    isolated(
        "storage::device::spdk::rollback_tests::the_bind_runbook_quotes_each_notice_of_a_kept_controller_as_the_park_writes_it",
        || {
            let runbook = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(RUNBOOK);
            let runbook = std::fs::read_to_string(runbook).unwrap();
            let rows = [
                Some(Some(Kept::Unproven)),
                Some(Some(Kept::Undetached)),
                Some(None),
                None,
            ];
            for refused in rows {
                let (parking, parked) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    HELD.set(Some(Box::new(move |why: &str| {
                        parking.send(why.to_owned()).unwrap();
                    })));
                    let (env, arena) = (
                        Environment::detached(),
                        crate::storage::gate_fixture::arena(),
                    );
                    let mut registration = registration_tests::registered(&env, &arena);
                    let _ = attach_or_hold(&mut registration, |registration| {
                        let Some(kept) = refused else {
                            panic!("planted in the attach");
                        };
                        let lease = registration.device_attached();
                        if let Some(why) = kept {
                            registration.device_kept(lease, why);
                        }
                        Err::<(), _>(SpdkAttachError::Capture)
                    });
                });
                let why = parked.recv_timeout(Duration::from_secs(30)).unwrap();
                let notice = why.lines().next_back().unwrap();
                let line = format!("`{notice}; custody stays held until the host is contained`");
                assert_eq!(runbook.matches(&line).count(), 1, "{refused:?}: {line}");
            }
        },
    );
}

#[test]
fn each_connect_parks_behind_an_attach_that_unwinds_with_its_address_attached() {
    isolated(
        "storage::device::spdk::rollback_tests::each_connect_parks_behind_an_attach_that_unwinds_with_its_address_attached",
        || {
            let unwound = |cause: &str| Ended::Parked {
                why: format!(
                    "attach: {cause}\nkestrike: the attach unwound with its controller's stop unproven"
                ),
                disconnects: 0,
                detaches: 0,
            };
            for (bdf, ended) in ended_under(0x19, |script| script.facts = None) {
                assert_eq!(ended, unwound("scripted namespace facts"), "{bdf}");
                assert!(attached().contains(&bdf), "{bdf}");
            }
            let connecting: fn(&mut Script) = |script| {
                script.connecting = Some(Box::new(|| panic!("planted in the native connect")));
            };
            for (bdf, ended) in ended_under(0x1a, connecting) {
                assert_eq!(ended, unwound("planted in the native connect"), "{bdf}");
                assert!(attached().contains(&bdf), "{bdf}");
            }
        },
    );
}

#[test]
fn each_connect_parks_behind_a_null_connect_only_where_the_library_kept_its_controller() {
    isolated(
        "storage::device::spdk::rollback_tests::each_connect_parks_behind_a_null_connect_only_where_the_library_kept_its_controller",
        || {
            for (bdf, ended) in ended_under(0x17, kept_unconnected) {
                assert_eq!(
                    ended,
                    parked_unproven(&SpdkAttachError::Connect, 0),
                    "{bdf}"
                );
                assert!(attached().contains(&bdf), "{bdf}");
            }
            for (bdf, ended) in ended_under(0x18, unconnected) {
                assert_eq!(ended, Ended::Returned, "{bdf}");
                assert!(!attached().contains(&bdf), "{bdf}");
            }
        },
    );
}

#[test]
fn a_null_connect_keeps_the_address_the_lock_and_a_lease_only_where_the_library_kept_its_controller()
 {
    let left = |kept: bool| Left {
        refusal: Some(SpdkAttachError::Connect),
        rollback: Vec::new(),
        named: true,
        read: Vec::new(),
        leases: u32::from(kept),
        attached: kept,
        lock: if kept {
            Err(std::io::ErrorKind::WouldBlock)
        } else {
            Ok(())
        },
        freed: 0,
        undo: kept.then_some(RegistrationStep::DeviceStop),
    };
    for (index, (row, kind)) in KINDS.into_iter().enumerate() {
        let kept = refused(
            row,
            &format!("0000:5c:19.{index}"),
            CONFIG,
            kept_unconnected,
        );
        assert_eq!(kept, left(true), "{kind:?}");
        let released = refused(row, &format!("0000:5c:1a.{index}"), CONFIG, unconnected);
        assert_eq!(released, left(false), "{kind:?}");
    }
    let counted = |keeps: bool| {
        move |script: &mut Script| {
            script.controller = None;
            script.keeps = keeps;
            script.kept = 1;
        }
    };
    let released = refused(0, "0000:5c:1b.0", CONFIG, counted(false));
    assert_eq!(released, left(false), "a count that stands at 1");
    let kept = refused(0, "0000:5c:1b.1", CONFIG, counted(true));
    assert_eq!(kept, left(true), "a count that rises from 1 to 2");
    let falling: Box<dyn FnOnce()> = Box::new(|| SCRIPT.with_borrow_mut(|script| script.kept -= 1));
    let fell = refused_through(0, "0000:5c:1b.2", CONFIG, counted(false), Some(falling));
    assert_eq!(
        fell,
        left(true),
        "a count that falls from 1 to 0 inside the connect"
    );
}
