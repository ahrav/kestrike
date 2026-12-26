use std::cell::Cell;
use std::rc::Rc;

use super::super::device::identify_fixture::{EBS, Fields, facts_sized};
use super::super::device::sim::{Media, SimConfig, media, sim_attached};
use super::super::device::{AttachFacts, BlockWrite, Operation, TransferLimits};
use super::super::ledger::EngineBudget;
use super::super::owner_fixture::{
    CHUNK_LEN, FIXTURE, TestPlatform, arena, arena_on, heap_storage_on, storage_prefixed_as,
};
use super::super::portable::scripted::ScriptedClock;
use super::super::recovery::{FormatId, Labeled, MetadataOutcome, look, occupied, session_at};
use super::super::volume_fixture::{
    BUFFER, DEPTH, MEDIA, OneBlock, TICK, Unit, config_for, facts_for, fixture_format, unit,
};
use super::super::{BufferArena, ServingAuthority, Storage, Volume};

const SECTOR: usize = 512;
const ROUNDS: usize = 400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StandIn {
    Atomic(u32),
    Sealed,
    Wide(u32),
}

const STAND_INS: [StandIn; 5] = [
    StandIn::Atomic(4096),
    StandIn::Atomic(16_384),
    StandIn::Sealed,
    StandIn::Wide(4096),
    StandIn::Wide(16_384),
];

thread_local! {
    static BLOCK: Cell<u32> = const { Cell::new(SECTOR as u32) };
}

struct Block;

impl Block {
    fn hold(bytes: u32) -> Self {
        BLOCK.set(bytes);
        Self
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        BLOCK.set(SECTOR as u32);
    }
}

fn facts_of(capacity: u64) -> AttachFacts {
    let block = BLOCK.get();
    if block == SECTOR as u32 {
        return facts_for(capacity, BUFFER);
    }
    let fields = Fields {
        lbads: u8::try_from(block.trailing_zeros()).expect("a block below 2^32 bytes"),
        awupf: u16::try_from(unit() / block - 1).expect("a unit of at most BUFFER bytes"),
        nsfeat: 0,
        nawupf: 0,
        nabo: 0,
        nabspf: 0,
        vendor: None,
        limits: TransferLimits {
            namespace_max: BUFFER,
            boundary: 0,
            command: BUFFER,
        },
        ..EBS
    };
    AttachFacts {
        block_write: BlockWrite::Atomic,
        ..facts_sized(fields, capacity / SECTOR as u64)
    }
}

impl StandIn {
    fn hold(self) -> (Option<Unit>, Option<OneBlock>, Block) {
        let block = Block::hold(self.block() as u32);
        match self {
            Self::Atomic(4096) | Self::Wide(4096) => (None, None, block),
            Self::Atomic(bytes) | Self::Wide(bytes) => (Some(Unit::hold(bytes)), None, block),
            Self::Sealed => (None, Some(OneBlock::hold(BlockWrite::Sealed)), block),
        }
    }

    fn write(self) -> BlockWrite {
        match self {
            Self::Atomic(_) | Self::Wide(_) => BlockWrite::Atomic,
            Self::Sealed => BlockWrite::Sealed,
        }
    }

