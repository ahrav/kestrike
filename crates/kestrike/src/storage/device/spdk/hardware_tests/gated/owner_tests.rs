use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::LocalKey;
use std::time::{Duration, Instant};

use super::super::cell::cap::Capped;
use super::super::cell::measure::Stopped;
use super::super::cell::ops::Class;
use super::super::cell::owner::{CellRig, FORM, Opened, Refused, Shape};
use super::super::cell::sim::Sim;
use super::owner::{BOUNDS, Direct, Gated, Inside, Tenured, admitted, records, tenure};
use super::sizing::{self, Pattern};
use crate::bind::authority_tests::{Setup, owner_records, owner_setup};
use crate::failover::attachments::InstanceId;
use crate::failover::evidence::Pair;
use crate::failover::poll::Holder;
use crate::failover::records::{Host, ShardRecord, VolumeId, VolumeRecord};
use crate::storage::device::sim::SimDisk;
use crate::storage::gate_fixture::{self, Control, Reserving, registry, reserving_as};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::Key;
use crate::storage::{
    BufferArena, CommandTable, DeviceRange, Disk, EngineBudget, IO_UNIT, Operation, PoolKind,
    Refusal, ReservationLimits, ServingAuthority,
};

const WATCHDOG: Duration = Duration::from_secs(60);

struct Doubled {
    registry: Control,
    limits: ReservationLimits,
    pinned: Option<Pair>,
}

impl Doubled {
    fn new() -> Self {
        Self {
            registry: registry(),
            limits: ReservationLimits::new(8, 2, 1_000_000, 1_000_000).unwrap(),
            pinned: None,
        }
    }
}

impl<'a> Inside<'a, Sim<'a>> for Doubled {
    type Disk = Capped<Reserving>;

    fn limits(&self) -> ReservationLimits {
        self.limits
    }

    fn issued(&self, caller: Pair) -> Pair {
        self.pinned.unwrap_or(caller)
    }

    fn wrap(&mut self, capped: Capped<SimDisk>, pair: Pair) -> Capped<Reserving> {
        let bytes = capped.geometry().capacity;
        let issued = Inside::<Sim<'_>>::issued(self, pair);
        let doubled =
            reserving_as(capped.into_inner(), &self.registry, issued, 1).with_limits(self.limits);
        Capped::new(doubled, bytes).unwrap_or_else(|_| panic!("the cap of a capped disk"))
    }

    fn unwrap(&mut self, disk: Capped<Reserving>) -> Capped<SimDisk> {
        let bytes = disk.geometry().capacity;
        Capped::new(disk.into_inner().into_disk(), bytes)
            .unwrap_or_else(|_| panic!("the cap of a capped disk"))
    }
}

fn shape() -> Shape {
    Shape {
        bytes: 64 << 20,
        keys: 24,
        classes: vec![
            Class {
                metadata: 64,
                body: 4096,
            },
            Class {
                metadata: 256,
                body: 200_000,
            },
        ],
        concurrency: 4,
        record: None,
        cpus: None,
    }
}

const PATTERN: Pattern = Pattern {
    fills: 24,
    invalidations: 8,
};

fn own() -> Pair {
    crate::failover::fresh::tests::own()
}

struct Flag(&'static LocalKey<Cell<bool>>, bool);

impl Flag {
    fn set(key: &'static LocalKey<Cell<bool>>) -> Self {
        Self(key, key.with(|flag| flag.replace(true)))
    }
}

impl Drop for Flag {
    fn drop(&mut self) {
        let was = self.1;
        self.0.with(|flag| flag.set(was));
    }
}

fn rig(arena: &BufferArena<TestPlatform>) -> (Sim<'_>, Rc<Cell<u32>>) {
    let mut rig = Sim::new(arena, shape().bytes);
    let drivers = Rc::new(Cell::new(0));
    let counted = Rc::clone(&drivers);
    rig.watch = Some(Box::new(move |control| {
        if control.is_some() {
            counted.set(counted.get() + 1);
        }
    }));
    (rig, drivers)
}

struct Run<'r> {
    ordinal: u64,
    pair: Pair,
    pattern: Pattern,
    stopped: bool,
    patience_us: u64,
    opened: &'r dyn Fn(&Setup),
}

