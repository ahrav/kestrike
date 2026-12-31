//! Reads of objects of several extents: a published sequence object built
//! by storage-level placement, each extent's record written by the
//! fixture, read through the volume under one right. Cases: exact bytes
//! with and without commands ahead crossing extent boundaries, buffers
//! large enough that a whole extent fits the commands ahead, buffers of a
//! whole extent, under which the commands ahead hold one extent each as
//! far as the volume reads ahead, nonzero
//! metadata, a busy pool gate at a boundary, a checksum-valid later extent
//! naming another context at each later index, a short or failed command
//! at a boundary, first headers whose lengths name another extent count, and a cancel with commands ahead across the boundary
//! that drains device and response-buffer custody separately. A planted
//! extent of other bytes, sealed with valid crcs, shows the exact-bytes
//! oracle rejects substituted payload.
//!
//! Reads by key: an object of three extents published through a fill in an
//! indexed storage and read through `Volume::read_key`. The read's `Done`
//! carries information exactly when the first extent's header verified: a
//! later extent's header mismatch carries the first extent's, which names
//! the object, and a first extent's header mismatch carries none and
//! exposes no byte.

use std::sync::atomic::Ordering;

use super::blocks::Block;
use super::config::StorageConfig;
use super::device::sim::{Event as SimEvent, Fault, SimControl};
use super::device::{DeviceStatus, Operation, PoolKind, RefusalReason, SubmitRefusal};
use super::gate::GateError;
use super::geometry::EXTENT_PAYLOAD;
use super::held::Held;
use super::layout::IO_UNIT;
use super::lease::ExtentLease;
use super::owner::Storage;
use super::owner_fixture::{
    publish, publish_sequence, sequence_storage, sequence_storage_with_metadata,
};
use super::placement::PlacementConfig;
use super::record::{
    Crc32c, ExtentPosition, HeaderMismatch, RecordConfig, RecordIdentity, encode_header,
};
use super::sequence_tests::{Object, built_for};
use super::test_platform::TestPlatform;
use super::volume::{
    Grant, KeyReadError, MAX_READ_AHEAD, ReadEvent, ReadOp, ReadRefusal, ReadStatus, Unread,
    VerifiedReadInfo,
};
use super::volume_fixture::{
    BUFFER, Device, SESSION, arena, arena_sized, arena_with, attach_shaped, attach_with, place,
    settle, step,
};
use super::word;
use super::{
    AllocationId, ExtentReservation, IDENTITY_UNREAD, Resident, WorkBudget, restart_sessions,
};

const KEY: [u8; 32] = [0x3c; 32];
/// The payload of an object's last extent, metadata included.
pub(crate) const LAST: usize = 100;
/// The storage's metadata cap.
pub(crate) const METADATA: usize = 40;

/// A storage of 768 units whose largest object has three extents, with one
/// arena root, `read_ahead` commands ahead per read and a read share of
/// four commands.
pub(crate) fn storage(read_ahead: u8) -> Storage<TestPlatform> {
    storage_of(read_ahead, 2, 3)
}

/// The storage of [`storage`] with `read_ops` read operations and a largest
/// object of `extents` extents; its read share grows past four commands
/// where the read-ahead needs it.
pub(super) fn storage_of(read_ahead: u8, read_ops: u32, extents: usize) -> Storage<TestPlatform> {
    let units = 768;
    let mut volume = crate::storage::test_volume(units * IO_UNIT, 4);
    volume.alloc_search_words = crate::storage::work_bound(units as u64, 4, 64);
    volume.block_roots = 1;
    volume.read_ahead = read_ahead;
    volume.read_ops = read_ops;
    // Room for the current command and every command ahead.
    volume.read_commands = 4.max(u32::from(read_ahead) + 1);
    let config = StorageConfig {
        page_size: 4096,
        engine_budget: 1 << 26,
        body_cap: (extents - 1) * EXTENT_PAYLOAD as usize + LAST,
        metadata_cap: Some(METADATA),
        lease_limit: 8,
        object_rights: 8,
        reader_limit: 2,
        volume,
    };
    Storage::initialize(
        &config.validate().unwrap(),
        &PlacementConfig { control_home: 0 },
        TestPlatform::heap(4096),
    )
    .unwrap()
}

pub(crate) fn budget() -> WorkBudget {
    WorkBudget::new(1 << 20)
}

/// The payload of an object of `count` extents, metadata first when it has
/// any: a byte pattern that changes every unit.
fn payload(count: u32) -> Vec<u8> {
    let len = (count as usize - 1) * EXTENT_PAYLOAD as usize + LAST;
    (0..len)
        .map(|at| (at % 251) as u8 ^ (at / 4096) as u8)
        .collect()
}

/// A change to an extent's identity and the mismatch it must produce.
type Change = (fn(&mut RecordIdentity), fn(HeaderMismatch) -> bool);

/// One change to each field of an extent's identity, by the field's name.
const CHANGES: [(&str, Change); 4] = [
    (
        "key",
        (
            |identity| identity.key[0] ^= 1,
            |m| m == HeaderMismatch::Key,
        ),
    ),
    (
        "allocation",
        (
            |identity| identity.allocation ^= 1,
            |m| matches!(m, HeaderMismatch::Allocation { .. }),
        ),
    ),
    (
        "session",
        (
            |identity| identity.session += 2,
            |m| matches!(m, HeaderMismatch::Session { .. }),
        ),
    ),
    (
        "cache version",
        (
            |identity| identity.version ^= 1,
            |m| matches!(m, HeaderMismatch::CacheVersion { .. }),
        ),
    ),
];

/// What the fixture writes differently at one extent.
#[derive(Clone, Copy)]
pub(crate) enum Plant {
    /// Seals the extent under the identity `change` makes.
    Identity(u32, fn(&mut RecordIdentity)),
    /// Seals the extent over other payload bytes, with valid crcs.
    Bytes(u32),
    /// Seals the first extent under whole lengths one extent shorter.
    Fewer,
}

/// A published object.
pub(super) struct Published<'s> {
    pub(super) resident: Resident<'s, TestPlatform>,
    pub(super) lease: ExtentLease<'s, TestPlatform>,
    object: Object,
    pub(super) payload: Vec<u8>,
}

/// A published object of `count` extents with `metadata` bytes of
/// metadata, built by storage-level placement, each extent's record
/// written by [`planted`]; `plant` writes one extent differently.
pub(super) fn published<'s>(
    storage: &'s Storage<TestPlatform>,
    control: &SimControl,
    count: u32,
    metadata: usize,
    plant: Option<Plant>,
) -> Published<'s> {
    let mut owner: ExtentReservation<'s, TestPlatform> = storage
        .reserve(Some(metadata), Some(LAST - metadata), &mut budget())
        .unwrap();
    owner.mark_written();
    let id = owner.id();
    let completed = owner.complete(KEY, u64::MAX, &mut budget()).ok().unwrap();
    let (resident, lease) = completed.handoff(&mut budget()).ok().unwrap();
    let (object, payload) = planted(storage, control, id, KEY, count, metadata, plant);
    Published {
        resident,
        lease,
        object,
        payload,
    }
}

/// The payload of the object [`planted`] builds for `id`: see there.
pub(crate) fn plant_sequence(
    storage: &Storage<TestPlatform>,
    control: &SimControl,
    id: AllocationId,
    key: [u8; 32],
    count: u32,
    metadata: usize,
    plant: Option<Plant>,
) -> Vec<u8> {
    planted(storage, control, id, key, count, metadata, plant).1
}

