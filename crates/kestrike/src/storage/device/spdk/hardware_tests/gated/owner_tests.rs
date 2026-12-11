use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::super::cell::cap::Capped;
use super::super::cell::measure::Stopped;
use super::super::cell::ops::Class;
use super::super::cell::owner::{CellRig, Opened, Refused, Shape};
use super::super::cell::sim::Sim;
use super::owner::{BOUNDS, Direct, Gated, Inside, Tenured, admitted, tenure};
use super::sizing::{self, Pattern};
use crate::bind::authority_tests::{Setup, owner_records, owner_setup};
use crate::failover::evidence::Pair;
use crate::failover::records::{Host, ShardRecord, VolumeRecord};
use crate::storage::device::sim::SimDisk;
use crate::storage::gate_fixture::{self, Control, Reserving, registry, reserving_as};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::Key;
use crate::storage::{
    CommandTable, DeviceRange, Disk, EngineBudget, IO_UNIT, PoolKind, Refusal, ReservationLimits,
    ServingAuthority,
};

struct Doubled {
    registry: Control,
    limits: ReservationLimits,
}

impl Doubled {
    fn new() -> Self {
        Self {
            registry: registry(),
            limits: ReservationLimits::new(8, 2, 1_000_000, 1_000_000).unwrap(),
        }
    }
}

impl<'a> Inside<'a, Sim<'a>> for Doubled {
    type Disk = Capped<Reserving>;

    fn limits(&self) -> ReservationLimits {
        self.limits
    }

    fn wrap(&mut self, capped: Capped<SimDisk>, pair: Pair) -> Capped<Reserving> {
        let bytes = capped.geometry().capacity;
        let doubled =
            reserving_as(capped.into_inner(), &self.registry, pair, 1).with_limits(self.limits);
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

fn rig(arena: &crate::storage::BufferArena<TestPlatform>) -> (Sim<'_>, Rc<Cell<u32>>) {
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

fn tenured_as(
    rig: &mut Sim<'_>,
    doubled: &mut Doubled,
    setup: &Setup,
    (ordinal, pair, shape, pattern): (u64, Pair, &Shape, Pattern),
) -> Tenured {
    let stop = AtomicBool::new(false);
    let opened = || stop.store(true, Ordering::Release);
    let was = crate::storage::INLINE_RECOVERY.with(|inline| inline.replace(true));
    let tenured = tenure(
        rig,
        doubled,
        Gated {
            dir: &setup.state,
            ordinal,
            pair,
            local: owner_records(setup),
            shape,
            pattern,
            stop: &stop,
            patience_us: 10_000_000,
            opened: &opened,
        },
    );
    crate::storage::INLINE_RECOVERY.with(|inline| inline.set(was));
    tenured
}

fn tenured(rig: &mut Sim<'_>, doubled: &mut Doubled, setup: &Setup, ordinal: u64) -> Tenured {
    tenured_as(rig, doubled, setup, (ordinal, own(), &shape(), PATTERN))
}

fn record(setup: &Setup, name: &str) -> serde_json::Value {
    let text = std::fs::read_to_string(setup.state.join(name)).unwrap();
    serde_json::from_str(text.strip_suffix('\n').unwrap()).unwrap()
}

fn records(setup: &Setup) -> BTreeMap<String, Vec<u8>> {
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

fn seeded_for(setup: &Setup, owner: Option<Host>) {
    let (mut client, (shard, host, namespace)) = crate::soak::gated_client(&setup.lock).unwrap();
    let sized = sizing::sized(&shape(), PATTERN, &BOUNDS).unwrap();
    let volume = crate::failover::records::VolumeId::new(
        &crate::failover::fresh::tests::local_record()
            .binding()
            .volume,
    )
    .unwrap();
    client
        .create_shard(ShardRecord {
            shard,
            generation: crate::net::ownership::ShardGeneration::new(1).unwrap(),
            active: volume,
            owner: owner.unwrap_or(host),
            attempts: 0,
            spare: None,
            checkpoint: None,
            cut: 0,
            pages: sized.pages,
            page_cap: sized.page_cap,
            namespace,
            ancestry: Default::default(),
            standby: None,
            reach: crate::failover::records::Reach::Shared,
            label: None,
            binding: None,
        })
        .unwrap();
    if owner.is_none() {
        return;
    }
    let event = crate::failover::records::AttachmentEvent {
        seq: 0,
        kind: crate::failover::records::EventKind::Attach,
        host,
        era: crate::failover::records::ERA,
        instance: None,
    };
    let record = VolumeRecord {
        volume,
        state: crate::failover::records::VolumeState::Active,
        source: crate::failover::records::CreationSource::Provisioned,
        lineage: crate::failover::records::Lineage::None,
        modification: None,
        layout: sized.layout,
        next: 1,
        forced: false,
        fence: 0,
        pairs: Vec::new(),
        events: vec![event],
        shard: None,
    };
    client.create(Key::Volume(volume), record).unwrap();
}

#[test]
fn an_empty_store_opens_fresh_and_its_clean_stop_opens_warm_with_one_stop_a_tenure() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let mut doubled = Doubled::new();
    let first = tenured(&mut rig, &mut doubled, &setup, 1);
    assert_eq!(
        (first.open, first.code.as_str(), &first.stopped),
        (Opened::Cold, "opened fresh", &Stopped::Clean)
    );
    assert_eq!((rig.stops, drivers.get(), rig.attached()), (1, 1, false));
    let start = record(&setup, "cell-gated.1");
    assert_eq!(
        (
            &start["owner"],
            &start["checkpoint_named"],
            &start["seeded"]
        ),
        (
            &serde_json::json!("gated"),
            &serde_json::json!(false),
            &serde_json::json!(["shard-1", "volume-vol-0123456789abcdef0"])
        )
    );
    assert_eq!(start["first_publish"]["cause"], "time-ceiling");
    assert_eq!(start["played"], serde_json::json!(["attachment-listing"]));
    let open = record(&setup, "cell-open.1");
    assert_eq!(open.as_object().unwrap().len(), 13);
    for (key, value) in [
        ("open", serde_json::json!("cold")),
        ("reason_code", serde_json::json!("opened fresh")),
        ("authority", serde_json::json!("gated")),
        ("coverage", serde_json::json!("store")),
        ("owner_file", serde_json::json!(false)),
        ("fallback", serde_json::Value::Null),
        ("ordinal", serde_json::json!(1)),
    ] {
        assert_eq!(open[key], value, "{key}");
    }
    let named = shard_record(&setup).checkpoint.expect("a named checkpoint");
    assert_eq!(Some(named.session), open["session"].as_u64());

    let second = tenured(&mut rig, &mut doubled, &setup, 2);
    assert_eq!(
        (second.open, second.code.as_str(), &second.stopped),
        (Opened::Warm, "opened warm", &Stopped::Clean)
    );
    assert_eq!((rig.stops, drivers.get(), rig.attached()), (2, 2, false));
    assert_eq!(second.installed, 0);
    let start = record(&setup, "cell-gated.2");
    assert_eq!(
        (&start["checkpoint_named"], &start["seeded"]),
        (&serde_json::json!(true), &serde_json::json!([]))
    );
    assert!(start["first_publish"].is_object());
    let open = record(&setup, "cell-open.2");
    let word = (&open["open"], &open["reason_code"]);
    assert_eq!(
        word,
        (
            &serde_json::json!("warm"),
            &serde_json::json!("opened warm")
        )
    );
    assert!(open["session"].as_u64() > record(&setup, "cell-open.1")["session"].as_u64());
    let named = shard_record(&setup).checkpoint.expect("a named checkpoint");
    assert_eq!(Some(named.session), open["session"].as_u64());
}

fn refused_with_no_driver(setup: &Setup, ordinal: u64, code: &str) {
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let before = records(setup);
    let tenured = tenured(&mut rig, &mut Doubled::new(), setup, ordinal);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.stopped),
        (Opened::Refused, code, &Stopped::Clean)
    );
    assert_eq!(records(setup), before, "the store's records");
    assert_eq!((drivers.get(), rig.stops, rig.contained), (0, 0, 0));
    let open = record(setup, &format!("cell-open.{ordinal}"));
    assert_eq!(
        (&open["open"], &open["reason_code"]),
        (&serde_json::json!("refused"), &serde_json::json!(code))
    );
    assert_eq!(
        record(setup, &format!("cell-gated.{ordinal}"))["seeded"],
        serde_json::json!([])
    );
}

