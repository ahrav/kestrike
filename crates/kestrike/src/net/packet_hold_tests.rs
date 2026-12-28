//! `PacketPool::hold` over a receive buffer that holds a frame as a card lays it: 42 bytes of Ethernet, IPv4
//! and UDP headers at the start of the data room, the 192-byte frame header, then the body.

use super::datagram::{FRAME_OVERHEAD, HEADER_LEN};
use super::packet::{PacketUse, test_pool};

/// The body of the frame: one whole I/O unit and 904 bytes of the next.
const BODY: usize = 5000;

/// A 16,384-byte receive buffer's data room starts 3,862 bytes in, so the frame's body starts at byte 3,862 +
/// 42 + 192 = 4,096 and ends at byte 9,096, 3,192 bytes short of the end of its unit at 12,288. The hold names
/// exactly the body's bytes at that address. The 3,192 bytes behind the body read zero where 0xEE stood, and
/// byte 12,288 keeps its 0xEE. The lease's drop gives its data count back while the reference keeps the
/// buffer off the free stack, and the hold's drop frees it. A hold that started at the lease's first byte
/// would name the frame header, at byte 3,904.
#[test]
fn a_hold_names_the_body_on_its_unit_and_zeroes_the_unit_s_tail() {
    let pool = test_pool(4, 1).unwrap();
    let mut lease = pool.acquire(PacketUse::Data).unwrap();
    let frame = FRAME_OVERHEAD + HEADER_LEN + BODY;
    let room = lease.buffer_mut();
    room.fill(0xEE);
    for (at, byte) in room[FRAME_OVERHEAD + HEADER_LEN..frame]
        .iter_mut()
        .enumerate()
    {
        *byte = at as u8;
    }
    lease.set_len(frame);
    lease.keep(FRAME_OVERHEAD..frame);
    let buffer = lease.bytes().as_ptr().addr() - 3862 - FRAME_OVERHEAD;
    let hold = pool
        .hold(&mut lease, HEADER_LEN..HEADER_LEN + BODY)
        .unwrap();
    assert_eq!(hold.device_addr().addr().get() - buffer, 4096);
    let body: Vec<u8> = (0..BODY).map(|at| at as u8).collect();
    assert_eq!(hold.bytes(), body);
    assert_eq!(&lease.bytes()[HEADER_LEN..], body);
    assert_eq!(pool.report().data, 1);
    drop(lease);
    let report = pool.report();
    assert_eq!(
        (report.data, report.free),
        (0, 3),
        "the reference keeps the buffer"
    );
    assert_eq!(hold.bytes(), body);
    drop(hold);
    assert_eq!(pool.report().free, 4);
    // The buffer is the free stack's top, so the next lease reads what the hold left behind the body.
    let mut again = pool.acquire(PacketUse::Data).unwrap();
    assert_eq!(again.bytes().as_ptr().addr() - 3862, buffer);
    let room = again.buffer_mut();
    let end = FRAME_OVERHEAD + HEADER_LEN + BODY;
    assert!(room[end..end + 3192].iter().all(|byte| *byte == 0));
    assert_eq!(room[end + 3192], 0xEE, "byte 12,288 of the buffer");
}
