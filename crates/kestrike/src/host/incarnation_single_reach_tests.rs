//! These tests exercise [`incarnate`] on a single-reach simulated disk.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::super::{Announce, Composition, Device, Held, Incarnated, Opening, Single, incarnate};
use super::{Wire, attachment, inline, linked};
use crate::bind::DeviceKind;
use crate::failover::fresh::Refusals;
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{Label, LabelState, Reach, ShardRecord};
use crate::failover::report::RecoveryStatus;
use crate::failover::restart::tests::shard_now;
use crate::failover::single_reach::SingleReachCheck;
use crate::failover::single_reach::tests::{
    Locals, execution_bytes, fresh_store, instance, single,
};
use crate::host::cause::Cause;
use crate::host::fencer::Admitted;
use crate::host::lane::Lane;
use crate::host::link::Link;
use crate::host::link::tests::run;
use crate::host::recover::{Role, survey};
use crate::host::recover_reach_tests::{admitted, compared, mapped_at};
use crate::host::recover_tests::{inputs, role_pair};
use crate::host::serve::tests::{content, endpoint_on, warm_volume};
use crate::host::{Duties, Exit, HostGate, Refusal};
use crate::net::link::{Faults, network};
use crate::net::owner_tests::{Mux, collect, sourced_client};
use crate::net::{Outcome as Fetched, Owner, Releases, SessionState};
use crate::storage::device::sim::{Media, SimDisk, media, sim_attached};
use crate::storage::gate_fixture::{ZeroClock, arena_with};
use crate::storage::store::sim::{MemLog, Recorder, Request, Shared};
use crate::storage::store::{Client, Key};
use crate::storage::store_tests::shard;
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{BUFFER, MEDIA, config_for, facts, root_formats};
use crate::storage::warm_sim::{object_key, storage};
use crate::storage::{EngineBudget, IO_UNIT, OpenReason, Operation};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Handed {
    Reserving,
    Single(Reach),
    SingleUnsupplied(Reach),
}

fn mapped(reach: Reach) -> crate::bind::NvmeBinding {
    match reach {
        Reach::Shared => crate::bind::mappings_tests::sample(None).nvme.unwrap(),
        single => mapped_at(single),
    }
}

struct Ran {
    exit: Exit,
    open: Opening,
    connects: u32,
    admits: u32,
    requests: Vec<Request>,
    fetched: Option<(Fetched, Vec<u8>)>,
    writes_at_fetch: usize,
    custody: Option<&'static str>,
}

type Serving<'s, 'a, 'm> = Owner<'s, 'a, 'm, TestPlatform, SimDisk, Mux<'a>>;