impl Run<'_> {
    fn of(ordinal: u64) -> Self {
        Self {
            ordinal,
            pair: own(),
            pattern: PATTERN,
            stopped: false,
            patience_us: 10_000_000,
            opened: &|_| {},
        }
    }
}

fn tenured_by(rig: &mut Sim<'_>, doubled: &mut Doubled, setup: &Setup, run: Run<'_>) -> Tenured {
    let stop = AtomicBool::new(run.stopped);
    let (done, fired) = (AtomicBool::new(false), AtomicBool::new(false));
    let opened = || {
        (run.opened)(setup);
        stop.store(true, Ordering::Release);
    };
    let shape = shape();
    let _inline = Flag::set(&crate::storage::INLINE_RECOVERY);
    let tenured = std::thread::scope(|threads| {
        threads.spawn(|| {
            let started = Instant::now();
            while !done.load(Ordering::Acquire) {
                if started.elapsed() > WATCHDOG {
                    fired.store(true, Ordering::Release);
                    stop.store(true, Ordering::Release);
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let tenured = tenure(
            rig,
            doubled,
            Gated {
                dir: &setup.state,
                ordinal: run.ordinal,
                pair: run.pair,
                local: owner_records(setup),
                shape: &shape,
                pattern: run.pattern,
                stop: &stop,
                patience_us: run.patience_us,
                opened: &opened,
            },
        );
        done.store(true, Ordering::Release);
        tenured
    });
    assert!(
        !fired.load(Ordering::Acquire),
        "the tenure outlived {WATCHDOG:?}: {tenured:?}"
    );
    tenured
}

fn tenure_of(rig: &mut Sim<'_>, doubled: &mut Doubled, setup: &Setup, ordinal: u64) -> Tenured {
    tenured_by(rig, doubled, setup, Run::of(ordinal))
}

fn record(setup: &Setup, name: &str) -> serde_json::Value {
    let text = std::fs::read_to_string(setup.state.join(name)).unwrap();
    serde_json::from_str(text.strip_suffix('\n').unwrap()).unwrap()
}

fn store_records(setup: &Setup) -> BTreeMap<String, Vec<u8>> {
    let store = setup.state.join(crate::soak::STORE_DIR);
    let Ok(entries) = std::fs::read_dir(&store) else {
        return BTreeMap::new();
    };
    (entries.map(Result::unwrap))
        .map(|entry| entry.file_name().into_string().unwrap())
        .filter(|name| name != "watermark")
        .map(|name| (name.clone(), std::fs::read(store.join(&name)).unwrap()))
        .collect()
}

fn shard_record(setup: &Setup) -> ShardRecord {
    let (mut client, (shard, ..)) = crate::soak::gated_client(&setup.lock).unwrap();
    *client
        .read::<ShardRecord>(Key::Shard(shard))
        .unwrap()
        .value()
}

fn seeded_for(setup: &Setup, change: impl FnOnce(&mut ShardRecord), volume: bool) {
    let (mut client, (shard, host, namespace)) = crate::soak::gated_client(&setup.lock).unwrap();
    let binding = crate::failover::fresh::tests::local_record()
        .binding()
        .clone();
    let holder = Holder {
        volume: VolumeId::new(&binding.volume).unwrap(),
        host,
        instance: InstanceId::new(&binding.instance).unwrap(),
    };
    let sized = sizing::sized(&shape(), PATTERN, &BOUNDS).unwrap();
    let (mut shard_record, volume_record): (ShardRecord, VolumeRecord) =
        records((shard, &holder, namespace), &sized);
    change(&mut shard_record);
    client.create_shard(shard_record).unwrap();
    if volume {
        let key = Key::Volume(volume_record.volume);
        client.create(key, volume_record).unwrap();
    }
}

#[test]
fn an_empty_store_opens_fresh_and_its_clean_stop_opens_warm_with_one_stop_a_tenure() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let mut doubled = Doubled::new();
    let at_open = std::cell::RefCell::new(Vec::new());
    let seen = |setup: &Setup| {
        let ordinal = at_open.borrow().len() + 1;
        let start = record(setup, &format!("cell-gated.{ordinal}"));
        let open = record(setup, &format!("cell-open.{ordinal}"));
        let named = shard_record(setup).checkpoint.map(|named| named.session);
        assert_eq!(
            named,
            open["session"].as_u64(),
            "the checkpoint named at the open record"
        );
        at_open.borrow_mut().push((start, open));
    };
    let run = |ordinal| Run {
        opened: &seen,
        ..Run::of(ordinal)
    };
    let first = tenured_by(&mut rig, &mut doubled, &setup, run(1));
    assert_eq!(
        (first.open, first.code.as_str(), &first.stopped),
        (Opened::Cold, "opened fresh", &Stopped::Clean)
    );
    assert_eq!((rig.stops, drivers.get(), rig.attached()), (1, 1, false));
    let (start, open) = at_open.borrow()[0].clone();
    assert_eq!(start["first_publish"]["cause"], "time-ceiling");
    assert_eq!(
        (&open["open"], &open["reason_code"]),
        (&"cold".into(), &"opened fresh".into())
    );
    assert_eq!(record(&setup, "cell-gated.1"), start);
    assert_eq!(record(&setup, "cell-open.1"), open);
    let expected = serde_json::json!({
        "form": 1, "run": "simulated", "cycle": 1, "ordinal": 1, "owner": "gated",
        "why": super::owner::WHY, "checkpoint_named": false,
        "seeded": ["shard-1", "volume-vol-0123456789abcdef0"],
        "played": ["attachment-listing"], "first_publish": start["first_publish"],
    });
    assert_eq!(start, expected);
    let shard = shard_record(&setup);
    let named = shard.checkpoint.expect("a named checkpoint");
    assert_eq!(open.as_object().unwrap().len(), 13);
    let expected = serde_json::json!({
        "open": "cold", "reason_code": "opened fresh",
        "format_version": crate::storage::recovery::BLOCK_VERSION,
        "generation": shard.generation.get(), "session": named.session, "owner_file": false,
        "fallback": null, "authority": "gated", "coverage": "store", "form": FORM,
        "run": "simulated", "cycle": 1, "ordinal": 1,
    });
    assert_eq!(open, expected);

    let second = tenured_by(&mut rig, &mut doubled, &setup, run(2));
    assert_eq!(
        (second.open, second.code.as_str(), &second.stopped),
        (Opened::Warm, "opened warm", &Stopped::Clean)
    );
    assert_eq!((rig.stops, drivers.get(), rig.attached()), (2, 2, false));
    assert_eq!(second.installed, 0);
    let (start, open) = at_open.borrow()[1].clone();
    assert_eq!(
        (&start["checkpoint_named"], &start["seeded"]),
        (&true.into(), &serde_json::json!([]))
    );
    assert!(start["first_publish"].is_object());
    assert_eq!(
        (&open["open"], &open["reason_code"]),
        (&"warm".into(), &"opened warm".into())
    );
    assert!(open["session"].as_u64() > Some(named.session));
    let named = shard_record(&setup).checkpoint.expect("a named checkpoint");
    assert_eq!(Some(named.session), open["session"].as_u64());
}

#[test]
fn a_stop_ahead_of_the_first_publish_refuses_the_open_and_stops_the_driver_once() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let run = Run {
        stopped: true,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (tenured.open, &tenured.stopped),
        (Opened::Refused, &Stopped::Clean)
    );
    assert!(!tenured.code.starts_with("opened"), "{tenured:?}");
    assert_eq!((rig.stops, drivers.get(), rig.contained), (1, 1, 0));
    assert_eq!(
        record(&setup, "cell-gated.1")["first_publish"],
        serde_json::Value::Null
    );
    let open = record(&setup, "cell-open.1");
    assert_eq!(
        (&open["open"], &open["reason_code"]),
        (&"refused".into(), &tenured.code.clone().into())
    );
    assert_eq!(shard_record(&setup).checkpoint, None);
}

fn refused_with_no_driver(setup: &Setup, run: Run<'_>, code: &str) -> Tenured {
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let before = store_records(setup);
    let ordinal = run.ordinal;
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), setup, run);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.stopped),
        (Opened::Refused, code, &Stopped::Clean)
    );
    assert_eq!(store_records(setup), before, "the store's records");
    assert_eq!((drivers.get(), rig.stops, rig.contained), (0, 0, 0));
    let open = record(setup, &format!("cell-open.{ordinal}"));
    assert_eq!(
        (&open["open"], &open["reason_code"]),
        (&"refused".into(), &code.into())
    );
    let start = record(setup, &format!("cell-gated.{ordinal}"));
    assert_eq!(start["seeded"], serde_json::json!([]));
    tenured
}

