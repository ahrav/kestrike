//! Constructed images model torn writes of a 4096-byte metadata block on a sealed area.

use super::super::device::identify_fixture::{NVME_CD01, facts};
use super::super::device::{BlockWrite, PersistenceProfile};
use super::super::record::Crc32c;
use super::super::seeded::SplitMix64;
use super::block::{Fold, Layout, PLANT, Plant, Role, Undecodable};
use super::capture::CaptureEntry;
use super::checkpoint::{Checkpoint, Counted, UNIT_LEN, UnitDamage, encode_counted};
use super::checkpoint_tests::{Fed, entries, outside};
use super::delta::{BlockHole, Record, open as open_block};
use super::delta_tests::{SESSION as DELTA_SESSION, block, packed_sectored, wide};
use super::layout::Slot;
use super::persisted::{Area, AreaRefusal};
use super::root::{Probe, Root, Wide, decode, encode, encode_in};
use super::{FormatId, GuardedLoad};

const SECTORS: usize = UNIT_LEN / 512;
const MIXES: u32 = 3u32.pow(SECTORS as u32);
pub(crate) const LANDINGS: u32 = MIXES + SECTORS as u32 - 1;
const LAYOUT: Layout = Layout {
    unit: 4096,
    metadata_units: 16,
};
const FORMAT: FormatId = FormatId([7; 16]);

fn one_block() -> PersistenceProfile {
    PersistenceProfile::derive(&facts(NVME_CD01)).expect("the capture derives a profile")
}

fn area(block_write: BlockWrite) -> Area {
    let profile = match block_write {
        BlockWrite::Sealed => one_block(),
        BlockWrite::Atomic => profile(7),
    };
    Area::new(profile, LAYOUT.metadata_units, block_write).expect("the area admits the prefix")
}

fn profile(awupf: u16) -> PersistenceProfile {
    PersistenceProfile::derive(&facts(super::super::device::identify_fixture::Fields {
        awupf,
        ..NVME_CD01
    }))
    .expect("the fixture derives a profile")
}

fn probe(
    crc: Crc32c,
    area: &Area,
    block: &[u8],
    slot: Slot,
) -> Result<(FormatId, Root), Undecodable> {
    match super::root::probe(crc, area, block, slot, true) {
        Probe::Decoded(decoded) => decoded,
        Probe::Read(wide) => panic!("a wider read was asked for: {wide:?}"),
    }
}

fn landing(old: &[u8], new: &[u8], mix: u32) -> Vec<u8> {
    let mut bytes = old.to_vec();
    let mut digits = mix;
    for sector in 0..SECTORS {
        let range = sector * 512..(sector + 1) * 512;
        match digits % 3 {
            0 => {}
            1 => bytes[range.clone()].copy_from_slice(&new[range]),
            _ => {
                let mut words =
                    SplitMix64::new(u64::from(mix) << 8 ^ sector as u64 ^ 0x5EA1_ED00_0000_0000);
                for word in bytes[range].as_chunks_mut::<8>().0 {
                    *word = words.next_u64().to_le_bytes();
                }
            }
        }
        digits /= 3;
    }
    bytes
}

fn kept(new: &[u8], sector: usize) -> Vec<u8> {
    let mut bytes = new.to_vec();
    let mut words = SplitMix64::new(sector as u64 ^ 0x1DE7_717F_0000_0000);
    let at = sector * 512 + super::sector::TAG;
    for word in bytes[at..(sector + 1) * 512].as_chunks_mut::<8>().0 {
        *word = words.next_u64().to_le_bytes();
    }
    bytes
}

pub(crate) fn landings<'a>(
    old: &'a [u8],
    new: &'a [u8],
) -> impl Iterator<Item = (u32, Vec<u8>)> + 'a {
    (0..MIXES)
        .map(move |mix| (mix, landing(old, new, mix)))
        .chain((1..SECTORS).map(move |sector| (MIXES + sector as u32, kept(new, sector))))
}

fn garbage(seed: u64) -> Vec<u8> {
    let mut words = SplitMix64::new(seed);
    (0..UNIT_LEN / 8)
        .flat_map(|_| words.next_u64().to_le_bytes())
        .collect()
}

fn root(generation: u64) -> Root {
    Root::reset(
        generation,
        crate::storage::TEST_CLOCK.encode(),
        crate::storage::TEST_FEED.encode(),
    )
}

fn continuation(generation: u64, history: u64) -> Root {
    Root {
        history,
        incarnation: history,
        ..root(generation)
    }
}

