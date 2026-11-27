//! At persistence-unit sizes of 4096 and 16384 bytes, both roots retain the tenure's session after checkpoint writes
//! to slots 0 and 1. An attach under a lower session reports `StaleSession` and preserves both roots. A device whose
//! persistence unit is above the root area's 16384 bytes refuses at attach before any device command, and a volume
//! whose roots carry encoding version `0x8003`, the layout before the root area, refuses `Unsupported` at its probe
//! and writes no byte of the device.

use super::super::checkpoint::{Checkpoint, PossiblyNamed, StagedCheckpoint};
use super::super::device::identify_fixture::{EBS, Fields, facts_sized};
use super::super::device::sim::{Media, Mode, SCRIPT, SimConfig, StatusForm, media, sim_attached};
use super::super::device::{Operation, TransferLimits};
use super::super::ledger::EngineBudget;
use super::super::owner_fixture::{CHUNK_LEN, FIXTURE, PREFIX_UNITS, arena, storage_prefixed_as};
use super::super::portable::scripted::ScriptedClock;
use super::super::recovery::checkpoint::UNIT_LEN;
use super::super::recovery::{Slot, session_at};
use super::super::volume_fixture::{
    DEPTH, MEDIA, TICK, Unit, attach_probing, attach_under, bootstrap, fixture_format,
    root_generations, step, writes,
};
use super::super::{MetadataOutcome, ServingAuthority};
use super::checkpoint::UnitDone;
use super::{AttachError, Volume};
use crate::failover::records::{Layout, UNIT_ENTRIES};
use crate::net::ownership::Shard;

/// The widest persistence unit, in bytes, whose two root blocks fit the root area.
const WIDEST_UNIT: u32 = 16_384;

/// Within each slot, unit 0 carries counts and unit 1 holds up to `UNIT_ENTRIES` rows.
const LAYOUT: Layout = Layout {
    units: PREFIX_UNITS,
    slots: 3,
    slot_units: 2,
    entries: UNIT_ENTRIES as u32,
};

fn two_checkpoints(unit: u32) -> (Media, u64) {
    let store = media(MEDIA);
    let session = session_at(1, 2);
    let held = session.get();
    let storage = storage_prefixed_as(FIXTURE, CHUNK_LEN);
    let arena = arena(16);
    let authority = ServingAuthority::fixture_under(session);
    let (mut volume, control) =
        attach_under(&storage, &arena, &store, authority).expect("the tenure attaches");
    bootstrap(&mut volume, &control);
    assert_eq!(
        root_generations(&store, unit),
        [Some(held); 2],
        "the cold attach wrote both roots at {unit}"
    );
    let shard = Shard::new(7).unwrap();
    let mut possible = PossiblyNamed::new((shard, held), LAYOUT, None);
    for slot in 0..2u32 {
        let checkpoint = Checkpoint {
            shard,
            session: held,
            capture: slot + 1,
        };
        let units = vec![Box::new([0x5A; UNIT_LEN]); LAYOUT.slot_units as usize];
        let mut stage = StagedCheckpoint::reserved_at(&mut possible, checkpoint, slot, units);
        for at in 0..LAYOUT.slot_units {
            volume
                .stage_unit_write(&possible, &mut stage, at)
                .expect("the unit write stages");
            let done = (0..1000)
                .find_map(|_| {
                    step(&mut volume, &control, &mut Vec::with_capacity(16));
                    volume.take_unit()
                })
                .expect("the unit command ends");
            assert_eq!(done, UnitDone::Written { slot, unit: at });
        }
    }
    drop(volume);
    (store, held)
}

fn probe_below(unit: u32) {
    let _unit = Unit::hold(unit);
    let (store, held) = two_checkpoints(unit);
    let before = root_generations(&store, unit);
    let storage = storage_prefixed_as(FIXTURE, CHUNK_LEN);
    let arena = arena(16);
    let probe = attach_probing(&storage, &arena, &store, session_at(1, 1), false)
        .expect("the probe attaches");
    assert_eq!(
        (probe.first, probe.last),
        (MetadataOutcome::StaleSession, MetadataOutcome::StaleSession),
        "at {unit}"
    );
    assert_eq!(probe.root_writes, [], "at {unit}");
    assert_eq!(
        before,
        [Some(held); 2],
        "the checkpoint units left both roots at {unit}"
    );
    assert_eq!(root_generations(&store, unit), [Some(held); 2], "at {unit}");
}

#[test]
fn two_checkpoints_on_a_16384_byte_unit_leave_both_roots_and_a_lower_session_refuses_stale() {
    probe_below(16_384);
}

#[test]
fn two_checkpoints_on_a_4096_byte_unit_leave_both_roots_and_a_lower_session_refuses_stale() {
    probe_below(4096);
}

/// The attach facts of a device whose namespace writes `unit` bytes atomically and whose command limit is twice that.
fn facts_at(unit: u32) -> super::super::device::AttachFacts {
    let fields = Fields {
        awupf: 0,
        nsfeat: 0x02,
        nawupf: u16::try_from(unit / 512 - 1).expect("a unit of whole sectors"),
        nabo: 0,
        nabspf: 0,
        vendor: None,
        limits: TransferLimits {
            namespace_max: 2 * unit,
            boundary: 0,
            command: 2 * unit,
        },
        ..EBS
    };
    facts_sized(fields, MEDIA / 512)
}