    fn block(self) -> usize {
        match self {
            Self::Atomic(_) | Self::Sealed => SECTOR,
            Self::Wide(_) => 4096,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Start {
    outcome: MetadataOutcome,
    barred: bool,
    writes: usize,
}

const OPENED: Start = Start {
    outcome: MetadataOutcome::Open,
    barred: false,
    writes: 2,
};

const BARRED: Start = Start {
    outcome: MetadataOutcome::Unformatted,
    barred: true,
    writes: 0,
};

fn under(attempts: u32) -> ServingAuthority {
    ServingAuthority::fixture_under(session_at(1, attempts))
}

fn start_over(
    store: &Media,
    authority: ServingAuthority,
    grounds: (&Storage<TestPlatform>, &BufferArena<TestPlatform>),
) -> Start {
    started_over(store, authority, grounds).0
}

fn started_over(
    store: &Media,
    authority: ServingAuthority,
    (storage, arena): (&Storage<TestPlatform>, &BufferArena<TestPlatform>),
) -> (Start, usize) {
    let capacity = store.borrow().len() as u64;
    let config = SimConfig {
        capacity,
        ..config_for(7)
    };
    let (disk, control) = sim_attached(config, Rc::clone(store), facts_of(capacity));
    let mut volume = Volume::attach(
        storage,
        arena,
        disk,
        ScriptedClock::trusted(),
        authority,
        DEPTH,
        TICK,
        &mut EngineBudget::new(1 << 25),
    )
    .map_err(|(error, _)| error)
    .expect("attach");
    assert_eq!(
        volume.table.geometry().block_size(),
        BLOCK.get(),
        "premise: the device reports the stand-in's logical block"
    );
    volume.guard_first_format();
    let mut out = Vec::with_capacity(16);
    let mut barred = false;
    let mut looked = 0;
    for _ in 0..ROUNDS {
        match volume.metadata_outcome() {
            MetadataOutcome::Bootstrapping => {}
            MetadataOutcome::Unformatted if volume.first_format_barred() => {
                barred = true;
                break;
            }
            MetadataOutcome::Unformatted => volume
                .format_from(fixture_format)
                .expect("the format is admitted"),
            _ => break,
        }
        control.tick(64);
        let (looking, read) = (volume.looking(), control.accepted(Operation::Read));
        let _ = volume.poll_storage(0, &mut out);
        out.clear();
        if looking || volume.looking() {
            looked += control.accepted(Operation::Read) - read;
        }
    }
    let start = Start {
        outcome: volume.metadata_outcome(),
        barred,
        writes: control.accepted(Operation::Write),
    };
    (start, looked)
}

fn start(store: &Media, authority: ServingAuthority) -> Start {
    let storage = storage_prefixed_as(FIXTURE, CHUNK_LEN);
    start_over(store, authority, (&storage, &arena(16)))
}

fn formatted() -> Media {
    let store = media(MEDIA);
    assert_eq!(start(&store, under(1)), OPENED);
    store
}

fn landing(roots: &Media, slot: usize, landed: impl Fn(usize) -> bool) -> Media {
    let unit = unit() as usize;
    let store = media(MEDIA);
    let (from, mut to) = (roots.borrow(), store.borrow_mut());
    to[..slot * unit].copy_from_slice(&from[..slot * unit]);
    for sector in (0..unit / SECTOR).filter(|&sector| landed(sector)) {
        let at = slot * unit + sector * SECTOR;
        to[at..at + SECTOR].copy_from_slice(&from[at..at + SECTOR]);
    }
    drop((from, to));
    store
}

fn planted(at: usize, bytes: &[u8]) -> Media {
    let store = media(MEDIA);
    store.borrow_mut()[at..at + bytes.len()].copy_from_slice(bytes);
    store
}

fn barred_unchanged(store: &Media, authority: ServingAuthority, case: &str) {
    let before = store.borrow().clone();
    assert_eq!(start(store, authority), BARRED, "{case}");
    assert!(*store.borrow() == before, "{case}: a byte changed");
}

fn drawn() -> FormatId {
    let mut id = [0; 16];
    fixture_format(&mut id).expect("the fixture's format ID");
    FormatId(id)
}

#[test]
fn a_crash_at_each_write_and_sector_landing_of_a_first_format_formats_or_opens_at_the_next_start() {
    for stand_in in STAND_INS {
        let _held = stand_in.hold();
        let roots = formatted();
        let sectors = unit() as usize / SECTOR;
        for label in [Labeled::Shared, Labeled::Pending(drawn())] {
            let next = || under(2).labeled(label);
            for slot in 0..2 {
                for cut in 0..=sectors {
                    let first = landing(&roots, slot, |sector| sector < cut);
                    let case = format!("{stand_in:?} {label:?} slot {slot} sector {cut}");
                    assert_eq!(start(&first, next()), OPENED, "{case}: the sectors below");
                    let alone = landing(&roots, slot, |sector| sector == cut);
                    assert_eq!(start(&alone, next()), OPENED, "{case}: that sector alone");
                }
            }
            let both = landing(&roots, 2, |_| false);
            assert_eq!(start(&both, next()), OPENED, "{stand_in:?} {label:?}");
        }
    }
}

#[test]
fn a_garbage_sector_bars_the_format_except_in_slot_a_of_a_sealed_area_under_a_pending_label() {
    let pending = Labeled::Pending(FormatId([7; 16]));
    for stand_in in STAND_INS {
        let _held = stand_in.hold();
        let roots = formatted();
        let unit = unit() as usize;
        let sectors = unit / SECTOR;
        for slot in 0..2 {
            let root = roots.borrow()[slot * unit..][..unit].to_vec();
            assert!(
                !occupied(&root, stand_in.block(), stand_in.write()),
                "{stand_in:?}"
            );
            for sector in 0..sectors {
                let case = format!("{stand_in:?} slot {slot} sector {sector}");
                let mut torn = root.clone();
                torn[sector * SECTOR..][..SECTOR].fill(0xA5);
                assert!(
                    occupied(&torn, stand_in.block(), stand_in.write()),
                    "{case}"
                );
                if ![0, 1, sectors - 1].contains(&sector) {
                    continue;
                }
                let over_root = planted(slot * unit, &torn);
                let alone = planted(slot * unit + sector * SECTOR, &[0xA5; SECTOR]);
                for store in [over_root, alone] {
                    barred_unchanged(&store, under(2), &case);
                    let labeled = under(2).labeled(pending);
                    match (stand_in, slot) {
                        (StandIn::Sealed, 0) => {
                            assert_eq!(start(&store, labeled), OPENED, "{case}: pending");
                        }
                        _ => barred_unchanged(&store, labeled, &format!("{case}: pending")),
                    }
                }
            }
        }
    }
}

#[test]
fn the_look_bars_each_signature_at_its_place_and_passes_every_other_byte_of_its_span() {
    let word = 0x00ba_b10c_u64;
    let signatures = [
        (65_536 + 64, b"_BHRfS_M".to_vec()),
        (16_384, vec![1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]),
        (16_384, vec![1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]),
        (131_072, word.to_le_bytes().to_vec()),
        (131_072 + 127 * 1024, word.to_be_bytes().to_vec()),
    ];
    let misses = [
        (65_536 + 65, b"_BHRfS_M".to_vec()),
        (131_072 + 512, word.to_le_bytes().to_vec()),
        (look::SPAN as usize, word.to_le_bytes().to_vec()),
    ];
    for stand_in in STAND_INS {
        let _held = stand_in.hold();
        for (at, bytes) in &signatures {
            let case = format!("{stand_in:?} byte {at}");
            barred_unchanged(&planted(*at, bytes), under(2), &case);
        }
        for (at, bytes) in &misses {
            let started = start(&planted(*at, bytes), under(2));
            assert_eq!(started, OPENED, "{stand_in:?} byte {at}");
        }
        let filled = media(MEDIA);
        filled.borrow_mut()[32_768..look::SPAN as usize].fill(0x5A);
        assert_eq!(start(&filled, under(2)), OPENED, "{stand_in:?} filled span");
    }
}

#[test]
fn the_look_skips_the_places_past_the_device_s_capacity() {
    let capacity = (128 << 10) + 16 * 4096;
    assert!(capacity < look::SPAN as usize && capacity > 131_072 + 1024);
    let small = |store: &Media| {
        let storage = heap_storage_on(128 << 10, 16 << 10);
        let arena = arena_on(TestPlatform::heap(4096), 16, 8);
        start_over(store, under(2), (&storage, &arena))
    };
    let blank = Rc::new(std::cell::RefCell::new(vec![0; capacity]));
    assert_eq!(small(&blank), OPENED);
    let held = Rc::new(std::cell::RefCell::new(vec![0; capacity]));
    held.borrow_mut()[131_072..131_080].copy_from_slice(&0x00ba_b10c_u64.to_le_bytes());
    assert_eq!(small(&held), BARRED);
}

#[test]
fn a_blank_volume_s_look_reads_consecutive_places_in_one_command_as_far_as_a_buffer_holds() {
    use super::super::volume_fixture::pools_on;
    let look_reads = |stand_in: StandIn, maintenance: u32| {
        let _held = stand_in.hold();
        let storage = storage_prefixed_as(FIXTURE, CHUNK_LEN);
        let arena = pools_on(
            TestPlatform::heap(4096),
            (16, BUFFER),
            (4, BUFFER),
            maintenance,
        );
        let (started, looked) = started_over(&media(MEDIA), under(2), (&storage, &arena));
        assert_eq!(started, OPENED, "{stand_in:?} {maintenance}");
        looked
    };
    assert_eq!(
        [
            look_reads(StandIn::Atomic(4096), 16_384),
            look_reads(StandIn::Sealed, 16_384),
            look_reads(StandIn::Atomic(16_384), 16_384),
            look_reads(StandIn::Wide(4096), 16_384),
            look_reads(StandIn::Wide(16_384), 16_384),
            look_reads(StandIn::Atomic(4096), 4096),
        ],
        [10, 10, 10, 10, 10, 34],
        "the read commands of a look over a blank volume. Under a unit of 4,096 bytes and a maintenance \
         buffer of 16,384, blocks 4 and 16 go alone and blocks 32 to 63 four to a command; under a unit of \
         16,384, blocks 1 and 4 and each of blocks 8 to 15 go alone; under a buffer of one unit of 4,096 \
         bytes, each of the 34 blocks goes alone. The fleet history's cold bring-up over a zeroed \
         replacement takes 8 turns and one more for each of these commands, and its alarm cells fire \
         `producer-missing` on three consecutive reports, which a bring-up holds from 21 turns on: three \
         more commands under the buffer of 16,384 turn those cells"
    );
}

#[test]
fn a_look_s_run_ends_at_the_device_s_capacity() {
    use super::super::volume_fixture::pools_on;
    let capacity = 50 * 4096;
    let small = |store: &Media| {
        let storage = heap_storage_on(128 << 10, 16 << 10);
        let arena = pools_on(TestPlatform::heap(4096), (16, BUFFER), (8, BUFFER), BUFFER);
        started_over(store, under(2), (&storage, &arena))
    };
    let blank = Rc::new(std::cell::RefCell::new(vec![0; capacity]));
    assert_eq!(
        small(&blank),
        (OPENED, 7),
        "a device of 50 blocks under a buffer of four: blocks 4 and 16 alone, blocks 32 to 47 four to a \
         command, and blocks 48 and 49 in the last one"
    );
    let held = Rc::new(std::cell::RefCell::new(vec![0; capacity]));
    let slot = 131_072 + 68 * 1024;
    assert_eq!(slot / 4096, 49, "the slot lies in the device's last block");
    held.borrow_mut()[slot..slot + 8].copy_from_slice(&0x00ba_b10c_u64.to_le_bytes());
    assert_eq!(small(&held).0, BARRED);
}
