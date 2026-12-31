use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::super::device::identify_fixture::{EBS, Fields, facts_sized};
use super::super::device::sim::{Fill, Media, SimConfig, media, sim_attached};
use super::super::device::{AttachFacts, BlockWrite, Operation, TransferLimits};
use super::super::ledger::EngineBudget;
use super::super::owner_fixture::{
    CHUNK_LEN, FIXTURE, TestPlatform, arena, arena_on, heap_storage_on, storage_prefixed_as,
};
use super::super::portable::scripted::ScriptedClock;
use super::super::recovery::{
    FormatId, HeldBack, Labeled, MetadataOutcome, Pattern, Slot, StoreLabel, look, patterned,
    session_at,
};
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
    held: Option<HeldBack>,
    writes: usize,
}

const OPENED: Start = Start {
    outcome: MetadataOutcome::Open,
    held: None,
    writes: 2,
};

fn held(check: HeldBack) -> Start {
    Start {
        outcome: MetadataOutcome::Unformatted,
        held: Some(check),
        writes: 0,
    }
}

fn pattern(slot: Slot, block: u32, pattern: Pattern) -> Start {
    held(HeldBack::Pattern {
        slot,
        block,
        pattern,
    })
}

fn under(attempts: u32) -> ServingAuthority {
    ServingAuthority::fixture_under(session_at(1, attempts))
}

fn recording() -> ServingAuthority {
    under(2).store_labeled(StoreLabel::Nothing)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    Absent,
    Label,
    Store,
}

const MARKS: [Mark; 3] = [Mark::Label, Mark::Store, Mark::Absent];

impl Mark {
    fn next(self) -> ServingAuthority {
        match self {
            Self::Absent => under(2),
            Self::Label => under(2).labeled(Labeled::Pending(drawn())),
            Self::Store => under(2).store_labeled(StoreLabel::Pending(drawn())),
        }
    }

