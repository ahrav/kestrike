//! The client's invalidate path. Over one owner session, `Client::take_invalidated` returns the oldest INVALIDATED
//! received and not yet taken, and the inbox holds `INVALIDATED_INBOX` untaken acknowledgments and drops the next one
//! to arrive. Over the native transport, the one-frame send that `Client::invalidate` calls reads a frame the device
//! may hold as taken, and a frame the port refused with nothing uncertain as blocked.

use crate::native::mock::{self, Forged, MockPort, iova};
use crate::native::{Burst, BurstReport, Role, Wire};
use crate::net::composed_tests::{LOCAL, PEER};
use crate::net::ena_hardware_tests::BATCH;
use crate::net::owner_tests::{ENDPOINT, PRINCIPALS, entries, key};
use crate::net::put_tests::{Scene, fenced_coverage, scene};
use crate::storage::store::Client as StoreClient;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store_tests::seeded_under;
use crate::storage::{Crc32c, EngineBudget, PoolKind};

use super::{Header, INVALIDATED_INBOX, Invalidated, KeyRing, Kind, Sent, header, transmit};

/// One INVALIDATE of key `name` from client 0, covered by the owner and acknowledged to the client, which polls for
/// the INVALIDATED and leaves its inbox untaken. Returns the acknowledgment that INVALIDATE draws: its request
/// field, key and interval, the value the client's inbox is offered.
fn acknowledge(
    scene: &mut Scene<'_, '_>,
    coverage: &mut StoreClient<Shared, MemLog>,
    name: u8,
) -> Invalidated {
    let request = scene.clients[0].invalidate(key(name), 3, 5).unwrap();
    scene.turns(4);
    let mut acknowledged = Vec::new();
    scene
        .owner
        .cover_pending(coverage, &mut acknowledged, 0)
        .unwrap();
    assert_eq!(
        acknowledged.len(),
        1,
        "the owner covers the INVALIDATE of key {name}"
    );
    scene.turns(4);
    scene.clients[0].poll(scene.turn * 100);
    Invalidated {
        request,
        key: key(name),
        low: 3,
        high: 5,
    }
}

/// Two more acknowledgments than the inbox holds reach one client over one owner session before any take. The drain
/// returns exactly the first `INVALIDATED_INBOX` in arrival order: the inbox kept the oldest and dropped each one that
/// arrived while it was full. An acknowledgment that arrives after the drain is taken, so the full inbox alone
/// dropped the two.
#[test]
fn a_full_inbox_drops_the_next_acknowledgment_and_drains_the_oldest_first() {
    scene(&PRINCIPALS, |mut scene| {
        let store = seeded_under(scene.owner.tenure());
        let (fencing, mut coverage) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let arrived: Vec<Invalidated> = (0..INVALIDATED_INBOX + 2)
            .map(|name| acknowledge(&mut scene, &mut coverage, u8::try_from(name).unwrap()))
            .collect();
        let mut requests: Vec<u64> = arrived.iter().map(|ack| ack.request).collect();
        requests.sort_unstable();
        requests.dedup();
        assert_eq!(
            requests.len(),
            INVALIDATED_INBOX + 2,
            "every acknowledgment carries its own request field"
        );
        let mut drained = Vec::new();
        while let Some(taken) = scene.clients[0].take_invalidated() {
            drained.push(taken);
        }
        assert_eq!(
            drained.len(),
            INVALIDATED_INBOX,
            "the inbox holds INVALIDATED_INBOX untaken acknowledgments and drops the next one to arrive"
        );
        assert_eq!(
            drained,
            arrived[..INVALIDATED_INBOX],
            "the drain is the oldest INVALIDATED_INBOX acknowledgments in arrival order"
        );
        let later = acknowledge(&mut scene, &mut coverage, 200);
        assert_eq!(
            scene.clients[0].take_invalidated(),
            Some(later),
            "an acknowledgment that arrives at a drained inbox is kept"
        );
        assert_eq!(scene.clients[0].take_invalidated(), None);
    });
}