fn as_hook<'s, 'a, 'm, 'l, F>(hook: F) -> F
where
    F: FnMut(
        &mut Serving<'s, 'a, 'm>,
        &Duties<'l, Recorder, MemLog, TestPlatform>,
        u64,
    ) -> Option<Exit>,
{
    hook
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Drive {
    Stops,
    Gets(u8),
    Unwindowed,
}

impl Drive {
    fn serving(self) -> (crate::host::Inputs, super::Serving) {
        let fixed = inputs();
        if self != Self::Unwindowed {
            return (fixed, linked());
        }
        let (window, periods) = super::periods_past_their_sum();
        let limits = crate::storage::gate_fixture::limits();
        let bounds = crate::storage::gate_fixture::bounds_with(limits, window, 0);
        let narrow = crate::host::Inputs::new(fixed.shard(), *fixed.holder(), bounds, limits, 4);
        let serving = super::Serving {
            periods,
            ..linked()
        };
        (narrow.expect("the inputs"), serving)
    }
}

struct Sours;

impl Drop for Sours {
    fn drop(&mut self) {
        panic!("the drop of the admission's capture unwinds");
    }
}

fn incarnation(
    (store, device): (&Shared, &Media),
    local: &mut Locals,
    (handed, sours): (Handed, bool),
    drive: Drive,
) -> Ran {
    let (fixed, serving) = drive.serving();
    let get = match drive {
        Drive::Gets(n) => Some(n),
        Drive::Stops | Drive::Unwindowed => None,
    };
    let surveyed = survey(
        &mut crate::storage::store_tests::client(store),
        shard(),
        fixed.holder(),
    );
    let (role, _, record) = surveyed.expect("the role read");
    let own = role_pair(role, store);
    let (disk, control) = sim_attached(config_for(7), Rc::clone(device), facts(BUFFER));
    if record.reach != Reach::Shared {
        control.state_single_reach(own, record.reach);
    }
    let (connects, admits) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let connected = Rc::clone(&connects);
    let connect = Admitted(move |_| {
        connected.set(connected.get() + 1);
        Ok((disk, own, compared()))
    });
    let single = match handed {
        Handed::Reserving => None,
        Handed::Single(reach) | Handed::SingleUnsupplied(reach) => {
            let (admitted_at, mut admit) = (Rc::clone(&admits), admitted());
            let capture = sours.then(|| Sours);
            Some(Single {
                mapped: mapped(reach),
                admit: Box::new(move |reach| {
                    let _held = &capture;
                    admitted_at.set(admitted_at.get() + 1);
                    admit(reach)
                }),
            })
        }
    };
    let _supplied = match handed {
        Handed::Single(reach) if reach != Reach::Shared => {
            Some(crate::storage::device::assume_supplies(mapped(reach).kind))
        }
        _ => None,
    };
    let arena = arena_with(16, 9);
    let recorder = Recorder::new(store);
    let client = Client::open(recorder.clone(), MemLog::default()).expect("a client");
    let (mut plane, mut refusals) = (fresh_tests::plane(), Refusals::default());
    let mut status = RecoveryStatus::NO_ATTEMPT;
    let volume = storage(1);
    let (wire, peer_wire) = (Wire::new(), Wire::new());
    let (receive, peer_pool) = (wire.pool(), peer_wire.pool());
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (peer_end, owner_end, net) = network(64, 8384, 21, [Faults::default(); 2]);
    let nonce = |nonce: &mut [u8; 16]| {
        nonce[0] = 2;
        Ok(())
    };
    let peer = sourced_client(0, &peer_pool, &releases, peer_end, Box::default(), nonce);
    let peer = RefCell::new(peer);
    let mut budget = EngineBudget::new(1 << 26);
    let stop = AtomicBool::new(false);
    let link = Link::default();
    let unbound = |_| None;
    let (mut lines, mut sink, mut opens) = (Vec::new(), Vec::new(), Vec::new());
    let composition = Composition {
        announce: Announce {
            link: &link,
            run: run(2),
            ended: None,
            tries: std::num::NonZeroU32::MIN,
            taken_us: 0,
        },
        inputs: &fixed,
        instance: &unbound,
        execution: execution_bytes(),
        client,
        local,
        plane: &mut plane,
        refusals: &mut refusals,
        device: Device {
            connect,
            arena: &arena,
            clock: &ZeroClock,
            single,
        },
        clock: Box::new(ZeroClock),
        recovery: &mut status,
        attachment: attachment(&volume),
        endpoint: endpoint_on(&wire, &receive, owner_end),
        budget: &mut budget,
        serving,
        stop: &stop,
        witness_us: &mut || 0,
        window_us: 0,
        persist: &mut |_| panic!("an owner role persists through its sequence"),
        record: &mut lines,
        sink: &mut sink,
        opens: &mut opens,
        patience_us: u64::MAX,
    };
    let turn = Cell::new(0_u64);
    let now = || {
        let at = turn.get() * 100;
        assert!(turn.get() < 40_000, "the incarnation never ended");
        net.borrow_mut().advance(turn.get());
        let _ = peer.borrow_mut().poll(at);
        control.tick(64);
        turn.set(turn.get() + 1);
        at
    };
    let (fetched, writes_at_fetch) = (RefCell::new(None), Cell::new(0));
    let (sessioned, asked) = (Cell::new(false), Cell::new(None));
    let mut bytes = Vec::new();
    let hook = as_hook(|_, _, now| {
        let Some(n) = get else {
            stop.store(true, Ordering::Release);
            return None;
        };
        let mut peer = peer.borrow_mut();
        let Some(id) = asked.get() else {
            if !sessioned.replace(true) {
                peer.session(now);
            }
            if peer.state() == SessionState::Active {
                let get = peer.get(object_key(n), 1 << 16, 1 << 20, now, 30_000_000);
                asked.set(Some(get.expect("an admitted GET")));
            }
            return None;
        };
        collect(&mut peer, id, &mut bytes);
        if let Some(outcome) = peer.outcome(id) {
            let _ = peer.retire(id);
            *fetched.borrow_mut() = Some((outcome, std::mem::take(&mut bytes)));
            writes_at_fetch.set(control.accepted(Operation::Write));
            stop.store(true, Ordering::Release);
        }
        None
    });
    let opened = RefCell::new(None);
    let told = |open: &Opening| *opened.borrow_mut() = Some(open.clone());
    let lane = |client: &mut Option<Client<Recorder, MemLog>>| {
        Ok(Lane::inline(client.take().expect("the client"), &volume))
    };
    let custody = Cell::new(None);
    let stopped = |held: Held<'_, '_, '_, TestPlatform, SimDisk, Mux<'_>>| {
        let (name, proven) = match held {
            Held::Driver { .. } => ("driver", true),
            Held::Transport(_) => ("transport", true),
            Held::Table { .. } => ("table", false),
            Held::Volume { .. } => ("volume", false),
            Held::Owner(_) => ("owner", false),
            Held::Unwound(_) => ("unwound", false),
        };
        custody.set(Some(name));
        proven.then_some(()).ok_or(())
    };
    let park = |_: u64| {
        stop.store(true, Ordering::Release);
        true
    };
    let gate = HostGate::qualified();
    let incarnated = inline(|| {
        incarnate(
            (&gate, StandbyGate::qualified()),
            composition,
            now,
            (super::admitted, lane, told),
            hook,
            stopped,
            park,
        )
    });
    let Incarnated::Ended(ending) = incarnated else {
        panic!("an owner role ends its incarnation");
    };
    assert_eq!(opened.into_inner().as_ref(), Some(&ending.open));
    Ran {
        exit: ending.exit,
        open: ending.open,
        connects: connects.get(),
        admits: admits.get(),
        requests: recorder.take(),
        fetched: fetched.into_inner(),
        writes_at_fetch: writes_at_fetch.get(),
        custody: custody.get(),
    }
}

fn committed(device: &Media) -> Option<Label> {
    let [Some(id), Some(other)] = root_formats(device, IO_UNIT as u32) else {
        panic!("the device holds two roots");
    };
    assert_eq!(id, other, "both roots carry one format ID");
    Some(Label {
        state: LabelState::Committed,
        id,
    })
}

fn attached() -> Reach {
    crate::bind::identity_reach(DeviceKind::Hdd, mapped_at(Reach::Attached).pci)
}

#[test]
fn a_fresh_single_reach_incarnation_serves_and_its_restart_behind_a_clean_stop_opens_cold() {
    for reach in [instance(), attached()] {
        let store = fresh_store(single(fresh_tests::shard_record(0), reach));
        let device = media(MEDIA);
        let mut local = Locals::default();
        let handed = (Handed::Single(reach), false);
        let fresh = incarnation((&store, &device), &mut local, handed, Drive::Stops);
        assert_eq!(fresh.exit, Exit::Stopped, "{reach:?}: {:?}", fresh.open);
        assert!(
            matches!(&fresh.open, Opening::Fresh(_, a) if a.get() == 2),
            "{reach:?}: the fresh tenure serves at E = 1: {:?}",
            fresh.open
        );
        assert_eq!((fresh.connects, fresh.admits), (1, 1), "{reach:?}");
        let first = shard_now(&store);
        assert_eq!((first.attempts, first.reach), (1, reach), "{reach:?}");
        assert_eq!(
            first.label,
            committed(&device),
            "{reach:?}: the record's label commits the format the open wrote"
        );
        let restart = incarnation((&store, &device), &mut local, handed, Drive::Stops);
        assert_eq!(restart.exit, Exit::Stopped, "{reach:?}: {:?}", restart.open);
        assert!(
            matches!(&restart.open, Opening::Cold(_, a) if a.get() == 4),
            "{reach:?}: the restart serves at E = 2 with no checkpoint named: {:?}",
            restart.open
        );
        assert_eq!(restart.connects, 1, "{reach:?}");
        let second = shard_now(&store);
        assert_eq!(
            (second.attempts, second.reach, second.label),
            (2, reach, first.label),
            "{reach:?}"
        );
    }
}

#[test]
fn a_restart_behind_an_owner_that_ended_with_a_suffix_open_opens_warm_and_serves_a_filled_key() {
    let (store, device) = warm_volume();
    let label = committed(&device);
    crate::failover::takeover::tests::rewrite(&store, |record| ShardRecord {
        label,
        ..single(record, instance())
    });
    let before = shard_now(&store);
    assert!(
        before.checkpoint.is_some() && !before.ancestry.as_slice().is_empty(),
        "premise: the record names a checkpoint and a suffix behind it"
    );
    let mut local = Locals::holding(crate::failover::assignment_tests::record(), false);
    let handed = (Handed::Single(instance()), false);
    let ran = incarnation((&store, &device), &mut local, handed, Drive::Gets(2));
    let served_at = 2 * (u64::from(before.attempts) + 1);
    assert!(
        matches!(&ran.open, Opening::Warm(_, a) if u64::from(a.get()) == served_at),
        "{:?}",
        ran.open
    );
    assert_eq!(ran.exit, Exit::Stopped);
    assert_eq!(
        ran.fetched,
        Some((Fetched::Complete, content(2, 0xee))),
        "object 2 answers the bytes of the suffix's replacement"
    );
    assert_eq!(ran.writes_at_fetch, 0, "the hit stands ahead of any write");
    let after = shard_now(&store);
    assert_eq!(
        (after.attempts, after.reach, after.label),
        (before.attempts + 1, before.reach, before.label)
    );
    assert_eq!(
        (after.checkpoint, after.cut, after.ancestry.as_slice()[0]),
        (before.checkpoint, before.cut, before.ancestry.as_slice()[0]),
        "the restart keeps the checkpoint, the cut and the suffix it loaded"
    );
}

fn holding() -> Locals {
    Locals::holding(crate::failover::assignment_tests::record(), false)
}

fn fresh_at(reach: Reach) -> (Shared, Locals) {
    let record = fresh_tests::shard_record(0);
    let store = match reach {
        Reach::Shared => fresh_tests::store(record, fresh_tests::volume_record()),
        single_reach => fresh_store(single(record, single_reach)),
    };
    (store, Locals::default())
}

fn restart_at(reach: Reach) -> (Shared, Locals) {
    use crate::failover::restart::tests as restart_tests;
    let record = restart_tests::shard_record(3);
    let store = match reach {
        Reach::Shared => restart_tests::store(record, restart_tests::volume_record()),
        single_reach => {
            crate::failover::single_reach::tests::restart_store(single(record, single_reach))
        }
    };
    (store, holding())
}

fn standby_at_shared() -> (Shared, Locals) {
    use crate::failover::restart::tests as restart_tests;
    let (store, local) = restart_at(Reach::Shared);
    let (own, other) = (
        restart_tests::host(),
        crate::failover::takeover::tests::b_host(),
    );
    crate::failover::takeover::tests::rewrite(&store, |record| ShardRecord {
        owner: other,
        standby: Some(own),
        ..record
    });
    (store, local)
}

fn refused_with_nothing_written(
    (store, mut local): (Shared, Locals),
    handed: Handed,
    check: impl FnOnce(&ShardRecord) -> SingleReachCheck,
    arm: &str,
) {
    let before = shard_now(&store);
    let check = check(&before);
    let device = media(MEDIA);
    let untouched = device.borrow().clone();
    let ran = incarnation((&store, &device), &mut local, (handed, false), Drive::Stops);
    assert_eq!(
        ran.exit,
        Exit::Refused(Refusal::SingleReach(check.clone())),
        "{arm}"
    );
    let cause = Cause::Open(OpenReason::SingleReach(check));
    assert_eq!(ran.open, Opening::Refused(cause), "{arm}");
    assert_eq!((ran.connects, ran.admits), (0, 0), "{arm}: no closure ran");
    let reads = (ran.requests.iter()).all(|request| matches!(request, Request::Read(_)));
    assert!(
        reads && !ran.requests.is_empty(),
        "{arm}: {:?}",
        ran.requests
    );
    assert_eq!(
        (local.persists, local.markers, local.stands()),
        (0, 0, false),
        "{arm}: the local record and the hold stay unwritten"
    );
    assert_eq!(shard_now(&store), before, "{arm}");
    assert!(*device.borrow() == untouched, "{arm}: the device's bytes");
    assert_eq!(ran.custody, Some("transport"), "{arm}");
}

#[test]
fn a_record_and_a_device_of_two_reaches_are_refused_ahead_of_every_write_and_of_the_connect() {
    let (shared, one, other) = (Reach::Shared, instance(), attached());
    let rows = [
        (fresh_at(one), Handed::Reserving, "fresh, no parts"),
        (restart_at(one), Handed::Reserving, "restart, no parts"),
        (
            fresh_at(shared),
            Handed::Single(one),
            "fresh, shared record",
        ),
        (
            restart_at(shared),
            Handed::Single(one),
            "restart, shared record",
        ),
        (standby_at_shared(), Handed::Single(one), "standby"),
        (
            fresh_at(one),
            Handed::Single(shared),
            "fresh, shared device",
        ),
        (
            restart_at(other),
            Handed::Single(shared),
            "restart, shared device",
        ),
        (
            fresh_at(one),
            Handed::Single(other),
            "fresh, the other reach",
        ),
        (
            restart_at(other),
            Handed::Single(one),
            "restart, the other reach",
        ),
    ];
    for (world, handed, arm) in rows {
        let check = |record: &ShardRecord| SingleReachCheck::Reach(record.reach);
        refused_with_nothing_written(world, handed, check, arm);
    }
}

#[test]
fn a_refused_single_reach_fencer_ends_the_incarnation_with_its_check_and_nothing_written() {
    let unsupplied = |_: &ShardRecord| SingleReachCheck::Unsupplied;
    let handed = Handed::SingleUnsupplied(instance());
    refused_with_nothing_written(fresh_at(instance()), handed, unsupplied, "fresh");
    refused_with_nothing_written(restart_at(instance()), handed, unsupplied, "restart");
}

#[test]
fn an_admission_whose_drop_unwinds_ends_the_incarnation_unwound_with_nothing_connected() {
    let reach = SingleReachCheck::Reach(Reach::Shared);
    let unwound = Exit::Rerun(crate::host::Rerun::Unwound);
    let rows = [
        (
            Handed::Single(instance()),
            Cause::Open(OpenReason::SingleReach(reach)),
            "a refused reach keeps its cause",
        ),
        (
            Handed::Single(Reach::Shared),
            Cause::Exit(unwound.clone()),
            "a shared device's unused admission",
        ),
    ];
    for (handed, cause, arm) in rows {
        let (store, mut local) = fresh_at(Reach::Shared);
        let (before, device) = (shard_now(&store), media(MEDIA));
        let ran = incarnation((&store, &device), &mut local, (handed, true), Drive::Stops);
        assert_eq!(ran.exit, unwound, "{arm}");
        assert_eq!(ran.open, Opening::Refused(cause), "{arm}");
        assert_eq!((ran.connects, ran.admits), (0, 0), "{arm}");
        assert_eq!((shard_now(&store), local.persists), (before, 0), "{arm}");
    }
}

#[test]
fn refused_periods_end_an_incarnation_unwound_where_the_admission_s_drop_unwinds() {
    let (store, mut local) = fresh_at(instance());
    let (before, device) = (shard_now(&store), media(MEDIA));
    let handed = (Handed::Single(instance()), true);
    let ran = incarnation((&store, &device), &mut local, handed, Drive::Unwindowed);
    assert_eq!(ran.exit, Exit::Rerun(crate::host::Rerun::Unwound));
    let refused = Exit::Fault(super::UNWINDOWED.to_owned());
    assert_eq!(ran.open, Opening::Refused(Cause::Exit(refused)));
    assert_eq!((ran.connects, ran.admits), (0, 0));
    assert!(ran.requests.is_empty(), "{:?}", ran.requests);
    assert_eq!((shard_now(&store), local.persists), (before, 0));
}

#[test]
fn a_retired_role_keeps_its_exit_beside_a_device_the_build_attaches_no_kind_of() {
    let (store, mut local) = restart_at(instance());
    crate::failover::takeover::tests::rewrite_volume(&store, |volume| {
        volume.state = crate::failover::records::VolumeState::Retired;
    });
    let (before, device) = (shard_now(&store), media(MEDIA));
    let handed = (Handed::SingleUnsupplied(instance()), false);
    let ran = incarnation((&store, &device), &mut local, handed, Drive::Stops);
    assert_eq!(ran.exit, Exit::Retired, "{:?}", ran.open);
    assert_eq!(ran.open, Opening::Refused(Cause::Exit(Exit::Retired)));
    assert_eq!((ran.connects, ran.admits), (0, 0));
    assert_eq!((shard_now(&store), local.persists), (before, 0));
}