fn root_block(layout: Layout, root: &Root, slot: Slot) -> Vec<u8> {
    let mut bytes = vec![0; layout.unit as usize];
    encode(Crc32c::detect(), layout, FORMAT, root, slot, &mut bytes);
    bytes
}

fn sectored_root(root: &Root, slot: Slot) -> Vec<u8> {
    let mut bytes = vec![0; UNIT_LEN];
    let sealed = area(BlockWrite::Sealed);
    encode_in(Crc32c::detect(), &sealed, FORMAT, root, slot, &mut bytes);
    bytes
}

pub(crate) fn reseal(bytes: &mut [u8]) {
    let crc = Crc32c::detect();
    let mut running = crc.start();
    running.update(&bytes[..64]);
    running.update(&[0; 4]);
    running.update(&bytes[68..]);
    let sum = running.finish();
    bytes[64..68].copy_from_slice(&sum.to_le_bytes());
}

fn root_matrix(old: &[u8]) -> Result<[u32; 3], String> {
    let crc = Crc32c::detect();
    let sealed = area(BlockWrite::Sealed);
    let new = sectored_root(&root(9), Slot::A);
    let before = probe(crc, &sealed, old, Slot::A).ok();
    let mut seen = [0; 3];
    for (mix, bytes) in landings(old, &new) {
        match probe(crc, &sealed, &bytes, Slot::A) {
            Ok((format, decoded)) if (format, &decoded) == (FORMAT, &root(9)) && bytes == new => {
                seen[1] += 1
            }
            Ok(decoded) if Some(&decoded) == before.as_ref() && bytes == old => seen[0] += 1,
            Err(Undecodable::Invalid) => seen[2] += 1,
            Err(Undecodable::Blank) if bytes.iter().all(|&byte| byte == 0) => seen[2] += 1,
            other => {
                return Err(format!(
                    "a torn root landing decoded as a root: landing {mix}: {other:?}"
                ));
            }
        }
    }
    Ok(seen)
}

pub(crate) type Units = Vec<Box<[u8; UNIT_LEN]>>;

pub(crate) fn slot_images() -> [(u32, Units, Vec<CaptureEntry>); 2] {
    let crc = Crc32c::detect();
    let new_entries = entries(13);
    let old_entries: Vec<_> = (new_entries.iter().cloned())
        .map(|mut entry| {
            entry.version = 2;
            entry
        })
        .collect();
    let encode_slot = |capture, entries: &[CaptureEntry]| {
        let members = (entries, Counted::of(entries));
        let crc = (crc, BlockWrite::Sealed);
        encode_counted(
            crc,
            slot_checkpoint(capture),
            members,
            u32::MAX,
            &mut Vec::new(),
        )
    };
    let old = encode_slot(5, &old_entries).unwrap();
    let new = encode_slot(6, &new_entries).unwrap();
    assert_eq!(
        (old.len(), new.len()),
        (2, 2),
        "a count unit and one data unit"
    );
    [(5, old, old_entries), (6, new, new_entries)]
}

pub(crate) fn unit_read(
    torn: &[u8],
    unit: usize,
    (capture, image, kept): &(u32, Units, Vec<CaptureEntry>),
) -> Result<bool, String> {
    let mut fed = Fed::of_sectored(image.len(), *capture);
    for (at, whole) in image.iter().enumerate() {
        fed.land(at, if at == unit { torn } else { &whole[..] });
    }
    let slot = fed.finish();
    let damage = slot.damage.clone();
    let load = slot.load();
    match damage {
        None if torn == &image[unit][..] && load == GuardedLoad::Warm(kept.clone()) => Ok(true),
        _ if torn == &image[unit][..] => Err(format!(
            "read as capture {capture}: a whole unit was refused"
        )),
        Some(damage)
            if matches!(
                damage.first,
                UnitDamage::Header { unit: at, .. } | UnitDamage::Chunk { unit: at }
                    if at as usize == unit
            ) && (&damage.failed, &damage.unread) == (&vec![unit as u32], &vec![])
                && load == GuardedLoad::Warm(outside(kept, unit)) =>
        {
            Ok(false)
        }
        other => Err(format!("read as capture {capture}: {other:?}")),
    }
}

fn unit_matrix(unit: usize) -> Result<[u32; 2], String> {
    let images = slot_images();
    let mut seen = [0; 2];
    for (mix, torn) in landings(&images[0].1[unit][..], &images[1].1[unit][..]) {
        for image in &images {
            let whole = unit_read(&torn, unit, image)
                .map_err(|read| format!("unit {unit} landing {mix} {read}"))?;
            seen[usize::from(!whole)] += 1;
        }
    }
    Ok(seen)
}

