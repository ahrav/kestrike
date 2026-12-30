//! Controls of the buffer arena's custody cases in `storage::device`. Each case plants one custody fault, takes the
//! steps of the case it controls and asserts what that case refuses. Without its plant each case fails.

use crate::storage::test_platform::{Op, TestPlatform};
use crate::storage::{
    BufferArena, BufferConfig, EngineBudget, HugepageSize, NodeMask, PoolKind, PoolSpec,
};

const KIND: PoolKind = PoolKind::ReadResponse;

/// An arena of two 4 KiB buffers in one 2 MiB backing page.
fn arena() -> BufferArena<TestPlatform> {
    let pools = [PoolSpec {
        kind: KIND,
        count: 2,
        buffer_len: 4096,
    }];
    let validated = BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes: NodeMask::from_nodes(&[0]).unwrap(),
        pools: &pools,
    }
    .validate()
    .unwrap();
    let platform = TestPlatform::heap(4096);
    BufferArena::initialize(&validated, platform, &mut EngineBudget::new(usize::MAX)).unwrap()
}

/// The device's reference returns ahead of the device's read, so the handle gives a mutable view and the device reads
/// the byte written through it.
#[test]
fn negative_control_a_reference_returned_ahead_of_the_read_lets_the_handle_change_the_bytes() {
    let arena = arena();
    let mut buffer = arena.acquire(KIND).unwrap();
    let hold = buffer.source(0..8).unwrap().hold().unwrap();
    let device = hold.device_addr();
    drop(hold);
    buffer.bytes_mut()[0] = 1;
    // SAFETY: `device` is the first byte of a held buffer in the live backing, and the view above has ended.
    let read = unsafe { device.read() };
    assert_eq!(
        read, 1,
        "the device reads a byte that the handle changed under it"
    );
}

/// The custody record ends the hold of a forgotten handle, so the release passes and unmaps the backing under it.
#[test]
fn negative_control_a_forgotten_holder_that_no_record_counts_lets_the_release_unmap_its_buffer() {
    let arena = arena();
    let log = arena.platform().log();
    let buffer = arena.acquire(KIND).unwrap();
    let index = buffer.index();
    let held = buffer.range(4096).unwrap().addr().as_ptr().addr();
    std::mem::forget(buffer);
    arena.pools().release_index(KIND, index);
    assert_eq!(arena.release().unwrap(), crate::storage::Released::Complete);
    let unmaps = log.calls(Op::Unmap);
    assert!(
        matches!(unmaps[..], [unmap] if (unmap.base..unmap.base + unmap.len).contains(&held)),
        "the release unmapped the buffer of a forgotten holder"
    );
}

/// A buffer returns to its pool while its handle lives, so the next acquire hands the same bytes to a second writer.
#[test]
fn negative_control_a_buffer_freed_under_its_handle_reads_back_another_writer_s_bytes() {
    let arena = arena();
    let mut first = arena.acquire(KIND).unwrap();
    arena.pools().release_index(KIND, first.index());
    let mut second = arena.acquire(KIND).unwrap();
    first.bytes_mut().fill(1);
    second.bytes_mut().fill(2);
    let saw_second = first.bytes().contains(&2);
    // The two handles share one hold, so one of them alone may end it.
    std::mem::forget(first);
    assert!(
        saw_second,
        "a live writable buffer reads back another buffer's bytes"
    );
}