#[test]
fn a_store_with_no_volume_record_of_the_bound_volume_is_refused_absent_with_no_driver() {
    let mut setup = owner_setup();
    drop(crate::soak::tenure_authority(&mut setup.lock));
    refused_with_no_driver(&setup, Run::of(1), "StoreError::Absent");

    let setup = owner_setup();
    seeded_for(&setup, |_| {}, false);
    refused_with_no_driver(&setup, Run::of(1), "StoreError::Absent");
    refused_with_no_driver(&setup, Run::of(2), "StoreError::Absent");

    let setup = owner_setup();
    let elsewhere = VolumeId::new("vol-0fedcba9876543210").unwrap();
    seeded_for(&setup, |record| record.active = elsewhere, false);
    refused_with_no_driver(&setup, Run::of(1), "StoreError::Absent");
}

#[test]
fn a_shard_record_of_another_volume_beside_the_bound_volume_s_record_ends_retired_with_no_driver() {
    let setup = owner_setup();
    let elsewhere = VolumeId::new("vol-0fedcba9876543210").unwrap();
    seeded_for(&setup, |record| record.active = elsewhere, true);
    refused_with_no_driver(&setup, Run::of(1), "Exit::Retired");
}

#[test]
fn a_shard_record_of_another_host_is_refused_waits_and_a_fixture_draw_follows_a_seeded_store() {
    let setup = owner_setup();
    seeded_for(&setup, |record| record.owner = Host::new(2).unwrap(), true);
    refused_with_no_driver(&setup, Run::of(1), "Recovery::Waits");

    let mut setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let first = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
    assert_eq!(first.open, Opened::Cold);
    let before = shard_record(&setup).attempts;
    drop(crate::soak::tenure_authority(&mut setup.lock));
    assert_eq!(shard_record(&setup).attempts, before + 1);
}