    fn guards(self, stand_in: StandIn) -> bool {
        self != Self::Absent || stand_in.write() == BlockWrite::Atomic
    }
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
    let mut held = None;
    let mut looked = 0;
    for _ in 0..ROUNDS {
        match volume.metadata_outcome() {
            MetadataOutcome::Bootstrapping => {}
            MetadataOutcome::Unformatted => match volume.first_format_held() {
                Some(check) => {
                    held = Some(check);
                    break;
                }
                None => crate::storage::store_tests::format_fixture(&mut volume)
                    .expect("the format is admitted"),
            },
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
        held,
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

fn landing(fresh: &Media, roots: &Media, slot: usize, landed: impl Fn(usize) -> bool) -> Media {
    let unit = unit() as usize;
    let store = Rc::new(RefCell::new(fresh.borrow().clone()));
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

fn held_unchanged(store: &Media, authority: ServingAuthority, expected: Start, case: &str) {
    let before = store.borrow().clone();
    assert!(expected.held.is_some() && expected.writes == 0, "{case}");
    assert_eq!(start(store, authority), expected, "{case}");
    assert!(*store.borrow() == before, "{case}: a byte changed");
}

fn drawn() -> FormatId {
    let mut id = [0; 16];
    fixture_format(&mut id).expect("the fixture's format ID");
    FormatId(id)
}

fn torn_held(fresh: &Media, landed: impl Fn(usize) -> bool) -> bool {
    let fresh = fresh.borrow();
    let kept = |at: usize| fresh[at * SECTOR..][..SECTOR].iter().any(|&byte| byte != 0);
    landed(0) && (1..8).any(|at| !landed(at) && kept(at))
}

const TORN: &str = "with no mark on an atomic area a tear of slot A is held back where the RESET root's first \
                    sector landed beside a later sector of block 0 that kept bytes other than zeros";

const HEADS: [usize; 4] = [0, 512, 1024, 2048];

fn headed(head: usize) -> Media {
    let store = media(MEDIA);
    store.borrow_mut()[unit() as usize..][..head].fill(0);
    store
}

#[test]
fn a_new_volume_formats_under_each_fill_of_its_unwritten_blocks() {
    for fill in Fill::ALL {
        let _fill = fill.hold();
        for stand_in in STAND_INS {
            let _held = stand_in.hold();
            for (mark, head) in MARKS
                .into_iter()
                .flat_map(|mark| HEADS.map(|head| (mark, head)))
            {
                let started = start(&headed(head), mark.next());
                let case = format!("{fill:?} {stand_in:?} {mark:?}, {head} zero bytes at slot B");
                assert_eq!(started, OPENED, "{case}");
            }
        }
    }
}

#[test]
fn a_first_format_torn_at_each_write_and_sector_landing_formats_or_opens_under_its_pending_mark() {
    for fill in Fill::ALL {
        let _fill = fill.hold();
        for (stand_in, head) in STAND_INS
            .into_iter()
            .flat_map(|stand_in| HEADS.map(|head| (stand_in, head)))
        {
            let _held = stand_in.hold();
            let (fresh, roots) = (headed(head), formatted());
            let sectors = unit() as usize / SECTOR;
            for mark in MARKS {
                for (slot, cut, below) in (0..2)
                    .flat_map(|slot| (0..=sectors).map(move |cut| (slot, cut)))
                    .flat_map(|(slot, cut)| [(slot, cut, true), (slot, cut, false)])
                {
                    let landed = |sector: usize| match below {
                        true => sector < cut,
                        false => sector == cut,
                    };
                    let guarded =
                        slot == 0 && mark == Mark::Absent && stand_in.write() == BlockWrite::Atomic;
                    let expected = match guarded && torn_held(&fresh, landed) {
                        true => pattern(Slot::A, 0, Pattern::Block),
                        false => OPENED,
                    };
                    let store = landing(&fresh, &roots, slot, landed);
                    assert_eq!(
                        start(&store, mark.next()),
                        expected,
                        "{fill:?} {stand_in:?} {mark:?} {head} zero bytes at slot B, slot {slot} sector \
                         {cut}, the sectors below it ({below}) or that sector alone: {TORN}"
                    );
                }
                let both = landing(&fresh, &roots, 2, |_| false);
                let case = format!("{fill:?} {stand_in:?} {mark:?}");
                assert_eq!(start(&both, mark.next()), OPENED, "{case}: both roots");
            }
        }
    }
}

#[test]
fn a_first_format_torn_at_each_mix_of_a_slot_s_first_eight_sectors_formats_or_opens_under_its_pending_mark()
 {
    let mut starts = 0;
    for fill in Fill::ALL {
        let _fill = fill.hold();
        for stand_in in STAND_INS {
            let _held = stand_in.hold();
            let (fresh, roots) = (media(MEDIA), formatted());
            for (mark, slot) in MARKS.into_iter().flat_map(|mark| [(mark, 0), (mark, 1)]) {
                for mix in 1..255_u8 {
                    let landed = |sector: usize| sector < 8 && mix >> sector & 1 == 1;
                    let guarded =
                        slot == 0 && mark == Mark::Absent && stand_in.write() == BlockWrite::Atomic;
                    let expected = match guarded && torn_held(&fresh, landed) {
                        true => pattern(Slot::A, 0, Pattern::Block),
                        false => OPENED,
                    };
                    let store = landing(&fresh, &roots, slot, landed);
                    assert_eq!(
                        start(&store, mark.next()),
                        expected,
                        "{fill:?} {stand_in:?} {mark:?} slot {slot}, landed sectors {mix:#010b}: {TORN}"
                    );
                    starts += 1;
                }
            }
        }
    }
    assert_eq!(
        starts,
        7 * 5 * 3 * 2 * 254,
        "each of the 254 mixes of landed and kept sectors, in either slot, under each mark, stand-in and fill"
    );
}

#[test]
fn a_patterned_sector_holds_the_format_back_and_a_seeded_one_passes_slot_a_under_a_pending_mark() {
    for fill in Fill::ALL {
        let _fill = fill.hold();
        for stand_in in STAND_INS {
            let _held = stand_in.hold();
            let roots = formatted();
            let unit = unit() as usize;
            let sectors = unit / SECTOR;
            for slot in [Slot::A, Slot::B] {
                let at = slot.block() as usize * unit;
                let root = roots.borrow()[at..][..unit].to_vec();
                assert_eq!(
                    patterned(&root, stand_in.write(), false),
                    None,
                    "{stand_in:?}: a RESET root"
                );
                for sector in [0, 1, sectors - 1] {
                    let case = format!("{fill:?} {stand_in:?} {slot:?} sector {sector}");
                    let mut filled = root.clone();
                    filled[sector * SECTOR..][..SECTOR].fill(0xA5);
                    let over_root = planted(at, &filled);
                    let alone = planted(at + sector * SECTOR, &[0xA5; SECTOR]);
                    let mut seeded = root.clone();
                    let mut words = super::super::seeded::SplitMix64::new(0x6A5B_1E55_0000_0037);
                    for word in seeded[sector * SECTOR..][..SECTOR].as_chunks_mut::<8>().0 {
                        *word = words.next_u64().to_le_bytes();
                    }
                    let garbled = planted(at, &seeded);
                    for mark in MARKS {
                        let case = format!("{case} {mark:?}");
                        if !mark.guards(stand_in) {
                            for store in [&over_root, &alone, &garbled] {
                                let store = Rc::new(RefCell::new(store.borrow().clone()));
                                assert_eq!(start(&store, mark.next()), OPENED, "{case}");
                            }
                            continue;
                        }
                        let found = || pattern(slot, (sector / 8) as u32, Pattern::Block);
                        held_unchanged(&over_root, mark.next(), found(), &case);
                        held_unchanged(&alone, mark.next(), found(), &case);
                        match (mark, slot) {
                            (Mark::Label | Mark::Store, Slot::A) => {
                                let store = Rc::new(RefCell::new(garbled.borrow().clone()));
                                assert_eq!(start(&store, mark.next()), OPENED, "{case}: seeded");
                            }
                            _ if stand_in.write() == BlockWrite::Atomic
                                && (sector == 0 || sector >= 8) =>
                            {
                                let store = Rc::new(RefCell::new(garbled.borrow().clone()));
                                assert_eq!(
                                    start(&store, mark.next()),
                                    OPENED,
                                    "{case}: a seeded sector is the one sector counted in its block. \
                                     Every other sector of that block is an all-zero sector of an \
                                     atomic RESET root, since the block holds no sector 1 to 7 beside \
                                     the root's first sector"
                                );
                            }
                            _ => held_unchanged(&garbled, mark.next(), found(), &case),
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn the_look_holds_each_signature_at_its_place_and_passes_every_other_byte_of_its_span() {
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
    for fill in Fill::ALL {
        let _fill = fill.hold();
        for stand_in in STAND_INS {
            let _held = stand_in.hold();
            for (at, bytes) in &signatures {
                let case = format!("{fill:?} {stand_in:?} byte {at}");
                let store = planted(*at, bytes);
                let before = store.borrow().clone();
                let started = start(&store, recording());
                assert!(*store.borrow() == before, "{case}: a byte changed");
                if *at >= 2 * unit() as usize {
                    assert_eq!(started, held(HeldBack::Signature), "{case}");
                } else {
                    let outcome = (started.outcome, started.held.is_some(), started.writes);
                    assert_eq!(outcome, (MetadataOutcome::Unformatted, true, 0), "{case}");
                }
            }
            for (at, bytes) in &misses {
                let started = start(&planted(*at, bytes), recording());
                assert_eq!(started, OPENED, "{fill:?} {stand_in:?} byte {at}");
            }
            let filled = media(MEDIA);
            filled.borrow_mut()[32_768..look::SPAN as usize].fill(0x5A);
            let case = format!("{fill:?} {stand_in:?} filled span");
            assert_eq!(start(&filled, recording()), OPENED, "{case}");
        }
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
    for fill in Fill::ALL {
        let _fill = fill.hold();
        assert_eq!(small(&media(capacity as u64)), OPENED, "{fill:?}");
        let store = media(capacity as u64);
        store.borrow_mut()[131_072..131_080].copy_from_slice(&0x00ba_b10c_u64.to_le_bytes());
        assert_eq!(small(&store), held(HeldBack::Signature), "{fill:?}");
    }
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
        let (started, looked) = started_over(&media(MEDIA), recording(), (&storage, &arena));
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
    let blank = Rc::new(RefCell::new(vec![0; capacity]));
    assert_eq!(
        small(&blank),
        (OPENED, 7),
        "a device of 50 blocks under a buffer of four: blocks 4 and 16 alone, blocks 32 to 47 four to a \
         command, and blocks 48 and 49 in the last one"
    );
    let signed = Rc::new(RefCell::new(vec![0; capacity]));
    let slot = 131_072 + 68 * 1024;
    assert_eq!(slot / 4096, 49, "the slot lies in the device's last block");
    signed.borrow_mut()[slot..slot + 8].copy_from_slice(&0x00ba_b10c_u64.to_le_bytes());
    assert_eq!(small(&signed).0, held(HeldBack::Signature));
}

fn spread(len: usize) -> Vec<u8> {
    (0..len).map(|at| (at * 7 + 3) as u8).collect()
}

fn raised(bytes: &mut [u8], value: u8, times: usize) {
    let mut left = times;
    for byte in bytes.iter_mut().filter(|byte| **byte != value) {
        if left == 0 {
            break;
        }
        *byte = value;
        left -= 1;
    }
    assert_eq!(left, 0);
}

#[test]
fn a_sector_of_zeros_is_left_out_of_both_counts_and_a_reset_sector_is_counted_unless_torn() {
    let count = |bytes: &[u8], value: u8| bytes.iter().filter(|&&byte| byte == value).count();
    for sector in 0..8 {
        let mut slot = spread(4096);
        slot[sector * SECTOR..][..SECTOR].fill(0);
        assert_eq!(
            patterned(&slot, BlockWrite::Atomic, false),
            None,
            "sector {sector} of zeros beside seven sectors that hold each byte value twice"
        );
        let mut slot = vec![0; 4096];
        slot[sector * SECTOR..][..SECTOR].copy_from_slice(&spread(SECTOR));
        assert_eq!(
            patterned(&slot, BlockWrite::Atomic, false),
            None,
            "seven sectors of zeros beside sector {sector}, which holds each byte value twice"
        );
    }

    let mut slot = spread(4096);
    slot[..SECTOR].fill(0);
    raised(&mut slot[3 * SECTOR..][..SECTOR], 0x41, 22);
    assert_eq!(count(&slot[3 * SECTOR..][..SECTOR], 0x41), 24);
    assert_eq!(
        patterned(&slot, BlockWrite::Atomic, false),
        None,
        "24 in a sector"
    );
    raised(&mut slot[3 * SECTOR..][..SECTOR], 0x41, 1);
    assert_eq!(
        patterned(&slot, BlockWrite::Atomic, false),
        Some((0, Pattern::Sector(3))),
        "25 in a sector beside a sector of zeros"
    );

    let mut slot = spread(4096);
    slot[..SECTOR].fill(0);
    for sector in slot[SECTOR..].chunks_mut(SECTOR) {
        raised(sector, 0x7E, 7);
    }
    raised(&mut slot[SECTOR..][..SECTOR], 0x7E, 1);
    assert_eq!(
        (count(&slot, 0x7E), count(&slot, 0)),
        (64, 512 + 14),
        "premise: 64 of one value and 14 zeros in the seven sectors that are not all zeros"
    );
    assert_eq!(
        patterned(&slot, BlockWrite::Atomic, false),
        None,
        "64 over the sectors that are not all zeros"
    );
    raised(&mut slot[SECTOR..][..SECTOR], 0x7E, 1);
    assert_eq!(
        patterned(&slot, BlockWrite::Atomic, false),
        Some((0, Pattern::Block)),
        "65 over the sectors that are not all zeros"
    );

    for stand_in in [StandIn::Atomic(4096), StandIn::Sealed] {
        let _held = stand_in.hold();
        let roots = formatted();
        let root = roots.borrow()[..4096].to_vec();
        for kept in 0..8 {
            let mut slot = spread(4096);
            slot[kept * SECTOR..][..SECTOR].copy_from_slice(&root[kept * SECTOR..][..SECTOR]);
            let zeros = slot[kept * SECTOR..][..SECTOR]
                .iter()
                .all(|&byte| byte == 0);
            assert_eq!(
                zeros,
                stand_in == StandIn::Atomic(4096) && kept > 0,
                "premise: of a RESET root's sectors, the atomic root's later ones alone are all zeros"
            );
            let counted = match zeros {
                true => None,
                false => Some((0, Pattern::Block)),
            };
            let case = format!("{stand_in:?}: the RESET root's sector {kept} beside seven others");
            assert_eq!(patterned(&slot, stand_in.write(), false), counted, "{case}");
            assert_eq!(
                patterned(&slot, stand_in.write(), true),
                None,
                "{case}, torn"
            );
        }
    }
}

#[test]
fn a_block_reads_patterned_one_byte_above_each_bound_and_not_at_it() {
    let count = |bytes: &[u8], value: u8| bytes.iter().filter(|&&byte| byte == value).count();
    let mut slot = spread(16_384);
    assert_eq!(
        (count(&slot[..512], 0x41), count(&slot[..4096], 0x41)),
        (2, 16)
    );
    assert_eq!(patterned(&slot, BlockWrite::Atomic, false), None);
    raised(&mut slot[2 * 4096 + 5 * 512..][..512], 0x41, 22);
    assert_eq!(count(&slot[2 * 4096 + 5 * 512..][..512], 0x41), 24);
    assert_eq!(
        patterned(&slot, BlockWrite::Atomic, false),
        None,
        "24 in a sector"
    );
    raised(&mut slot[2 * 4096 + 5 * 512..][..512], 0x41, 1);
    let found = Some((2, Pattern::Sector(5)));
    assert_eq!(
        patterned(&slot, BlockWrite::Atomic, false),
        found,
        "25 in a sector"
    );
    assert_eq!(patterned(&slot, BlockWrite::Sealed, true), found);

    let mut slot = spread(8192);
    for sector in slot[4096..].chunks_mut(512) {
        raised(sector, 0x7E, 6);
    }
    assert_eq!(count(&slot[4096..], 0x7E), 64);
    assert_eq!(
        patterned(&slot, BlockWrite::Atomic, false),
        None,
        "64 in a block"
    );
    raised(&mut slot[4096..4608], 0x7E, 1);
    let found = Some((1, Pattern::Block));
    assert_eq!(
        patterned(&slot, BlockWrite::Atomic, false),
        found,
        "65 in a block"
    );

    assert_eq!(
        patterned(&[0; 16_384], BlockWrite::Atomic, false),
        None,
        "zeros"
    );
    let text = |check: HeldBack| check.to_string();
    assert_eq!(
        text(HeldBack::Pattern {
            slot: Slot::B,
            block: 2,
            pattern: Pattern::Sector(5)
        }),
        "root slot B, its 4096-byte block 2: one byte value stands more than 24 times in the block's \
         512-byte sector 5"
    );
    assert_eq!(
        text(HeldBack::Pattern {
            slot: Slot::A,
            block: 0,
            pattern: Pattern::Block
        }),
        "root slot A, its 4096-byte block 0: one byte value stands more than 64 times in the block"
    );
    assert_eq!(
        text(HeldBack::Signature),
        "a Btrfs or ZFS signature stands at its place in the volume's first 262144 bytes"
    );
    assert_eq!(
        text(HeldBack::Unread),
        "a read of a signature place did not complete"
    );
}

#[path = "first_format_armed_tests.rs"]
mod armed_tests;

#[path = "first_look_tests.rs"]
mod first_look;