fn slot_checkpoint(capture: u32) -> Checkpoint {
    super::checkpoint_tests::checkpoint(capture)
}

fn delta_matrix(zeroed: bool) -> Result<[u32; 2], String> {
    let old = match zeroed {
        true => vec![0; UNIT_LEN],
        false => packed_sectored(1, &[Record::Insert(wide(3, 40, 200))])[0].to_vec(),
    };
    let new = packed_sectored(9, &[Record::Insert(wide(0, 0, 200))])[0].to_vec();
    assert_ne!(
        old[1024..1536],
        new[1024..1536],
        "the images differ past their first sector"
    );
    let mut seen = [0; 2];
    let mut refused = None;
    for (mix, torn) in landings(&old, &new) {
        for (lsn, image) in [(1, &old), (9, &new)] {
            let (mut held, mut read) = (image.clone(), torn.clone());
            let whole = read_block(lsn, &mut held).ok();
            match read_block(lsn, &mut read) {
                Ok(parts) if torn == *image && Some(&parts) == whole.as_ref() => seen[0] += 1,
                Err(BlockHole::Header(_) | BlockHole::Chunk)
                    if torn != *image || (zeroed && lsn == 1) =>
                {
                    seen[1] += 1
                }
                Ok(_) => {
                    return Err(format!(
                        "a torn delta landing decoded as a block: landing {mix} read at LSN {lsn}"
                    ));
                }
                Err(other) => {
                    refused.get_or_insert(format!(
                        "a delta landing met another refusal: landing {mix} read at LSN {lsn}: {other:?}"
                    ));
                }
            }
        }
    }
    match refused {
        Some(refused) => Err(refused),
        None => Ok(seen),
    }
}

fn read_block(lsn: u64, bytes: &mut [u8]) -> Result<Vec<(super::delta::Head, Vec<u8>)>, BlockHole> {
    let crc = Crc32c::detect();
    let parts = open_block(
        crc,
        BlockWrite::Sealed,
        block(lsn),
        DELTA_SESSION,
        bytes,
        Vec::new(),
    )?;
    Ok(parts
        .into_iter()
        .map(|(head, body)| (head, body.to_vec()))
        .collect())
}

fn first_sector_splits() -> Result<u32, String> {
    let crc = Crc32c::detect();
    let (sealed, atomic) = (area(BlockWrite::Sealed), area(BlockWrite::Atomic));
    let new = sectored_root(&root(9), Slot::A);
    let mut refused_atomic = 0;
    for old in [
        sectored_root(&root(7), Slot::A),
        root_block(LAYOUT, &root(7), Slot::A),
        vec![0; UNIT_LEN],
        garbage(11),
    ] {
        for (head, tail) in [(&old, &new), (&new, &old)] {
            for rest in [&old, &new] {
                for point in 0..=512 {
                    let mut bytes = rest.clone();
                    bytes[..point].copy_from_slice(&head[..point]);
                    bytes[point..512].copy_from_slice(&tail[point..512]);
                    let images = [&old, &new];
                    match probe(crc, &sealed, &bytes, Slot::A) {
                        Ok(_) if images.contains(&&bytes) => {}
                        Err(Undecodable::Invalid) => {}
                        Err(Undecodable::Blank) if bytes.iter().all(|&byte| byte == 0) => {}
                        other => return Err(format!("first sector split at {point}: {other:?}")),
                    }
                    if matches!(
                        probe(crc, &atomic, &bytes, Slot::A),
                        Err(Undecodable::Unsupported { .. } | Undecodable::ForeignLayout)
                    ) {
                        refused_atomic += 1;
                    }
                }
            }
        }
    }
    Ok(refused_atomic)
}

