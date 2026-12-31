//! A fragment that a slower of the eight flows brings behind later frames of its session.

use super::super::session::{Newest, accept};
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

/// The polls behind the first one in which the transport takes no datagram, as a card that holds each of the client's descriptors does.
const REFUSED: u64 = 17;

/// Three uploads have 93 fragments due, more than one poll's 64 frames. The transport takes one datagram, none in the next [`REFUSED`] polls, and one more. The owner's replay window takes the first of the two behind the second, as a slower flow brings it, since the polls between them spent no sequence.
#[test]
fn polls_that_the_transport_refuses_leave_the_owner_s_window_as_wide() {
    let pool = super::super::packet::test_pool(96, 64).unwrap();
    let releases = releases();
    let shared = crate::storage::owner_fixture::arena(93);
    let sources = super::super::memory::sources(&shared, 93, &mut EngineBudget::new(1 << 20));
    let (client_end, mut owner_end, net) = network(256, 8400, 43, [Faults::default(); 2]);
    let (transport, limits) = Throttled::new(client_end);
    let caps = Caps { window: 32, ..CAPS };
    let mut owner = Owner::sized(vec![], [0x0A; 16], caps, SERVE);
    let memory = ClientMemory {
        receive: &pool,
        releases: &releases,
        requests: RequestTable::new(8, 1, 8),
        sources: sources.unwrap(),
        routes: routes(),
    };
    let config = ClientConfig {
        caps,
        batch: 64,
        ..CONFIG
    };
    let mut budget = EngineBudget::new(1 << 24);
    let mut client =
        Client::initialize(config, memory, transport, &keys(), 1, &mut budget).unwrap();
    client.session(0);
    let mut turn = drive(&mut client, &mut owner, &mut owner_end, &net, 0, 50, active);
    let object = object(31 * 8192, 44);
    let puts: Vec<_> = (0..3)
        .map(|at| {
            let (key, now_us) = ([7 + at; 32], turn * 100);
            let id = client.put(key, CacheVersion(0), now_us, 1 << 40).unwrap();
            quiet(&mut client, &net, turn);
            let wire = client.put_wire(id).unwrap();
            let authority = header(Kind::PutAuthority, wire, key);
            let (authority, _) = put_frame(Kind::PutAuthority, &authority);
            deliver(
                &mut client,
                &mut owner,
                &mut owner_end,
                &net,
                authority,
                turn,
            );
            client.prepare(id, 0, object.len() as u32, 60_000).unwrap();
            turn += 1;
            quiet(&mut client, &net, turn);
            let manifest = Manifest {
                allocation: PUT_SERIAL,
                metadata_len: 0,
                body_len: object.len() as u32,
            };
            let ready = Header {
                status: 0,
                grant: 31,
                ..super::super::serve::manifest_header(Kind::PutReady, wire, key, &manifest)
            };
            turn += 1;
            deliver(&mut client, &mut owner, &mut owner_end, &net, ready, turn);
            id
        })
        .collect();
    for id in puts {
        for (index, fragment) in object.chunks(8192).enumerate() {
            client.supply(id, index as u32, fragment).unwrap();
        }
    }
    net.borrow_mut().clear(1);
    for poll in 0..REFUSED + 2 {
        limits
            .allowance
            .set(Some(usize::from(poll % (REFUSED + 1) == 0)));
        client.poll(turn * 100);
    }
    let mut sent = Vec::new();
    net.borrow_mut().retain(1, |datagram| {
        let header = parse(owner.crc, datagram, false).unwrap().header();
        sent.push((header.kind, header.sequence));
        true
    });
    let [(Kind::PutData, slower), (Kind::PutData, faster)] = sent[..] else {
        panic!("premise: two fragments left: {sent:?}")
    };
    let mut bits = vec![0; Sessions::words(caps.window)];
    let mut newest = Newest::default();
    assert_eq!(accept(&mut bits, &mut newest, faster), Ok(()));
    let taken = accept(&mut bits, &mut newest, slower);
    assert_eq!((taken, faster - slower), (Ok(()), 1));
}