#[test]
fn a_pair_other_than_the_local_record_s_or_the_driver_s_is_refused_ahead_of_the_driver() {
    let foreign = gate_fixture::foreign();
    let halves = [
        foreign,
        Pair {
            exhid: own().exhid,
            key: foreign.key,
        },
        Pair {
            exhid: foreign.exhid,
            key: own().key,
        },
    ];
    for pair in halves {
        let setup = owner_setup();
        let run = Run { pair, ..Run::of(1) };
        refused_with_pair(&setup, run, None);
        let setup = owner_setup();
        refused_with_pair(&setup, Run::of(1), Some(pair));
    }
}

fn refused_with_pair(setup: &Setup, run: Run<'_>, pinned: Option<Pair>) {
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let mut doubled = Doubled {
        pinned,
        ..Doubled::new()
    };
    let tenured = tenured_by(&mut rig, &mut doubled, setup, run);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.stopped),
        (Opened::Refused, "pair", &Stopped::Clean)
    );
    assert_eq!((drivers.get(), rig.stops), (0, 0));
    let local = crate::failover::restart::LocalSource::local(&setup.lock).unwrap();
    assert_eq!(local.pair(), own());
}

#[test]
fn a_pair_the_admission_derives_from_a_pending_proof_opens_and_a_refused_one_runs_no_tenure() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let pair = admitted(&gate_fixture::pending_for(own()), own()).unwrap();
    let run = Run { pair, ..Run::of(1) };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Cold, "opened fresh")
    );
    let refused = admitted(&gate_fixture::pending_for(gate_fixture::foreign()), own());
    assert_eq!(refused, Err(Refused::new("pair")));
    assert_eq!((drivers.get(), rig.stops), (1, 1));
}