/// Attaches the fixture's volume over `store` on a device reporting [`facts_at`] `unit`, and returns attach's refusal,
/// or `None` for an attach that succeeded, beside the commands and medium admissions the device's driver received.
fn attach_at(unit: u32, store: &Media) -> (Option<AttachError>, usize) {
    let storage = storage_prefixed_as(FIXTURE, CHUNK_LEN);
    let arena = arena(16);
    let config = SimConfig {
        seed: 7,
        capacity: MEDIA,
        queue_depth: u32::from(DEPTH),
        max_transfer: 2 * unit,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    };
    let (disk, control) = sim_attached(config, std::rc::Rc::clone(store), facts_at(unit));
    let refused = Volume::attach(
        &storage,
        &arena,
        disk,
        ScriptedClock::trusted(),
        ServingAuthority::fixture(),
        DEPTH,
        TICK,
        &mut EngineBudget::new(1 << 25),
    )
    .err()
    .map(|(error, _)| error);
    (refused, control.driver_calls())
}

/// A device whose persistence unit is 32768 bytes, whose two root blocks pass the root area, refuses at attach with
/// the `RootArea` reason naming that unit, read from the refusal's debug text, and its driver receives no command: no
/// Register, no read and no write. The same device at the widest admitted unit, 16384 bytes, attaches.
#[test]
fn an_attach_on_a_unit_above_16384_bytes_refuses_the_root_area_before_any_device_command() {
    let wide = 2 * WIDEST_UNIT;
    let store = media(MEDIA);
    store.borrow_mut().fill(0xC3);
    let before = store.borrow().clone();
    let (refused, calls) = attach_at(wide, &store);
    assert_eq!(
        (format!("{refused:?}").as_str(), calls),
        ("Some(Metadata(RootArea { unit: 32768 }))", 0)
    );
    assert!(
        *store.borrow() == before,
        "the refused attach changed the media"
    );
    let _unit = Unit::hold(WIDEST_UNIT);
    assert_eq!(attach_at(WIDEST_UNIT, &store).0, None);
}

/// The two golden roots of encoding version `0x8003`, slot A's then slot B's.
const PREVIOUS: [&[u8]; 2] = [
    include_bytes!("../../sim/fixtures/root-empty-range.block"),
    include_bytes!("../../sim/fixtures/root-one-block-range.block"),
];

/// Media holding the `0x8003` roots at `unit` bytes: each slot's block opens with its golden root, the rest of the
/// block reads `tail[slot]`, and every other byte of the media reads `0xC3`. A `None` tail leaves the whole block of
/// that slot at `0x5A`, as the checkpoint units of that layout left root B at 16384 bytes.
fn previous_volume(unit: usize, tails: [Option<u8>; 2]) -> Media {
    let store = media(MEDIA);
    let mut bytes = store.borrow_mut();
    bytes.fill(0xC3);
    for (slot, tail) in tails.into_iter().enumerate() {
        let block = &mut bytes[slot * unit..(slot + 1) * unit];
        match tail {
            Some(tail) => {
                block.fill(tail);
                block[..PREVIOUS[slot].len()].copy_from_slice(PREVIOUS[slot]);
            }
            None => block.fill(0x5A),
        }
    }
    drop(bytes);
    store
}

/// Probes `store` at `unit` bytes under a session above the golden roots' generation: the bootstrap ends
/// `Unsupported` naming slot A and version `0x8003`, a format request is refused with that outcome, the device
/// accepts no write command over the probe and the refused format, and every byte of the media is as it was.
fn refuses_unsupported_with_no_write(unit: u32, store: &Media) {
    let before = store.borrow().clone();
    let storage = storage_prefixed_as(FIXTURE, CHUNK_LEN);
    let arena = arena(16);
    let authority = ServingAuthority::fixture_under(session_at(9, 1));
    let (mut volume, control) =
        attach_under(&storage, &arena, store, authority).expect("the volume attaches");
    let refused = MetadataOutcome::Unsupported {
        slot: Slot::A,
        version: 0x8003,
    };
    let mut out = Vec::with_capacity(16);
    for _ in 0..64 {
        if volume.metadata_outcome() != MetadataOutcome::Bootstrapping {
            break;
        }
        control.tick(64);
        let _ = volume.poll_storage(0, &mut out);
        out.clear();
    }
    assert_eq!(volume.metadata_outcome(), refused, "at {unit}");
    assert_eq!(
        volume.format_from(fixture_format),
        Err(refused),
        "at {unit}"
    );
    for _ in 0..8 {
        control.tick(64);
        let _ = volume.poll_storage(0, &mut out);
        out.clear();
    }
    assert_eq!(volume.metadata_outcome(), refused, "at {unit}");
    assert_eq!(
        volume.readiness(),
        super::super::readiness::State::Withheld,
        "at {unit}"
    );
    assert!(control.accepted(Operation::Read) >= 1, "at {unit}");
    assert_eq!(writes(&control), 0, "at {unit}");
    drop(volume);
    assert!(
        *store.borrow() == before,
        "the refused volume's bytes changed at {unit}"
    );
}

/// A volume the code before the root area formatted, read from the `0x8003` golden roots, refuses `Unsupported` at
/// its probe and keeps every byte: at 4096 bytes with both roots whole, and at 16384 bytes both as formatted and after
/// that layout's checkpoint units overwrote root A past its first 4096 bytes and all of root B.
#[test]
fn a_volume_of_root_version_0x8003_refuses_unsupported_at_its_probe_and_writes_nothing() {
    refuses_unsupported_with_no_write(4096, &previous_volume(4096, [Some(0), Some(0)]));
    let _unit = Unit::hold(16_384);
    refuses_unsupported_with_no_write(16_384, &previous_volume(16_384, [Some(0), Some(0)]));
    refuses_unsupported_with_no_write(16_384, &previous_volume(16_384, [Some(0x5A), None]));
}
