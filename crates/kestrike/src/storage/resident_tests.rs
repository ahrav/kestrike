//! These tests cover [`Resident`](super::resident::Resident) storage and device I/O for records that fit in one device unit.

use super::device::sim::{Mode, SCRIPT, SimConfig, StatusForm, sim};
use super::device::{
    BufferArena, BufferConfig, CommandToken, Completion, CompletionSink, DeviceRange, Disk,
    Operation, PoolKind, PoolSpec, SubmitRefusal,
};
use super::ledger::EngineBudget;
use super::os::HugepageSize;
use super::placement::NodeMask;
use super::resident::{Resident, ResidentError};
use super::test_platform::TestPlatform;

const CHUNK: u32 = 8192;
const UNIT: u32 = 4096;
/// For an 8192-byte window, the record header uses 108 fixed bytes and two 4-byte entries, leaving 3980 payload bytes in one device unit.
const ONE_UNIT_PAYLOAD: usize = 4096 - (108 + 8);

fn key(byte: u8) -> [u8; 32] {
    [byte; 32]
}

fn table(slots: usize) -> Resident {
    Resident::new(slots, CHUNK).unwrap()
}

#[test]
fn put_then_get_returns_the_stored_payload() {
    let mut resident = table(4);
    for (name, len) in [(1u8, 64usize), (2, 300), (3, 1000), (4, 3000)] {
        let body = vec![name; len];
        resident.put(key(name), &body).unwrap();
        assert_eq!(resident.get(&key(name)), Some(body.as_slice()));
    }
    assert_eq!(resident.get(&key(9)), None);
}

#[test]
fn put_replaces_the_payload_of_an_existing_key() {
    let mut resident = table(1);
    resident.put(key(1), &[7, 7, 7]).unwrap();
    resident.put(key(1), &[8, 8]).unwrap();
    assert_eq!(resident.get(&key(1)), Some(&[8, 8][..]));
}

#[test]
fn a_payload_past_one_unit_is_left_out_and_a_full_table_keeps_its_bodies() {
    let mut resident = table(1);
    let over = vec![1u8; ONE_UNIT_PAYLOAD + 1];
    assert_eq!(
        resident.put(key(1), &over),
        Err(ResidentError::TooLarge {
            len: ONE_UNIT_PAYLOAD + 1,
            limit: ONE_UNIT_PAYLOAD as u64,
        })
    );
    assert_eq!(resident.get(&key(1)), None);
    let fit = vec![2u8; ONE_UNIT_PAYLOAD];
    resident.put(key(2), &fit).unwrap();
    assert_eq!(resident.get(&key(2)), Some(fit.as_slice()));
    assert_eq!(resident.put(key(3), &[1]), Err(ResidentError::Full));
    assert_eq!(resident.get(&key(2)), Some(fit.as_slice()));
    assert_eq!(resident.get(&key(3)), None);
}

#[test]
fn new_rejects_zero_slots_and_a_zero_window() {
    assert!(matches!(
        Resident::new(0, CHUNK),
        Err(ResidentError::NoSlots)
    ));
    assert!(matches!(Resident::new(1, 0), Err(ResidentError::Chunk(_))));
}

fn device() -> (super::device::sim::SimDisk, super::device::sim::SimControl) {
    sim(SimConfig {
        seed: 1,
        capacity: 1 << 20,
        queue_depth: 4,
        max_transfer: 64 * 1024,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    })
}

fn arena() -> BufferArena<TestPlatform> {
    let pools = [
        PoolSpec {
            kind: PoolKind::ReadResponse,
            count: 2,
            buffer_len: UNIT,
        },
        PoolSpec {
            kind: PoolKind::ReceiveWrite,
            count: 2,
            buffer_len: UNIT,
        },
        PoolSpec {
            kind: PoolKind::Maintenance,
            count: 1,
            buffer_len: UNIT,
        },
    ];
    let validated = BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes: NodeMask::from_nodes(&[0]).unwrap(),
        pools: &pools,
    }
    .validate()
    .unwrap();
    BufferArena::initialize(
        &validated,
        TestPlatform::heap(4096),
        &mut EngineBudget::new(usize::MAX),
    )
    .unwrap()
}

fn submit(
    disk: &mut super::device::sim::SimDisk,
    op: Operation,
    raw: u64,
    buffer: &super::device::Buffer<'_>,
) -> Result<(), SubmitRefusal> {
    let device = DeviceRange::new(0, UNIT).unwrap();
    let memory = buffer.range(UNIT).unwrap();
    // SAFETY: the caller holds `buffer` and reads it only after this command's completion is picked.
    unsafe {
        match op {
            Operation::Read => disk.submit_read(CommandToken::from_raw(raw), device, memory),
            Operation::Write => disk.submit_write(CommandToken::from_raw(raw), device, memory),
        }
    }
}

fn pick(disk: &mut super::device::sim::SimDisk) -> Vec<Completion> {
    let mut out = Vec::with_capacity(4);
    let mut sink = CompletionSink::new(&mut out, 4);
    disk.pick_completions(&mut sink);
    assert_eq!(sink.refused(), 0);
    out
}

#[test]
fn a_resident_fill_and_hit_accept_no_device_command_and_a_unit_record_is_one_write_and_one_read() {
    let arena = arena();
    let (mut disk, control) = device();
    let mut resident = table(2);
    let body = vec![0xABu8; 300];
    resident.put(key(1), &body).unwrap();
    assert_eq!(resident.get(&key(1)), Some(body.as_slice()));
    assert_eq!(control.capture().accepted, 0);
    assert!(control.capture().events.is_empty());

    let mut write = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    write.bytes_mut().fill(0xCD);
    submit(&mut disk, Operation::Write, 1, &write).unwrap();
    control.tick(1);
    assert_eq!(pick(&mut disk).len(), 1);
    let mut read = arena.acquire(PoolKind::ReadResponse).unwrap();
    read.bytes_mut().fill(0);
    submit(&mut disk, Operation::Read, 2, &read).unwrap();
    control.tick(1);
    assert_eq!(pick(&mut disk).len(), 1);
    assert!(read.bytes().iter().all(|byte| *byte == 0xCD));

    let capture = control.capture();
    assert!(!capture.overflow);
    assert_eq!(capture.accepted, 2);
    let lengths: Vec<u32> = capture
        .events
        .iter()
        .filter_map(|event| match event {
            super::device::sim::Captured::Submitted { device, .. } => Some(device.byte_len()),
            _ => None,
        })
        .collect();
    assert_eq!(lengths, vec![UNIT, UNIT]);
    drop((write, read));
    assert!(arena.release().is_ok());
}