fn area_table() -> Result<(), String> {
    let units = LAYOUT.metadata_units;
    let cells = [
        (
            0,
            BlockWrite::Atomic,
            Err(AreaRefusal::Layout {
                refusal: super::layout::TileRefusal::UnitBelowIoUnit,
                unit: 512,
            }),
        ),
        (
            3,
            BlockWrite::Atomic,
            Err(AreaRefusal::Layout {
                refusal: super::layout::TileRefusal::UnitBelowIoUnit,
                unit: 2048,
            }),
        ),
        (0, BlockWrite::Sealed, Ok(4096)),
        (3, BlockWrite::Sealed, Ok(4096)),
        (7, BlockWrite::Atomic, Ok(4096)),
        (31, BlockWrite::Atomic, Ok(16_384)),
        (
            7,
            BlockWrite::Sealed,
            Err(AreaRefusal::SealedUnit { unit: 4096 }),
        ),
        (
            31,
            BlockWrite::Sealed,
            Err(AreaRefusal::SealedUnit { unit: 16_384 }),
        ),
        (
            63,
            BlockWrite::Atomic,
            Err(AreaRefusal::RootArea { unit: 32_768 }),
        ),
        (
            63,
            BlockWrite::Sealed,
            Err(AreaRefusal::SealedUnit { unit: 32_768 }),
        ),
    ];
    for (awupf, block_write, expected) in cells {
        let profile = profile(awupf);
        let built = Area::new(profile.clone(), units, block_write);
        let got = built
            .as_ref()
            .map(|area| area.layout().unit)
            .map_err(|refusal| *refusal);
        if got != expected {
            return Err(format!(
                "the area admitted a unit below 4096 bytes under Atomic or missed its cell: AWUPF {awupf} under {block_write:?}: {got:?}"
            ));
        }
        let Ok(area) = built else { continue };
        let blocks = units * 4096 / u64::from(area.layout().unit);
        for at in 0..blocks {
            let range = area.range(at);
            let whole = super::super::device::DeviceRange::new(
                at * u64::from(area.layout().unit),
                area.layout().unit,
            )
            .ok();
            if range != whole {
                return Err(format!("AWUPF {awupf} block {at}: {range:?}"));
            }
            let qualified = range.is_some_and(|range| profile.qualifies(range));
            if qualified != (block_write == BlockWrite::Atomic) {
                return Err(format!("AWUPF {awupf} block {at} qualifies: {qualified}"));
            }
        }
    }
    Ok(())
}

pub(crate) struct Planted;

impl Planted {
    fn arm(plant: Plant) -> Self {
        PLANT.set(Some(plant));
        Self
    }
}

/// Arms [`Plant::FoldCapped`] on the calling thread until the returned guard drops.
pub(crate) fn fold_capped() -> Planted {
    Planted::arm(Plant::FoldCapped)
}

pub(crate) fn skips_identity() -> Planted {
    Planted::arm(Plant::SkipsIdentity)
}

pub(crate) fn magic_alone() -> Planted {
    Planted::arm(Plant::MagicAlone)
}

impl Drop for Planted {
    fn drop(&mut self) {
        PLANT.set(None);
    }
}

#[test]
fn every_torn_landing_of_a_sealed_root_reads_old_new_or_root_invalid() {
    let sealed = area(BlockWrite::Sealed);
    for old in [
        sectored_root(&root(7), Slot::A),
        sectored_root(&continuation(7, 5), Slot::A),
        root_block(LAYOUT, &root(7), Slot::A),
        vec![0; UNIT_LEN],
        garbage(5),
    ] {
        let seen = root_matrix(&old).unwrap();
        let whole_old = probe(Crc32c::detect(), &sealed, &old, Slot::A).is_ok();
        assert_eq!(seen.iter().sum::<u32>(), LANDINGS);
        assert_eq!(
            (seen[0] > 0, seen[1] > 0, seen[2] > 0),
            (whole_old, true, true),
            "{seen:?}"
        );
    }
}

#[test]
fn every_torn_landing_of_a_checkpoint_unit_reads_old_new_or_unit_header_or_unit_chunk() {
    for unit in 0..2 {
        let seen = unit_matrix(unit).unwrap();
        assert_eq!(seen.iter().sum::<u32>(), 2 * LANDINGS);
        assert!(seen.iter().all(|&count| count > 0), "unit {unit}: {seen:?}");
    }
}

#[test]
fn every_torn_landing_of_a_delta_block_reads_old_new_or_block_header_or_block_chunk() {
    for zeroed in [false, true] {
        let seen = delta_matrix(zeroed).unwrap();
        assert_eq!(seen.iter().sum::<u32>(), 2 * LANDINGS);
        assert!(
            seen.iter().all(|&count| count > 0),
            "zeroed {zeroed}: {seen:?}"
        );
    }
}

#[test]
fn a_first_sector_split_at_each_byte_reads_old_new_or_root_invalid_on_a_sealed_area() {
    let refused_atomic = first_sector_splits().unwrap();
    assert!(
        refused_atomic > 0,
        "on an atomic area the same splits keep the baseline's refusals"
    );
}

