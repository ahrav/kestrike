//! On the simulated volume, a full-extent fill over a 131,072-byte grant writes 131,072 and 126,976 bytes, with the
//! header segment last.

use super::device::sim::Event;
use super::device::{CommandToken, IO_UNIT};
use super::geometry::EXTENT_PAYLOAD;
use super::publish_tests::{TRIES, budget};
use super::sequence_write_tests::{reserve, storage, stream};
use super::test_platform::TestPlatform;
use super::volume::ReadStatus;
use super::volume_fixture::{Device, maintenance_len, pools_on, read_back};
use crate::index::Key;

const KEY: Key = [0x31; 32];
const GRANT: u32 = 131_072;

fn payload() -> Vec<u8> {
    (0..EXTENT_PAYLOAD).map(|at| (at * 7 + 3) as u8).collect()
}

#[test]
fn a_full_extent_fill_over_a_131_072_grant_writes_131_072_and_126_976_bytes_the_header_segment_last()
 {
    let storage = storage();
    let arena = pools_on(
        TestPlatform::heap(4096),
        (4, GRANT),
        (4, GRANT),
        maintenance_len(),
    );
    let mut dev = Device::granting(&storage, &arena, (GRANT, 8));
    let payload = payload();
    let mut fill = reserve(&storage, &KEY, &payload);
    dev.control.set_capture_bound(1 << 16);
    dev.control.clear_capture();
    let mut data: Vec<CommandToken> = Vec::new();
    stream(&mut dev, &mut fill, &payload, |_, _, token| {
        data.push(token)
    });
    let ready = fill.is_ready(&dev.volume);
    let lease = (fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget()))
        .expect("the ready fill publishes");
    let delivered = read_back(&mut dev.volume, &dev.control, &lease);
    let events = dev.control.events();
    let executed = |wanted: &dyn Fn(&CommandToken) -> bool| -> Vec<usize> {
        (events.iter())
            .filter_map(|event| match event {
                Event::Executed { token, len, .. } if wanted(token) => Some(*len),
                _ => None,
            })
            .collect()
    };
    let segments: Vec<usize> = (data.iter())
        .map(|token| executed(&|seen| seen == token))
        .map(|lens| lens.iter().sum())
        .collect();
    let (read, bytes) = (delivered.status, delivered.bytes == payload);
    drop(lease);
    drop(dev);
    assert!(ready, "premise: the fill was ready before its publish");
    assert_eq!(
        segments,
        [126_976, 131_072],
        "the record's 258,048 bytes go as the tail segment, then the header segment"
    );
    assert_eq!((63 * IO_UNIT) as usize, 126_976 + 131_072);
    assert_eq!((read, bytes), (ReadStatus::Complete, true));
}
