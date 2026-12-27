super::super::binding::head_form! {
use std::collections::VecDeque;
use std::rc::Rc;

use super::*;
use super::super::owner::{CellRig, Refused, Storages, open};
use super::super::owner_tests::{INSTANT, Tight, all, clean_stop, drive, opened, shape, zero};
use super::super::ops::Outcome;
use super::super::sim::{Sim, SingleReach};
use crate::bind::DeviceKind;
use crate::bind::authority_tests::Setup;
use crate::failover::records::{
    EventKind, Label, LabelState, Layout, Reach, ShardRecord, VolumeId, VolumeRecord, VolumeState,
};
use crate::storage::device::sim::Media;
use crate::storage::store::{Key, StoreError};
use crate::storage::test_platform::TestPlatform;

pub(in super::super) struct Reached {
    pub(in super::super) reach: Reach,
    pub(in super::super) kind: DeviceKind,
    pci: (u16, u16),
    pub(in super::super) a: (&'static str, &'static str),
    pub(in super::super) b: (&'static str, &'static str),
}

pub(in super::super) const REACHES: [Reached; 2] = [
    Reached {
        reach: Reach::Instance,
        kind: DeviceKind::Nvme,
        pci: (0x1d0f, 0xcd01),
        a: ("AWS1F2E3D4C5B6A7980", "vol-0123456789abcdef0"),
        b: ("AWS0B0B0B0B0B0B0B0B0", "vol-0b0b0b0b0b0b0b0b0"),
    },
    Reached {
        reach: Reach::Attached,
        kind: DeviceKind::Hdd,
        pci: (0x1d0f, 0x8061),
        a: ("vol0123456789abcdef0", "vol-0123456789abcdef0"),
        b: ("vol0b0b0b0b0b0b0b0b0", "vol-0b0b0b0b0b0b0b0b0"),
    },
];

impl Reached {
    pub(in super::super) fn serials(&self, a: &'static str, b: &'static str) -> Self {
        Self {
            reach: self.reach,
            kind: self.kind,
            pci: self.pci,
            a: (a, self.a.1),
            b: (b, self.b.1),
        }
    }
}

pub(in super::super) fn handed_back(setup: &Setup) {
    let path = setup.lock.directory().anchored().join("mappings");
    std::fs::remove_file(path).unwrap();
}

pub(in super::super) fn mapped(setup: &mut Setup, reached: &Reached, (serial, volume): (&str, &str)) {
    let mut mappings = (setup.lock.mappings())
        .unwrap_or_else(|_| crate::bind::mappings_tests::sample(None));
    let recorded = mappings.nvme.take().unwrap();
    mappings.nvme = Some(crate::bind::NvmeBinding {
        kind: reached.kind,
        pci: reached.pci,
        serial: serial.into(),
        volume: volume.into(),
        ..recorded
    });
    let path = setup.lock.directory().anchored().join("mappings");
    mappings.write(&path).unwrap();
}

pub(in super::super) struct Served {
    pub(in super::super) open: OpenRecord,
    pub(in super::super) media: Media,
    label: Option<Label>,
    first_reads: Vec<Outcome>,
}

fn reaching<'a>(setup: &'a mut Setup, reach: Reach) -> SingleReach<'a> {
    let pair = crate::storage::gate_fixture::own();
    let lock = &mut setup.lock;
    let time = Rc::new(std::cell::Cell::new(0));
    SingleReach {
        draw: Box::new(move || crate::soak::tenancy(lock, pair)),
        pair,
        reach,
        records: None,
        failed: None,
        closed: 0,
        turn: Some(Box::new(move |volume, _| {
            let Some(mark) = volume.serving_window().2 else {
                return;
            };
            let now = volume.serving_now();
            if now <= mark {
                time.set(now + 1_000_000);
                let clock = crate::storage::volume_fixture::ServingTime(Rc::clone(&time));
                volume.set_serving_clock(Box::new(clock));
            }
        })),
    }
}

pub(in super::super) enum Medium {
    Blank,
    Filled(u8),
    Of(Media),
}

fn unopened(setup: &mut Setup, reach: Reach, medium: Medium) -> OpenRecord {
    let (record, opened) = unopened_or(setup, reach, medium);
    assert!(!opened, "{record:?}");
    record
}

