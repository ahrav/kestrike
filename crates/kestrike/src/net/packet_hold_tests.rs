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

/// A buffer whose data lease ended stays out of the pool while a reference reads it, so it still takes one of the three places data has in a pool of four with one kept back. Two more data leases fill the cap; a third, or a control lease turned to data, would take the buffer that is kept back, and a control lease takes it. The reference's end gives the place back.
#[test]
fn a_buffer_a_reference_holds_behind_its_lease_s_end_keeps_its_place_under_the_data_cap() {
    let pool = test_pool(4, 1).unwrap();
    let mut first = pool.acquire(PacketUse::Data).unwrap();
    first.set_len(BODY);
    let hold = pool.hold_inner(&mut first, 0..BODY).unwrap();
    drop(first);
    let _second = pool.acquire(PacketUse::Data).unwrap();
    let third = pool.acquire(PacketUse::Data).unwrap();
    assert!(
        pool.acquire(PacketUse::Data).is_err(),
        "the free buffer is kept back"
    );
    let mut control = pool.acquire(PacketUse::Control).expect("the reserve");
    assert!(!control.has_data_room());
    assert!(control.retain_as_data().is_err(), "a control lease as data");
    drop(third);
    assert!(control.retain_as_data().is_ok(), "a data lease ended");
    assert!(pool.acquire(PacketUse::Data).is_err(), "the cap again");
    drop(hold);
    assert!(
        pool.acquire(PacketUse::Data).is_ok(),
        "the reference's place is free"
    );
}

#[test]
fn a_check_s_hold_and_an_edged_hold_leave_the_bytes_behind_a_body_and_pad_back_zeroes_them() {
    let pool = test_pool(4, 1).unwrap();
    let mut lease = pool.acquire(PacketUse::Data).unwrap();
    let frame = FRAME_OVERHEAD + LEAD + BODY;
    lease.buffer_mut().fill(0xEE);
    lease.set_len(frame);
    lease.keep(FRAME_OVERHEAD..frame);
    let behind = |lease: &mut super::packet::PacketLease<'_>| {
        lease.buffer_mut()[LEAD + BODY..][..3193].to_vec()
    };
    for padded in [false, true] {
        let check = pool.hold_inner(&mut lease, LEAD..LEAD + BODY).unwrap();
        // SAFETY: The test reads the lease's bytes through fresh references created after both holds are dropped.
        let mut piece = unsafe { pool.hold_edged(&mut lease, LEAD..LEAD + BODY, 0) }.unwrap();
        if padded {
            assert!(piece.pad_back(), "the piece and the check inside it");
            assert_eq!(piece.bytes().len(), 8192);
        }
        drop((check, piece));
        let bytes = behind(&mut lease);
        let tail = if padded { 0 } else { 0xEE };
        assert_eq!(bytes[..3192], [tail; 3192], "padded {padded}");
        assert_eq!(bytes[3192], 0xEE, "byte 12,288 of the buffer");
    }
}

#[test]
fn each_hold_of_a_body_leaves_its_unit_s_tail_zero_and_a_rewritten_tail_is_zeroed_again() {
    let pool = test_pool(4, 1).unwrap();
    let mut lease = pool.acquire(PacketUse::Data).unwrap();
    let (frame, end) = (FRAME_OVERHEAD + LEAD + BODY, FRAME_OVERHEAD + LEAD + BODY);
    lease.buffer_mut().fill(0xEE);
    lease.set_len(frame);
    lease.keep(FRAME_OVERHEAD..frame);
    drop(pool.hold(&mut lease, LEAD..LEAD + BODY).unwrap());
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