/// Exactly as many acknowledgments as the inbox holds, 64, reach one client before any take. None is dropped: the
/// drain returns all of them in arrival order, and the one that arrives after the drain is taken once.
#[test]
fn an_inbox_filled_to_its_bound_drops_nothing() {
    assert_eq!(INVALIDATED_INBOX, 64, "the inbox holds 64");
    scene(&PRINCIPALS, |mut scene| {
        let store = seeded_under(scene.owner.tenure());
        let (fencing, mut coverage) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let arrived: Vec<Invalidated> = (0..INVALIDATED_INBOX)
            .map(|name| acknowledge(&mut scene, &mut coverage, u8::try_from(name).unwrap()))
            .collect();
        let mut drained = Vec::new();
        while let Some(taken) = scene.clients[0].take_invalidated() {
            drained.push(taken);
        }
        let later = acknowledge(&mut scene, &mut coverage, 200);
        let mut requests: Vec<u64> = (arrived.iter().chain([&later]))
            .map(|ack| ack.request)
            .collect();
        requests.sort_unstable();
        requests.dedup();
        assert_eq!(
            requests.len(),
            INVALIDATED_INBOX + 1,
            "every acknowledgment carries its own request field"
        );
        assert_eq!(
            drained, arrived,
            "a full inbox drains every acknowledgment in arrival order"
        );
        assert_eq!(
            scene.clients[0].take_invalidated(),
            Some(later),
            "an acknowledgment that arrives at a drained inbox is kept"
        );
        assert_eq!(scene.clients[0].take_invalidated(), None);
    });
}

/// Sends one INVALIDATE frame of an active session's shape, key 1 and versions `3..=5`, through [`transmit`], the
/// one-frame send that `Client::invalidate` calls, over a burst on a mock port that takes no packet and, when
/// `uncertain` is set, reports the packet it refused as one the device may hold. Returns what the send came to and
/// the burst's counters after it.
fn send_one_frame_to_a_port_that_takes_none(uncertain: bool) -> (Sent, BurstReport) {
    let arena = mock::arena();
    let headers = mock::arena_pool(arena, PoolKind::PacketHeader, Role::Header);
    let payload = mock::payload_pool(arena, mock::COUNT);
    let receive = mock::arena_pool(arena, PoolKind::PacketReceive, Role::Receive);
    let port = MockPort {
        accept: 0,
        uncertain,
        ..MockPort::open()
    };
    let wire = Wire::new(
        LOCAL,
        std::slice::from_ref(&PEER),
        &mut EngineBudget::unlimited(),
    )
    .unwrap();
    let translation = Box::leak(Box::new(Forged(iova, || true)));
    let mut burst = Burst::new(
        port,
        wire,
        [headers.state, payload.state, receive.state],
        translation,
        mock::watch(),
        BATCH,
        &mut EngineBudget::unlimited(),
    )
    .unwrap();
    let ring = KeyRing::load(
        &PRINCIPALS[..1],
        &entries()[..1],
        1,
        &mut EngineBudget::unlimited(),
    )
    .unwrap();
    let frame = Header {
        principal: PRINCIPALS[0],
        key_epoch: ring.epoch(),
        owner_nonce: [0x0A; 16],
        client_nonce: [0x0C; 16],
        sequence: 1,
        epoch: 1,
        allocation: 3,
        offset: 5,
        ..header(Kind::Invalidate, 1, key(1))
    };
    let sent = transmit(Crc32c::detect(), &ring, &mut burst, ENDPOINT, &frame, &[]);
    (sent, burst.report())
}

/// A lone frame the port did not take and reported as one the device may hold reads taken, so `Client::invalidate`
/// returns the frame's request number and its caller sends no second INVALIDATE under a new one. The transport
/// quarantined the frame and counts no transmission for it.
#[test]
fn a_frame_the_device_may_hold_reads_taken_and_counts_as_no_transmission() {
    let (sent, report) = send_one_frame_to_a_port_that_takes_none(true);
    assert_eq!(
        sent,
        Sent::Taken,
        "the transport took the frame from its caller"
    );
    assert_eq!(
        (report.quarantined, report.sent, report.ring_full),
        (1, 0, 0),
        "the frame is quarantined, not sent and not left with the caller"
    );
}

/// The control with nothing uncertain: the same port takes no packet and reports none the device may hold, so the
/// send reads blocked, nothing is quarantined, and the frame stays with the caller to offer again.
#[test]
fn a_frame_the_port_refused_with_nothing_uncertain_reads_blocked() {
    let (sent, report) = send_one_frame_to_a_port_that_takes_none(false);
    assert_eq!(sent, Sent::Blocked, "the frame stays with the caller");
    assert_eq!(
        (report.quarantined, report.sent, report.ring_full),
        (0, 0, 1),
        "nothing is quarantined or sent, and the ring took no datagram"
    );
}
