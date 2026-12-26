//! These tests exercise [`incarnate`] on a single-reach simulated disk.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::super::{
    Announce, Composition, Device, Held, Opening, Single, Waiting, incarnate, standby,
};
use super::{Wire, attachment, inline, linked};
use crate::bind::DeviceKind;
use crate::failover::evidence::Pair;
use crate::failover::fresh::Refusals;
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{Label, LabelState, Reach, ShardRecord, VolumeRecord};
use crate::failover::report::RecoveryStatus;
use crate::failover::restart::tests::shard_now;
use crate::failover::single_reach::SingleReachCheck;
use crate::failover::single_reach::tests::{
    Locals, execution_bytes, first_generation, fresh_store, instance, single,
};
use crate::host::cause::Cause;
use crate::host::duties::Periods;
use crate::host::fencer::{Admitted, Connect, Connected, Release};
use crate::host::lane::Lane;
use crate::host::link::Link;
use crate::host::link::tests::run;
use crate::host::recover::{Role, survey};
use crate::host::recover_reach_tests::{admitted, compared, mapped_at};
use crate::host::recover_tests::{inputs, role_pair};
use crate::host::serve::tests::{content, endpoint_on, warm_volume, warm_volume_holding};
use crate::host::time_namespace::Source;
use crate::host::{Duties, Exit, HostGate, Refusal, Rerun};
use crate::net::link::{Faults, network};
use crate::net::owner_tests::{Mux, collect, sourced_client};
use crate::net::{Outcome as Fetched, Owner, Releases, SessionState};
use crate::storage::device::sim::{Media, SimDisk, media, sim_attached};
use crate::storage::gate_fixture::{ZeroClock, arena_with, bounds_with, limits};
use crate::storage::store::sim::{MemLog, Recorder, Request, Shared};
use crate::storage::store::{Client, Key};
use crate::storage::store_tests::shard;
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{BUFFER, MEDIA, config_for, facts, root_formats};
use crate::storage::warm_sim::{SuffixRecord, invalidation_of, object_key, storage};
use crate::storage::{CaptureEntry, EngineBudget, IO_UNIT, OpenReason, Operation, ServingClock};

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
    left: Option<Exit>,
    open: Opening,
    connects: u32,
    admits: u32,
    requests: Vec<Request>,
    fetched: Vec<(Fetched, Vec<u8>)>,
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

