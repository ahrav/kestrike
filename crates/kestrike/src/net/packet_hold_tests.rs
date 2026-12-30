//! The `PacketPool::hold` test uses the PUT DATA receive layout: 42 bytes of Ethernet, IPv4 and UDP headers at
//! the start of the data room, a 192-byte frame header, a 16-byte header tag, then the body.

use super::datagram::{FRAME_OVERHEAD, HEADER_LEN, HEADER_TAG_LEN};
use super::packet::{PacketUse, test_pool};

/// The body of the frame: one whole I/O unit and 904 bytes of the next.
const BODY: usize = 5000;
const LEAD: usize = HEADER_LEN + HEADER_TAG_LEN;

/// A 16,384-byte receive buffer's data room starts 3,846 bytes in, so the frame's body starts at byte 3,846 +
/// 42 + 192 + 16 = 4,096 and ends at byte 9,096, 3,192 bytes short of the end of its unit at 12,288. The hold names
/// exactly the body's bytes at that address. The 3,192 bytes behind the body read zero where 0xEE stood, and
/// byte 12,288 keeps its 0xEE. The lease's drop gives its data count back while the reference keeps the
/// buffer off the free stack, and the hold's drop frees it. The lease starts at the frame header at buffer
/// offset 3,888; `LEAD` is the body offset relative to the lease.
#[test]
fn a_hold_names_the_body_on_its_unit_and_zeroes_the_unit_s_tail() {
    let pool = test_pool(4, 1).unwrap();
    let mut lease = pool.acquire(PacketUse::Data).unwrap();
    let frame = FRAME_OVERHEAD + LEAD + BODY;
    let room = lease.buffer_mut();
    room.fill(0xEE);
    for (at, byte) in room[FRAME_OVERHEAD + LEAD..frame].iter_mut().enumerate() {
        *byte = at as u8;
    }
    lease.set_len(frame);
    lease.keep(FRAME_OVERHEAD..frame);
    let buffer = lease.bytes().as_ptr().addr() - 3846 - FRAME_OVERHEAD;
    let hold = pool.hold(&mut lease, LEAD..LEAD + BODY).unwrap();
    assert_eq!(hold.device_addr().addr().get() - buffer, 4096);
    let body: Vec<u8> = (0..BODY).map(|at| at as u8).collect();
    assert_eq!(hold.bytes(), body);
    assert_eq!(&lease.bytes()[LEAD..], body);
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
    assert_eq!(again.bytes().as_ptr().addr() - 3846, buffer);
    let room = again.buffer_mut();
    let end = FRAME_OVERHEAD + LEAD + BODY;
    assert!(room[end..end + 3192].iter().all(|byte| *byte == 0));
    assert_eq!(room[end + 3192], 0xEE, "byte 12,288 of the buffer");
}

#[test]
fn each_hold_of_a_body_leaves_its_unit_s_tail_zero_and_a_rewritten_tail_is_zeroed_again() {
    let pool = test_pool(4, 1).unwrap();
    let mut lease = pool.acquire(PacketUse::Data).unwrap();
    let (frame, end) = (FRAME_OVERHEAD + LEAD + BODY, FRAME_OVERHEAD + LEAD + BODY);
    lease.buffer_mut().fill(0xEE);
    lease.set_len(frame);
    lease.keep(FRAME_OVERHEAD..frame);
    let check = pool.hold_inner(&mut lease, LEAD..LEAD + BODY).unwrap();
    // SAFETY: The test reads the lease's bytes through fresh references after both holds are dropped.
    let piece = unsafe { pool.hold_edged(&mut lease, LEAD..LEAD + BODY, 0) }.unwrap();
    drop((check, piece));
    let tail = |lease: &mut super::packet::PacketLease<'_>| {
        let room = lease.buffer_mut();
        room[end - FRAME_OVERHEAD..end - FRAME_OVERHEAD + 3192].to_vec()
    };
    assert!(tail(&mut lease).iter().all(|byte| *byte == 0));
    lease.buffer_mut()[end - FRAME_OVERHEAD + 7] = 0x5A;
    let again = pool.hold(&mut lease, LEAD..LEAD + BODY).unwrap();
    drop(again);
    assert!(
        tail(&mut lease).iter().all(|byte| *byte == 0),
        "a byte written behind the body between two holds is zeroed by the next hold"
    );
}