#[test]
fn constructed_first_sectors_are_torn_on_a_sealed_area_and_whole_foreign_roots_keep_their_refusals()
{
    let crc = Crc32c::detect();
    let (sealed, atomic) = (area(BlockWrite::Sealed), area(BlockWrite::Atomic));
    let new = root_block(LAYOUT, &root(9), Slot::A);
    let mut version = new.clone();
    version[8..10].copy_from_slice(&0x8003u16.to_le_bytes());
    let mut layout = new.clone();
    layout[16..24].copy_from_slice(&8u64.to_le_bytes());
    for (torn, baseline) in [
        (&version, Undecodable::Unsupported { version: 0x8003 }),
        (&layout, Undecodable::ForeignLayout),
    ] {
        assert_eq!(
            probe(crc, &sealed, torn, Slot::A),
            Err(Undecodable::Invalid)
        );
        assert_eq!(probe(crc, &atomic, torn, Slot::A), Err(baseline));
        assert_eq!(decode(crc, LAYOUT, torn, Slot::A), Err(baseline));
    }
    let (mut whole_version, mut whole_layout) = (version.clone(), layout.clone());
    reseal(&mut whole_version);
    reseal(&mut whole_layout);
    let mut role = version.clone();
    role[10] = 2;
    reseal(&mut role);
    for (whole, refusal) in [
        (&whole_version, Undecodable::Foreign { version: 0x8003 }),
        (&whole_layout, Undecodable::ForeignLayout),
        (&role, Undecodable::Unsupported { version: 0x8003 }),
    ] {
        for area in [&sealed, &atomic] {
            assert_eq!(probe(crc, area, whole, Slot::A), Err(refusal));
        }
    }
}

#[test]
fn the_area_admits_a_unit_below_4096_bytes_only_as_sealed_blocks() {
    area_table().unwrap();
}

#[test]
fn a_block_opener_that_skips_its_crc_fails_the_root_matrix() {
    let _planted = Planted::arm(Plant::OpenSkipsCrc);
    let failed = root_matrix(&sectored_root(&root(7), Slot::A)).unwrap_err();
    assert!(
        failed.starts_with("a torn root landing decoded as a root"),
        "{failed}"
    );
}

#[test]
fn a_delta_decode_that_skips_its_chunk_crc_fails_the_delta_matrix() {
    let _planted = Planted::arm(Plant::DeltaSkipsChunk);
    let failed = delta_matrix(false).unwrap_err();
    assert!(
        failed.starts_with("a torn delta landing decoded as a block"),
        "{failed}"
    );
}

#[test]
fn an_area_that_admits_sealed_blocks_under_atomic_fails_the_area_table() {
    let _planted = Planted::arm(Plant::AtomicAdmitsSealed);
    let failed = area_table().unwrap_err();
    assert!(
        failed.starts_with("the area admitted a unit below 4096 bytes under Atomic")
            && failed.contains("AWUPF 0 under Atomic"),
        "{failed}"
    );
}

#[test]
fn area_refusal_sealed_unit_refuses_the_sealed_verdict_on_a_unit_of_4096_bytes_or_more() {
    for (awupf, unit) in [(7, 4096), (15, 8192), (31, 16_384), (63, 32_768)] {
        assert_eq!(
            Area::new(profile(awupf), LAYOUT.metadata_units, BlockWrite::Sealed),
            Err(AreaRefusal::SealedUnit { unit }),
        );
    }
    assert!(Area::new(profile(3), LAYOUT.metadata_units, BlockWrite::Sealed).is_ok());
}

fn recording(unit: u32) -> Vec<u8> {
    let mut first = root_block(LAYOUT, &root(9), Slot::A);
    first[12..16].copy_from_slice(&unit.to_le_bytes());
    first
}

#[test]
fn a_candidate_whose_byte_offset_passes_32_bits_reads_no_root_over_a_first_block_that_records_8192_bytes()
 {
    let (crc, sealed) = (Crc32c::detect(), area(BlockWrite::Sealed));
    let first = recording(8192);
    for block in [1 << 20, (1 << 20) + 2, 1 << 52, (1 << 52) + 2, u64::MAX] {
        let fed = Wide::candidate(block).feed(crc, &sealed, &first);
        assert!(
            matches!(fed, Probe::Decoded(Err(Undecodable::Invalid))),
            "a candidate at block {block} takes a header of 8,192 bytes: {fed:?}"
        );
    }
}

#[test]
fn a_candidate_at_blocks_2_to_64_takes_the_header_that_records_its_own_byte_offset_alone() {
    let (crc, sealed) = (Crc32c::detect(), area(BlockWrite::Sealed));
    for block in 2..=64u64 {
        let own = u32::try_from(block * 4096).unwrap();
        let fed = Wide::candidate(block).feed(crc, &sealed, &recording(own));
        let Probe::Read(wide) = fed else {
            panic!("block {block}: a header of {own} bytes begins no fold: {fed:?}");
        };
        assert_eq!((wide.unit(), wide.block()), (Some(own), block + 1));
        let other = if block == 2 { 12_288 } else { 8192 };
        let fed = Wide::candidate(block).feed(crc, &sealed, &recording(other));
        assert!(
            matches!(fed, Probe::Decoded(Err(Undecodable::Invalid))),
            "block {block} takes a header of {other} bytes: {fed:?}"
        );
    }
}

