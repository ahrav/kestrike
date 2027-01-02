//! The per-peer GET reserve at the owner's start and under a peer's live upload.
//!
//! Start validates `put.peer_puts <= peer_requests - peer_get_reserve` by checked subtraction, and a
//! peer-share refusal of a GET implies at least `peer_get_reserve` live GET records for that peer.
//!
//! Three tests over `net::owner`, with a per-peer share of 2 records and a per-peer GET reserve of 1:
//!   - start refuses a per-peer PUT cap of 2 with `OwnerError::GetReserve` and accepts the exact fit of 1;
//!   - on the accepted configuration, a peer's one live upload leaves the share's second record to the
//!     peer's GET, and the GET that is refused for the peer's share is refused beside one live GET record.
//!     The refused GET names the wire slot the upload freed: the upload ends with its writes at the device,
//!     and its record drains inside the share;
//!   - under a session of four wire slots, the same refusal meets the share while the upload and the GET
//!     are both live and no record drains.
//!
//! Each test computes what it saw into plain values while its fixtures are alive, lets the fixtures go, and
//! asserts last.

use crate::storage::owner_fixture::{arena, storage};

use super::datagram::PeerId;
use super::frame::{Kind, Status};
use super::geometry::FRAGMENT_LEN;
use super::link::{Faults, network};
use super::owner::{OwnerConfig, OwnerError};
use super::owner_tests::{MEASURED_OWNER, OWNER, PRINCIPALS, payload, pool};
use super::put::PutConfig;
use super::put_tests::{cancel, error, prepare, request, scene_with, start_owner};
use super::requests::PeerCensus;
use super::serve::PressureRefusals;

/// A peer's share of the request table, in records.
const SHARE: u32 = 2;
/// Records of a peer's share that its uploads must leave to its GETs.
const RESERVE: u32 = 1;

/// `OWNER` with a per-peer share of `SHARE`, a per-peer GET reserve of `RESERVE` and a per-peer PUT cap of
/// `peer_puts`. The global PUT cap of 2 and the global reserve of 1 fit the table of 4 slots, so the
/// per-peer reserve is the only reserve `peer_puts` can break.
fn capped(peer_puts: u32) -> OwnerConfig {
    OwnerConfig {
        peer_requests: SHARE,
        peer_get_reserve: RESERVE,
        put: PutConfig {
            peer_puts,
            ..OWNER.put
        },
        ..OWNER
    }
}

/// The result of starting an owner under `config` that serves the first `peers` principals, each over
/// its own link and each granted PUT. The owner and every fixture end before this returns.
fn started(config: OwnerConfig, peers: usize) -> Result<(), OwnerError> {
    let storage = storage(8);
    let buffers = arena(8);
    let receive = pool();
    let (_a, first, _net_a) = network(64, 8400, 94, [Faults::default(); 2]);
    let (_b, second, _net_b) = network(64, 8400, 95, [Faults::default(); 2]);
    let mut ends = vec![first, second];
    ends.truncate(peers);
    let result = start_owner(
        &storage,
        &buffers,
        &receive,
        ends,
        config,
        &PRINCIPALS[..peers],
        super::auth::os_entropy,
    );
    match result {
        Ok(owner) => {
            drop(owner);
            Ok(())
        }
        Err((error, _)) => Err(error),
    }
}

/// With one peer, a PUT cap of 2 for the peer satisfies the PUT shape (`peers * peer_puts <= puts`) and the
/// global reserve (`puts <= request_slots - get_reserve`), and leaves the peer's share of 2 no record for
/// its GETs: `peer_puts <= peer_requests - peer_get_reserve` is `2 <= 1`. Start refuses that configuration
/// with `GetReserve` and accepts the cap of 1, for one peer and for two.
#[test]
fn start_refuses_a_peer_put_cap_of_the_whole_share_and_accepts_the_exact_fit() {
    let shape = (
        OWNER.request_slots,
        OWNER.get_reserve,
        OWNER.put.puts,
        OWNER.put.peer_puts,
    );
    let whole_share = started(capped(SHARE), 1);
    let exact_fit = started(capped(SHARE - RESERVE), 1);
    let exact_fit_two_peers = started(capped(SHARE - RESERVE), 2);

    assert_eq!(
        shape,
        (4, 1, 2, 1),
        "the base configuration's global caps fit one peer's PUT cap of 2"
    );
    assert_eq!(
        exact_fit,
        Ok(()),
        "a per-peer PUT cap of the share less the reserve starts"
    );
    assert_eq!(
        exact_fit_two_peers,
        Ok(()),
        "the exact fit starts with two peers"
    );
    assert_eq!(
        whole_share,
        Err(OwnerError::GetReserve),
        "a per-peer PUT cap equal to the peer's whole share leaves its GETs no record and is refused at start"
    );
}

