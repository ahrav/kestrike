//! A fragment that a slower of the eight flows brings behind later frames of its session.

use super::*;

/// The full DATA frames, of 8,426 bytes on the wire, that a link of 100 gigabits a second carries in the 500 microseconds a get waits before it names a hole.
const PASSED: u64 = 742;

/// A get of two fragments takes fragment 0 where the session has admitted a frame [`PASSED`] numbers behind it: the get ends complete in that poll and asks for no fragment again. The same frame once more is a duplicate.
#[test]
fn a_fragment_that_a_slower_flow_brings_inside_a_gap_s_wait_is_taken() {
    let (pool, releases) = (receive_pool(), releases());
    let (client_end, mut owner_end, net) = network(64, 8400, 31, [Faults::default(); 2]);
    let mut client = client(&pool, &releases, client_end);
    let source = object(2 * 8192, 5);
    let mut owner = Owner::new(vec![([1; 32], source.clone())]);
    client.session(0);
    let turn = drive(&mut client, &mut owner, &mut owner_end, &net, 0, 50, active);
    let id = client
        .get([1; 32], 0, 40_000, turn * 100, 1_000_000)
        .unwrap();
    let mut frames = Vec::new();
    let turn = drive(
        &mut client,
        &mut owner,
        &mut owner_end,
        &net,
        turn,
        50,
        |_| {
            net.borrow_mut().retain(0, |datagram| {
                frames.push(datagram.to_vec());
                false
            });
            frames.len() == 2
        },
    );
    let read = |bytes: &[u8]| parse(owner.crc, bytes, false).unwrap().header();
    let first = read(&frames[0]);
    let second = Header {
        sequence: first.sequence + PASSED,
        ..read(&frames[1])
    };
    assert_eq!((first.index, second.index), (0, 1));
    let body = &frames[1][HEADER_LEN..];
    let faster = sealed_header(
        owner.crc,
        &owner.ring,
        &second,
        [body, &[]],
        Direction::OwnerToClient,
    );
    let mut arrive = |bytes: &[u8], turn: u64| {
        net.borrow_mut().inject(0, bytes);
        net.borrow_mut().advance(turn);
        client.poll(turn * 100)
    };
    assert_eq!(arrive(&[&faster[..], body].concat(), turn).accepted, 1);
    let slower = arrive(&frames[0], turn + 1);
    assert_eq!((slower.accepted, slower.dropped), (1, 0), "{slower:?}");
    let again = arrive(&frames[0], turn + 2);
    assert_eq!((again.accepted, again.dropped), (0, 1), "{again:?}");
    assert_eq!(client.outcome(id), Some(Outcome::Complete));
    assert_eq!(client.fetch_report().gap_acks, 0);
    let mut taken = Vec::new();
    while let Some(lease) = client.take(id) {
        taken.extend_from_slice(lease.bytes());
    }
    assert!(taken == source, "the bytes of both fragments");
}