/// Extends the published object `id` names under `key`, whose one extent
/// holds the last [`LAST`] bytes of the payload, to `count` extents and
/// writes each extent's record at its locator with its own header: the
/// whole lengths, its index and its offset. `plant` writes one extent
/// differently. Returns the object and its payload, whose first `metadata`
/// bytes are metadata.
fn planted(
    storage: &Storage<TestPlatform>,
    control: &SimControl,
    id: AllocationId,
    key: [u8; 32],
    count: u32,
    metadata: usize,
    plant: Option<Plant>,
) -> (Object, Vec<u8>) {
    let object = built_for(storage, id, count, count);
    {
        let mut access = storage.live_pool().unwrap().lock().unwrap();
        access
            .tables()
            .publish_payload((count as usize - 1) * EXTENT_PAYLOAD as usize);
    }
    let payload = payload(count);
    let config = RecordConfig { chunk_len: 8192 }.validate().unwrap();
    let (m, b) = (metadata as u32, (payload.len() - metadata) as u32);
    for (index, locator) in object.extents.iter().enumerate() {
        let offset = index * EXTENT_PAYLOAD as usize;
        let end = (offset + EXTENT_PAYLOAD as usize).min(payload.len());
        let whole = match plant {
            Some(Plant::Fewer) if index == 0 => b - EXTENT_PAYLOAD as u32,
            _ => b,
        };
        let layout = config.extent_layout(m, whole, (end - offset) as u64);
        let mut bytes = vec![0; layout.record_units() as usize * IO_UNIT];
        let header = layout.header_bytes();
        bytes[header..header + end - offset].copy_from_slice(&payload[offset..end]);
        let mut identity = RecordIdentity {
            key,
            allocation: id.record_tag(),
            session: SESSION,
            version: 0,
        };
        match plant {
            Some(Plant::Identity(at, change)) if at as usize == index => change(&mut identity),
            Some(Plant::Bytes(at)) if at as usize == index => bytes[header] ^= 0xff,
            _ => {}
        }
        let position = ExtentPosition {
            index: index as u32,
            offset: offset as u64,
        };
        encode_header(Crc32c::detect(), &layout, &identity, position, &mut bytes).unwrap();
        place(storage, control, *locator, &bytes);
    }
    (object, payload)
}

/// The rights the object's slot counts.
fn rights(storage: &Storage<TestPlatform>, object: &Object) -> usize {
    let slot = object.owner.slot_index();
    word::refs(
        storage.live_pool().unwrap().records()[slot]
            .ident
            .load(Ordering::Acquire),
    )
}

/// Commands each extent's record needs at `span` bytes a command, for an
/// object of `len` payload bytes with `metadata` bytes of metadata.
pub(crate) fn commands(len: usize, metadata: usize, span: u32) -> Vec<u64> {
    let config = RecordConfig { chunk_len: 8192 }.validate().unwrap();
    let (m, b) = (metadata as u32, (len - metadata) as u32);
    (0..len.div_ceil(EXTENT_PAYLOAD as usize))
        .map(|index| {
            let start = index as u64 * EXTENT_PAYLOAD;
            let payload = (len as u64 - start).min(EXTENT_PAYLOAD);
            let record = config.extent_layout(m, b, payload).record_len();
            record.div_ceil(u64::from(span))
        })
        .collect()
}

/// Commands the first extent's record needs at `span` bytes a command.
fn first_commands(len: usize, metadata: usize, span: u32) -> u64 {
    commands(len, metadata, span)[0]
}

/// What one read through [`read_through`] saw.
struct Seen {
    bytes: Vec<u8>,
    info: Option<VerifiedReadInfo>,
    status: ReadStatus,
    /// The read submitted more commands than the first extent's record
    /// needs while that extent's bytes were still undelivered, which only a
    /// command ahead in the second extent makes.
    crossed: bool,
    /// The most commands the device held at once.
    peak: usize,
}

/// Ticks the read `op`, whose bytes before payload offset `start` were
/// taken, to its `Done`, granting a command after each chunk until a grant
/// reports the read exhausted, and none after, as a network read does: its
/// bytes in order with one whole-object information. A grant reports the
/// read exhausted only once it submitted every command, `total` of them.
/// `commands` is the first extent's command count. Every chunk's range
/// spans its own bytes, and the `Done` is the last event of its tick.
fn read_through(
    device: &mut Device<'_, '_>,
    op: ReadOp,
    start: u64,
    (commands, total): (u64, u64),
) -> Seen {
    let mut out = Vec::with_capacity(16);
    let mut seen = Seen {
        bytes: Vec::new(),
        info: None,
        status: ReadStatus::Quiesced,
        crossed: false,
        peak: 0,
    };
    let mut exhausted = false;
    for _ in 0..512 {
        step(&mut device.volume, &device.control, &mut out);
        seen.peak = seen.peak.max(device.control.outstanding());
        seen.crossed |= seen.bytes.len() < EXTENT_PAYLOAD as usize
            && device.volume.report().reads_submitted > commands;
        let mut events = out.drain(..);
        while let Some(event) = events.next() {
            match event {
                ReadEvent::Chunk {
                    info, range, chunk, ..
                } => {
                    assert!(seen.info.is_none_or(|seen| seen == info), "one information");
                    seen.info = Some(info);
                    assert_eq!(range.start, start + seen.bytes.len() as u64, "in order");
                    seen.bytes.extend_from_slice(chunk.bytes());
                    assert_eq!(range.end, start + seen.bytes.len() as u64, "in order");
                    if !exhausted {
                        exhausted = device.volume.grant_read(op) == Ok(Grant::Exhausted);
                        let submitted = device.volume.report().reads_submitted;
                        assert!(
                            !exhausted || submitted >= total,
                            "exhausted at {submitted} of {total} commands"
                        );
                    }
                }
                ReadEvent::Done { status, info, .. } => {
                    assert!(seen.info.is_none() || info == seen.info);
                    assert!(events.next().is_none(), "no event follows the Done");
                    seen.info = info;
                    seen.status = status;
                    return seen;
                }
            }
        }
    }
    panic!("no Done");
}

/// Two- and three-extent objects read back their exact bytes under the
/// lease's one right, with the whole lengths in every event and chunks in
/// order across each boundary. Commands ahead cross the boundary exactly
/// when the volume reads ahead, the device holds at most the current
/// command and those ahead, and the read's right ends with its last
/// terminal. Response buffers of 128 KiB, which fit a whole extent in the
/// commands ahead, keep granting until every command is submitted.
#[test]
fn a_sequence_reads_its_exact_bytes_under_one_right_across_every_boundary() {
    for (span, read_ahead, metadata) in [
        (BUFFER, 0, 0),
        (BUFFER, 2, METADATA),
        (BUFFER, 3, 0),
        (128 * 1024, 2, METADATA),
        (128 * 1024, 3, 0),
    ] {
        for count in [2, 3] {
            let case = format!("{span} {read_ahead} {metadata} {count}");
            let storage = storage(read_ahead);
            let buffers = arena_sized(4, span, 4);
            let (volume, control) = attach_with(&storage, &buffers, span);
            let mut device = Device { volume, control };
            let p = published(&storage, &device.control, count, metadata, None);
            let before = rights(&storage, &p.object);
            let op = device.volume.read(p.lease.duplicate(), u64::MAX).unwrap();
            assert_eq!(rights(&storage, &p.object), before + 1, "{case}: one right");
            for _ in 0..read_ahead {
                let _ = device.volume.grant_read(op);
            }
            let all = commands(p.payload.len(), metadata, span);
            let seen = read_through(&mut device, op, 0, (all[0], all.iter().sum()));
            assert_eq!(seen.status, ReadStatus::Complete, "{case}");
            assert!(seen.bytes == p.payload, "{case}: exact bytes");
            let info = seen.info.unwrap();
            let lengths = (metadata as u32, (p.payload.len() - metadata) as u32);
            assert_eq!((info.metadata_len(), info.body_len()), lengths, "{case}");
            assert_eq!(seen.crossed, read_ahead > 0, "{case}: crossing");
            assert!(
                seen.peak <= usize::from(read_ahead) + 1,
                "{case}: {}",
                seen.peak
            );
            assert_eq!(
                rights(&storage, &p.object),
                before,
                "{case}: the right ended"
            );
            drop((p.resident, p.lease));
        }
    }
}

/// A response buffer that holds one whole extent's record, so each extent
/// reads in one command.
pub(super) const EXTENT_SPAN: u32 = 256 * 1024;
/// Extents of the objects the whole-extent cases read: two more than a
/// read holds at once at the deepest read-ahead.
const DEEP: u32 = MAX_READ_AHEAD as u32 + 3;
/// Response buffers of the whole-extent cases: one for each command a read
/// holds at the deepest read-ahead and for the chunks a case keeps.
pub(super) const DEEP_BUFFERS: u32 = MAX_READ_AHEAD as u32 + 4;

/// A device over `storage` whose commands each read one whole extent, with
/// a command table deep enough for the deepest read-ahead's read share.
pub(super) fn extent_device<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a super::device::BufferArena<TestPlatform>,
) -> Device<'s, 'a> {
    let depth = 2 * (u16::from(MAX_READ_AHEAD) + 1);
    let (volume, control) = attach_shaped(storage, buffers, depth, EXTENT_SPAN).unwrap();
    Device { volume, control }
}