/// What the live share of peer 0 showed at each step.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    /// The peer's live records and its PUT records once its upload began.
    upload: (u32, u32),
    /// The reply to the peer's second PUT BEGIN, and the BEGINs refused for the peer's share.
    second_begin: (Option<Status>, u64),
    /// The peer's live records and its PUT records after its first GET, and the ERROR frames toward the
    /// peer for that GET.
    reserved_get: (u32, u32, usize),
    /// The PUT ERROR statuses for the upload's CANCEL and the peer's active and draining record counts after
    /// cancellation. Both fragment writes are at the device when the CANCEL arrives.
    drained: (Vec<Status>, u32, u32),
    /// The statuses of the ERROR frames for the peer's further GET, the GET refusals for request pressure
    /// by cause, and the peer's live records and PUT records at that refusal.
    further_get: (Vec<Status>, PressureRefusals, u32, u32),
    /// DATA frames the owner sent for the first GET once the disk ran.
    served: bool,
}

/// On the accepted configuration, peer 0 holds one upload live. Its second BEGIN is refused
/// `RequestPressure` for the peer's PUT cap, its GET takes the share's second record, and a further GET,
/// issued while both records are live, is refused `RequestPressure` for the peer's share. At that refusal
/// the peer holds `RESERVE` live GET records.
///
/// A CANCEL ends the upload ahead of the further GET, with both fragment writes at the device. The upload's
/// record drains inside the share, and the further GET names the wire slot the upload freed.
#[test]
fn one_live_upload_leaves_the_peers_get_the_reserved_record_of_its_share() {
    let config = capped(SHARE - RESERVE);
    let (upload_at, begin_at, get_at, further_at) =
        (request(0, 1), request(1, 1), request(1, 2), request(0, 2));
    let object = payload(2 * FRAGMENT_LEN as usize, 67);
    let mut seen = None;
    scene_with(config, &PRINCIPALS, |mut scene| {
        let peer = PeerId(0);
        let live = |scene: &super::put_tests::Scene<'_, '_>| {
            let census = scene.owner.peer_census(peer);
            (
                census.active + census.draining,
                scene.owner.put_occupancy().records[0],
            )
        };
        let serial = scene.begin(0, upload_at, 5);
        let upload = live(&scene);

        let begin = scene.frame(0, Kind::PutBegin, begin_at, 7, |_| {});
        let refused = error(&scene.one(0, &begin));
        let second_begin = (refused, scene.owner.put_report().refused_peer_share);

        let ready = scene.frame(
            0,
            Kind::PutPrepare,
            upload_at,
            5,
            prepare(serial, object.len() as u32, 60_000),
        );
        assert_eq!(scene.one(0, &ready).kind, Kind::PutReady);
        // The polls below run the owner alone, so the upload's writes and the GET's read stay pending at the device.
        for index in 0..2 {
            let (header, body) = scene.fragment_from(0, upload_at, serial, 5, &object, index);
            scene.inject_edited(0, &header, &body, |_| {});
        }
        scene.polls(2);

        let get = scene.get(0, get_at, 1);
        scene.inject(0, &get);
        scene.polls(2);
        let errors = scene
            .sent(0)
            .iter()
            .filter(|header| header.kind == Kind::Error && header.request == get_at)
            .count();
        let (records, puts) = live(&scene);
        let reserved_get = (records, puts, errors);

        let stop = scene.frame(0, Kind::PutCancel, upload_at, 5, cancel(serial));
        scene.inject(0, &stop);
        scene.polls(2);
        let ended = scene.replies(0).iter().filter_map(error).collect();
        let census = scene.owner.peer_census(peer);
        let drained = (ended, census.active, census.draining);

        for _ in 0..2 {
            let further = scene.get(0, further_at, 1);
            scene.inject(0, &further);
            scene.polls(2);
        }
        let statuses: Vec<Status> = scene
            .sent(0)
            .iter()
            .filter(|header| header.kind == Kind::Error && header.request == further_at)
            .filter_map(|header| Status::from_wire(header.status))
            .collect();
        let (records, puts) = live(&scene);
        let pressure = scene.owner.serve_report().refused_pressure;
        let further_get = (statuses, pressure, records, puts);

        scene.turns(8);
        let served = scene
            .sent(0)
            .iter()
            .any(|header| header.kind == Kind::Data && header.request == get_at);
        seen = Some(Seen {
            upload,
            second_begin,
            reserved_get,
            drained,
            further_get,
            served,
        });
    });

    let seen = seen.expect("the scene ran");
    let peer_share = PressureRefusals {
        busy: 0,
        peer: 1,
        table: 0,
        reads: 0,
    };
    assert_eq!(
        seen,
        Seen {
            upload: (1, 1),
            second_begin: (Some(Status::RequestPressure), 1),
            reserved_get: (SHARE, SHARE - RESERVE, 0),
            drained: (vec![Status::Cancelled], 1, 1),
            further_get: (
                vec![Status::RequestPressure],
                peer_share,
                SHARE,
                SHARE - RESERVE
            ),
            served: true,
        },
        "the upload holds one record of the share, the second BEGIN is refused, the GET takes the reserved \
         record, the cancelled upload drains, and the further GET is refused for the peer's share beside \
         {RESERVE} live GET record"
    );
}