#[test]
fn a_table_left_holding_a_command_is_contained_with_no_stop_and_an_unproven_end() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let tenured = {
        let _keeps = Flag::set(&crate::host::fencer::KEEPS_COMMAND);
        tenure_of(&mut rig, &mut Doubled::new(), &setup, 1)
    };
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, "Exit::Held")
    );
    assert_eq!(
        tenured.stopped,
        Stopped::Unproven("fencer-table".to_owned())
    );
    assert_eq!((drivers.get(), rig.stops, rig.contained), (1, 0, 1));
}

#[test]
fn a_refused_driver_start_carries_the_rig_s_code_and_a_refused_stop_reads_unfinished() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    rig.driver_refused = Some(Refused::new("driver-start"));
    let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, "driver-start")
    );
    assert_eq!((drivers.get(), rig.stops), (0, 0));

    let setup = owner_setup();
    let (mut rig, drivers) = self::rig(&arena);
    rig.stop_refuses = true;
    let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Cold, "opened fresh")
    );
    assert_eq!(
        tenured.stopped,
        Stopped::Unfinished("stop-driver".to_owned())
    );
    assert_eq!((drivers.get(), rig.stops), (1, 1));
}

#[test]
fn an_open_record_that_cannot_be_written_ends_the_tenure_refused_with_the_driver_stopped() {
    let setup = owner_setup();
    std::fs::create_dir(setup.state.join("cell-open.1")).unwrap();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, "Exit::Fault")
    );
    assert!(
        tenured
            .reason
            .as_deref()
            .is_some_and(|why| why.starts_with("open record"))
    );
    assert!(
        matches!(tenured.stopped, Stopped::Unfinished(_)),
        "{tenured:?}"
    );
    assert_eq!((drivers.get(), rig.stops), (1, 1));
    std::fs::remove_dir(setup.state.join("cell-open.1")).unwrap();
}

#[test]
fn the_sizing_admits_one_extent_refuses_more_and_a_seeded_store_refuses_a_larger_pattern() {
    let class = |body| Shape {
        classes: vec![Class { metadata: 64, body }],
        ..shape()
    };
    let extent = crate::storage::EXTENT_PAYLOAD as usize;
    assert!(sizing::sized(&class(extent - 64), PATTERN, &BOUNDS).is_ok());
    let refused = sizing::sized(&class(extent - 63), PATTERN, &BOUNDS).unwrap_err();
    assert!(refused.contains("passes one extent's payload"), "{refused}");
    let sized = sizing::sized(&shape(), PATTERN, &BOUNDS).unwrap();
    let larger = Pattern {
        fills: PATTERN.fills * 64,
        ..PATTERN
    };
    let more = sizing::sized(&shape(), larger, &BOUNDS).unwrap();
    assert!(more.layout.units > sized.layout.units);
    assert!(sizing::carried(&more.layout, &sized.layout).is_ok());
    assert!(sizing::carried(&sized.layout, &more.layout).is_err());
    let keyed = Shape {
        keys: shape().keys + 1,
        ..shape()
    };
    let other = sizing::sized(&keyed, PATTERN, &BOUNDS).unwrap();
    assert!(sizing::carried(&other.layout, &sized.layout).is_err());
    let page = crate::storage::page_coverage::page_len(PATTERN.invalidations as usize);
    assert_eq!(sized.page_cap.get() as usize, page);

    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    assert_eq!(
        tenure_of(&mut rig, &mut Doubled::new(), &setup, 1).open,
        Opened::Cold
    );
    let run = Run {
        pattern: larger,
        ..Run::of(2)
    };
    let again = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (again.open, again.code.as_str()),
        (Opened::Refused, "sizing-carried")
    );
    let paged = Pattern {
        fills: PATTERN.fills - 1,
        invalidations: PATTERN.invalidations + 1,
    };
    assert!(
        sizing::carried(
            &sizing::sized(&shape(), paged, &BOUNDS).unwrap().layout,
            &sized.layout
        )
        .is_ok()
    );
    let run = Run {
        pattern: paged,
        ..Run::of(3)
    };
    let again = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (again.open, again.code.as_str()),
        (Opened::Refused, "sizing-pages")
    );
    assert_eq!((drivers.get(), rig.stops), (1, 1));
}

