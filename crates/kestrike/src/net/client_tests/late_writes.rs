//! After `Net::write_late` changes a DATA byte following `poll_into`, the fragment delivered to the caller must still match the corresponding bytes in `source`.

use super::super::datagram::HEADER_LEN;
use super::*;

const FULL: usize = FRAGMENT_LEN as usize;

fn fragment_behind_a_late_write(len: usize, index: usize, late: usize) {
    let source = object(len, 101);
    let pool = receive_pool();
    let releases = releases();
    let (client_end, mut owner_end, net) = network(64, 8400, 101, [Faults::default(); 2]);
    let mut owner = Owner::new(vec![([1; 32], source.clone())]);
    let mut client = client(&pool, &releases, client_end);
    client.session(0);
    let (link, end) = (&net, &mut owner_end);
    let start = drive(&mut client, &mut owner, end, link, 0, 1_000, active);
    let id = client
        .get([1; 32], 0, 1 << 20, start * 100, 1_000_000)
        .unwrap();
    let count = len.div_ceil(FULL);
    let queued = held_reply(&mut client, &mut owner, &mut owner_end, &net, start, count);
    let mut lodged = Lodged {
        id,
        bytes: vec![MARK; len],
    };
    let mut now = (start + 100) * 100;
    for (at, frame) in queued.iter().enumerate().take(index + 1) {
        net.borrow_mut().inject(0, frame);
        let report = client.poll_into(now, &mut lodged);
        assert_eq!(report.accepted, 1, "premise: fragment {at} of {len} bytes");
        now += 100;
        if at < index {
            drop(client.take(id));
        }
    }
    // SAFETY: The fetch core holds the datagram, and the client keeps no borrow of its bytes between calls.
    unsafe { net.borrow_mut().write_late(0, HEADER_LEN + late) };
    let lease = client.take(id).expect("the fragment is delivered");
    let range = index * FULL..((index + 1) * FULL).min(len);
    let handed = match lease.copied() {
        true => &lodged.bytes[range.clone()],
        false => lease.bytes(),
    };
    assert!(
        handed == &source[range],
        "fragment {index} of {len} bytes, byte {late} changed: copied {}",
        lease.copied()
    );
}

#[test]
fn a_byte_that_changes_behind_a_fragment_s_check_reaches_no_caller() {
    for len in [1, 1_000, 1_023, 1_024, 4_096, FULL] {
        for late in [0, len - 1] {
            fragment_behind_a_late_write(len, 0, late);
        }
    }
    for tail in [1, 1_000, 1_024, 5_001, FULL] {
        for late in [0, tail - 1] {
            fragment_behind_a_late_write(FULL + tail, 1, late);
        }
    }
}