/// The tokens of the read commands the device accepted, oldest first.
fn read_tokens(control: &SimControl) -> Vec<super::device::CommandToken> {
    control
        .events()
        .into_iter()
        .filter_map(|event| match event {
            SimEvent::Submitted(token, Operation::Read) => Some(token),
            _ => None,
        })
        .collect()
}

/// Steps `steps` times with no grant and appends each delivered chunk to
/// `bytes`, which holds the payload so far: every chunk starts where the
/// bytes end, and the read does not end.
fn take_in_order(device: &mut Device<'_, '_>, steps: usize, bytes: &mut Vec<u8>) {
    let mut out = Vec::with_capacity(16);
    for _ in 0..steps {
        step(&mut device.volume, &device.control, &mut out);
        for event in out.drain(..) {
            let ReadEvent::Chunk { range, chunk, .. } = event else {
                panic!("the read ended before its last extent");
            };
            assert_eq!(range.start, bytes.len() as u64, "in order");
            bytes.extend_from_slice(chunk.bytes());
        }
    }
}

/// An object of one-command extents on a volume that reads one command
/// ahead and up to the most a volume reads. Each grant up to the read-ahead submits its
/// command in its own call, before any terminal and before the first
/// header verified, so the device holds one command for each of the first
/// `1 + read_ahead` extents; one more grant is kept and submits at the
/// first hand-off. With no further grant the read hands off exactly the
/// extents those commands cover, in order, and granted on it completes
/// with its exact bytes and its right ended.
#[test]
fn a_sequence_holds_a_command_in_each_extent_its_read_ahead_reaches() {
    for read_ahead in 1..=MAX_READ_AHEAD {
        let case = format!("{read_ahead} ahead");
        let held = 1 + usize::from(read_ahead);
        let storage = storage_of(read_ahead, 2, DEEP as usize);
        let buffers = arena_sized(DEEP_BUFFERS, EXTENT_SPAN, 4);
        let mut device = extent_device(&storage, &buffers);
        let p = published(&storage, &device.control, DEEP, 0, None);
        assert_eq!(
            commands(p.payload.len(), 0, EXTENT_SPAN),
            [1; DEEP as usize]
        );
        let before = rights(&storage, &p.object);
        let op = device.volume.read(p.lease.duplicate(), u64::MAX).unwrap();
        for _ in 0..read_ahead {
            assert_eq!(device.volume.grant_read(op), Ok(Grant::Added), "{case}");
        }
        assert_eq!(
            device.volume.report().reads_submitted,
            held as u64,
            "{case}"
        );
        assert_eq!(device.control.outstanding(), held, "{case}");
        assert_eq!(device.volume.grant_read(op), Ok(Grant::Added), "{case}");
        assert_eq!(
            device.volume.report().reads_submitted,
            held as u64,
            "{case}: a grant past the read-ahead waits for a hand-off"
        );
        let mut bytes = Vec::new();
        take_in_order(&mut device, 32, &mut bytes);
        assert_eq!(
            device.volume.report().reads_submitted,
            held as u64 + 1,
            "{case}: the kept grant's command"
        );
        let covered = (held + 1) * EXTENT_PAYLOAD as usize;
        assert_eq!(
            bytes.len(),
            covered,
            "{case}: the extents the commands cover"
        );
        let _ = device.volume.grant_read(op);
        let rest = read_through(&mut device, op, bytes.len() as u64, (u64::MAX, 0));
        assert_eq!(rest.status, ReadStatus::Complete, "{case}");
        bytes.extend_from_slice(&rest.bytes);
        assert!(bytes == p.payload, "{case}: exact bytes");
        assert_eq!(
            rights(&storage, &p.object),
            before,
            "{case}: the right ended"
        );
        drop((p.resident, p.lease));
    }
}

/// The device answers one command at a time, oldest first, and a grant
/// follows each hand-off, as a network read grants. After every hand-off
/// the device holds a command for each of the next `1 + read_ahead`
/// extents, or for every extent left, so the read keeps that many extents
/// in flight to its end, and the bytes arrive in order and exact.
#[test]
fn a_granted_sequence_keeps_one_plus_read_ahead_extents_on_the_device() {
    for read_ahead in 1..=MAX_READ_AHEAD {
        let case = format!("{read_ahead} ahead");
        let storage = storage_of(read_ahead, 2, DEEP as usize);
        let buffers = arena_sized(DEEP_BUFFERS, EXTENT_SPAN, 4);
        let mut device = extent_device(&storage, &buffers);
        let p = published(&storage, &device.control, DEEP, METADATA, None);
        let op = device.volume.read(p.lease.duplicate(), u64::MAX).unwrap();
        for _ in 0..read_ahead {
            let _ = device.volume.grant_read(op);
        }
        let mut bytes = Vec::new();
        for extent in 0..DEEP as usize {
            let tokens = read_tokens(&device.control);
            let left = DEEP as usize - extent;
            assert_eq!(
                tokens.len() - extent,
                left.min(1 + usize::from(read_ahead)),
                "{case}: commands on the device before extent {extent} hands off"
            );
            for token in &tokens[extent + 1..] {
                // A command already held or answered refuses the hold.
                let _ = device.control.try_hold(*token);
            }
            device.control.release(tokens[extent]);
            let before = bytes.len();
            if left > 1 {
                take_in_order(&mut device, 2, &mut bytes);
                assert_eq!(
                    bytes.len() - before,
                    EXTENT_PAYLOAD as usize,
                    "{case}: extent {extent} alone hands off"
                );
                let _ = device.volume.grant_read(op);
            } else {
                let last = read_through(&mut device, op, before as u64, (u64::MAX, 0));
                assert_eq!(last.status, ReadStatus::Complete, "{case}");
                bytes.extend_from_slice(&last.bytes);
            }
        }
        assert!(bytes == p.payload, "{case}: exact bytes");
        drop((p.resident, p.lease));
    }
}

/// Commands ahead in as many later extents as a volume reads ahead, whose
/// terminals arrive newest first, before the first extent's: no extent
/// passes the current one, and once the first extent's command arrives
/// every held extent hands off in payload order with its exact bytes.
#[test]
fn commands_ahead_in_later_extents_finishing_newest_first_deliver_in_payload_order() {
    let storage = storage_of(MAX_READ_AHEAD, 2, DEEP as usize);
    let buffers = arena_sized(DEEP_BUFFERS, EXTENT_SPAN, 4);
    let mut device = extent_device(&storage, &buffers);
    let p = published(&storage, &device.control, DEEP, 0, None);
    let op = device.volume.read(p.lease.duplicate(), u64::MAX).unwrap();
    for _ in 0..MAX_READ_AHEAD {
        assert_eq!(device.volume.grant_read(op), Ok(Grant::Added));
    }
    let tokens = read_tokens(&device.control);
    assert_eq!(tokens.len(), 1 + usize::from(MAX_READ_AHEAD));
    for token in &tokens {
        device.control.hold(*token);
    }
    let mut bytes = Vec::new();
    for token in tokens[1..].iter().rev() {
        device.control.release(*token);
        take_in_order(&mut device, 3, &mut bytes);
        assert!(bytes.is_empty(), "a later extent waits for the first");
    }
    device.control.release(tokens[0]);
    take_in_order(&mut device, 16, &mut bytes);
    let covered = tokens.len() * EXTENT_PAYLOAD as usize;
    assert!(bytes == p.payload[..covered], "the held extents in order");
    let _ = device.volume.grant_read(op);
    let rest = read_through(&mut device, op, bytes.len() as u64, (u64::MAX, 0));
    assert_eq!(rest.status, ReadStatus::Complete);
    bytes.extend_from_slice(&rest.bytes);
    assert!(bytes == p.payload, "exact bytes");
    drop((p.resident, p.lease));
}

