//! These tests read a full extent using the `AttachShape` selected for a grant below 262,144 bytes.

use crate::storage::device::sim::{Event, Mode, SimConfig, SimControl, StatusForm};
use crate::storage::device::{IO_UNIT, Operation, SECTOR};
use crate::storage::ledger::EngineBudget;
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume::volume_tests::{
    CAPACITY, CHUNK, Record, SESSION, TICK, TestVolume, place, record, storage_for_shape,
};
use crate::storage::volume::{ReadEvent, ReadStatus, Volume};
use crate::storage::volume_fixture::{attached, bootstrap, pools_on, step};
use crate::storage::{AttachShape, BufferArena, Storage};

const FULL: u64 = 254_464;

fn full_body() -> u32 {
    let body = 62 * IO_UNIT as u32;
    let layout = crate::storage::RecordConfig { chunk_len: CHUNK }
        .validate()
        .expect("a valid chunk length")
        .layout(0, body);
    assert_eq!(
        (
            layout.record_len().next_multiple_of(SECTOR as u64),
            layout.record_units()
        ),
        (FULL, 63),
        "premise: the record reads to byte {FULL} and spans 63 units"
    );
    body
}

struct Composed {
    shape: AttachShape,
    storage: Storage<TestPlatform>,
    arena: BufferArena<TestPlatform>,
}

fn composed(granted: u32) -> Composed {
    let shape = AttachShape::select(granted, CHUNK).expect("a grant whose buffer holds the chunk");
    let buffer = shape.buffer_bytes;
    Composed {
        shape,
        storage: storage_for_shape(&shape, full_body() as usize),
        arena: pools_on(TestPlatform::heap(4096), (16, buffer), (8, buffer), 4096),
    }
}

fn attach<'s, 'a>(
    composed: &'s Composed,
    arena: &'a BufferArena<TestPlatform>,
    granted: u32,
) -> (TestVolume<'s, 'a>, SimControl) {
    let (disk, control) = attached(SimConfig {
        seed: 7,
        capacity: CAPACITY,
        queue_depth: u32::from(composed.shape.table_depth),
        max_transfer: granted,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: crate::storage::device::sim::SCRIPT,
    });
    let admitted =
        AttachShape::admit_granted(&composed.storage, arena, &disk, composed.shape.table_depth);
    assert_eq!(
        admitted,
        Ok(composed.shape),
        "the serving gate's check admits the composition"
    );
    let mut volume = Volume::attach(
        &composed.storage,
        arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        crate::storage::ServingAuthority::fixture(),
        composed.shape.table_depth,
        TICK,
        &mut EngineBudget::new(1 << 24),
    )
    .map_err(|(error, _)| error)
    .expect("attach");
    bootstrap(&mut volume, &control);
    (volume, control)
}

struct Seen {
    handed: Vec<u8>,
    ends: Vec<u64>,
    status: Option<ReadStatus>,
    commands: Vec<usize>,
}

fn read(granted: u32, damaged: Option<u32>) -> (Record, Seen) {
    let composed = composed(granted);
    let (mut volume, control) = attach(&composed, &composed.arena, granted);
    let mut placed = record(0, 0, full_body(), SESSION, 0x5ea1);
    if let Some(index) = damaged {
        let at = u64::from(index) * u64::from(CHUNK) + 5;
        placed.bytes[at as usize] ^= 0x40;
    }
    place(&composed.storage, &control, &placed);
    control.clear_capture();
    let op = volume
        .read_raw(&placed.read, u64::MAX)
        .expect("an admitted read");
    let mut seen = Seen {
        handed: Vec::new(),
        ends: Vec::new(),
        status: None,
        commands: Vec::new(),
    };
    let mut out = Vec::with_capacity(8);
    for _ in 0..256 {
        step(&mut volume, &control, &mut out);
        for event in out.drain(..) {
            match event {
                ReadEvent::Chunk { range, chunk, .. } => {
                    seen.handed.extend_from_slice(chunk.bytes());
                    seen.ends.push(range.end);
                    let _ = volume.grant_read(op);
                }
                ReadEvent::Done { status, .. } => seen.status = Some(status),
            }
        }
        if seen.status.is_some() && control.outstanding() == 0 {
            break;
        }
    }
    let events = control.events();
    let reads: Vec<_> = (events.iter())
        .filter_map(|event| match event {
            Event::Submitted(token, Operation::Read) => Some(*token),
            _ => None,
        })
        .collect();
    seen.commands = (events.iter())
        .filter_map(|event| match event {
            Event::Executed { token, len, .. } if reads.contains(token) => Some(*len),
            _ => None,
        })
        .collect();
    drop(volume);
    (placed, seen)
}

#[test]
fn a_full_extent_reads_as_131_072_and_123_392_bytes_over_a_131_072_grant_and_verifies() {
    let (placed, seen) = read(131_072, None);
    assert_eq!(seen.commands, [131_072, 123_392]);
    assert_eq!(seen.status, Some(ReadStatus::Complete));
    assert_eq!(seen.handed, placed.payload);
}

#[test]
fn a_full_extent_reads_as_four_commands_over_a_65_536_grant_and_verifies() {
    let (placed, seen) = read(65_536, None);
    assert_eq!(seen.commands, [65_536, 65_536, 65_536, 57_856]);
    assert_eq!(seen.status, Some(ReadStatus::Complete));
    assert_eq!(seen.handed, placed.payload);
}

#[test]
fn a_damaged_chunk_of_the_second_command_ends_the_read_with_no_chunk_at_or_past_it() {
    let (placed, seen) = read(131_072, Some(17));
    assert_eq!(seen.status, Some(ReadStatus::ChunkMismatch { index: 17 }));
    assert_eq!(
        seen.commands.len(),
        2,
        "premise: the read submitted its second command"
    );
    let header = placed.layout.header_bytes() as u64;
    let before = 17 * u64::from(CHUNK) - header;
    assert_eq!(
        seen.ends.last(),
        Some(&before),
        "chunk 16 is the last handed off"
    );
    assert_eq!(seen.handed, placed.payload[..before as usize]);
}