const WINDOW_US: u64 = 20_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Drive {
    Stops,
    Gets(&'static [u8]),
    Late(&'static [u8]),
    Unwindowed,
    Unvetted,
    Window(u64),
}

impl Drive {
    fn serving(self) -> (crate::host::Inputs, super::Serving) {
        let fixed = inputs();
        let (window, periods) = match self {
            Self::Unwindowed => super::periods_past_their_sum(),
            Self::Window(window) => (window, linked().periods),
            Self::Late(_) => {
                let bounds = bounds_with(limits(), WINDOW_US, 0);
                let periods = Periods::new(&bounds, 2_500, 125_000, (500, 1_000));
                (WINDOW_US, periods.expect("periods the window holds"))
            }
            Self::Stops | Self::Gets(_) | Self::Unvetted => return (fixed, linked()),
        };
        let limits = limits();
        let bounds = bounds_with(limits, window, 0);
        let narrow = crate::host::Inputs::new(fixed.shard(), *fixed.holder(), bounds, limits, 4);
        let serving = super::Serving {
            periods,
            ..linked()
        };
        (narrow.expect("the inputs"), serving)
    }
}

struct Turning(Rc<Cell<u64>>);

impl ServingClock for Turning {
    fn now_us(&self) -> Option<u64> {
        Some(self.0.get() * 100)
    }
}

const UNVETTED: &str = "the case's vetting step refuses";

fn vetting<S, L>(
    refuses: bool,
) -> impl FnOnce(&mut Client<S, L>, Role, &VolumeRecord, &ShardRecord) -> Result<(), String> {
    move |_, _, _, _| match refuses {
        true => Err(UNVETTED.to_owned()),
        false => Ok(()),
    }
}

fn admitting(disk: SimDisk, own: Pair, connects: Rc<Cell<u32>>) -> impl Connect<SimDisk> {
    Admitted(move |_| {
        connects.set(connects.get() + 1);
        Ok((disk, own, compared()))
    })
}

fn bare(disk: SimDisk, own: Pair, connects: Rc<Cell<u32>>) -> impl Connect<SimDisk> {
    move || -> Connected<SimDisk> {
        connects.set(connects.get() + 1);
        Ok((disk, own))
    }
}

struct Sours;

impl Drop for Sours {
    fn drop(&mut self) {
        panic!("the drop of the admission's capture unwinds");
    }
}

fn incarnation(
    world: (&Shared, &Media),
    local: &mut Locals,
    handed: (Handed, bool),
    drive: Drive,
) -> Ran {
    incarnation_over(world, local, handed, drive, admitting)
}

fn incarnation_over<C: Connect<SimDisk>>(
    (store, device): (&Shared, &Media),
    local: &mut Locals,
    (handed, sours): (Handed, bool),
    drive: Drive,
    connector: impl FnOnce(SimDisk, Pair, Rc<Cell<u32>>) -> C,
) -> Ran {
    let (fixed, serving) = drive.serving();
    let (gets, late): (&[u8], bool) = match drive {
        Drive::Gets(keys) => (keys, false),
        Drive::Late(keys) => (keys, true),
        Drive::Stops | Drive::Unwindowed | Drive::Unvetted | Drive::Window(_) => (&[], false),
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
    let connect = connector(disk, own, Rc::clone(&connects));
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
    let turn = Rc::new(Cell::new(0_u64));
    let clock: Box<dyn ServingClock> = match late {
        true => Box::new(Turning(Rc::clone(&turn))),
        false => Box::new(ZeroClock),
    };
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
        clock,
        time: &Source::INITIAL,
        recovery: &mut status,
        attachment: attachment(&volume),
        endpoint: endpoint_on(&wire, &receive, owner_end),
        budget: &mut budget,
        serving,
        stop: &stop,
        witness_us: &mut || 0,
        window_us: 0,
        persist: &mut |_| panic!("an owner role persists through its sequence"),
        attached: &mut || panic!("an owner role asks for no device reading"),
        record: &mut lines,
        sink: &mut sink,
        opens: &mut opens,
        patience_us: u64::MAX,
    };
    let now = || {
        let at = turn.get() * 100;
        assert!(turn.get() < 40_000, "the incarnation never ended");
        net.borrow_mut().advance(turn.get());
        let _ = peer.borrow_mut().poll(at);
        control.tick(64);
        turn.set(turn.get() + 1);
        at
    };
    let (fetched, writes_at_fetch) = (RefCell::new(Vec::new()), Cell::new(0));
    let (sessioned, asked, first) = (Cell::new(false), Cell::new(None), Cell::new(None));
    let mut bytes = Vec::new();
    let hook = as_hook(|_, _, now| {
        let since = first.get().unwrap_or(now);
        first.set(Some(since));
        let Some(&n) = gets.get(fetched.borrow().len()) else {
            stop.store(true, Ordering::Release);
            return None;
        };
        if late && now < since + 2 * WINDOW_US {
            return None;
        }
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
            asked.set(None);
            if fetched.borrow().is_empty() {
                writes_at_fetch.set(control.accepted(Operation::Write));
            }
            fetched
                .borrow_mut()
                .push((outcome, std::mem::take(&mut bytes)));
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
    let ending = inline(|| {
        incarnate(
            (&gate, StandbyGate::qualified()),
            composition,
            now,
            (vetting(drive == Drive::Unvetted), lane, told),
            hook,
            stopped,
            park,
        )
    });
    assert_eq!(opened.into_inner().as_ref(), Some(&ending.open));
    Ran {
        exit: ending.exit,
        left: ending.left,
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
        let store = fresh_store(first_generation(single(
            fresh_tests::shard_record(0),
            reach,
        )));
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

fn invalidating(replace: SuffixRecord, entries: &[CaptureEntry]) -> Vec<SuffixRecord> {
    let invalidated = (entries.iter()).find(|entry| entry.key == object_key(3));
    vec![
        replace,
        invalidation_of(invalidated.expect("the checkpoint names object 3")),
    ]
}

fn warm_single(reach: Reach) -> (Shared, Media, ShardRecord) {
    let (store, device, _) = warm_volume_holding((1, 1), false, invalidating);
    let label = committed(&device);
    crate::failover::takeover::tests::rewrite(&store, |record| ShardRecord {
        label,
        ..single(record, reach)
    });
    let before = shard_now(&store);
    assert!(
        before.checkpoint.is_some() && !before.ancestry.as_slice().is_empty(),
        "premise: the record names a checkpoint and a suffix behind it"
    );
    (store, device, before)
}

#[test]
fn a_restart_behind_an_owner_that_ended_with_a_suffix_open_opens_warm_and_keeps_its_invalidation() {
    let (store, device, before) = warm_single(instance());
    let mut local = holding();
    let handed = (Handed::Single(instance()), false);
    let gets = Drive::Gets(&[2, 3, 1]);
    let ran = incarnation((&store, &device), &mut local, handed, gets);
    let served_at = 2 * (u64::from(before.attempts) + 1);
    assert!(
        matches!(&ran.open, Opening::Warm(_, a) if u64::from(a.get()) == served_at),
        "{:?}",
        ran.open
    );
    assert_eq!(ran.exit, Exit::Stopped);
    assert_eq!(
        ran.fetched,
        [
            (Fetched::Complete, content(2, 0xee)),
            (Fetched::Missing, Vec::new()),
            (Fetched::Complete, content(1, 1)),
        ],
        "object 2 answers its replacement's bytes, the invalidated object 3 misses and object 1 answers the \
         checkpoint's bytes"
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

#[test]
fn a_serving_single_reach_tenure_answers_a_hit_behind_the_end_of_its_first_window() {
    let (store, device, _) = warm_single(instance());
    let mut local = holding();
    let handed = (Handed::Single(instance()), false);
    let late = Drive::Late(&[2]);
    let ran = incarnation((&store, &device), &mut local, handed, late);
    assert!(matches!(&ran.open, Opening::Warm(..)), "{:?}", ran.open);
    assert_eq!(
        ran.fetched,
        [(Fetched::Complete, content(2, 0xee))],
        "the GET was asked two windows behind the first serving turn"
    );
    assert_eq!(ran.exit, Exit::Stopped);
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

fn named(reach: Reach, standby: bool) -> (Shared, Locals) {
    use crate::failover::restart::tests as restart_tests;
    let (store, local) = restart_at(reach);
    let (own, other) = (
        restart_tests::host(),
        crate::failover::takeover::tests::b_host(),
    );
    crate::failover::takeover::tests::rewrite(&store, |record| ShardRecord {
        owner: other,
        standby: standby.then_some(own),
        ..record
    });
    (store, local)
}

fn standby_at(reach: Reach) -> (Shared, Locals) {
    named(reach, true)
}

fn retired_at(reach: Reach) -> (Shared, Locals) {
    let (store, local) = restart_at(reach);
    crate::failover::takeover::tests::rewrite_volume(&store, |volume| {
        volume.state = crate::failover::records::VolumeState::Retired;
    });
    (store, local)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Connector {
    Admitting,
    Bare,
}

fn connected_by(
    (store, device): (&Shared, &Media),
    local: &mut Locals,
    (handed, sours, connector): (Handed, bool, Connector),
    drive: Drive,
) -> Ran {
    let (world, handed) = ((store, device), (handed, sours));
    match connector {
        Connector::Admitting => incarnation_over(world, local, handed, drive, admitting),
        Connector::Bare => incarnation_over(world, local, handed, drive, bare),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refused {
    Parks,
    Leaves,
}

fn refused_with_nothing_written(
    world: (Shared, Locals),
    handed: (Handed, Connector),
    refusal: (SingleReachCheck, Refused),
    arm: &str,
) {
    refused_under(Drive::Stops, world, handed, refusal, arm);
}

fn refused_under(
    drive: Drive,
    (store, mut local): (Shared, Locals),
    (handed, connector): (Handed, Connector),
    (check, refused): (SingleReachCheck, Refused),
    arm: &str,
) {
    let before = shard_now(&store);
    let device = media(MEDIA);
    let untouched = device.borrow().clone();
    let handed = (handed, false, connector);
    let ran = connected_by((&store, &device), &mut local, handed, drive);
    match refused {
        Refused::Parks => {
            let exit = Exit::Refused(Refusal::SingleReach(check.clone()));
            assert_eq!(ran.exit, exit, "{arm}");
            let cause = Cause::Open(OpenReason::SingleReach(check));
            assert_eq!(ran.open, Opening::Refused(cause), "{arm}");
            assert_eq!(ran.left, Some(Exit::Stopped), "{arm}: the park ran");
            assert_eq!(ran.custody, Some("transport"), "{arm}");
        }
        Refused::Leaves => {
            let Exit::Fault(text) = &ran.exit else {
                panic!("{arm}: {:?}", ran.exit);
            };
            assert!(text.ends_with(&format!(": {check:?}")), "{arm}: {text}");
            let cause = Cause::Exit(ran.exit.clone());
            assert_eq!(ran.open, Opening::Refused(cause), "{arm}");
            assert_eq!(ran.left, None, "{arm}: no park runs behind a fault");
            assert_eq!(ran.custody, None, "{arm}: no stop runs behind a fault");
        }
    }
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
}

#[test]
fn a_record_and_a_device_of_two_reaches_are_refused_ahead_of_every_write_and_of_the_connect() {
    use Connector::Admitting;
    use Refused::{Leaves, Parks};
    let (shared, one, other) = (Reach::Shared, instance(), attached());
    let rows = [
        (
            fresh_at(one),
            Handed::Reserving,
            Admitting,
            Parks,
            "fresh, no parts",
        ),
        (
            restart_at(one),
            Handed::Reserving,
            Admitting,
            Parks,
            "restart, no parts",
        ),
        (
            fresh_at(shared),
            Handed::Single(one),
            Admitting,
            Parks,
            "fresh, shared record",
        ),
        (
            restart_at(shared),
            Handed::Single(one),
            Admitting,
            Parks,
            "restart, shared record",
        ),
        (
            standby_at(shared),
            Handed::Single(one),
            Admitting,
            Leaves,
            "standby, shared record",
        ),
        (
            fresh_at(one),
            Handed::Single(shared),
            Admitting,
            Parks,
            "fresh, shared device",
        ),
        (
            restart_at(other),
            Handed::Single(shared),
            Admitting,
            Parks,
            "restart, shared device",
        ),
        (
            fresh_at(one),
            Handed::Single(other),
            Admitting,
            Parks,
            "fresh, the other reach",
        ),
        (
            restart_at(other),
            Handed::Single(one),
            Admitting,
            Parks,
            "restart, the other reach",
        ),
    ];
    for (world, handed, connector, refused, arm) in rows {
        let check = SingleReachCheck::Reach(shard_now(&world.0).reach);
        refused_with_nothing_written(world, (handed, connector), (check, refused), arm);
    }
}

#[test]
fn a_connector_of_another_kind_than_the_record_s_reach_is_refused_ahead_of_every_write() {
    use Connector::{Admitting, Bare};
    use Refused::{Leaves, Parks};
    let (shared, one) = (Reach::Shared, instance());
    let rows = [
        (
            fresh_at(shared),
            Handed::Single(shared),
            Admitting,
            Parks,
            "fresh, shared entry",
        ),
        (
            standby_at(shared),
            Handed::Single(shared),
            Admitting,
            Leaves,
            "standby, shared entry",
        ),
        (
            fresh_at(one),
            Handed::Single(one),
            Bare,
            Parks,
            "fresh, a bare closure",
        ),
        (
            fresh_at(shared),
            Handed::Reserving,
            Admitting,
            Parks,
            "fresh, no parts",
        ),
        (
            standby_at(shared),
            Handed::Reserving,
            Admitting,
            Leaves,
            "standby, no parts",
        ),
        (
            fresh_at(shared),
            Handed::Single(shared),
            Bare,
            Parks,
            "fresh, unused parts",
        ),
        (
            standby_at(shared),
            Handed::Single(shared),
            Bare,
            Leaves,
            "standby, unused parts",
        ),
    ];
    for (world, handed, connector, refused, arm) in rows {
        let check = SingleReachCheck::Reach(shard_now(&world.0).reach);
        refused_with_nothing_written(world, (handed, connector), (check, refused), arm);
    }
}

#[test]
fn an_unnamed_role_under_a_single_reach_record_faults_with_the_reach_ahead_of_every_write() {
    use Connector::{Admitting, Bare};
    let (one, other) = (instance(), attached());
    let rows = [
        (
            named(one, false),
            Handed::Single(one),
            Admitting,
            "the record's own parts",
        ),
        (
            named(other, false),
            Handed::Single(other),
            Admitting,
            "the other reach, its own parts",
        ),
        (
            named(one, false),
            Handed::Reserving,
            Bare,
            "a shared device",
        ),
    ];
    for (world, handed, connector, arm) in rows {
        let check = SingleReachCheck::Reach(shard_now(&world.0).reach);
        assert_ne!(check, SingleReachCheck::Reach(Reach::Shared), "{arm}");
        let leaves = (check, Refused::Leaves);
        refused_with_nothing_written(world, (handed, connector), leaves, arm);
    }
}

#[test]
fn a_refused_single_reach_fencer_ends_the_incarnation_with_its_check_and_nothing_written() {
    let handed = (Handed::SingleUnsupplied(instance()), Connector::Admitting);
    let unsupplied = (SingleReachCheck::Unsupplied, Refused::Parks);
    refused_with_nothing_written(fresh_at(instance()), handed, unsupplied.clone(), "fresh");
    refused_with_nothing_written(restart_at(instance()), handed, unsupplied, "restart");
}

#[test]
fn a_window_above_the_ceiling_parks_a_single_reach_incarnation_and_a_corrected_one_serves() {
    let one = instance();
    let handed = Handed::Single(one);
    let over = |world, arm| {
        let refusal = (SingleReachCheck::Window(10_000_001), Refused::Parks);
        let handed = (handed, Connector::Admitting);
        refused_under(Drive::Window(10_000_001), world, handed, refusal, arm);
    };
    over(restart_at(one), "restart");
    let record = first_generation(single(fresh_tests::shard_record(0), one));
    let store = fresh_store(record);
    over((store.clone(), Locals::default()), "fresh");
    let (device, mut local) = (media(MEDIA), Locals::default());
    let world = (&store, &device);
    let corrected = incarnation(
        world,
        &mut local,
        (handed, false),
        Drive::Window(10_000_000),
    );
    assert_eq!(corrected.exit, Exit::Stopped, "{:?}", corrected.open);
    assert!(
        matches!(&corrected.open, Opening::Fresh(_, a) if a.get() == 2),
        "the same record starts under a window at the ceiling: {:?}",
        corrected.open
    );
}

#[test]
fn a_refused_vetting_step_ends_a_single_reach_restart_ahead_of_its_fencer() {
    let (store, mut local) = restart_at(instance());
    let (before, device) = (shard_now(&store), media(MEDIA));
    let untouched = device.borrow().clone();
    let handed = (Handed::SingleUnsupplied(instance()), false);
    let ran = incarnation((&store, &device), &mut local, handed, Drive::Unvetted);
    let Exit::Fault(text) = &ran.exit else {
        panic!("{:?}: a fencer that was built refuses the kind", ran.exit);
    };
    assert!(text.ends_with(UNVETTED), "{text}");
    assert_eq!((ran.connects, ran.admits), (0, 0));
    let reads = (ran.requests.iter()).all(|request| matches!(request, Request::Read(_)));
    assert!(reads && !ran.requests.is_empty(), "{:?}", ran.requests);
    assert_eq!((local.persists, local.markers), (0, 0));
    assert_eq!(shard_now(&store), before);
    assert!(*device.borrow() == untouched, "the device's bytes");
}

#[test]
fn an_early_end_keeps_its_cause_where_the_admission_s_drop_unwinds() {
    let (shared, one) = (Reach::Shared, instance());
    let reach = SingleReachCheck::Reach(shared);
    let unserved = format!("{}: {reach:?}", super::super::UNSERVED);
    let unvetted = format!("{}: {UNVETTED}", super::super::UNVETTED);
    let alone = SingleReachCheck::Reach(one);
    let alone = format!("{}: {alone:?}", super::super::UNSERVED);
    let unwound = Exit::Rerun(Rerun::Unwound);
    let rows = [
        (
            fresh_at(shared),
            Drive::Stops,
            Cause::Open(OpenReason::SingleReach(reach)),
            "a refused reach",
        ),
        (
            standby_at(shared),
            Drive::Stops,
            Cause::Exit(Exit::Fault(unserved)),
            "a standby's refused reach",
        ),
        (
            restart_at(one),
            Drive::Unvetted,
            Cause::Exit(Exit::Fault(unvetted)),
            "a refused vetting step",
        ),
        (
            retired_at(one),
            Drive::Stops,
            Cause::Exit(Exit::Retired),
            "a retired role",
        ),
        (
            named(one, false),
            Drive::Stops,
            Cause::Exit(Exit::Fault(alone)),
            "an unnamed role",
        ),
    ];
    for ((store, mut local), drive, cause, arm) in rows {
        let (before, device) = (shard_now(&store), media(MEDIA));
        let handed = (Handed::Single(one), true);
        let ran = incarnation((&store, &device), &mut local, handed, drive);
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
    assert_eq!(ran.exit, Exit::Rerun(Rerun::Unwound));
    let refused = Exit::Fault(super::UNWINDOWED.to_owned());
    assert_eq!(ran.open, Opening::Refused(Cause::Exit(refused)));
    assert_eq!((ran.connects, ran.admits), (0, 0));
    assert!(ran.requests.is_empty(), "{:?}", ran.requests);
    assert_eq!((shard_now(&store), local.persists), (before, 0));
}

#[test]
fn a_retired_role_keeps_its_exit_beside_a_device_the_build_attaches_no_kind_of() {
    let (store, mut local) = retired_at(instance());
    let (before, device) = (shard_now(&store), media(MEDIA));
    let handed = (Handed::SingleUnsupplied(instance()), false);
    let ran = incarnation((&store, &device), &mut local, handed, Drive::Stops);
    assert_eq!(ran.exit, Exit::Retired, "{:?}", ran.open);
    assert_eq!(ran.open, Opening::Refused(Cause::Exit(Exit::Retired)));
    assert_eq!((ran.connects, ran.admits), (0, 0));
    assert_eq!((shard_now(&store), local.persists), (before, 0));
}

struct Stood {
    exit: Exit,
    cause: Option<Cause>,
    unconnected: bool,
    calls: (u32, u32),
    requests: usize,
}

fn standby_alone<C: Connect<SimDisk>>(
    parts: Option<bool>,
    connector: impl FnOnce(SimDisk, Pair, Rc<Cell<u32>>) -> C,
) -> Stood {
    let (store, local) = standby_at(Reach::Shared);
    let fixed = inputs();
    let (disk, _control) = sim_attached(config_for(7), media(MEDIA), facts(BUFFER));
    let (connects, admits) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let own = role_pair(Role::Unnamed, &store);
    let connect = connector(disk, own, Rc::clone(&connects));
    let single = parts.map(|sours| {
        let (admitted_at, mut admit) = (Rc::clone(&admits), admitted());
        let capture = sours.then(|| Sours);
        Single {
            mapped: mapped(Reach::Shared),
            admit: Box::new(move |reach| {
                let _held = &capture;
                admitted_at.set(admitted_at.get() + 1);
                admit(reach)
            }),
        }
    });
    let arena = arena_with(16, 9);
    let recorder = Recorder::new(&store);
    let mut client = Client::open(recorder.clone(), MemLog::default()).expect("a client");
    let mut status = RecoveryStatus::NO_ATTEMPT;
    let (link, stop) = (Link::default(), AtomicBool::new(false));
    let unbound = |_| None;
    let waiting = Waiting {
        stop: &stop,
        period: |_: u64| -> bool { panic!("a refused branch waits for no period") },
        now: || -> u64 { panic!("a refused branch reads no witness clock") },
        window_us: 0,
        persist: |_| panic!("a refused branch persists nothing"),
        attached: &mut || panic!("a refused branch asks for no device reading"),
    };
    let device = Device {
        connect,
        arena: &arena,
        clock: &ZeroClock,
        single,
    };
    let stood = standby(
        (
            &HostGate::qualified(),
            &StandbyGate::qualified(),
            &Source::INITIAL,
        ),
        (&link, run(2)),
        (&fixed, &unbound),
        (&mut client, &local),
        device,
        Box::new(ZeroClock),
        &mut status,
        waiting,
    );
    let ended: Box<crate::host::recover::Ended<'_, SimDisk>> = match stood {
        Err(ended) => ended,
        Ok(_) => panic!("a refused branch takes no tenure"),
    };
    Stood {
        exit: ended.exit.clone(),
        cause: ended.cause.clone(),
        unconnected: matches!(ended.device, Release::Unconnected),
        calls: (connects.get(), admits.get()),
        requests: recorder.take().len(),
    }
}

#[test]
fn a_standby_branch_handed_single_reach_parts_faults_ahead_of_its_fencer_and_of_its_wait() {
    let rows = [
        (
            standby_alone(Some(false), bare),
            false,
            "the device's parts",
        ),
        (
            standby_alone(None, admitting),
            false,
            "a connector that takes an admission",
        ),
        (
            standby_alone(Some(true), bare),
            true,
            "parts whose admission unwinds as it drops",
        ),
    ];
    for (stood, sours, arm) in rows {
        let fault = match (&stood.exit, &stood.cause) {
            (exit, None) if !sours => exit,
            (Exit::Rerun(Rerun::Unwound), Some(Cause::Exit(fault))) if sours => fault,
            end => panic!("{arm}: {end:?}"),
        };
        assert!(matches!(fault, Exit::Fault(_)), "{arm}: {fault:?}");
        assert!(stood.unconnected, "{arm}");
        assert_eq!(stood.calls, (0, 0), "{arm}: no closure ran");
        assert_eq!(stood.requests, 0, "{arm}: no store request");
    }
}
