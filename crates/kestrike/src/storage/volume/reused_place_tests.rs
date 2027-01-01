use crate::failover::records::{ShardRecord, VolumeRecord};
use crate::failover::restart::tests as restart_tests;
use crate::failover::takeover::tests::{
    Card, a_holds_c_registered, c_host, c_pair, fence_owner, stored_c, takeover_of, with_c,
};
use crate::storage::device::Operation;
use crate::storage::device::sim::Captured;
use crate::storage::lookup::LookupError;
use crate::storage::lookup_tests::lookup;
use crate::storage::record::{RecordIdentity, RecordLayout};
use crate::storage::seeded::SplitMix64;
use crate::storage::store_tests::client;
use crate::storage::volume_fixture::{BUFFER, identity_bytes, matching, read_back};
use crate::storage::warm_sim::{
    CAPS, append_suffix, attach_successor, block_unit, layout as records_layout, object_key,
    prefix, removal_of, shard_store, storage, tenure_a_with, tick,
};
use crate::storage::{
    ExtentLocator, IO_UNIT, MetadataOutcome, ReadStatus, Readiness, ServingAuthority,
};

use super::gate_fixture::{ZeroClock, arena_with, bounds_of, limits};
use super::helpers::PARK;

const COUNT: u8 = 6;
const OLD: u8 = COUNT;
const BODY: usize = 20_000;
const COMMAND: usize = BUFFER as usize;