#[test]
fn a_fixture_draw_s_store_and_a_half_seeded_store_are_refused_absent_with_no_driver_started() {
    let mut setup = owner_setup();
    drop(crate::soak::tenure_authority(&mut setup.lock));
    refused_with_no_driver(&setup, 1, "StoreError::Absent");

    let setup = owner_setup();
    seeded_for(&setup, None);
    refused_with_no_driver(&setup, 1, "StoreError::Absent");
    refused_with_no_driver(&setup, 2, "StoreError::Absent");
}

#[test]
fn a_store_whose_shard_record_names_another_host_is_refused_waits_and_a_fixture_draw_follows_a_seeded_store()
 {
    let setup = owner_setup();
    seeded_for(&setup, Some(Host::new(2).unwrap()));
    refused_with_no_driver(&setup, 1, "Recovery::Waits");

    let mut setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let first = tenured(&mut rig, &mut Doubled::new(), &setup, 1);
    assert_eq!(first.open, Opened::Cold);
    let before = shard_record(&setup).attempts;
    drop(crate::soak::tenure_authority(&mut setup.lock));
    assert_eq!(shard_record(&setup).attempts, before + 1);
}

#[test]
fn a_caller_pair_other_than_the_local_record_s_is_refused_ahead_of_the_driver() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let shape = shape();
    let foreign = gate_fixture::foreign();
    let tenured = tenured_as(
        &mut rig,
        &mut Doubled::new(),
        &setup,
        (1, foreign, &shape, PATTERN),
    );
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.stopped),
        (Opened::Refused, "pair", &Stopped::Clean)
    );
    assert_eq!((drivers.get(), rig.stops), (0, 0));
    let local = crate::failover::restart::LocalSource::local(&setup.lock).unwrap();
    assert_eq!(local.pair(), own());
}

