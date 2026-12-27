//! The client's invalidate path. Over one owner session, `Client::take_invalidated` returns the oldest INVALIDATED
//! received and not yet taken, and the inbox holds `INVALIDATED_INBOX` untaken acknowledgments and drops the next one
//! to arrive. Each record carries the epoch of the session that admitted its frame, which the sibling of
//! `Client::invalidate` returns for the session that sent the INVALIDATE; the client's reader of its capacity interval
//! stands here too. Over the native transport, the one-frame send that `Client::invalidate` calls reads a frame the
//! device may hold as taken, and a frame the port refused with nothing uncertain as blocked.

use crate::native::mock::{self, Forged, MockPort, iova};
use crate::native::{Burst, BurstReport, Role, Wire};
use crate::net::composed_tests::{LOCAL, PEER};
use crate::net::driver_tests::sealed_invalidated;
use crate::net::ena_hardware_tests::BATCH;
use crate::net::frame::Kind;
use crate::net::owner_tests::{ENDPOINT, PRINCIPALS, entries, key};
use crate::net::put_tests::{Scene, fenced_coverage, scene};
use crate::net::rules::Message;
use crate::storage::store::Client as StoreClient;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store_tests::seeded_under;
use crate::storage::{Crc32c, EngineBudget, PoolKind};

use super::{Header, INVALIDATED_INBOX, Invalidated, KeyRing, Sent, header, transmit};

/// One INVALIDATE of key `name` from client 0, covered by the owner and acknowledged to the client, which polls for
/// the INVALIDATED and leaves its inbox untaken. The INVALIDATE goes out through the sibling of `Client::invalidate`,
/// whose record is held to the frame on the link: its request field, and the epoch of the client's active session,
/// which the session table gives. Returns the acknowledgment that INVALIDATE draws: its request field, key and
/// interval with that epoch, the value the client's inbox is offered.
fn acknowledge(
    scene: &mut Scene<'_, '_>,
    coverage: &mut StoreClient<Shared, MemLog>,
    name: u8,
) -> Invalidated {
    let active = session_epoch(scene);
    let sent = scene.clients[0].invalidate_under(key(name), 3, 5).unwrap();
    let newest = scene.nets[0].borrow().peek(1);
    let frame = newest.and_then(|bytes| Message::decode(0, 1, 0, &bytes).header);
    let frame = frame.expect("the INVALIDATE stands on the link toward the owner");
    assert_eq!(
        (frame.kind, frame.request, frame.epoch, sent.epoch),
        (Kind::Invalidate, sent.request, active, active),
        "the sibling's record names the request field and the epoch its frame bears, the active session's"
    );
    let request = sent.request;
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
        epoch: active,
    }
}

/// The epoch of client 0's active session, as its session table gives it.
fn session_epoch(scene: &Scene<'_, '_>) -> u64 {
    let epoch = scene.clients[0].session_epoch();
    epoch.expect("client 0 holds an active session")
}

/// The interval at which a request that waited for local buffer capacity is offered again is the lesser of the
/// client's fetch and upload retry intervals, whichever of the two that is.
#[test]
fn the_capacity_interval_is_the_lesser_of_the_fetch_and_the_upload_retry_interval() {
    scene(&PRINCIPALS, |mut scene| {
        let client = &mut scene.clients[0];
        let rows = [
            (1_000, 3_000, 1_000),
            (3_000, 1_000, 1_000),
            (2_000, 2_000, 2_000),
        ];
        for (fetch, upload, lesser) in rows {
            (client.config.fetch.retry_us, client.config.upload.retry_us) = (fetch, upload);
            assert_eq!(
                client.capacity_interval_us(),
                lesser,
                "a fetch retry of {fetch} microseconds and an upload retry of {upload}"
            );
        }
    });
}

/// An INVALIDATED under another epoch than the active session's never reaches the inbox. The frame is sealed by the
/// fixtures' sealer under the active session's two boot nonces and the epoch behind its own, at a send sequence the
/// session has not seen: the session table refuses it as a mismatch and the inbox stays empty. The same frame under
/// the active session's epoch reaches the inbox, as a record of that epoch, so the epoch alone decided. An admission
/// that holds no frame to the session's epoch takes the first frame as well.
#[test]
fn an_invalidated_under_another_epoch_than_the_active_session_s_never_reaches_the_inbox() {
    scene(&PRINCIPALS, |mut scene| {
        let active = session_epoch(&scene);
        let observed = scene.clients[0].observe().active;
        let owner_nonce = observed.expect("an active session").owner_nonce;
        let client_nonce = scene.clients[0].boot_nonce();
        let named = (9, key(1), 3, 5);
        let offer = |scene: &mut Scene<'_, '_>, epoch| {
            let session = (owner_nonce, client_nonce, epoch);
            let datagram = sealed_invalidated(session, 1 << 20, named);
            scene.nets[0].borrow_mut().inject(0, &datagram);
            let refused = scene.clients[0].session_report().mismatched;
            scene.clients[0].poll(scene.turn * 100);
            let mismatched = scene.clients[0].session_report().mismatched - refused;
            (scene.clients[0].take_invalidated(), mismatched)
        };
        assert_eq!(
            offer(&mut scene, active + 1),
            (None, 1),
            "the session table refuses a frame of another epoch, and the inbox holds nothing"
        );
        let admitted = Invalidated {
            request: named.0,
            key: named.1,
            low: named.2,
            high: named.3,
            epoch: active,
        };
        assert_eq!(
            offer(&mut scene, active),
            (Some(admitted), 0),
            "the same frame under the active session's epoch reaches the inbox"
        );
    });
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

/// A lone frame the port did not take and reported as one the device may hold: [`transmit`], the one-frame send,
/// reads it taken. The transport quarantined the frame, counts no transmission for it and counts no frame left
/// with the caller for a full ring.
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