/// A later extent sealed under another key ends the read at its header
/// while commands ahead hold the extents past it: every byte before the
/// extent is delivered, none of its own or of the extents after it, and
/// the read's right ends after the last terminal.
#[test]
fn a_wrong_later_context_ends_the_read_with_commands_ahead_past_it() {
    let (_, (change, expected)) = CHANGES[0];
    for index in 1..=u32::from(MAX_READ_AHEAD) {
        let storage = storage_of(MAX_READ_AHEAD, 2, DEEP as usize);
        let buffers = arena_sized(DEEP_BUFFERS, EXTENT_SPAN, 4);
        let mut device = extent_device(&storage, &buffers);
        let plant = Plant::Identity(index, change);
        let p = published(&storage, &device.control, DEEP, 0, Some(plant));
        let before = rights(&storage, &p.object);
        let op = device.volume.read(p.lease.duplicate(), u64::MAX).unwrap();
        for _ in 0..MAX_READ_AHEAD {
            let _ = device.volume.grant_read(op);
        }
        assert_eq!(
            device.control.outstanding(),
            1 + usize::from(MAX_READ_AHEAD),
            "commands hold the planted extent and those around it"
        );
        let seen = read_through(&mut device, op, 0, (u64::MAX, 0));
        let ReadStatus::HeaderMismatch(mismatch) = seen.status else {
            panic!("extent {index}: {:?}", seen.status);
        };
        assert!(expected(mismatch), "{mismatch:?}");
        let start = index as usize * EXTENT_PAYLOAD as usize;
        assert!(seen.bytes == p.payload[..start], "only the extents before");
        settle(&mut device.volume, &device.control);
        assert_eq!(rights(&storage, &p.object), before, "extent {index}");
        drop((p.resident, p.lease));
    }
}

/// A command ahead into the third extent that the device queue refuses
/// keeps the locator it read, so its retry submits while the pool gate is
/// held and the commands of the first two extents are still on the device.
#[test]
fn a_refused_crossing_two_extents_ahead_retries_with_the_locator_it_read() {
    let storage = storage_of(2, 2, DEEP as usize);
    let buffers = arena_sized(DEEP_BUFFERS, EXTENT_SPAN, 4);
    let mut device = extent_device(&storage, &buffers);
    let p = published(&storage, &device.control, DEEP, 0, None);
    let op = device.volume.read(p.lease.duplicate(), u64::MAX).unwrap();
    assert_eq!(device.volume.grant_read(op), Ok(Grant::Added));
    let first = read_tokens(&device.control);
    assert_eq!(first.len(), 2, "the first two extents' commands");
    for token in &first {
        device.control.hold(*token);
    }
    device.control.refuse_next(queue_full());
    assert_eq!(device.volume.grant_read(op), Ok(Grant::Added));
    assert_eq!(
        device.volume.report().reads_refused,
        1,
        "the crossing command"
    );
    assert_eq!(device.volume.report().reads_submitted, 2);
    let mut out = Vec::with_capacity(16);
    let held = storage.live_pool().unwrap().lock().unwrap();
    for _ in 0..4 {
        step(&mut device.volume, &device.control, &mut out);
        assert!(out.is_empty());
    }
    assert_eq!(
        device.volume.report().reads_submitted,
        3,
        "the retry submits under the held gate"
    );
    assert_eq!(
        device.control.outstanding(),
        2,
        "the first two extents' commands"
    );
    drop(held);
    for token in &first {
        device.control.release(*token);
    }
    let seen = read_through(&mut device, op, 0, (u64::MAX, 0));
    assert_eq!(seen.status, ReadStatus::Complete);
    assert!(seen.bytes == p.payload, "exact bytes");
    drop((p.resident, p.lease));
}

/// The planted control: a later extent sealed over other bytes with valid
/// crcs reads back whole, and the exact-bytes oracle rejects it.
#[test]
#[should_panic(expected = "exact bytes")]
fn negative_control_substituted_later_bytes_fail_the_exact_bytes_oracle() {
    let storage = storage(0);
    let buffers = arena();
    let mut device = Device::new(&storage, &buffers);
    let p = published(&storage, &device.control, 2, 0, Some(Plant::Bytes(1)));
    let op = device.volume.read(p.lease.duplicate(), u64::MAX).unwrap();
    let seen = read_through(&mut device, op, 0, (u64::MAX, 0));
    assert_eq!(seen.status, ReadStatus::Complete);
    assert!(seen.bytes == p.payload, "exact bytes");
}

/// A busy pool gate when the read reaches the next extent keeps the read
/// waiting with no command outstanding; once the gate frees, the read
/// continues and delivers the exact bytes.
#[test]
fn a_busy_gate_at_a_boundary_holds_the_read_until_it_frees() {
    let storage = storage(0);
    let buffers = arena();
    let mut device = Device::new(&storage, &buffers);
    let p = published(&storage, &device.control, 2, 0, None);
    let op = device.volume.read(p.lease.duplicate(), u64::MAX).unwrap();
    let mut out = Vec::with_capacity(16);
    let mut bytes = Vec::new();
    for round in 0.. {
        if bytes.len() >= EXTENT_PAYLOAD as usize {
            break;
        }
        assert!(
            round < 256,
            "the first extent stalled at {} bytes",
            bytes.len()
        );
        step(&mut device.volume, &device.control, &mut out);
        for event in out.drain(..) {
            let ReadEvent::Chunk { chunk, .. } = event else {
                panic!("the first extent ends no read");
            };
            bytes.extend_from_slice(chunk.bytes());
            if bytes.len() < EXTENT_PAYLOAD as usize {
                let _ = device.volume.grant_read(op);
            }
        }
    }
    let held = storage.live_pool().unwrap().lock().unwrap();
    assert_eq!(device.volume.grant_read(op), Ok(Grant::Added));
    for _ in 0..4 {
        step(&mut device.volume, &device.control, &mut out);
        assert!(out.is_empty(), "the read waits for the gate");
        assert_eq!(device.control.outstanding(), 0);
    }
    drop(held);
    let rest = read_through(&mut device, op, EXTENT_PAYLOAD, (u64::MAX, 0));
    assert_eq!(rest.status, ReadStatus::Complete);
    bytes.extend_from_slice(&rest.bytes[..]);
    assert!(
        bytes.len() == p.payload.len() && bytes == p.payload,
        "exact bytes"
    );
    drop((p.resident, p.lease));
}

fn queue_full() -> SubmitRefusal {
    SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: None,
    }
}

#[test]
fn a_busy_gate_at_a_boundary_holds_only_its_own_read() {
    let storage = storage_of(0, 3, 3);
    let buffers = arena();
    let mut device = Device::new(&storage, &buffers);
    let objects: Vec<_> = (0..3)
        .map(|_| published(&storage, &device.control, 2, 0, None))
        .collect();
    let ops: Vec<_> = objects
        .iter()
        .map(|p| device.volume.read(p.lease.duplicate(), u64::MAX).unwrap())
        .collect();
    let (inside, boundary) = ([ops[0], ops[2]], ops[1]);
    let mut out = Vec::with_capacity(16);
    let mut bytes = Vec::new();
    for round in 0.. {
        if bytes.len() >= EXTENT_PAYLOAD as usize {
            break;
        }
        assert!(round < 256, "the first extent stalled at {}", bytes.len());
        step(&mut device.volume, &device.control, &mut out);
        for event in out.drain(..) {
            match event {
                ReadEvent::Chunk { op, chunk, .. } if op == boundary => {
                    bytes.extend_from_slice(chunk.bytes());
                    if bytes.len() < EXTENT_PAYLOAD as usize {
                        let _ = device.volume.grant_read(boundary);
                    }
                }
                ReadEvent::Chunk { .. } => {}
                ReadEvent::Done { status, .. } => panic!("no read ends: {status:?}"),
            }
        }
    }
    let held = storage.live_pool().unwrap().lock().unwrap();
    assert_eq!(device.volume.grant_read(boundary), Ok(Grant::Added));
    for round in 0..2 {
        for op in inside {
            device.control.refuse_next(queue_full());
            assert_eq!(device.volume.grant_read(op), Ok(Grant::Added));
        }
        let submitted = device.volume.report().reads_submitted;
        step(&mut device.volume, &device.control, &mut out);
        assert_eq!(
            device.volume.report().reads_submitted,
            submitted + 2,
            "round {round}: both reads inside their first extent submit"
        );
        let mut delivered = 0;
        for _ in 0..8 {
            if delivered == 2 {
                break;
            }
            step(&mut device.volume, &device.control, &mut out);
            for event in out.drain(..) {
                let ReadEvent::Chunk { op, .. } = event else {
                    panic!("no read ends");
                };
                assert!(inside.contains(&op), "the held read delivers nothing");
                delivered += 1;
            }
        }
        assert_eq!(delivered, 2, "round {round}");
    }
    drop(held);
    let rest = read_through(&mut device, boundary, EXTENT_PAYLOAD, (u64::MAX, 0));
    assert_eq!(rest.status, ReadStatus::Complete);
    bytes.extend_from_slice(&rest.bytes);
    assert!(bytes == objects[1].payload, "exact bytes");
    for op in inside {
        device.volume.cancel_read(op).unwrap();
    }
    settle(&mut device.volume, &device.control);
    drop(objects);
}