pub(in super::super) fn unopened_or(setup: &mut Setup, reach: Reach, medium: Medium) -> (OpenRecord, bool) {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    zero(&mut rig, scratch.path(), &shape()).unwrap();
    match medium {
        Medium::Blank => {}
        Medium::Filled(byte) => rig.media.borrow_mut().fill(byte),
        Medium::Of(media) => rig.media = media,
    }
    rig.reach = Some(reaching(setup, reach));
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape(), &storages, &mut || Ok(()));
    let opened = tenure.is_some();
    if let Some(tenure) = tenure {
        clean_stop(&mut rig, tenure).unwrap();
    }
    (record, opened)
}

pub(in super::super) fn served(setup: &mut Setup, reach: Reach) -> Served {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    zero(&mut rig, scratch.path(), &shape()).unwrap();
    rig.reach = Some(reaching(setup, reach));
    let storages = Storages::default();
    let (open, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    let enrolled = rig.records().and_then(|records| records.enrolled());
    let label = enrolled.and_then(|read| read.value().label);
    let first_reads = drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Get));
    let filled = drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    assert!(filled.iter().all(|&outcome| outcome == Outcome::Acked), "{filled:?}");
    clean_stop(&mut rig, tenure).unwrap();
    Served {
        open,
        media: Rc::clone(&rig.media),
        label,
        first_reads,
    }
}

pub(in super::super) fn cycle_of(setup: &Setup, serial: &str, first: &OpenRecord) -> Base {
    let base = base(&setup.state);
    publish(&setup.state, IDENTITY, &identity(&base, serial, NODE));
    started(&setup.state, &base, 1, first, Some(Ended::Clean));
    base
}

pub(in super::super) fn shard(setup: &Setup) -> ShardRecord {
    let (mut client, (shard, ..)) = crate::soak::gated_client(&setup.lock).unwrap();
    *client.read::<ShardRecord>(Key::Shard(shard)).unwrap().value()
}

fn volume(setup: &Setup, name: &str) -> Result<VolumeRecord, StoreError> {
    let (mut client, _) = crate::soak::gated_client(&setup.lock).unwrap();
    let key = Key::Volume(VolumeId::new(name).unwrap());
    client.read::<VolumeRecord>(key).map(|read| read.value().clone())
}

fn stored(setup: &Setup) -> Vec<(String, Vec<u8>)> {
    let mut entries = listed(&setup.state);
    entries.extend(listed(&setup.state.join(crate::soak::STORE_DIR)));
    entries
}

type Lock = crate::bind::OwnerLock;

pub(in super::super) const STORE: Store<'static, Lock> = Store {
    held: &super::super::binding::shard_held,
    superseded: &super::super::binding::superseded,
};

fn admitted_to(
    setup: &Setup,
    base: &Base,
    serial: &str,
    volumes: (&str, Option<&str>),
) -> Option<(i32, String)> {
    let cut = Cell::new(None);
    let b = device(base, serial);
    let given = (base, Event::Replace);
    let volumes = (Some(volumes.0.to_owned()), volumes.1.map(str::to_owned));
    let answered = succeeded_by(Ok(b.clone()), given, volumes, &setup.lock, &cut, &STORE);
    let cut = cut.take();
    match &cut {
        None => assert_eq!(answered, Ok(b)),
        Some((_, why)) => assert_eq!(answered, Err(why.clone())),
    }
    cut
}

fn acted(setup: &Setup, base: &Base, serial: &str, volume: &str) -> Option<(i32, String)> {
    admitted_to(setup, base, serial, (volume, None))
}

fn refused_with(setup: &Setup, base: &Base, (serial, volume): (&str, &str)) -> String {
    let standing = stored(setup);
    let (exit, why) = acted(setup, base, serial, volume).expect("a refusal");
    assert_eq!(exit, 2, "{why}");
    assert_eq!(stored(setup), standing, "nothing is written");
    why.strip_prefix(PREFIX).expect(&why).to_owned()
}