fn content(n: u8) -> Vec<u8> {
    let body = if n == OLD { BODY } else { 40 };
    let bytes = (0..body).map(|at| n ^ (at as u8).wrapping_mul(31));
    object_key(n)[..4].iter().copied().chain(bytes).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Nothing,
    FirstPayload,
    FirstCommand {
        grain: usize,
        landing: Landing,
        rest: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Landing {
    Run { from: usize, to: usize },
    Drawn(u64),
}

const SECTOR: usize = 512;

fn lay(held: &mut [u8], later: &[u8], grain: usize, landing: Landing) {
    for (index, (held, later)) in held.chunks_mut(grain).zip(later.chunks(grain)).enumerate() {
        let kind = match landing {
            Landing::Run { from, to } => u64::from((from..to).contains(&index)),
            Landing::Drawn(seed) => {
                let kinds = if grain == SECTOR { 3 } else { 2 };
                let stream = (index as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
                SplitMix64::new(seed ^ stream).below(kinds)
            }
        };
        match kind {
            0 => {}
            1 => held.copy_from_slice(later),
            _ => held.iter_mut().for_each(|byte| *byte ^= 0x5A),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Body {
    Same,
    Other,
    Matching,
}

#[derive(Debug, PartialEq, Eq)]
enum Old {
    Missing,
    Read(ReadStatus, Vec<u8>),
}

#[derive(Debug)]
struct Seen {
    live: bool,
    installed: u64,
    old: Old,
    exact: Vec<u8>,
    later: Vec<u8>,
    layout: RecordLayout,
    extent: [Vec<u8>; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Road {
    Warm,
    Cold,
}

pub(super) fn store_naming_no_checkpoint() -> crate::storage::store::sim::Shared {
    restart_tests::store(
        ShardRecord {
            standby: Some(c_host()),
            checkpoint: None,
            ..restart_tests::shard_record(4)
        },
        VolumeRecord {
            layout: records_layout(),
            ..with_c()
        },
    )
}

struct Capped;

impl Capped {
    fn hold() -> Self {
        CAPS.with(|caps| caps.set(Some((16, BODY))));
        Self
    }
}

impl Drop for Capped {
    fn drop(&mut self) {
        CAPS.with(|caps| caps.set(None));
    }
}

fn later_payload(layout: &RecordLayout, old: &[u8], body: Body) -> Vec<u8> {
    let header = layout.header_bytes();
    let unit = header.next_multiple_of(IO_UNIT);
    let mut payload = old.to_vec();
    match body {
        Body::Same => {}
        Body::Other => payload[4..].iter_mut().for_each(|byte| *byte = !*byte),
        Body::Matching => {
            for index in 0..layout.chunk_count() {
                let chunk = layout.chunk(index).expect("a chunk of the record");
                let (start, end) = (chunk.start as usize, chunk.end as usize);
                let (from, to) = (start.max(unit - header), end.min(COMMAND - header));
                if from + 5 <= to {
                    let crafted = matching(&old[start..end], from - start);
                    payload[start..end].copy_from_slice(&crafted);
                }
            }
        }
    }
    payload
}

fn recovered(removal: bool, part: Part, body: Body) -> Seen {
    opened(Road::Warm, removal, part, body)
}

fn opened(road: Road, removal: bool, part: Part, body: Body) -> Seen {
    let _capped = Capped::hold();
    let a = tenure_a_with(COUNT, content);
    let records = match road {
        Road::Warm => shard_store(a.named, false),
        Road::Cold => store_naming_no_checkpoint(),
    };
    let entry = (a.entries.iter())
        .find(|entry| entry.key == object_key(OLD))
        .expect("the capture holds the old entry")
        .clone();
    let storage = storage(1);
    let old = content(OLD);
    let layout = storage.record.layout(4, BODY as u32);
    let later = later_payload(&layout, &old, body);
    let identity = RecordIdentity {
        key: entry.key,
        allocation: entry.allocation + 1,
        session: entry.session,
        version: entry.version + 1,
    };
    let record = identity_bytes(&storage, &identity, &later[..4], &later[4..]);
    let unit = layout.header_bytes().next_multiple_of(IO_UNIT);
    let landed = match part {
        Part::Nothing | Part::FirstCommand { .. } => 0..0,
        Part::FirstPayload => unit..COMMAND,
    };
    let locator = ExtentLocator::from_bits(entry.extents[0]);
    let at = (prefix() + locator.start_unit()) as usize * IO_UNIT;
    let held = a.media.borrow()[at..at + record.len()].to_vec();
    a.media.borrow_mut()[at + landed.start..at + landed.end].copy_from_slice(&record[landed]);
    if let Part::FirstCommand {
        grain,
        landing,
        rest,
    } = part
    {
        let mut media = a.media.borrow_mut();
        lay(
            &mut media[at..at + COMMAND],
            &record[..COMMAND],
            grain,
            landing,
        );
        if rest {
            media[at + COMMAND..at + record.len()].copy_from_slice(&record[COMMAND..]);
        }
    }
    let laid = a.media.borrow()[at..at + record.len()].to_vec();
    if removal {
        let appended = append_suffix(&records, 0, &[removal_of(&entry)], false);
        assert!(
            appended.unreserved.is_none() && appended.blocks.len() == 1,
            "premise: the owner's suffix holds one sealed REMOVE block"
        );
        for (lsn, bytes) in &appended.blocks {
            let at = block_unit(*lsn) as usize * IO_UNIT;
            a.media.borrow_mut()[at..at + IO_UNIT].copy_from_slice(bytes);
        }
    }

    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    fence_owner(&records);
    let taken = takeover_of(&records, c_host())
        .run(&mut client(&records), &stored_c(), &mut card)
        .expect("the takeover");
    let own = taken.fenced().own();
    let (authority, _fencing) =
        ServingAuthority::restarted(bounds_of(limits()), Box::new(ZeroClock), taken);
    let buffers = arena_with(4, 9);
    let (mut volume, control, _) = attach_successor(&storage, &buffers, &a.media, authority, own);
    PARK.with(|park| park.set(true));
    for _ in 0..128 {
        if !volume.readiness().initializing() {
            break;
        }
        tick(&mut volume, &control);
    }
    let live = volume.metadata_outcome() == MetadataOutcome::Open
        && match volume.begin_replay(storage.feed_contract(), 0) {
            Ok(Readiness::Replaying) => volume.complete_replay() == Ok(Readiness::Live),
            began => began == Ok(Readiness::Live),
        };
    let installed = volume.recovery_report().warm.installed;
    let (mut seen, mut exact) = (Old::Missing, Vec::new());
    if live {
        let mut reader = storage.register().expect("a registration");
        for n in 1..=COUNT {
            match lookup(&mut reader, &object_key(n), 4) {
                Ok(lease) => {
                    let delivered = read_back(&mut volume, &control, &lease);
                    if n == OLD {
                        seen = Old::Read(delivered.status, delivered.bytes);
                    } else if delivered.status == ReadStatus::Complete
                        && delivered.bytes == content(n)
                    {
                        exact.push(n);
                    }
                }
                Err(LookupError::Missing) => {}
                Err(_) => panic!("object {n}: the lookup ended other than found or missing"),
            }
        }
    }
    PARK.with(|park| park.set(false));
    Seen {
        live,
        installed,
        old: seen,
        exact,
        later,
        layout,
        extent: [held, laid],
    }
}

fn others() -> Vec<u8> {
    (1..COUNT).collect()
}

#[test]
fn a_removal_on_the_media_keeps_the_units_a_later_fill_landed_behind_its_header_s_out_of_every_read()
 {
    let old = content(OLD);
    let restored = recovered(false, Part::FirstPayload, Body::Matching);
    assert!(restored.live && restored.later != old);
    assert_eq!(
        restored.old,
        Old::Read(ReadStatus::Complete, restored.later.clone()),
        "premise: the body matches the old chunks' checksums, so a restored entry reads it whole"
    );

    let excluded = recovered(true, Part::FirstPayload, Body::Matching);
    assert_eq!(
        (
            excluded.live,
            excluded.installed,
            &excluded.old,
            &excluded.exact
        ),
        (true, u64::from(COUNT) - 1, &Old::Missing, &others()),
        "a cut that landed the first command's units behind the header's"
    );

    let cut = recovered(true, Part::Nothing, Body::Same);
    assert_eq!(
        (cut.live, cut.installed, &cut.old, &cut.exact),
        (true, u64::from(COUNT) - 1, &Old::Missing, &others()),
        "a cut between the removal's record and the fill's first write"
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owed {
    NothingBehindTheHeader,
    ChunksAheadOf(u32),
    Whole,
}

fn owes(layout: &RecordLayout, [held, laid]: &[Vec<u8>; 2]) -> Owed {
    let header = layout.header_bytes();
    if held[..header] != laid[..header] {
        return Owed::NothingBehindTheHeader;
    }
    let changed = (0..layout.chunk_count()).find(|&index| {
        let chunk = layout.chunk(index).expect("a chunk of the record");
        let bytes = header + chunk.start as usize..header + chunk.end as usize;
        held[bytes.clone()] != laid[bytes]
    });
    changed.map_or(Owed::Whole, Owed::ChunksAheadOf)
}

fn reads_as_owed(seen: &Seen, old: &[u8]) -> Option<Owed> {
    let owed = owes(&seen.layout, &seen.extent);
    let agrees = match (owed, &seen.old) {
        (Owed::NothingBehindTheHeader, Old::Read(ReadStatus::HeaderMismatch(_), bytes)) => {
            bytes.is_empty()
        }
        (Owed::ChunksAheadOf(index), Old::Read(ReadStatus::ChunkMismatch { index: at }, bytes)) => {
            let chunk = seen.layout.chunk(index).expect("a chunk of the record");
            *at == index && bytes[..] == old[..chunk.start as usize]
        }
        (Owed::Whole, Old::Read(ReadStatus::Complete, bytes)) => bytes[..] == old[..],
        _ => false,
    };
    agrees.then_some(owed)
}

fn first_command(grain: usize, landing: Landing, rest: bool) -> Part {
    Part::FirstCommand {
        grain,
        landing,
        rest,
    }
}

#[test]
fn an_older_entry_restored_over_a_later_fill_s_first_command_cut_between_two_units_or_two_sectors_hands_off_none_of_that_fill_s_bytes()
 {
    let old = content(OLD);
    for grain in [IO_UNIT, SECTOR] {
        let grains = COMMAND / grain;
        let (mut at_the_header, mut at_a_chunk, mut behind_whole_chunks) = (0, 0, 0);
        for cut in 1..grains {
            for (from, to) in [(0, cut), (cut, grains)] {
                for rest in [false, true] {
                    let part = first_command(grain, Landing::Run { from, to }, rest);
                    let seen = recovered(false, part, Body::Other);
                    let said = format!(
                        "grains of {grain} bytes, the later fill's grains {from}..{to} of {grains} landed, its second command {rest}"
                    );
                    assert_eq!(
                        (seen.live, seen.installed, &seen.exact),
                        (true, u64::from(COUNT), &others()),
                        "{said}: the warm start restores every entry and reads the other objects whole"
                    );
                    let Some(owed) = reads_as_owed(&seen, &old) else {
                        panic!(
                            "{said}: the restored entry read {:?}, {} bytes, where the extent owes {:?}",
                            match &seen.old {
                                Old::Read(status, _) => Some(*status),
                                Old::Missing => None,
                            },
                            match &seen.old {
                                Old::Read(_, bytes) => bytes.len(),
                                Old::Missing => 0,
                            },
                            owes(&seen.layout, &seen.extent)
                        );
                    };
                    match owed {
                        Owed::NothingBehindTheHeader => at_the_header += 1,
                        Owed::ChunksAheadOf(0) => at_a_chunk += 1,
                        Owed::ChunksAheadOf(_) => behind_whole_chunks += 1,
                        Owed::Whole => panic!("{said}: premise: the cut changed the record"),
                    }
                    assert_eq!(
                        from == 0,
                        owed == Owed::NothingBehindTheHeader,
                        "{said}: a landing that begins at the command's first grain puts the later header over the old pages, and no other landing touches the header"
                    );
                }
            }
        }
        assert!(
            at_the_header == 2 * (grains - 1) && at_a_chunk > 0 && behind_whole_chunks > 0,
            "grains of {grain} bytes: {at_the_header} reads ended at the header, {at_a_chunk} at the first chunk and {behind_whole_chunks} behind whole chunks of the old object"
        );
    }
}

#[test]
fn drawn_landings_of_a_later_fill_s_first_command_by_units_and_by_sectors_hand_off_none_of_that_fill_s_bytes()
 {
    let old = content(OLD);
    for grain in [IO_UNIT, SECTOR] {
        let (mut at_the_header, mut at_a_chunk) = (0, 0);
        for seed in 0..256 {
            let rest = seed % 2 == 1;
            let part = first_command(grain, Landing::Drawn(seed), rest);
            let seen = recovered(false, part, Body::Other);
            assert_eq!(
                (seen.live, seen.installed, &seen.exact),
                (true, u64::from(COUNT), &others()),
                "grains of {grain} bytes, seed {seed}: the warm start restores every entry"
            );
            let owed = reads_as_owed(&seen, &old).unwrap_or_else(|| {
                panic!(
                    "grains of {grain} bytes, seed {seed}: the restored entry read {:?} where the extent owes {:?}",
                    match &seen.old {
                        Old::Read(status, bytes) => Some((*status, bytes.len())),
                        Old::Missing => None,
                    },
                    owes(&seen.layout, &seen.extent)
                )
            });
            match owed {
                Owed::NothingBehindTheHeader => at_the_header += 1,
                Owed::ChunksAheadOf(_) => at_a_chunk += 1,
                Owed::Whole => {}
            }
        }
        assert!(
            at_the_header >= 64 && at_a_chunk >= 32,
            "grains of {grain} bytes: of 256 drawn landings {at_the_header} changed the header and {at_a_chunk} a chunk behind an old header"
        );
    }
}

#[test]
fn a_removal_on_the_media_or_a_cold_open_keeps_a_later_fill_s_cut_first_command_out_of_every_read()
{
    for grain in [IO_UNIT, SECTOR] {
        let grains = COMMAND / grain;
        let cuts = (1..grains).map(|cut| Landing::Run { from: 0, to: cut });
        for landing in cuts.chain((0..16).map(Landing::Drawn)) {
            for rest in [false, true] {
                let part = first_command(grain, landing, rest);
                let said = format!(
                    "grains of {grain} bytes, {landing:?}, the later fill's second command {rest}"
                );
                let removed = recovered(true, part, Body::Other);
                assert_eq!(
                    (
                        removed.live,
                        removed.installed,
                        &removed.old,
                        &removed.exact
                    ),
                    (true, u64::from(COUNT) - 1, &Old::Missing, &others()),
                    "{said}: behind the removal's block the warm start restores no entry of the key"
                );
                let cold = opened(Road::Cold, false, part, Body::Other);
                assert_eq!(
                    (cold.live, cold.installed, &cold.old, &cold.exact),
                    (true, 0, &Old::Missing, &Vec::new()),
                    "{said}: a cold open installs no entry"
                );
            }
        }
    }
}

const NVME_COMMAND: usize = 131_072;

const NVME_BODY: usize = 200_000;

fn read_in_order<'s>(
    device: &mut crate::storage::volume_fixture::Device<'s, '_>,
    lease: &crate::storage::ExtentLease<'s, crate::storage::test_platform::TestPlatform>,
    extent: &std::ops::Range<u64>,
    second_first: bool,
) -> (ReadStatus, Vec<u8>) {
    use crate::storage::volume_fixture::{drive, step};
    device.control.clear_capture();
    let op = (device.volume)
        .read(lease.duplicate(), u64::MAX)
        .expect("premise: the volume admits the read");
    assert!(
        matches!(
            device.volume.grant_read(op),
            Ok(crate::storage::Grant::Added)
        ),
        "premise: the grant in the read's first turn is taken"
    );
    let asked: Vec<_> = (device.control.capture().events.iter())
        .filter_map(|event| match *event {
            Captured::Submitted {
                token,
                operation: Operation::Read,
                device: range,
                ..
            } if extent.contains(&range.start()) => Some((token, range.start() - extent.start)),
            _ => None,
        })
        .collect();
    assert_eq!(
        asked.iter().map(|asked| asked.1).collect::<Vec<_>>(),
        [0, NVME_COMMAND as u64],
        "premise: the read asks the object's two commands in its first turn"
    );
    if second_first {
        device.control.hold(asked[0].0);
        let mut out = Vec::with_capacity(8);
        for _ in 0..4 {
            step(&mut device.volume, &device.control, &mut out);
            assert!(
                out.is_empty(),
                "the volume hands off no event while the header's command is out: {out:?}"
            );
        }
        assert_eq!(
            device.control.outstanding(),
            1,
            "premise: the second command ended and the header's command is held"
        );
        device.control.release(asked[0].0);
    }
    let delivered = drive(&mut device.volume, &device.control, op);
    (delivered.status, delivered.bytes)
}

#[test]
fn on_nvme_a_later_fill_s_first_command_cut_between_two_units_or_two_sectors_hands_off_none_of_that_fill_s_bytes_in_either_order_of_the_object_s_two_reads()
 {
    use crate::bind::DeviceKind;
    use crate::storage::owner_fixture::{CHUNK_LEN, storage_of_extents};
    use crate::storage::publish_tests::{TRIES, budget, key};
    use crate::storage::test_platform::TestPlatform;
    use crate::storage::volume_fixture::{Device, OfKind, device_byte, maintenance_len, pools_on};
    use crate::storage::writable_tests::{bytes, reserve, reserve_at};
    use crate::storage::{AttachFacts, AttachShape, CacheVersion};
    let shape = AttachShape::expected(DeviceKind::Nvme, CHUNK_LEN);
    assert_eq!(
        shape.buffer_bytes as usize, NVME_COMMAND,
        "premise: a command of the kind nvme moves 131,072 bytes"
    );
    let storage = storage_of_extents(shape);
    let buffer = shape.buffer_bytes;
    let arena = pools_on(
        TestPlatform::heap(4096),
        (16, buffer),
        (16, buffer),
        maintenance_len(),
    );
    let nvme: fn(&mut AttachFacts) = |facts| facts.kind = DeviceKind::Nvme;
    let kind = OfKind::hold(nvme);
    let mut device = Device::shaped(&storage, &arena, shape);
    drop(kind);
    let (old, later) = (bytes(NVME_BODY, 1), bytes(NVME_BODY, 2));
    let placed = |slot: usize| {
        let locator = storage.live_pool().unwrap().records()[slot].locator();
        (
            device_byte(&storage, locator),
            locator.len_units() as usize * IO_UNIT,
        )
    };
    let mut fill =
        reserve(&storage, &key(1), 0, NVME_BODY).expect("premise: the object is admitted");
    let (at, len) = placed(fill.id().slot_index());
    device.fill(&mut fill, &old);
    let lease = fill
        .publish(&mut device.volume, u64::MAX, TRIES, &mut budget())
        .expect("premise: the object publishes");
    let held = device.control.device(at, len);
    let mut next = reserve_at(&storage, &key(1), CacheVersion(1), 0, NVME_BODY)
        .expect("premise: the later fill of the key is admitted");
    let (next_at, next_len) = placed(next.id().slot_index());
    device.fill(&mut next, &later);
    let record = device.control.device(next_at, next_len);
    next.abort();
    assert!(
        len == next_len && len > NVME_COMMAND && record != held,
        "premise: both records take the same units, more than one command, and differ"
    );
    let layout = storage.record.layout(0, NVME_BODY as u32);
    let extent = at as u64..(at + len) as u64;
    let mut ends = [0usize; 4];
    for grain in [IO_UNIT, SECTOR] {
        let grains = NVME_COMMAND / grain;
        let runs = (1..grains).flat_map(|cut| {
            [
                Landing::Run { from: 0, to: cut },
                Landing::Run {
                    from: cut,
                    to: grains,
                },
            ]
        });
        for landing in runs.chain((0..64).map(Landing::Drawn)) {
            for rest in [false, true] {
                let mut laid = held.clone();
                lay(
                    &mut laid[..NVME_COMMAND],
                    &record[..NVME_COMMAND],
                    grain,
                    landing,
                );
                if rest {
                    laid[NVME_COMMAND..].copy_from_slice(&record[NVME_COMMAND..]);
                }
                device.control.write_device(at, &laid);
                let owed = owes(&layout, &[held.clone(), laid]);
                for second_first in [false, true] {
                    let (status, read) = read_in_order(&mut device, &lease, &extent, second_first);
                    let agrees = match (owed, status) {
                        (Owed::NothingBehindTheHeader, ReadStatus::HeaderMismatch(_)) => {
                            read.is_empty()
                        }
                        (Owed::ChunksAheadOf(index), ReadStatus::ChunkMismatch { index: at }) => {
                            let chunk = layout.chunk(index).expect("a chunk of the record");
                            at == index && read[..] == old[..chunk.start as usize]
                        }
                        (Owed::Whole, ReadStatus::Complete) => read == old,
                        _ => false,
                    };
                    assert!(
                        agrees,
                        "grains of {grain} bytes, {landing:?}, the later fill's second command {rest}, the \
                         second read first {second_first}: the object read {status:?}, {} bytes, where the \
                         extent owes {owed:?}",
                        read.len()
                    );
                }
                ends[match owed {
                    Owed::NothingBehindTheHeader => 0,
                    Owed::ChunksAheadOf(0) => 1,
                    Owed::ChunksAheadOf(_) => 2,
                    Owed::Whole => 3,
                }] += 1;
            }
        }
    }
    assert!(
        ends[..3].iter().all(|&count| count >= 64),
        "too few landings ended a read at the header, at the first chunk or behind whole chunks of the \
         object: {ends:?}"
    );
}