#[test]
fn a_candidate_begins_under_the_area_of_its_first_block_and_panics_on_a_continuation_of_another_length()
 {
    let (crc, sealed) = (Crc32c::detect(), area(BlockWrite::Sealed));
    let wider = wider();
    let first = |len: usize, unit: u32| {
        let mut first = vec![0u8; len];
        first[..16].copy_from_slice(&recording(unit)[..16]);
        first
    };
    let layout = Layout {
        unit: 16_384,
        ..LAYOUT
    };
    let whole = root_block(layout, &continuation(9, 5), Slot::B);
    assert_ne!(
        whole[8192..],
        [0; 8192],
        "premise: the second half of the whole root holds its history"
    );
    let begun = || match Wide::candidate(2).feed(crc, &wider, &whole[..8192]) {
        Probe::Read(wide) => wide,
        fed => panic!("the candidate at block 2 begins no fold under its area: {fed:?}"),
    };
    let wide = begun();
    assert_eq!((wide.unit(), wide.block()), (Some(16_384), 3));
    let fed = Wide::candidate(2).feed(crc, &sealed, &first(4096, 8192));
    let Probe::Read(wide) = fed else {
        panic!(
            "block 2 of the 4,096-byte area: the header that records the fed area's offset begins no fold: {fed:?}"
        );
    };
    assert_eq!((wide.unit(), wide.block()), (Some(8192), 3));
    let mut other_magic = first(4096, 8192);
    other_magic[0] ^= 0xff;
    let refused = [
        (
            "byte 8,192 of the 4,096-byte area under a header of 16,384",
            &sealed,
            (2, 8192),
            first(4096, 16_384),
        ),
        (
            "byte 8,192 of the 4,096-byte area over a zeroed block",
            &sealed,
            (2, 8192),
            vec![0; 4096],
        ),
        (
            "byte 8,192 of the 4,096-byte area under another magic",
            &sealed,
            (2, 8192),
            other_magic,
        ),
        (
            "byte 2^31 of the 4,096-byte area, above the bytes a fold admits, under a header of 2^31",
            &sealed,
            (1 << 19, 1 << 31),
            first(4096, 1 << 31),
        ),
        (
            "byte 2^32 of the 8,192-byte area, past 32 bits, under a header of 2^31 that a fold also refuses",
            &wider,
            (1 << 19, 1 << 32),
            first(8192, 1 << 31),
        ),
        (
            "byte 2^32 + 16,384 of the 4,096-byte area, past 32 bits, under a header of its low 32 bits",
            &sealed,
            (PAST / 4096, PAST),
            first(4096, 16_384),
        ),
        (
            "byte 2^32 + 16,384 of the 8,192-byte area, past 32 bits, under a header of its low 32 bits",
            &wider,
            (PAST / 8192, PAST),
            first(8192, 16_384),
        ),
    ];
    const PAST: u64 = (1 << 32) + 16_384;
    const { assert!(PAST > u32::MAX as u64 && PAST as u32 == 16_384) };
    const { assert!((1u32 << 31) > super::block::WIDER_READ) };
    for (case, under, (block, offset), bytes) in refused {
        assert_eq!(
            block * u64::from(under.layout().unit),
            offset,
            "premise: {case}"
        );
        let fed = Wide::candidate(block).feed(crc, under, &bytes);
        assert!(
            matches!(fed, Probe::Decoded(Err(Undecodable::Invalid))),
            "{case}: {fed:?}"
        );
    }
    let fed = begun().feed(crc, &wider, &whole[8192..]);
    assert!(
        matches!(fed, Probe::Decoded(Err(Undecodable::ForeignLayout))),
        "the second half of the whole root of 16,384 bytes ends the fold on its crc: {fed:?}"
    );
    let fed = begun().feed(crc, &wider, &[0; 8192]);
    assert!(
        matches!(fed, Probe::Decoded(Err(Undecodable::Invalid))),
        "a zeroed second half fails the crc over the whole root: {fed:?}"
    );
    panics_at(
        "the second half fed under the 4,096-byte area",
        "recovery/root.rs:",
        "a continuation is one area unit: block 3\\n  left: 8192\\n right: 4096",
        || begun().feed(crc, &sealed, &whole[8192..]),
    );
    panics_at(
        "a zeroed second half, which fails the crc, fed under the 4,096-byte area",
        "recovery/root.rs:",
        "a continuation is one area unit: block 3\\n  left: 8192\\n right: 4096",
        || begun().feed(crc, &sealed, &[0; 8192]),
    );
    for len in [4096, 8191, 8193, 16_384] {
        let case = format!("a continuation of {len} bytes");
        panics_at(&case, "recovery/block.rs:", "a piece is one unit", || {
            begun().feed(crc, &sealed, &vec![0; len])
        });
    }
}