#[test]
fn a_volume_named_by_its_id_changes_the_generation_through_the_store_s_step_on_a_played_report() {
    let _gated = crate::storage::gated();
    for reached in &REACHES[1..] {
        let reach = reached.reach;
        let _assumed = crate::storage::device::assume_supplies(reached.kind);
        let mut setup = Setup::new();
        mapped(&mut setup, reached, reached.a);
        let a = served(&mut setup, reach);
        assert_eq!((a.open.open, a.open.generation), (Opened::Cold, Some(1)), "{reach:?}");
        assert_eq!(a.open.session, Some(session(1, 1)), "{reach:?}");
        let a_label = a.label.expect("the former's label");
        assert_eq!(a_label.state, LabelState::Committed, "{reach:?}");
        let base = cycle_of(&setup, reached.a.0, &a.open);
        let held = shard(&setup);
        assert_eq!((held.generation.get(), held.attempts, held.reach), (1, 1, reach));

        assert_eq!(acted(&setup, &base, reached.b.0, reached.b.1), None, "{reach:?}");
        let next = shard(&setup);
        assert_eq!((next.generation.get(), next.attempts), (2, 0), "{reach:?}");
        assert_eq!(next.active.as_str(), reached.b.1, "{reach:?}");
        assert_eq!((next.owner, next.reach, next.label), (held.owner, reach, None));
        let written = volume(&setup, reached.b.1).unwrap();
        let displaced = volume(&setup, held.active.as_str()).unwrap().layout;
        assert_eq!((written.state, written.layout), (VolumeState::Fresh, displaced));
        let events: Vec<_> = (written.events.iter())
            .map(|event| (event.kind, event.host, event.era))
            .collect();
        assert_eq!(events, [(EventKind::Attach, held.owner, 2)], "{reach:?}");
        let former = volume(&setup, reached.a.1).unwrap();
        assert_eq!((former.state, former.shard), (VolumeState::Provisioning, Some(held.shard)));
        let change = changed(&setup.state, 2, &base).unwrap().unwrap();
        let side = |serial: &str, generation, attempts| Side {
            serial: serial.to_owned(),
            generation,
            owner: held.owner.get(),
            attempts,
        };
        assert_eq!(change.former, side(reached.a.0, 1, 1), "{reach:?}");
        assert_eq!(change.successor, side(reached.b.0, 2, 0), "{reach:?}");
        let named = state::read(&setup.state, IDENTITY).unwrap();
        assert_eq!(named, Some(identity(&base, reached.b.0, NODE)), "{reach:?}");

        mapped(&mut setup, reached, reached.b);
        let b = served(&mut setup, reach);
        assert_eq!((b.open.open, b.open.generation), (Opened::Cold, Some(2)), "{reach:?}");
        assert_eq!(b.open.session, Some(session(2, 1)), "{reach:?}");
        assert!(b.first_reads.iter().all(|&read| read == Outcome::Miss), "{reach:?}");
        let b_label = b.label.expect("the successor's label");
        assert_eq!(b_label.state, LabelState::Committed, "{reach:?}");
        assert_ne!(b_label.id, a_label.id, "the successor draws its own label");
        started(&setup.state, &base, 2, &b.open, None);
        let judged = opening(Opened::Cold, 2, 1);
        let event = exercise(&base, Event::Replace, Arm::Event);
        assert_eq!(recorded(&event, 2, &judged), Ok(Some(true)), "{reach:?}");
    }
}

fn at_generation_2(setup: &mut Setup, reached: &Reached) {
    mapped(setup, reached, reached.a);
    served(setup, reached.reach);
    let own = |held: &Held| Ok((held.generation, held.attempts, "BlankDevice".to_owned()));
    let stepped = super::super::binding::superseded(&setup.lock, reached.b.1, &own);
    assert!(stepped.is_ok(), "{stepped:?}");
    mapped(setup, reached, reached.b);
}