#[test]
fn the_driver_inside_the_cap_refuses_a_range_past_the_cap_and_comes_back_as_the_rig_s_driver() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let given = rig.driver().unwrap();
    let cap = given.geometry().capacity;
    assert_eq!(cap, shape().bytes);
    let wrapped = Inside::<Sim<'_>>::wrap(&mut doubled, given, own());
    assert_eq!(wrapped.geometry().capacity, cap);
    let pools = gate_fixture::arena();
    let budget = &mut EngineBudget::new(usize::MAX);
    let mut table = CommandTable::new(wrapped, &pools, 4, budget)
        .map_err(|(error, _)| error)
        .unwrap();
    let buffer = || pools.acquire(PoolKind::ReceiveWrite).unwrap();
    let unit = IO_UNIT as u32;
    let past = table.submit_write(buffer(), DeviceRange::new(cap, unit).unwrap());
    assert_eq!(
        past.map_err(|rejected| rejected.refusal).err(),
        Some(Refusal::OutOfCapacity)
    );
    let wrapped = table.release_idle().map_err(|_| "an idle table").unwrap();
    let back = Inside::<Sim<'_>>::unwrap(&mut doubled, wrapped);
    assert_eq!(back.geometry().capacity, cap);
    let mut table = CommandTable::new(back, &pools, 4, budget)
        .map_err(|(error, _)| error)
        .unwrap();
    let last = DeviceRange::new(cap - u64::from(unit), unit).unwrap();
    assert!(table.submit_write(buffer(), last).is_ok());
    let control = rig.control().expect("the rig's driver").clone();
    assert_eq!(control.accepted(Operation::Write), 1);
    let mut out = Vec::with_capacity(4);
    for _ in 0..1024 {
        control.tick(64);
        table.poll(&mut out);
        if !out.is_empty() {
            break;
        }
    }
    assert_eq!(out.len(), 1, "the write's one terminal");
    out.clear();
    let back = table.release_idle().map_err(|_| "an idle table").unwrap();
    assert_eq!(rig.stop_driver(back), Ok(()));
    assert_eq!(rig.stops, 1);

    let given = rig.driver().unwrap();
    let mut direct = Direct {
        limits: doubled.limits,
        pair: gate_fixture::own(),
    };
    assert_eq!(
        Inside::<Sim<'_>>::issued(&direct, own()),
        gate_fixture::own()
    );
    let passed = Inside::<Sim<'_>>::wrap(&mut direct, given, own());
    let back = Inside::<Sim<'_>>::unwrap(&mut direct, passed);
    assert_eq!(back.geometry().capacity, cap);
    assert_eq!(rig.stop_driver(back), Ok(()));
    assert_eq!(rig.stops, 2);
}

#[test]
fn the_admission_takes_the_whole_pair_of_the_fencing_proof_and_refuses_any_other() {
    let refused = Err(Refused::new("pair"));
    let foreign = gate_fixture::foreign();
    let halves = [
        Pair {
            exhid: own().exhid,
            key: foreign.key,
        },
        Pair {
            exhid: foreign.exhid,
            key: own().key,
        },
    ];
    let pending = gate_fixture::pending_for(own());
    assert_eq!(admitted(&pending, own()), Ok(own()));
    for other in [foreign, halves[0], halves[1]] {
        assert_eq!(admitted(&pending, other), refused, "{other:?}");
        assert_eq!(
            admitted(&gate_fixture::pending_for(other), own()),
            refused,
            "{other:?}"
        );
    }
    let standby = ServingAuthority::fixture_standby();
    assert_eq!(admitted(&standby, own()), refused);
    assert_eq!(admitted(&standby, gate_fixture::own()), refused);
    let tokened = ServingAuthority::fixture();
    assert_eq!(
        admitted(&tokened, gate_fixture::own()),
        Ok(gate_fixture::own())
    );
    let mut both = ServingAuthority::fixture();
    gate_fixture::pend(&mut both, own());
    assert_eq!(admitted(&both, own()), Ok(own()));
    assert_eq!(admitted(&both, gate_fixture::own()), refused);
}
