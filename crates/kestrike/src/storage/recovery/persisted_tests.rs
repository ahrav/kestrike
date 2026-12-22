//! The metadata area attach admits and the evidence a metadata terminal gives: every block of the prefix must qualify, and `Persisted` stands only for a `Written` terminal of a qualifying range inside the prefix.

use super::super::device::BlockWrite;
use super::super::device::identify_fixture::{EBS, Fields, facts_sized};
use super::super::device::{
    BufferArena, CommandToken, DeviceRange, DeviceStatus, Failure, Operation, PersistenceProfile,
    PoolKind, Terminal, TransferLimits,
};
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{arena, facts_for};
use super::layout::TileRefusal;
use super::persisted::{Area, AreaRefusal, Persisted, Recorded};
use crate::failover::records::ACTIVATION_UNIT;

const CAPACITY: u64 = 1 << 22;

#[unit_fixture]
fn profile() -> PersistenceProfile {
    PersistenceProfile::derive(&facts_for(CAPACITY, 16_384)).expect("the fixture profile derives")
}

#[unit_fixture]
/// A 4096-byte unit whose one boundary falls at sector 76, inside block 9 of a 4096-byte layout.
fn boundary_in_block_nine() -> PersistenceProfile {
    let fields = Fields {
        awupf: 0,
        nsfeat: 0x02,
        nawupf: 7,
        nabo: 76,
        nabspf: u16::MAX,
        vendor: None,
        limits: TransferLimits {
            namespace_max: 16_384,
            boundary: 0,
            command: 16_384,
        },
        ..EBS
    };
    PersistenceProfile::derive(&facts_sized(fields, CAPACITY / 512)).expect("derives")
}

/// Attach admits a prefix only when it tiles into two or more whole blocks of the profile's unit, holds the activation unit past the root area, and every one of its blocks qualifies; a prefix that ends at or before the activation unit refuses `Prefix`, and a boundary inside block 9 refuses that block although blocks 0 to 8 qualify.
#[test]
fn an_area_admits_a_prefix_only_when_every_block_qualifies() {
    let area = Area::new(profile(), ACTIVATION_UNIT + 1, BlockWrite::Atomic)
        .expect("the root area and the activation unit");
    assert_eq!(area.range(0), DeviceRange::new(0, 4096).ok());
    assert_eq!(area.range(1), DeviceRange::new(4096, 4096).ok());
    assert_eq!(
        area.range(ACTIVATION_UNIT),
        DeviceRange::new(ACTIVATION_UNIT * 4096, 4096).ok()
    );
    assert_eq!(area.range(ACTIVATION_UNIT + 1), None, "past the prefix");
    for units in [2, ACTIVATION_UNIT] {
        assert_eq!(
            Area::new(profile(), units, BlockWrite::Atomic),
            Err(AreaRefusal::Prefix { units }),
            "a prefix of {units} units ends at or before the activation unit"
        );
    }
    assert_eq!(
        Area::new(profile(), 1, BlockWrite::Atomic),
        Err(AreaRefusal::Layout {
            refusal: TileRefusal::TooFewBlocks,
            unit: 4096
        })
    );
    assert!(Area::new(boundary_in_block_nine(), 9, BlockWrite::Atomic).is_ok());
    assert_eq!(
        Area::new(boundary_in_block_nine(), 10, BlockWrite::Atomic),
        Err(AreaRefusal::Unqualified { block: 9 })
    );
}

fn terminal<'a>(arena: &'a BufferArena<TestPlatform>, outcome: u8) -> Terminal<'a> {
    let (token, buffer) = (
        CommandToken::from_raw(7),
        arena.acquire(PoolKind::Maintenance).expect("free"),
    );
    let status = DeviceStatus::Kernel(4096);
    match outcome {
        0 => Terminal::Written {
            token,
            buffer,
            status,
        },
        1 => Terminal::Failed {
            token,
            op: Operation::Write,
            buffer,
            status,
            failure: Failure::Device,
        },
        _ => Terminal::Quiesced {
            token,
            op: Operation::Write,
            buffer,
        },
    }
}

/// `Persisted` stands only for a `Written` terminal whose recorded range is the qualifying range of its recorded block: failed and quiesced terminals, a range of another block and a block past the prefix give none.
#[test]
fn persisted_needs_a_written_terminal_of_its_own_block_s_qualifying_range() {
    let area = Area::new(profile(), ACTIVATION_UNIT + 1, BlockWrite::Atomic).expect("nine blocks");
    let arena = arena();
    let recorded = Recorded {
        block: 1,
        generation: 4,
        range: area.range(1).expect("block 1"),
    };
    let written = terminal(&arena, 0);
    let persisted = Persisted::of(&written, &recorded, &area).expect("evidence");
    assert_eq!(persisted.recorded(), &recorded);
    drop(written);
    for outcome in [1, 2] {
        let ended = terminal(&arena, outcome);
        assert_eq!(Persisted::of(&ended, &recorded, &area), None, "{outcome}");
    }
    let written = terminal(&arena, 0);
    let foreign = Recorded {
        range: area.range(0).expect("block 0"),
        ..recorded
    };
    assert_eq!(Persisted::of(&written, &foreign, &area), None);
    let outside = Recorded {
        block: ACTIVATION_UNIT + 1,
        range: DeviceRange::new((ACTIVATION_UNIT + 1) * 4096, 4096).unwrap(),
        ..recorded
    };
    assert_eq!(Persisted::of(&written, &outside, &area), None);
    let partial = Recorded {
        range: DeviceRange::new(4096, 2048).unwrap(),
        ..recorded
    };
    assert_eq!(Persisted::of(&written, &partial, &area), None);
}

/// Every prefix unit the records layout names, the activation record, each slot's units and the delta region, lies
/// inside the area and outside both root blocks, at each unit from 4096 to 16384 bytes.
#[test]
fn no_prefix_unit_shares_a_byte_with_a_root_block() {
    use crate::failover::records::{Layout, UNIT_ENTRIES, delta_blocks};
    let layout = Layout {
        units: 64,
        slots: 3,
        slot_units: 2,
        entries: UNIT_ENTRIES as u32,
    };
    assert_eq!(layout.check_floor(), Ok(()));
    for unit in [4096, 8192, 16_384] {
        let _unit = super::super::volume_fixture::Unit::hold(unit);
        let area = Area::new(profile(), layout.units, BlockWrite::Atomic).expect("the area tiles");
        let roots = [0, 1].map(|block| area.range(block).expect("a root block"));
        let slots = (0..layout.slots)
            .flat_map(|slot| (0..layout.slot_units).map(move |at| (slot, at)))
            .map(|(slot, at)| layout.prefix_unit(slot, at).expect("a slot unit"));
        let deltas = layout.units - delta_blocks(&layout)..layout.units;
        let units = std::iter::once(super::super::activation::UNIT)
            .chain(slots)
            .chain(deltas);
        for prefix in units {
            let range = area.unit_range(prefix).expect("inside the area");
            for root in roots {
                assert!(
                    range.end() <= root.start() || root.end() <= range.start(),
                    "unit {prefix} {range:?} meets root {root:?} at {unit}"
                );
            }
        }
    }
}