/// A read that waits at a busy gate for its next extent's locator waits for
/// no command of the read share, so while it waits a read admitted later
/// of a direct extent submits its first command in its own call and a grant of another read
/// submits that read's next command in the grant's call; once both are
/// cancelled and the gate frees, the held read completes with its exact
/// bytes.
#[test]
fn a_read_waiting_for_its_locator_defers_no_newcomer() {
    let storage = storage_of(0, 3, 3);
    let buffers = arena();
    let mut device = Device::new(&storage, &buffers);
    let objects: Vec<_> = (0..2)
        .map(|_| published(&storage, &device.control, 2, 0, None))
        .collect();
    let mut owner: ExtentReservation<'_, TestPlatform> =
        storage.reserve(Some(0), Some(LAST), &mut budget()).unwrap();
    owner.mark_written();
    let completed = owner
        .complete([0x5a; 32], u64::MAX, &mut budget())
        .ok()
        .unwrap();
    let (direct, direct_lease) = completed.handoff(&mut budget()).ok().unwrap();
    let boundary = device
        .volume
        .read(objects[0].lease.duplicate(), u64::MAX)
        .unwrap();
    let inside = device
        .volume
        .read(objects[1].lease.duplicate(), u64::MAX)
        .unwrap();
    let mut out = Vec::with_capacity(16);
    let (mut bytes, mut delivered) = (Vec::new(), false);
    for round in 0.. {
        if bytes.len() >= EXTENT_PAYLOAD as usize && delivered {
            break;
        }
        assert!(round < 256, "the first extent stalled at {}", bytes.len());
        step(&mut device.volume, &device.control, &mut out);
        for event in out.drain(..) {
            match event {
                ReadEvent::Chunk { op, chunk, .. } if op == boundary => {
                    bytes.extend_from_slice(chunk.bytes());
                    if bytes.len() < EXTENT_PAYLOAD as usize {
                        let _ = device.volume.grant_read(boundary);
                    }
                }
                ReadEvent::Chunk { .. } => delivered = true,
                ReadEvent::Done { status, .. } => panic!("no read ends: {status:?}"),
            }
        }
    }
    let held = storage.live_pool().unwrap().lock().unwrap();
    let before = device.volume.report();
    assert_eq!(device.volume.grant_read(boundary), Ok(Grant::Added));
    step(&mut device.volume, &device.control, &mut out);
    assert!(out.is_empty(), "the held read waits for the gate");
    assert_eq!(
        device.volume.report().reads_submitted,
        before.reads_submitted,
        "the held read submits nothing while the gate is busy"
    );
    let newcomer = device
        .volume
        .read(direct_lease.duplicate(), u64::MAX)
        .unwrap();
    let report = device.volume.report();
    assert_eq!(
        (report.reads_submitted, report.reads_waited),
        (before.reads_submitted + 1, before.reads_waited),
        "the newcomer's first command submits in its own call"
    );
    assert_eq!(device.volume.grant_read(inside), Ok(Grant::Added));
    assert_eq!(
        device.volume.report().reads_submitted,
        before.reads_submitted + 2,
        "the grant submits the inside read's next command in its call"
    );
    let mut ended = Vec::new();
    for op in [inside, newcomer] {
        device.volume.cancel_read(op).unwrap();
    }
    for _ in 0..64 {
        if ended.len() == 2 {
            break;
        }
        step(&mut device.volume, &device.control, &mut out);
        for event in out.drain(..) {
            match event {
                ReadEvent::Done { op, status, .. } if op != boundary => ended.push((op, status)),
                _ => panic!("the held read delivers nothing"),
            }
        }
    }
    ended.sort_by_key(|(op, _)| op.slot);
    assert_eq!(
        ended,
        [
            (inside, ReadStatus::Cancelled),
            (newcomer, ReadStatus::Cancelled)
        ],
        "both other reads end cancelled"
    );
    drop(held);
    let rest = read_through(&mut device, boundary, EXTENT_PAYLOAD, (u64::MAX, 0));
    assert_eq!(rest.status, ReadStatus::Complete);
    bytes.extend_from_slice(&rest.bytes);
    assert!(bytes == objects[0].payload, "exact bytes");
    settle(&mut device.volume, &device.control);
    drop((objects, direct, direct_lease));
}

/// A command ahead into the second extent that the device queue refuses
/// keeps the locator it read, so its retry submits while the pool gate is
/// held and the first extent's current command is still on the device.
#[test]
fn a_refused_crossing_retries_with_the_locator_it_read() {
    let storage = storage(1);
    let buffers = arena();
    let mut device = Device::new(&storage, &buffers);
    let p = published(&storage, &device.control, 2, 0, None);
    let commands = first_commands(p.payload.len(), 0, BUFFER);
    let op = device.volume.read(p.lease.duplicate(), u64::MAX).unwrap();
    let mut out = Vec::with_capacity(16);
    let mut bytes = Vec::new();
    // The device holds the first extent's final read and refuses the
    // crossing command, so the retry happens across the extent boundary.
    let mut last = None;
    let arm = |device: &Device<'_, '_>, last: &mut Option<_>| {
        if last.is_none() && device.volume.report().reads_submitted == commands {
            let newest = device
                .control
                .events()
                .into_iter()
                .rev()
                .find_map(|event| match event {
                    SimEvent::Submitted(token, Operation::Read) => Some(token),
                    _ => None,
                })
                .unwrap();
            device.control.hold(newest);
            device.control.refuse_next(queue_full());
            *last = Some(newest);
        }
    };
    let _ = device.volume.grant_read(op);
    arm(&device, &mut last);
    let mut refused = false;
    for _ in 0..256 {
        step(&mut device.volume, &device.control, &mut out);
        arm(&device, &mut last);
        for event in out.drain(..) {
            let ReadEvent::Chunk { chunk, .. } = event else {
                panic!("the first extent ends no read");
            };
            bytes.extend_from_slice(chunk.bytes());
            let _ = device.volume.grant_read(op);
            arm(&device, &mut last);
        }
        refused = device.volume.report().reads_refused > 0;
        if refused {
            break;
        }
    }
    assert!(refused, "the crossing command was refused");
    assert_eq!(device.volume.report().reads_submitted, commands);
    assert_eq!(
        device.control.outstanding(),
        1,
        "the first extent's last command"
    );
    let held = storage.live_pool().unwrap().lock().unwrap();
    for _ in 0..4 {
        step(&mut device.volume, &device.control, &mut out);
        assert!(out.is_empty());
    }
    assert_eq!(
        device.volume.report().reads_submitted,
        commands + 1,
        "the retry submits under the held gate"
    );
    drop(held);
    device.control.release(last.unwrap());
    let rest = read_through(&mut device, op, bytes.len() as u64, (u64::MAX, 0));
    assert_eq!(rest.status, ReadStatus::Complete);
    bytes.extend_from_slice(&rest.bytes);
    assert!(bytes == p.payload, "exact bytes");
    drop((p.resident, p.lease));
}

/// A later extent sealed with valid crcs under one changed identity
/// field, at index 1 or 2, ends the read at that header:
/// every byte before the extent is delivered and none of its own, the Done
/// carries the first extent's information, the read's right ends after
/// its last terminal, and the lookup counts no false positive.
#[test]
fn a_wrong_later_context_ends_the_read_with_none_of_its_bytes() {
    for read_ahead in [0, 3] {
        for index in [1, 2] {
            assert_eq!(
                exposed_at_a_later_extent(read_ahead, index, None),
                [""; 0],
                "{read_ahead} ahead, extent {index}: the read exposed bytes of an extent that changes this of the identity"
            );
        }
    }
}

#[test]
fn negative_control_a_read_that_leaves_one_identity_field_of_a_later_extent_unread_exposes_it() {
    let plants: [(&str, Unread); 4] = [
        ("key", (1, |expected, found| expected.key = found.key)),
        (
            "allocation",
            (1, |expected, found| expected.allocation = found.allocation),
        ),
        (
            "session",
            (1, |expected, found| expected.session = found.session),
        ),
        (
            "cache version",
            (1, |expected, found| expected.version = found.version),
        ),
    ];
    for (field, plant) in plants {
        assert_eq!(exposed_at_a_later_extent(0, 1, Some(plant)), [field]);
    }
}

