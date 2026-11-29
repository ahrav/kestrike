//! The waiting pass's cursor: a read that waits for a command of the read share is reached within one round of the waiting set wherever the tick cursor stands.

use super::lifecycle_tests::dones;
use super::volume_tests::{
    CHUNK, SESSION, TICK, TestVolume, arena_with, attach, last_submitted, place, record,
    storage_shared,
};
use super::{ReadStatus, TickConfig};

/// A marked waiting read takes a command within one round of the waiting set while each freed command's read is replaced by a read admitted into its slot, below the waiting read.
///
/// `storage_shared(3, 1)`: read A holds the one command of the share in slot 0, and reads B and W wait for it in slots 1 and 2, both marked. Each read's verification takes `read_ops` serving calls, so the tick cursor stands at the same slot at every call whose share has room, and at each read's `Done` a new read enters its freed slot and waits behind the marked reads. While one read holds the command the waiting set holds at most `read_ops - 1` reads, so a round of the waiting set reaches W within `read_ops - 1` freed commands.
#[test]
fn a_marked_waiting_read_takes_a_command_while_replacement_reads_enter_lower_slots() {
    const READ_OPS: u32 = 3;
    const FREED: usize = 4 * READ_OPS as usize;
    let storage = storage_shared(READ_OPS, 1);
    let arena = arena_with(READ_OPS, 1);
    let records: Vec<_> = (0..FREED as u64 + 3)
        .map(|at| record(at * 10, 0, CHUNK, SESSION, at + 1))
        .collect();
    let verified = records[0].layout.header_bytes() + CHUNK as usize;
    let tick = TickConfig {
        validate_bytes: verified.div_ceil(READ_OPS as usize),
        ..TICK
    };
    let (mut volume, control) = attach(&storage, &arena, tick);
    for placed in &records {
        place(&storage, &control, placed);
    }
    let mut unread = records.iter();
    let mut admit = |volume: &mut TestVolume<'_, '_>| {
        let placed = unread.next().expect("a record to admit");
        volume.read_raw(&placed.read, u64::MAX).expect("admitted")
    };
    let first = admit(&mut volume);
    let mut held = last_submitted(&control);
    control.hold(held);
    let _b = admit(&mut volume);
    let w = admit(&mut volume);
    assert_eq!(
        (
            first.slot,
            w.slot,
            volume.report().reads_submitted,
            volume.waiting.members(),
            volume.waiting.share_other(first.slot)
        ),
        (0, 2, 1, 2, true),
        "A holds the command in slot 0, and B and W wait for the share"
    );
    let waits =
        |volume: &TestVolume<'_, '_>, slot: u32| volume.waiting.next(slot, slot + 1).is_some();
    let cursor = volume.cursor;
    let mut out = Vec::with_capacity(16);
    let mut served = Vec::new();
    let mut reached = None;
    for freed in 1..=FREED {
        assert_eq!(
            volume.cursor, cursor,
            "the cursor stands at slot {cursor} at each freed command"
        );
        let before: Vec<u32> = (0..READ_OPS).filter(|&slot| waits(&volume, slot)).collect();
        control.release(held);
        control.tick(8);
        let submitted = volume.report().reads_submitted;
        volume.poll_storage(0, &mut out);
        assert_eq!(
            volume.report().reads_submitted,
            submitted + 1,
            "the terminal's call gives the freed command to one waiting read"
        );
        held = last_submitted(&control);
        control.hold(held);
        served.extend(before.iter().copied().filter(|&slot| !waits(&volume, slot)));
        if !waits(&volume, w.slot) {
            reached = Some(freed);
            break;
        }
        assert!(volume.waiting.shares(w.slot), "W stays marked");
        let mut calls = 1;
        let mut ended = dones(&mut out);
        while ended.is_empty() {
            assert!(
                calls < READ_OPS,
                "verification ends within {READ_OPS} calls"
            );
            volume.poll_storage(0, &mut out);
            calls += 1;
            ended = dones(&mut out);
        }
        assert_eq!(
            (calls, ended.len(), ended[0].1),
            (READ_OPS, 1, ReadStatus::Complete),
            "the read that held the command verifies in {READ_OPS} serving calls"
        );
        let replacement = admit(&mut volume);
        assert_eq!(
            (replacement.slot, waits(&volume, replacement.slot)),
            (ended[0].0.slot, true),
            "the replacement read enters the freed slot and waits"
        );
    }
    let bound = READ_OPS as usize - 1;
    assert!(
        reached.is_some_and(|freed| freed <= bound),
        "W in slot {} took a command at freed command {reached:?}, past the bound of {bound}; the freed commands went to slots {served:?}",
        w.slot
    );
}