#[test]
fn a_table_left_holding_a_command_is_contained_with_no_stop_and_an_unproven_end() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    crate::host::fencer::KEEPS_COMMAND.with(|keeps| keeps.set(true));
    let tenured = tenured(&mut rig, &mut Doubled::new(), &setup, 1);
    crate::host::fencer::KEEPS_COMMAND.with(|keeps| keeps.set(false));
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, "Exit::Held")
    );
    assert!(
        matches!(tenured.stopped, Stopped::Unproven(_)),
        "{:?}",
        tenured.stopped
    );
    assert_eq!((drivers.get(), rig.stops, rig.contained), (1, 0, 1));
}

#[test]
fn the_sizing_refuses_a_class_past_one_extent_and_a_pattern_a_seeded_layout_cannot_carry() {
    let mut wide = shape();
    wide.classes.push(Class {
        metadata: 64,
        body: crate::storage::EXTENT_PAYLOAD as usize,
    });
    let refused = sizing::sized(&wide, PATTERN, &BOUNDS).unwrap_err();
    assert!(refused.starts_with("classes: "), "{refused}");
    let sized = sizing::sized(&shape(), PATTERN, &BOUNDS).unwrap();
    let larger = Pattern {
        fills: PATTERN.fills * 64,
        ..PATTERN
    };
    let more = sizing::sized(&shape(), larger, &BOUNDS).unwrap();
    assert!(more.layout.units > sized.layout.units);
    assert!(sizing::carried(&sized.layout, &sized.layout).is_ok());
    assert!(sizing::carried(&more.layout, &sized.layout).is_ok());
    assert!(sizing::carried(&sized.layout, &more.layout).is_err());

    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let first = tenured(&mut rig, &mut Doubled::new(), &setup, 1);
    assert_eq!(first.open, Opened::Cold);
    let shape = shape();
    let again = tenured_as(
        &mut rig,
        &mut Doubled::new(),
        &setup,
        (2, own(), &shape, larger),
    );
    assert_eq!(
        (again.open, again.code.as_str()),
        (Opened::Refused, "sizing")
    );
    assert_eq!((drivers.get(), rig.stops), (1, 1));
}

#[test]
fn the_driver_inside_the_cap_refuses_a_range_past_the_cap_and_comes_back_under_it() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let given = rig.driver().unwrap();
    let cap = given.geometry().capacity;
    assert_eq!(cap, shape().bytes);
    let wrapped = Inside::<Sim<'_>>::wrap(&mut doubled, given, own());
    assert_eq!(wrapped.geometry().capacity, cap);
    let pools = gate_fixture::arena();
    let mut table = CommandTable::new(wrapped, &pools, 4, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, _)| error)
        .unwrap();
    let buffer = pools.acquire(PoolKind::ReceiveWrite).unwrap();
    let past = table
        .submit_write(buffer, DeviceRange::new(cap, IO_UNIT as u32).unwrap())
        .map_err(|rejected| rejected.refusal);
    assert_eq!(past.err(), Some(Refusal::OutOfCapacity));
    let wrapped = table.release_idle().map_err(|_| "an idle table").unwrap();
    let back = Inside::<Sim<'_>>::unwrap(&mut doubled, wrapped);
    assert_eq!(back.geometry().capacity, cap);
    assert_eq!(rig.stop_driver(back), Ok(()));
    assert_eq!(rig.stops, 1);

    let given = rig.driver().unwrap();
    let mut direct = Direct(doubled.limits);
    let passed = Inside::<Sim<'_>>::wrap(&mut direct, given, own());
    let back = Inside::<Sim<'_>>::unwrap(&mut direct, passed);
    assert_eq!(back.geometry().capacity, cap);
    assert_eq!(rig.stop_driver(back), Ok(()));
    assert_eq!(rig.stops, 2);
}

#[test]
fn the_admission_takes_the_pair_of_a_pending_proof_and_refuses_another_pair_or_no_proof() {
    let refused = Err(Refused::new("pair"));
    let pending = gate_fixture::pending_for(own());
    assert_eq!(admitted(&pending, own()), Ok(own()));
    assert_eq!(admitted(&pending, gate_fixture::foreign()), refused);
    let foreign = gate_fixture::pending_for(gate_fixture::foreign());
    assert_eq!(admitted(&foreign, own()), refused);
    assert_eq!(
        admitted(&ServingAuthority::fixture_standby(), own()),
        refused
    );
    assert_eq!(
        admitted(&ServingAuthority::fixture_standby(), gate_fixture::own()),
        refused
    );
    let tokened = ServingAuthority::fixture();
    assert_eq!(
        admitted(&tokened, gate_fixture::own()),
        Ok(gate_fixture::own())
    );
}