fn exposed_at_a_later_extent(
    read_ahead: u8,
    index: u32,
    unread: Option<Unread>,
) -> Vec<&'static str> {
    let mut exposed = Vec::new();
    for (field, (change, expected)) in CHANGES {
        let storage = storage(read_ahead);
        let buffers = arena();
        let _ = super::next_session();
        let mut device = Device::new(&storage, &buffers);
        assert!(
            device.volume.session() & 0xFFFF_FFFF >= 4,
            "premise: the reader's epoch admits each changed session"
        );
        let plant = Plant::Identity(index, change);
        let p = published(&storage, &device.control, 3, 0, Some(plant));
        let before = rights(&storage, &p.object);
        let op = device.volume.read(p.lease.duplicate(), u64::MAX).unwrap();
        for _ in 0..read_ahead {
            let _ = device.volume.grant_read(op);
        }
        IDENTITY_UNREAD.set(unread);
        let seen = read_through(&mut device, op, 0, (u64::MAX, 0));
        IDENTITY_UNREAD.set(None);
        let start = index as usize * EXTENT_PAYLOAD as usize;
        if seen.bytes.len() > start {
            exposed.push(field);
        }
        if unread.is_none() {
            let ReadStatus::HeaderMismatch(mismatch) = seen.status else {
                panic!("{read_ahead} {index} {field}: {:?}", seen.status);
            };
            assert!(expected(mismatch), "{field}: {mismatch:?}");
            assert!(seen.bytes == p.payload[..start], "only the extents before");
            assert!(seen.info.is_some(), "the first extent's information");
        }
        settle(&mut device.volume, &device.control);
        assert_eq!(rights(&storage, &p.object), before);
        assert_eq!(device.volume.report().lookup_false_positives, 0);
        drop((p.resident, p.lease));
    }
    exposed
}

/// Publishes a three-extent object under [`KEY`] through a fill, `plant`
/// writing one extent differently, and reads it by key through
/// `Volume::read_key` to its `Done`, then until the device holds no
/// command. Returns the object's payload and what the read saw.
///
/// The fixture seals every extent under [`SESSION`], the session of the
/// first fixture authority a thread draws, so the thread's session sequence
/// restarts before the volume attaches.
///
/// # Panics
///
/// If the read produces an event after its `Done`.
fn read_by_key(plant: Option<Plant>) -> (Vec<u8>, Seen) {
    let _sessions = restart_sessions();
    let storage = sequence_storage();
    let buffers = arena_with(8, 4);
    let mut device = Device::new(&storage, &buffers);
    let payload = publish_sequence(&storage, &mut device, &KEY, 3, 0, plant);
    let mut reader = storage.register().expect("a registration");
    let op = device
        .volume
        .read_key(&mut reader, &KEY, 3, &mut budget(), u64::MAX)
        .expect("the read is admitted");
    let seen = read_through(&mut device, op, 0, (u64::MAX, 0));
    let mut out = Vec::with_capacity(16);
    for _ in 0..512 {
        if device.control.outstanding() == 0 {
            break;
        }
        step(&mut device.volume, &device.control, &mut out);
        assert!(out.is_empty(), "the read ends exactly once");
    }
    (payload, seen)
}

/// `info` names the object [`read_by_key`] published: its key, the tenure's
/// session, cache version 0, no metadata and the whole payload's length.
fn names_the_object(info: &VerifiedReadInfo, payload: &[u8], case: &str) {
    let identity = info.identity();
    assert_eq!(identity.key, KEY, "{case}: the object's key");
    assert_eq!(identity.session, SESSION, "{case}: the tenure's session");
    assert_eq!(identity.version, 0, "{case}: the object's cache version");
    assert_eq!(info.metadata_len(), 0, "{case}: no metadata");
    assert_eq!(
        info.payload_len(),
        payload.len() as u64,
        "{case}: the whole object's length"
    );
}

/// A key read of an object whose extent 1 or 2 is sealed with valid crcs
/// under one changed identity field ends at that header after exactly the
/// bytes of the extents before it, and its `Done` carries the information
/// of its chunks, the first extent's, which names the object.
#[test]
fn a_key_read_s_later_header_mismatch_ends_with_the_first_extent_s_information() {
    for index in [1, 2] {
        for (name, (change, expected)) in CHANGES {
            let case = format!("{name} changed at extent {index}");
            let (payload, seen) = read_by_key(Some(Plant::Identity(index, change)));
            let ReadStatus::HeaderMismatch(mismatch) = seen.status else {
                panic!("{case}: the read ended {:?}", seen.status);
            };
            assert!(expected(mismatch), "{case}: the mismatch is {mismatch:?}");
            let before = index as usize * EXTENT_PAYLOAD as usize;
            assert!(
                seen.bytes == payload[..before],
                "{case}: the chunks hand off exactly the bytes of the extents before, {} of {before}",
                seen.bytes.len()
            );
            let Some(info) = seen.info else {
                panic!(
                    "{case}: the Done carries no information, though the first extent's header verified"
                );
            };
            names_the_object(&info, &payload, &case);
        }
    }
}

/// A key read of an object whose first extent is sealed with valid crcs
/// under one changed identity field ends at that header: no chunk arrives
/// and the `Done` carries no information, since no header verified.
#[test]
fn a_key_read_s_first_header_mismatch_ends_with_no_byte_and_no_information() {
    for (name, (change, expected)) in CHANGES {
        let case = format!("{name} changed at extent 0");
        let (_, seen) = read_by_key(Some(Plant::Identity(0, change)));
        let ReadStatus::HeaderMismatch(mismatch) = seen.status else {
            panic!("{case}: the read ended {:?}", seen.status);
        };
        assert!(expected(mismatch), "{case}: the mismatch is {mismatch:?}");
        assert!(seen.bytes.is_empty(), "{case}: no byte is exposed");
        assert_eq!(seen.info, None, "{case}: no header verified");
    }
}

/// The same key read with every extent sealed under the object's identity
/// completes with the exact payload and the object's information.
#[test]
fn an_unchanged_object_read_by_key_completes_with_its_information() {
    let case = "unchanged";
    let (payload, seen) = read_by_key(None);
    assert_eq!(seen.status, ReadStatus::Complete, "{case}");
    assert!(seen.bytes == payload, "{case}: the exact payload");
    let info = seen.info.expect("a complete read carries its information");
    names_the_object(&info, &payload, case);
}

/// `look` requests a block inspection when computing the admission byte bound for [`KEY`]. `admits` controls the admission decision.
fn asked_by_key<'s>(
    storage: &'s Storage<TestPlatform>,
    device: &mut Device<'s, '_>,
    (look, admits): (bool, bool),
) -> (Vec<u64>, Result<ReadOp, KeyReadError>) {
    let mut reader = storage.register().expect("a registration");
    let prepared = super::prepare::Preparation::new(storage).scalar(&KEY);
    let mut asked = Vec::new();
    let read = device.volume.read_key_prepared(
        &mut reader,
        &prepared,
        None,
        3,
        &mut budget(),
        u64::MAX,
        |bound| {
            asked.push(bound.bytes(look));
            admits
        },
    );
    (asked, read)
}

#[test]
fn a_two_extent_object_s_read_asks_its_admission_with_its_last_record_s_payload() {
    let _sessions = restart_sessions();
    let storage = sequence_storage();
    let buffers = arena_with(8, 4);
    let mut device = Device::new(&storage, &buffers);
    publish_sequence(&storage, &mut device, &KEY, 2, 0, None);
    let (asked, refused) = asked_by_key(&storage, &mut device, (true, false));
    assert_eq!(
        refused.err(),
        Some(KeyReadError::Read(ReadRefusal::Declined))
    );
    assert_eq!(
        asked,
        [EXTENT_PAYLOAD + LAST as u64],
        "one full extent, and the {LAST} payload bytes of its last record"
    );
    let (asked, _) = asked_by_key(&storage, &mut device, (false, false));
    assert_eq!(asked, [2 * EXTENT_PAYLOAD], "two full extents with no look");
}

#[test]
fn a_one_extent_object_s_read_asks_its_admission_with_its_payload_where_the_gate_is_free() {
    let _sessions = restart_sessions();
    let storage = sequence_storage();
    let buffers = arena_with(8, 4);
    let mut device = Device::new(&storage, &buffers);
    publish(&storage, &mut device, &KEY, 0, &[0x5a; 8_192]);
    let (asked, refused) = asked_by_key(&storage, &mut device, (true, false));
    assert_eq!(
        refused.err(),
        Some(KeyReadError::Read(ReadRefusal::Declined))
    );
    assert_eq!(
        asked,
        [8_192],
        "the 8,192 payload bytes of a record that its header carries into the sector ending at 8,704"
    );
    let (asked, _) = asked_by_key(&storage, &mut device, (false, false));
    assert_eq!(asked, [8_704], "the record's last sector with no look");
    let held = storage.live_pool().unwrap().lock().unwrap();
    let (asked, _) = asked_by_key(&storage, &mut device, (true, false));
    assert_eq!(asked, [8_704], "the record's last sector under a busy gate");
    drop(held);
}