#[test]
fn a_wide_read_panics_on_a_continuation_of_another_length_than_the_area_unit() {
    let (crc, sealed, wider) = (Crc32c::detect(), area(BlockWrite::Sealed), wider());
    let slot_a = || match super::root::probe(crc, &sealed, &recording(12_288), Slot::A, true) {
        Probe::Read(wide) => wide,
        other => panic!("slot A's header of 12,288 bytes begins no fold: {other:?}"),
    };
    let slot_b = || match Wide::candidate(3).feed(crc, &sealed, &recording(12_288)) {
        Probe::Read(wide) => wide,
        other => panic!("the candidate at block 3 begins no fold: {other:?}"),
    };
    let second = |wide: Wide| match wide.feed(crc, &sealed, &[0; 4096]) {
        Probe::Read(wide) => wide,
        other => panic!("the second of three pieces ends the fold: {other:?}"),
    };
    for (slot, wide) in [("A", &slot_a as &dyn Fn() -> Wide), ("B", &slot_b)] {
        for (piece, last) in [("second", false), ("last", true)] {
            for len in [4095, 4097, 8192] {
                let wide = if last { second(wide()) } else { wide() };
                let case = format!("slot {slot}: a {len}-byte {piece} piece");
                panics_at(&case, "recovery/block.rs:", "a piece is one unit", || {
                    wide.feed(crc, &sealed, &vec![0; len])
                });
            }
        }
        let case = format!("slot {slot}: an 8192-byte second piece under the 8,192-byte area");
        panics_at(&case, "recovery/block.rs:", "a piece is one unit", || {
            wide().feed(crc, &wider, &[0; 8192])
        });
        let case = format!("slot {slot}: a 4096-byte second piece under the 8,192-byte area");
        let wide_read = wide();
        let text = format!(
            "a continuation is one area unit: block {}\\n  left: 4096\\n right: 8192",
            wide_read.block()
        );
        panics_at(&case, "recovery/root.rs:", &text, || {
            wide_read.feed(crc, &wider, &[0; 4096])
        });
        let whole = second(wide()).feed(crc, &sealed, &[0; 4096]);
        assert!(
            matches!(whole, Probe::Decoded(Err(Undecodable::Invalid))),
            "slot {slot}: {whole:?}"
        );
    }
}

#[test]
fn a_fold_begins_over_no_first_piece_shorter_than_the_block_header() {
    let crc = Crc32c::detect();
    let magic = recording(8192);
    for unit in [4u32, 8, 16, 67, 68, 143] {
        let layout = Layout {
            unit,
            metadata_units: 16,
        };
        let mut first = vec![0u8; unit as usize];
        let held = first.len().min(8);
        first[..held].copy_from_slice(&magic[..held]);
        if unit >= 16 {
            first[12..16].copy_from_slice(&(2 * unit).to_le_bytes());
        }
        let fold = Fold::begin(crc, layout, &first, Role::Root, None);
        assert!(fold.is_none(), "unit {unit}: {fold:?}");
    }
}

#[test]
fn a_fold_begins_over_no_first_piece_shorter_than_a_head_and_a_trailer() {
    let crc = Crc32c::detect();
    let first = |unit: u32| {
        let mut first = vec![0u8; unit as usize];
        first[..16].copy_from_slice(&recording(2 * unit)[..16]);
        let layout = Layout {
            unit,
            metadata_units: 16,
        };
        Fold::begin(crc, layout, &first, Role::Root, None)
    };
    for unit in 144..=151u32 {
        let fold = first(unit);
        assert!(fold.is_none(), "unit {unit}: {fold:?}");
    }
    assert_eq!(first(152).map(|fold| fold.unit()), Some(304));
}

#[test]
fn a_fold_begins_over_no_first_piece_of_another_length_than_the_layout_unit() {
    let crc = Crc32c::detect();
    let first = recording(8192);
    let begin = |first: &[u8]| Fold::begin(crc, LAYOUT, first, Role::Root, None);
    assert_eq!(begin(&first).map(|fold| fold.unit()), Some(8192));
    let mut longer = first.clone();
    longer.push(0);
    let mut double = first.clone();
    double.resize(8192, 0);
    for other in [&first[..4095], &longer[..], &double[..]] {
        let fold = begin(other);
        assert!(fold.is_none(), "{} bytes: {fold:?}", other.len());
    }
}