/// On the accepted configuration under a session of four wire slots, peer 0's live upload and its live GET
/// hold its share of two records, both active. A further GET, on a wire slot no request binds and offered
/// ahead of the first GET's answer, is refused `RequestPressure` for the peer's share: at its repeat, since
/// the owner holds its first offer while the first GET reads. No record of the peer drains at the refusal,
/// and the first GET is served once the disk runs.
#[test]
fn a_further_get_beside_the_peers_live_upload_and_live_get_is_refused_for_its_share() {
    let config = OwnerConfig {
        caps: MEASURED_OWNER.caps,
        ..capped(SHARE - RESERVE)
    };
    let (upload_at, get_at, further_at) = (request(3, 1), request(1, 1), request(0, 1));
    let mut seen = None;
    scene_with(config, &PRINCIPALS, |mut scene| {
        let peer = PeerId(0);
        scene.begin(0, upload_at, 5);
        // The polls run the owner alone, so the GET's read stays pending at the device and its record live.
        let get = scene.get(0, get_at, 1);
        scene.inject(0, &get);
        scene.polls(2);
        let held = scene.owner.peer_census(peer);
        for _ in 0..2 {
            let further = scene.get(0, further_at, 1);
            scene.inject(0, &further);
            scene.polls(2);
        }
        let statuses: Vec<Status> = scene
            .sent(0)
            .iter()
            .filter(|header| header.kind == Kind::Error && header.request == further_at)
            .filter_map(|header| Status::from_wire(header.status))
            .collect();
        let pressure = scene.owner.serve_report().refused_pressure;
        let beside = scene.owner.peer_census(peer);
        scene.turns(8);
        let served = scene
            .sent(0)
            .iter()
            .any(|header| header.kind == Kind::Data && header.request == get_at);
        seen = Some((held, statuses, pressure, beside, served));
    });

    let both_active = PeerCensus {
        active: SHARE,
        draining: 0,
    };
    let peer_share = PressureRefusals {
        busy: 0,
        peer: 1,
        table: 0,
        reads: 0,
    };
    assert_eq!(
        seen,
        Some((
            both_active,
            vec![Status::RequestPressure],
            peer_share,
            both_active,
            true
        )),
        "the upload and the GET hold the share, the further GET is refused once for the peer's share beside \
         two active records and none draining, and the first GET is served"
    );
}