#[test]
fn a_look_under_a_busy_gate_bounds_two_full_extents_and_the_read_waits_for_the_gate() {
    let _sessions = restart_sessions();
    let storage = sequence_storage();
    let buffers = arena_with(8, 4);
    let mut device = Device::new(&storage, &buffers);
    let payload = publish_sequence(&storage, &mut device, &KEY, 2, 0, None);
    let held = storage.live_pool().unwrap().lock().unwrap();
    let (asked, read) = asked_by_key(&storage, &mut device, (true, true));
    assert_eq!(asked, [2 * EXTENT_PAYLOAD]);
    let op = read.expect("the read is admitted");
    let mut out = Vec::with_capacity(16);
    for _ in 0..4 {
        step(&mut device.volume, &device.control, &mut out);
        assert!(out.is_empty(), "the read waits for the gate");
        assert_eq!(device.control.outstanding(), 0);
    }
    drop(held);
    let seen = read_through(&mut device, op, 0, (u64::MAX, 0));
    assert_eq!(seen.status, ReadStatus::Complete);
    assert!(seen.bytes == payload, "exact bytes");
}

/// The record names a two-extent block in one of two states: unallocated or owned by another allocation. Three reads hold all three commands in the read share.
#[test]
fn a_stale_block_passes_the_admission_and_ends_the_waiting_read_at_its_first_command() {
    for (look, owned) in [(true, false), (false, false), (true, true), (false, true)] {
        let case = format!("look: {look}, owned by another allocation: {owned}");
        let _sessions = restart_sessions();
        let storage = sequence_storage_with_metadata(METADATA);
        let buffers = arena_with(8, 4);
        let mut device = Device::new(&storage, &buffers);
        publish_sequence(&storage, &mut device, &KEY, 2, 0, None);
        let direct = [0x5a; 32];
        publish(&storage, &mut device, &direct, 0, &[7; LAST]);
        let pool = storage.live_pool().unwrap();
        let (slot, block) = (0..pool.records().len())
            .find_map(|slot| match Held::decode(pool.records()[slot].locator()) {
                Some(Held::Sequence { block, .. }) => Some((slot, block)),
                _ => None,
            })
            .expect("the sequence's slot");
        let block = if owned {
            let mut access = pool.lock().unwrap();
            let mut tables = access.tables();
            let other = tables.owner((slot + 1) % pool.records().len());
            tables.blocks().allocate(other, 2, &mut budget()).unwrap()
        } else {
            Block(block.0 + 64)
        };
        let stale = Held::Sequence { block, count: 2 };
        pool.records()[slot].set_locator(stale.locator());
        let mut reader = storage.register().expect("a registration");
        let before = device.volume.report();
        for _ in 0..3 {
            device
                .volume
                .read_key(&mut reader, &direct, 3, &mut budget(), u64::MAX)
                .expect("a read of the share");
        }
        let (asked, read) = asked_by_key(&storage, &mut device, (look, true));
        assert_eq!(asked, [2 * EXTENT_PAYLOAD], "{case}");
        assert!(read.is_ok(), "{case}: {:?}", read.err());
        let report = device.volume.report();
        assert_eq!(
            (report.reads_submitted, report.reads_waited),
            (before.reads_submitted + 3, before.reads_waited + 1),
            "{case}: the read waits for a command of the share"
        );
        assert!(pool.try_lock_quiet().is_ok(), "{case}");
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut out = Vec::with_capacity(16);
            for _ in 0..64 {
                step(&mut device.volume, &device.control, &mut out);
            }
        }));
        let message = caught.expect_err("the first command reads the block");
        let message = message.downcast_ref::<String>().expect("a message");
        assert!(
            message.starts_with(super::tables::SEQUENCE_REFUSED),
            "{case}: {message}"
        );
        assert_eq!(pool.try_lock_quiet().err(), Some(GateError::Poisoned));
    }
}

#[test]
fn a_last_locator_with_no_units_and_a_tail_bounds_its_extent_whole() {
    let _sessions = restart_sessions();
    let storage = sequence_storage();
    let buffers = arena_with(8, 4);
    let mut device = Device::new(&storage, &buffers);
    publish_sequence(&storage, &mut device, &KEY, 2, 0, None);
    let pool = storage.live_pool().unwrap();
    {
        let mut access = pool.lock().unwrap();
        let mut tables = access.tables();
        let (slot, block) = (0..pool.records().len())
            .find_map(|slot| match Held::decode(tables.held_locator(slot)) {
                Some(Held::Sequence { block, .. }) => Some((slot, block)),
                _ => None,
            })
            .expect("the sequence's slot");
        let owner = tables.owner(slot);
        let mut blocks = tables.blocks();
        let mut prefix = blocks.open(block, owner, 2).unwrap();
        let (index, last) = prefix.pop().expect("the last locator");
        assert_eq!((index, last.record_end()), (1, 512));
        let no_units = super::extent::ExtentLocator::from_bits(1 << 37);
        assert_eq!(no_units.len_units(), 0);
        prefix.push(no_units).unwrap();
    }
    let (asked, _) = asked_by_key(&storage, &mut device, (true, false));
    assert_eq!(asked, [2 * EXTENT_PAYLOAD]);
}

/// A first header whose checksum-valid lengths name fewer extents than
/// the object's block holds ends the read at that header with no byte.
#[test]
fn lengths_naming_another_extent_count_end_the_read_at_the_first_header() {
    let storage = storage(0);
    let buffers = arena();
    let mut device = Device::new(&storage, &buffers);
    let p = published(&storage, &device.control, 3, 0, Some(Plant::Fewer));
    let op = device.volume.read(p.lease.duplicate(), u64::MAX).unwrap();
    let seen = read_through(&mut device, op, 0, (u64::MAX, 0));
    assert!(
        matches!(
            seen.status,
            ReadStatus::HeaderMismatch(HeaderMismatch::Lengths { .. })
        ),
        "{:?}",
        seen.status
    );
    assert!(seen.bytes.is_empty() && seen.info.is_none());
    drop((p.resident, p.lease));
}

/// A direct extent whose checksum-valid header claims the lengths of an
/// object of two extents ends the read at that header with no byte.
#[test]
fn a_direct_extent_claiming_two_extents_ends_the_read_at_its_header() {
    let storage = storage(0);
    let buffers = arena();
    let device = Device::new(&storage, &buffers);
    let mut owner: ExtentReservation<'_, TestPlatform> = storage
        .reserve(Some(0), Some(EXTENT_PAYLOAD as usize), &mut budget())
        .unwrap();
    owner.mark_written();
    let id = owner.id();
    let locator = owner.locator();
    let completed = owner.complete(KEY, u64::MAX, &mut budget()).ok().unwrap();
    let (resident, lease) = completed.handoff(&mut budget()).ok().unwrap();
    let config = RecordConfig { chunk_len: 8192 }.validate().unwrap();
    let layout = config.extent_layout(0, EXTENT_PAYLOAD as u32 + 1, EXTENT_PAYLOAD);
    let mut bytes = vec![0; layout.record_units() as usize * IO_UNIT];
    let identity = RecordIdentity {
        key: KEY,
        allocation: id.record_tag(),
        session: SESSION,
        version: 0,
    };
    encode_header(
        Crc32c::detect(),
        &layout,
        &identity,
        ExtentPosition::FIRST,
        &mut bytes,
    )
    .unwrap();
    place(&storage, &device.control, locator, &bytes);
    let mut device = device;
    let op = device.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let seen = read_through(&mut device, op, 0, (u64::MAX, 0));
    assert!(
        matches!(
            seen.status,
            ReadStatus::HeaderMismatch(HeaderMismatch::Lengths { .. })
        ),
        "{:?}",
        seen.status
    );
    assert!(seen.bytes.is_empty() && seen.info.is_none());
    drop((resident, lease));
}