#[test]
fn a_store_that_fails_inside_the_wait_or_behind_it_ends_the_open_of_generation_2_at_the_read_bound() {
    use std::os::unix::fs::PermissionsExt as _;
    let _gated = crate::storage::gated();
    let reached = &REACHES[0];
    let _assumed = crate::storage::device::assume_supplies(reached.kind);
    for behind in [false, true] {
        let mut setup = Setup::new();
        at_generation_2(&mut setup, reached);
        let record = setup.state.join(crate::soak::STORE_DIR).join("shard-1");
        let moded = record.clone();
        let mode = move |mode| std::fs::set_permissions(&moded, std::fs::Permissions::from_mode(mode));
        let scratch = Scratch::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        zero(&mut rig, scratch.path(), &shape()).unwrap();
        let mut reach = reaching(&mut setup, reached.reach);
        let mut passes = reach.turn.take().unwrap();
        let failed = Rc::new(std::cell::Cell::new(None));
        let failed_at = Rc::clone(&failed);
        let time = Rc::new(std::cell::Cell::new(0));
        reach.turn = Some(Box::new(move |volume, records| {
            let Some(mark) = volume.serving_window().2 else {
                return;
            };
            let now = volume.serving_now();
            if failed_at.get().is_none() && behind && now <= mark {
                return passes(volume, records);
            }
            if failed_at.get().is_none() {
                mode(0o644).unwrap();
                failed_at.set(Some(now > mark));
            }
            time.set(now + 1_000_000);
            let clock = crate::storage::volume_fixture::ServingTime(Rc::clone(&time));
            volume.set_serving_clock(Box::new(clock));
        }));
        rig.reach = Some(reach);
        let storages = Storages::default();
        let (open, tenure) = open(&mut rig, scratch.path(), &shape(), &storages, &mut || Ok(()));
        assert!(tenure.is_none(), "{open:?}");
        assert_eq!(failed.get(), Some(behind), "premise: where the store fails");
        let unrenewed = "Unrenewed { reads: 3, store: Some(Unavailable) }";
        assert_eq!((open.generation, open.reason_code.as_str()), (Some(2), unrenewed));
        drop(rig);
        std::fs::set_permissions(record, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
}

#[test]
fn the_open_of_generation_2_has_the_wait_beside_its_rig_s_patience_and_generation_1_the_patience_alone() {
    let _gated = crate::storage::gated();
    let reached = &REACHES[0];
    let _assumed = crate::storage::device::assume_supplies(reached.kind);
    for (generation, ended) in [(1, (Opened::Refused, "Bootstrapping")), (2, (Opened::Cold, "Open"))] {
        let mut setup = Setup::new();
        match generation {
            1 => mapped(&mut setup, reached, reached.a),
            _ => at_generation_2(&mut setup, reached),
        }
        let scratch = Scratch::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut sim = Sim::new(&arena, shape().bytes);
        zero(&mut sim, scratch.path(), &shape()).unwrap();
        sim.reach = Some(reaching(&mut setup, reached.reach));
        let mut rig = Tight::<INSTANT>::over(sim);
        let storages = Storages::default();
        let (open, tenure) = open(&mut rig, scratch.path(), &shape(), &storages, &mut || Ok(()));
        assert_eq!((open.open, open.reason_code.as_str()), ended, "generation {generation}: {open:?}");
        if let Some(tenure) = tenure {
            clean_stop(&mut rig.sim, tenure).unwrap();
        }
    }
}

#[test]
fn a_stated_serial_with_no_successor_name_is_refused_ahead_of_a_played_report() {
    let _gated = crate::storage::gated();
    let reached = &REACHES[0];
    let _assumed = crate::storage::device::assume_supplies(reached.kind);
    let mut setup = Setup::new();
    mapped(&mut setup, reached, reached.a);
    let a = served(&mut setup, reached.reach);
    let base = cycle_of(&setup, reached.a.0, &a.open);
    let why = refused_with(&setup, &base, reached.b);
    let named = "the store's shard record names another volume active than the former device's";
    assert_eq!(why, named);
    assert_eq!(unfinished(&base), Ok(()), "no intent is written");
}

#[test]
fn a_report_of_another_tenure_is_retained_and_the_store_stays_as_it_stood() {
    let _gated = crate::storage::gated();
    let reached = &REACHES[0];
    let _assumed = crate::storage::device::assume_supplies(reached.kind);
    let mut setup = Setup::new();
    mapped(&mut setup, reached, reached.a);
    let a = served(&mut setup, reached.reach);
    let (standing, held) = (stored(&setup), shard(&setup));
    assert_eq!(a.open.session, Some(session(held.generation.get(), held.attempts)));
    let blank = || "BlankDevice".to_owned();
    let earlier = |held: &Held| Ok((held.generation, held.attempts - 1, blank()));
    let retained = super::super::binding::superseded(&setup.lock, reached.b.1, &earlier);
    let Err(Unsuperseded::Refused(why)) = retained else {
        panic!("{retained:?}");
    };
    assert!(why.ends_with("(Retained)"), "{why}");
    assert_eq!(stored(&setup), standing);
    assert_eq!(shard(&setup), held);
    let unwritten = volume(&setup, reached.b.1);
    assert!(matches!(unwritten, Err(StoreError::Absent)), "{unwritten:?}");
}

#[test]
fn the_store_refuses_an_uncommitted_label_a_shared_reach_and_a_second_run() {
    let _gated = crate::storage::gated();
    let reached = &REACHES[1];
    let _assumed = crate::storage::device::assume_supplies(reached.kind);
    let pair = crate::storage::gate_fixture::own();
    let cold = open_of(Opened::Cold, Some((1, 1)));

    let mut unlabelled = Setup::new();
    mapped(&mut unlabelled, reached, reached.a);
    drop(crate::soak::tenancy(&mut unlabelled.lock, pair));
    let base = cycle_of(&unlabelled, reached.a.0, &cold);
    let why = refused_with(&unlabelled, &base, reached.b);
    assert_eq!(why, "the store's shard record holds no committed label");

    let mut shared = Setup::new();
    drop(crate::soak::tenancy(&mut shared.lock, pair));
    assert_eq!(shard(&shared).reach, Reach::Shared);
    let base = cycle_of(&shared, "vol0123456789abcdef0", &cold);
    let why = refused_with(&shared, &base, ("vol0b0b0b0b0b0b0b0b0", reached.b.1));
    let named = "the store's shard record states shared reach, whose volume the provisioning sequence replaces";
    assert_eq!(why, named);

    let mut cut = Setup::new();
    mapped(&mut cut, reached, reached.a);
    let a = served(&mut cut, reached.reach);
    let base = cycle_of(&cut, reached.a.0, &a.open);
    let own = |held: &Held| Ok((held.generation, held.attempts, "BlankDevice".to_owned()));
    let stepped = super::super::binding::superseded(&cut.lock, reached.b.1, &own);
    assert!(stepped.is_ok(), "{stepped:?}");
    let why = refused_with(&cut, &base, reached.b);
    assert_eq!(why, "the store's shard record names the successor's volume active");
}

#[test]
fn the_former_device_behind_the_change_is_refused_by_the_stores_record_and_takes_no_command() {
    let _gated = crate::storage::gated();
    for reached in &REACHES[1..] {
        let reach = reached.reach;
        let _assumed = crate::storage::device::assume_supplies(reached.kind);
        let mut setup = Setup::new();
        mapped(&mut setup, reached, reached.a);
        let a = served(&mut setup, reach);
        let base = cycle_of(&setup, reached.a.0, &a.open);
        assert_eq!(acted(&setup, &base, reached.b.0, reached.b.1), None, "{reach:?}");
        let written = a.media.borrow().clone();

        let why = refused_with(&setup, &base, reached.a);
        let stands = "cell-generation.2 stands, and a state directory takes one generation change";
        assert_eq!(why, stands, "{reach:?}");

        mapped(&mut setup, reached, reached.a);
        let pair = crate::storage::gate_fixture::own();
        let drawn = crate::soak::draw(&mut setup.lock, pair).take(&setup.lock);
        let Err(refusal) = drawn.map(drop) else {
            panic!("{reach:?}: the store drew a session for the former device");
        };
        let named = format!("shard 1 names {}, not {}", reached.b.1, reached.a.1);
        assert!(refusal.contains(&named), "{reach:?}: {refusal}");

        let scratch = Scratch::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        rig.media = Rc::clone(&a.media);
        let handed = Rc::new(Cell::new(0));
        let counted = Rc::clone(&handed);
        rig.watch = Some(Box::new(move |control| {
            counted.set(counted.get() + u32::from(control.is_some()));
        }));
        rig.drawn = Some(VecDeque::from([Err(Refused::new("store"))]));
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, scratch.path(), &shape(), &storages, &mut || Ok(()));
        assert!(tenure.is_none(), "{reach:?}");
        assert_eq!((record.open, record.reason_code.as_str()), (Opened::Refused, "store"));
        assert_eq!(handed.get(), 0, "{reach:?}: no driver is handed out over the former medium");
        assert!(*a.media.borrow() == written, "{reach:?}: the former medium keeps its bytes");
    }
}

pub(in super::super) fn admitted_on(setup: &mut Setup, reached: &Reached) -> (Base, Served, Intent) {
    mapped(setup, reached, reached.a);
    let a = served(setup, reached.reach);
    let base = cycle_of(setup, reached.a.0, &a.open);
    handed_back(setup);
    let volumes = (reached.a.1, Some(reached.b.1));
    assert_eq!(admitted_to(setup, &base, reached.b.0, volumes), None);
    let admitted = admitted_now().expect("the successor is admitted");
    let named = state::read(&setup.state, IDENTITY).unwrap();
    assert_eq!(named, Some(identity(&base, reached.b.0, NODE)));
    (base, a, admitted)
}

pub(in super::super) fn first_open(setup: &mut Setup, reached: &Reached, base: &Base, medium: Medium) -> OpenRecord {
    mapped(setup, reached, (reached.b.0, reached.a.1));
    let open = unopened(setup, reached.reach, medium);
    started(&setup.state, base, 2, &open, Some(Ended::Failed));
    handed_back(setup);
    open
}

#[test]
fn a_blank_successor_under_the_former_s_cache_name_reads_blank_device_and_the_store_s_step_follows()
{
    let _gated = crate::storage::gated();
    let reached = &REACHES[0];
    let _assumed = crate::storage::device::assume_supplies(reached.kind);
    let mut setup = Setup::new();
    let (base, a, admitted) = admitted_on(&mut setup, reached);
    let label: String = (a.label.unwrap().id.bytes().iter())
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let named = (
        admitted.ordinal,
        admitted.former.serial.as_str(),
        admitted.active.as_str(),
        admitted.successor.as_str(),
        admitted.volume.as_str(),
    );
    assert_eq!(named, (2, reached.a.0, reached.a.1, reached.b.0, reached.b.1));
    assert_eq!((admitted.former.generation, admitted.former.attempts), (1, 1));
    assert_eq!(admitted.label, label);
    assert_eq!(intended(&setup.state, 2, &base), Ok(Some(admitted.clone())));
    assert!(unfinished(&base).is_err(), "the intent stands ahead of the step");
    let held = shard(&setup);
    assert_eq!((held.generation.get(), held.attempts), (1, 1), "the admission steps nothing");

    let open = first_open(&mut setup, reached, &base, Medium::Blank);
    let refused = (Opened::Refused, "BlankDevice", Some(1), Some(session(1, 2)));
    let read = (open.open, open.reason_code.as_str(), open.generation, open.session);
    assert_eq!(read, refused);
    let held = shard(&setup);
    assert_eq!((held.generation.get(), held.attempts), (1, 2));
    assert_eq!(held.active.as_str(), reached.a.1);

    let now = Some(7_000_001);
    mapped(&mut setup, reached, (reached.b.0, reached.a.1));
    let standing = stored(&setup);
    let bound = observed_by(&base, &setup.lock, &admitted, (BOOT, now), &STORE);
    let stands = "a mappings record stands, so start 2 did not hand its device back";
    assert_eq!(bound, Err(Unsuperseded::Refused(stands.to_owned())));
    assert_eq!(stored(&setup), standing);
    handed_back(&setup);
    assert_eq!(observed_by(&base, &setup.lock, &admitted, (BOOT, now), &STORE), Ok(()));
    let next = shard(&setup);
    assert_eq!((next.generation.get(), next.attempts, next.label), (2, 0, None));
    assert_eq!(next.active.as_str(), reached.b.1);
    let written = volume(&setup, reached.b.1).unwrap();
    assert_eq!((written.state, written.events.len()), (VolumeState::Fresh, 1));
    let change = changed(&setup.state, 3, &base).unwrap().unwrap();
    let side = |serial: &str, generation, attempts| Side {
        serial: serial.to_owned(),
        generation,
        owner: held.owner.get(),
        attempts,
    };
    assert_eq!(change.former, side(reached.a.0, 1, 2));
    assert_eq!(change.successor, side(reached.b.0, 2, 0));
    let report = Report::Open {
        ordinal: 2,
        code: "BlankDevice".to_owned(),
        elapsed_us: Some(7_000_000),
    };
    assert_eq!(change.report, report);
    assert_eq!(unfinished(&base), Ok(()));

    mapped(&mut setup, reached, reached.b);
    let b = served(&mut setup, reached.reach);
    assert_eq!((b.open.open, b.open.generation), (Opened::Cold, Some(2)));
    assert_eq!(b.open.session, Some(session(2, 1)));
    assert!(b.first_reads.iter().all(|&read| read == Outcome::Miss));
    let (a_label, b_label) = (a.label.unwrap(), b.label.unwrap());
    assert_eq!(b_label.state, LabelState::Committed);
    assert_ne!(b_label.id, a_label.id, "the successor draws its own label");
    started(&setup.state, &base, 3, &b.open, None);
    let event = exercise(&base, Event::Replace, Arm::Event);
    let judged = opening(Opened::Cold, 2, 1);
    assert_eq!(recorded(&event, 3, &judged), Ok(Some(true)));
}

#[test]
fn a_successor_another_record_labelled_reads_other_device_and_the_generation_stays() {
    let _gated = crate::storage::gated();
    let reached = &REACHES[0];
    let _assumed = crate::storage::device::assume_supplies(reached.kind);
    let mut other = Setup::new();
    mapped(&mut other, reached, ("AWS0C0C0C0C0C0C0C0C0", "vol-0c0c0c0c0c0c0c0c0"));
    let foreign = served(&mut other, reached.reach);
    let mut setup = Setup::new();
    let (base, _, admitted) = admitted_on(&mut setup, reached);
    let labelled = Medium::Of(Rc::clone(&foreign.media));
    let open = first_open(&mut setup, reached, &base, labelled);
    let read = (open.open, open.reason_code.as_str(), open.generation);
    assert_eq!(read, (Opened::Refused, "OtherDevice", Some(1)));
    let (standing, held) = (stored(&setup), shard(&setup));
    assert_eq!((held.generation.get(), held.attempts), (1, 2));
    let ended = observed_by(&base, &setup.lock, &admitted, (BOOT, Some(9)), &STORE);
    let named = concat!(
        "start 2's open record reads refused OtherDevice, ",
        "and a blank disk reads refused BlankDevice",
    );
    assert_eq!(ended, Err(Unsuperseded::Refused(named.to_owned())));
    assert_eq!(stored(&setup), standing);
    assert_eq!(shard(&setup), held);
    assert_eq!(changed(&setup.state, 3, &base), Ok(None));
}

#[test]
fn a_successor_of_other_bytes_reads_slot_unreadable_and_it_and_a_moved_store_change_nothing() {
    let _gated = crate::storage::gated();
    let reached = &REACHES[0];
    let _assumed = crate::storage::device::assume_supplies(reached.kind);
    let mut unlabelled = Setup::new();
    let (base, _, admitted) = admitted_on(&mut unlabelled, reached);
    let open = first_open(&mut unlabelled, reached, &base, Medium::Filled(0x5a));
    assert_eq!((open.open, open.reason_code.as_str()), (Opened::Refused, "SlotUnreadable"));
    let ended = observed_by(&base, &unlabelled.lock, &admitted, (BOOT, Some(9)), &STORE);
    let named = concat!(
        "start 2's open record reads refused SlotUnreadable, ",
        "and a blank disk reads refused BlankDevice",
    );
    assert_eq!(ended, Err(Unsuperseded::Refused(named.to_owned())));
    assert_eq!(shard(&unlabelled).generation.get(), 1);

    let mut moved = Setup::new();
    let (base, _, admitted) = admitted_on(&mut moved, reached);
    let open = first_open(&mut moved, reached, &base, Medium::Blank);
    assert_eq!(open.reason_code, "BlankDevice");
    mapped(&mut moved, reached, reached.a);
    drop(crate::soak::tenancy(&mut moved.lock, crate::storage::gate_fixture::own()));
    handed_back(&moved);
    let (standing, held) = (stored(&moved), shard(&moved));
    assert_eq!((held.generation.get(), held.attempts), (1, 3));
    let ended = observed_by(&base, &moved.lock, &admitted, (BOOT, Some(9)), &STORE);
    let named = "the store's shard record names another tenure than the last start's open record";
    assert_eq!(ended, Err(Unsuperseded::Refused(named.to_owned())));
    assert_eq!(stored(&moved), standing);
    assert_eq!(shard(&moved), held);
}
}
