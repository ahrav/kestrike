//! A second read goes at the call that finds the first one's bytes wrong, whether or not that call has submits left.

use super::super::failed_read_leaves_tests::{held, reads, start, storage};
use super::super::hit_tests::published;
use super::super::publish_tests::key;
use super::super::volume_fixture::{Device, arena, settle, step};
use super::super::writable_tests::bytes;
use super::super::{Grant, ReadEvent, ReadStatus};
use crate::bind::DeviceKind;

/// With one submit a call, a read of two commands takes it and the wrong read behind that one is read again.
/// Each start of the call's walk runs, so one of them visits the long read first.
#[test]
fn a_second_read_behind_a_spent_burst_leaves_in_the_same_call_and_the_call_counts_both() {
    let mut most = 0;
    let slots = {
        let (storage, buffers) = (storage(), arena());
        let dev = Device::new(&storage, &buffers);
        dev.volume.reads.len()
    };
    for first in 0..slots {
        let storage = storage();
        let buffers = arena();
        let _kind = held(DeviceKind::Nvme);
        let mut dev = Device::new(&storage, &buffers);
        let long = published(&storage, &mut dev, &key(1), 0, &bytes(24_676, 1));
        let wrong = published(&storage, &mut dev, &key(2), 0, &bytes(100, 2));
        dev.control
            .damage(start(&storage, wrong.id().slot_index()), 512);
        let op = dev.volume.read(long.duplicate(), u64::MAX).unwrap();
        dev.volume.read(wrong.duplicate(), u64::MAX).unwrap();
        assert_eq!(
            dev.volume.grant_read(op),
            Ok(Grant::Added),
            "premise: the long read has a second command to submit behind its first one's bytes"
        );
        dev.volume.tick.submit_burst = 1;
        dev.volume.cursor = first;
        let before = reads(&dev.control).len();
        let mut out = Vec::with_capacity(16);
        dev.control.tick(64);
        let report = dev.volume.poll_storage(0, &mut out);
        let sent = reads(&dev.control).len() - before;
        assert_eq!(report.submitted as usize, sent, "a walk from slot {first}");
        most = most.max(sent);
        dev.volume.tick.submit_burst = 8;
        let mut ends = Vec::new();
        for _ in 0..64 {
            for event in out.drain(..) {
                match event {
                    ReadEvent::Chunk { op, .. } => {
                        let _ = dev.volume.grant_read(op);
                    }
                    ReadEvent::Done { status, .. } => ends.push(status),
                }
            }
            step(&mut dev.volume, &dev.control, &mut out);
        }
        assert_eq!(ends.len(), 2, "{ends:?}");
        assert!(ends.contains(&ReadStatus::Complete), "{ends:?}");
        drop((long, wrong));
        settle(&mut dev.volume, &dev.control);
    }
    assert_eq!(most, 2, "the burst's one submit and the second read");
}