/// Reads to the first command of the second extent, faults it as `fault`
/// before the device executes it, and returns what the read delivered and
/// how it ended.
fn faulted_at_boundary(fault: Fault, read_ahead: u8) -> (Vec<u8>, ReadStatus, usize, usize) {
    let storage = storage(read_ahead);
    let buffers = arena();
    let mut device = Device::new(&storage, &buffers);
    let p = published(&storage, &device.control, 2, 0, None);
    let before = rights(&storage, &p.object);
    let commands = first_commands(p.payload.len(), 0, BUFFER);
    let op = device.volume.read(p.lease.duplicate(), u64::MAX).unwrap();
    for _ in 0..read_ahead {
        let _ = device.volume.grant_read(op);
    }
    let mut out = Vec::with_capacity(16);
    let (mut bytes, mut faulted) = (Vec::new(), false);
    for _ in 0..512 {
        // The newest command is the second extent's first once the read
        // submitted one more than the first extent needs.
        if !faulted && device.volume.report().reads_submitted == commands + 1 {
            let newest = device
                .control
                .events()
                .into_iter()
                .rev()
                .find_map(|event| match event {
                    SimEvent::Submitted(token, Operation::Read) => Some(token),
                    _ => None,
                });
            device.control.fault(newest.unwrap(), fault);
            faulted = true;
        }
        step(&mut device.volume, &device.control, &mut out);
        for event in out.drain(..) {
            match event {
                ReadEvent::Chunk { chunk, .. } => {
                    bytes.extend_from_slice(chunk.bytes());
                    let _ = device.volume.grant_read(op);
                }
                ReadEvent::Done { status, .. } => {
                    settle(&mut device.volume, &device.control);
                    let after = rights(&storage, &p.object);
                    drop((p.resident, p.lease));
                    return (bytes, status, before, after);
                }
            }
        }
    }
    panic!("no Done");
}

/// A short or failed first command of the second extent, submitted as the
/// current command or ahead of the first extent's last, ends the read
/// with its status after every byte of the first extent and none of the
/// second; the right ends after the last terminal.
#[test]
fn a_short_or_failed_command_at_a_boundary_ends_the_read_after_the_first_extent() {
    let faults = [
        (Fault::Short { units: 0 }, ReadStatus::Short),
        (
            Fault::Status(DeviceStatus::Kernel(-5)),
            ReadStatus::DeviceError,
        ),
    ];
    for read_ahead in [0, 3] {
        for (fault, status) in faults {
            let (bytes, ended, before, after) = faulted_at_boundary(fault, read_ahead);
            assert_eq!(ended, status, "{read_ahead}");
            let first = &payload(2)[..EXTENT_PAYLOAD as usize];
            assert!(
                bytes == first,
                "{read_ahead} {status:?}: the first extent exactly"
            );
            assert_eq!(after, before, "the right ended");
        }
    }
}

/// A cancel once a command ahead reached the second extent ends the read:
/// while the device still holds commands after the Done, the read's right
/// stays counted; the commands drain to their terminals, the right then
/// ends, and the chunk the caller holds keeps its response buffer until it
/// drops.
#[test]
fn a_cancel_across_the_boundary_drains_device_and_buffer_custody_separately() {
    let storage = storage(3);
    let buffers = arena();
    let mut device = Device::new(&storage, &buffers);
    let p = published(&storage, &device.control, 2, 0, None);
    let before = rights(&storage, &p.object);
    let free = buffers.report(PoolKind::ReadResponse).free;
    let commands = first_commands(p.payload.len(), 0, BUFFER);
    let op = device.volume.read(p.lease.duplicate(), u64::MAX).unwrap();
    for _ in 0..3 {
        let _ = device.volume.grant_read(op);
    }
    let mut out = Vec::with_capacity(16);
    let (mut kept, mut delivered) = (None, 0);
    for _ in 0..512 {
        if device.volume.report().reads_submitted > commands && kept.is_some() {
            break;
        }
        step(&mut device.volume, &device.control, &mut out);
        for event in out.drain(..) {
            if let ReadEvent::Chunk { chunk, .. } = event {
                delivered += chunk.bytes().len();
                kept = Some(chunk);
                let _ = device.volume.grant_read(op);
            }
        }
    }
    // A second-extent command submitted before the first extent's bytes
    // were all delivered went ahead.
    assert!(
        device.volume.report().reads_submitted > commands && delivered < EXTENT_PAYLOAD as usize,
        "an ahead crossed"
    );
    // Holding every outstanding command keeps the device's custody past
    // the Done.
    let held: Vec<_> = device
        .control
        .ready(super::device::sim::Stage::Execute)
        .into_iter()
        .chain(device.control.ready(super::device::sim::Stage::Post))
        .collect();
    for &token in &held {
        let _ = device.control.try_hold(token);
    }
    device.volume.cancel_read(op).unwrap();
    let mut done = false;
    for _ in 0..8 {
        step(&mut device.volume, &device.control, &mut out);
        done |= out.drain(..).any(|event| {
            matches!(
                event,
                ReadEvent::Done {
                    status: ReadStatus::Cancelled,
                    ..
                }
            )
        });
        if done {
            break;
        }
    }
    assert!(done, "the cancel delivered its Done");
    assert!(
        device.control.outstanding() > 0,
        "held commands stay on the device"
    );
    assert_eq!(
        rights(&storage, &p.object),
        before + 1,
        "the right outlives the Done"
    );
    for &token in &held {
        device.control.release(token);
    }
    settle(&mut device.volume, &device.control);
    assert_eq!(
        rights(&storage, &p.object),
        before,
        "the right ended after the terminals"
    );
    assert_eq!(
        buffers.report(PoolKind::ReadResponse).free,
        free - 1,
        "the held chunk keeps its buffer"
    );
    drop(kept);
    assert_eq!(buffers.report(PoolKind::ReadResponse).free, free);
    drop((p.resident, p.lease));
}

/// Reads a three-extent object whole under the grants and span `root`
/// selects and passes each validated chunk, with the volume that holds its
/// window checksums, to `judge`. Returns the chunks judged.
fn each_chunk(
    root: u64,
    mut judge: impl FnMut(&mut super::seeded::SplitMix64, &Device<'_, '_>, &super::ValidatedChunk<'_>),
) -> usize {
    let mut rng = super::seeded::SplitMix64::new(root);
    let span = [BUFFER, 128 * 1024, 512 * 1024][rng.below(3) as usize];
    let metadata = [0, METADATA][rng.below(2) as usize];
    let read_ahead = rng.below(4) as u8;
    let storage = storage(read_ahead);
    let buffers = arena_sized(4, span, 4);
    let (volume, control) = attach_with(&storage, &buffers, span);
    let mut device = Device { volume, control };
    let p = published(&storage, &device.control, 3, metadata, None);
    let op = device.volume.read(p.lease.duplicate(), u64::MAX).unwrap();
    let mut out = Vec::with_capacity(16);
    let mut chunks = 0;
    for _ in 0..512 {
        step(&mut device.volume, &device.control, &mut out);
        for event in out.drain(..) {
            match event {
                ReadEvent::Chunk { chunk, .. } => {
                    judge(&mut rng, &device, &chunk);
                    chunks += 1;
                    drop(chunk);
                    let _ = device.volume.grant_read(op);
                }
                ReadEvent::Done { status, .. } => {
                    assert_eq!(status, ReadStatus::Complete, "root {root}");
                    settle(&mut device.volume, &device.control);
                    drop((p.resident, p.lease));
                    return chunks;
                }
            }
        }
    }
    panic!("no Done");
}

/// A checksum asked for a range that wraps the chunk's offset back before
/// its bytes, or for a range that runs backwards, panics on the range check
/// rather than returning a checksum, with or without debug assertions.
#[test]
fn a_chunk_s_checksum_of_a_wrapping_or_backward_range_panics() {
    let crc = Crc32c::detect();
    let mut answered = Vec::new();
    let chunks = each_chunk(0, |_, device, chunk| {
        let crcs = device.volume.chunk_crcs(chunk);
        let wrapping = std::ops::Range {
            start: usize::MAX - 7,
            end: 0,
        };
        let backward = std::ops::Range { start: 1, end: 0 };
        for range in [wrapping, backward] {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                chunk.crc(
                    crc,
                    &mut super::record::ZeroRuns::new(),
                    crcs,
                    range.clone(),
                )
            }));
            let refused = outcome.as_ref().is_err_and(|payload| {
                payload.downcast_ref::<&str>() == Some(&"a range inside the chunk")
            });
            if !refused {
                answered.push((range, outcome.ok()));
            }
        }
    });
    assert!(chunks > 0, "no chunk");
    assert!(
        answered.is_empty(),
        "ranges outside the chunk not refused by the range check: {answered:x?}"
    );
}