#[test]
fn a_candidate_fed_a_first_block_of_another_length_than_the_area_unit_panics() {
    let (crc, sealed, wider) = (Crc32c::detect(), area(BlockWrite::Sealed), wider());
    let first = recording(8192);
    let fed = Wide::candidate(2).feed(crc, &sealed, &first);
    let Probe::Read(wide) = fed else {
        panic!("a first block of one unit begins no fold: {fed:?}");
    };
    assert_eq!((wide.unit(), wide.block()), (Some(8192), 3));
    let mut longer = first.clone();
    longer.push(0);
    let mut double = first.clone();
    double.resize(8192, 0);
    let zeros = [0u8; 4095];
    let short = super::block::HEAD + super::block::TRAILER - 1;
    let rows = [
        ("one byte short", &sealed, 2, &first[..4095]),
        ("one byte long", &sealed, 2, &longer[..]),
        ("two units long", &sealed, 2, &double[..]),
        ("one byte short with no magic", &sealed, 2, &zeros[..]),
        (
            "shorter than a head and a trailer",
            &sealed,
            2,
            &first[..short],
        ),
        (
            "one byte short past 32 bits",
            &sealed,
            1 << 20,
            &first[..4095],
        ),
        (
            "one byte short at an offset past 64 bits",
            &sealed,
            u64::MAX,
            &first[..4095],
        ),
        ("one unit of the 4,096-byte area", &wider, 2, &first[..]),
    ];
    assert!(
        (1u64 << 20) * u64::from(sealed.layout().unit) > u64::from(u32::MAX),
        "premise: block 2^20 of the 4,096-byte area lies past 32 bits"
    );
    assert_eq!(
        u64::MAX.checked_mul(u64::from(sealed.layout().unit)),
        None,
        "premise: the byte offset of block u64::MAX of the 4,096-byte area overflows 64 bits"
    );
    assert_eq!(
        &first[..8],
        &recording(8192)[..8],
        "premise: the root magic"
    );
    for (label, under, block, other) in rows {
        let unit = under.layout().unit;
        let case = format!(
            "{label}: a first block of {} bytes at block {block} of the {unit}-byte area",
            other.len()
        );
        let text = format!(
            "a first block is one area unit: candidate block {block}\\n  left: {}\\n right: {unit}",
            other.len()
        );
        panics_at(&case, "recovery/root.rs:", &text, || {
            Wide::candidate(block).feed(crc, under, other)
        });
    }
}

/// `wider` shares the metadata prefix with [`area`].
fn wider() -> Area {
    let wider = Area::new(profile(15), LAYOUT.metadata_units, BlockWrite::Atomic)
        .expect("the area admits the prefix");
    assert_eq!(wider.layout().unit, 8192);
    wider
}

fn panics_at(case: &str, file: &str, text: &str, feed: impl FnOnce() -> Probe) {
    match crate::sim::unwind::caught(feed) {
        Err(panic) => assert!(
            panic.contains(file) && panic.contains(text),
            "{case} panicked with {panic:?}"
        ),
        Ok(fed) => panic!("{case} returned {fed:?}"),
    }
}

#[test]
fn a_warm_probe_decodes_slot_a_on_the_bytes_held_where_a_cold_probe_starts_the_wider_read() {
    let (crc, sealed) = (Crc32c::detect(), area(BlockWrite::Sealed));
    let first = recording(8192);
    let cold = super::root::probe(crc, &sealed, &first, Slot::A, true);
    assert!(matches!(cold, Probe::Read(_)), "{cold:?}");
    let warm = super::root::probe(crc, &sealed, &first, Slot::A, false);
    assert!(
        matches!(warm, Probe::Decoded(Err(Undecodable::Invalid))),
        "{warm:?}"
    );
    let mut whole = recording(8192);
    whole[8..10].copy_from_slice(&0x8003u16.to_le_bytes());
    reseal(&mut whole);
    let cold = super::root::probe(crc, &sealed, &whole, Slot::A, true);
    assert!(matches!(cold, Probe::Read(_)), "{cold:?}");
    let warm = super::root::probe(crc, &sealed, &whole, Slot::A, false);
    assert!(
        matches!(
            warm,
            Probe::Decoded(Err(Undecodable::Foreign { version: 0x8003 }))
        ),
        "{warm:?}"
    );
}
