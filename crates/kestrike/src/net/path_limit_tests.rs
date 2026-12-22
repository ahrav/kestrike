//! A path that loses long datagrams, between a real client and a real owner over the in-memory link. Each direction
//! of the path carries a datagram of at most its limit. A longer one is lost after the send call that took it
//! returned: the sender's transport reports it taken, and it reaches no receive. The limit is the UDP payload of a
//! 1,500-byte IPv4 path, which carries every lone 192-byte frame and a packed datagram of seven GET frames, and
//! loses a packed datagram of eight and a DATA datagram of one whole fragment.
//!
//! The transport sends each datagram at the size its frames give, and the security gate of `net`'s production
//! gates has the deployment verify the path MTU. On a path that breaks that gate, these tests hold the endpoints to
//! a safe end and a recovery:
//!
//! - GETs admitted at one time whose packed datagram is over the limit retry together in the same datagram, which
//!   is lost each time, and end `Failed` inside their deadline with no byte handed out; as many fresh GETs complete
//!   once the path carries the datagram, and seven GETs, whose datagram is under the limit, complete on the limited
//!   path.
//! - A GET whose DATA the path stops carrying ends `Incomplete` at its deadline with a strict prefix of the object
//!   handed out. An upload whose DATA the path stops carrying ends by its deadline unpublished, and its key stays
//!   absent. Requests that fit the limit finish on the limited path, and a fresh transfer of the same object
//!   succeeds once the path carries every length again.
//! - A limit on the direction in which a transfer sends only short datagrams leaves it to finish.

use std::cell::{Cell, RefCell};

use crate::sim::round::{Actor, legacy};
use crate::storage::owner_fixture::storage_windowed;
use crate::storage::{CacheVersion, Crc32c};

use super::adapters::FRAGMENT;
use super::client::ClientConfig;
use super::datagram::{HEADER_LEN, MAX_DATAGRAM, MAX_PACKED_GETS};
use super::fetch::{Decider, FetchConfig, Outcome, Terminal};
use super::frame::{Header, Kind, Status, parse};
use super::link::Net;
use super::owner::OwnerConfig;
use super::owner_tests::{OWNER, PRINCIPALS, client_config, key, payload};
use super::packed_scene_tests::{quiet, take};
use super::put_tests::{SOURCES, Scene, scene, scene_built};
use super::requests::RequestId;
use super::rules::frames_of;
use super::serve::ServeConfig;
use super::session::Caps;
use super::upload::{PrepareRefused, UploadOutcome};
use super::upload_read_back_tests::supply;

/// The longest UDP payload a 1,500-byte IPv4 path carries: the MTU less the 20-byte IPv4 header and the 8-byte UDP
/// header.
const PATH_LIMIT: usize = 1_500 - 20 - 8;

// The limit lies between seven and eight packed GET frames, and below a DATA datagram of one whole fragment.
const _: () = {
    assert!((MAX_PACKED_GETS - 1) * HEADER_LEN <= PATH_LIMIT);
    assert!(MAX_PACKED_GETS * HEADER_LEN > PATH_LIMIT);
    assert!(MAX_DATAGRAM > PATH_LIMIT);
};

/// The link end that datagrams toward client 0 travel to.
const TOWARD_CLIENT: usize = 0;

/// The link end that datagrams toward the owner travel to.
const TOWARD_OWNER: usize = 1;

/// The wait of each transfer the path stalls, in microseconds: shorter than the time the client's GET retries take
/// to run out, so the GET's deadline is what ends it.
const WAIT_US: u64 = 400_000;

#[unit_fixture]
/// The object the scene's owner publishes under key 1 before it starts: one fragment, whose DATA datagram fits the
/// limit.
fn small() -> Vec<u8> {
    payload(1000, 1)
}

#[unit_fixture]
/// An object of six whole fragments, the most the scene's storage holds, each a DATA datagram of [`MAX_DATAGRAM`]
/// bytes.
fn large(seed: u64) -> Vec<u8> {
    payload(6 * FRAGMENT, seed)
}

/// One datagram a poll handed to the link.
#[derive(Clone)]
struct Datagram {
    len: usize,
    /// The header of each frame: every frame of a packed datagram, and otherwise the datagram's one.
    frames: Vec<Header>,
    /// Whether the path lost it.
    lost: bool,
}

/// The path between client 0 and the owner, which loses each datagram longer than its direction's limit after the
/// send call that took it returned.
#[derive(Default)]
struct Path {
    /// The longest datagram the path carries toward the client and toward the owner; `None` carries every length.
    limits: [Cell<Option<usize>>; 2],
    /// Each datagram the path lost toward the client and toward the owner, in send order.
    lost: [RefCell<Vec<Datagram>>; 2],
}

impl Path {
    #[unit_fixture]
    /// Carries at most `limit` bytes a datagram toward end `toward` from here on.
    fn lower(&self, toward: usize, limit: usize) {
        self.limits[toward].set(Some(limit));
    }

    #[unit_fixture]
    /// Carries every length in both directions from here on.
    fn restore(&self) {
        for limit in &self.limits {
            limit.set(None);
        }
    }

    #[unit_fixture]
    /// Lengths of the datagrams lost so far toward end `toward`.
    fn lost(&self, toward: usize) -> Vec<usize> {
        self.lost[toward]
            .borrow()
            .iter()
            .map(|datagram| datagram.len)
            .collect()
    }

    #[unit_fixture]
    fn lost_frames(&self, toward: usize) -> Vec<Header> {
        self.lost[toward]
            .borrow()
            .iter()
            .flat_map(|datagram| datagram.frames.iter().copied())
            .collect()
    }

    /// Judges the datagrams the poll that just returned sent toward end `toward` of `net`, the ones in flight from
    /// queue position `from` on: takes each one over the direction's limit off the link before any receive, and
    /// returns them all in send order.
    fn carry(&self, net: &RefCell<Net<'_>>, toward: usize, from: usize) -> Vec<Datagram> {
        let crc = Crc32c::detect();
        let limit = self.limits[toward].get();
        let (mut sent, mut at) = (Vec::new(), 0);
        net.borrow_mut().retain(toward, |bytes| {
            at += 1;
            if at <= from {
                return true;
            }
            let lost = limit.is_some_and(|limit| bytes.len() > limit);
            let frames = frames_of(bytes)
                .map(|frame| {
                    parse(crc, frame, false)
                        .expect("a canonical frame")
                        .header()
                })
                .collect();
            let datagram = Datagram {
                len: bytes.len(),
                frames,
                lost,
            };
            if lost {
                self.lost[toward].borrow_mut().push(datagram.clone());
            }
            sent.push(datagram);
            !lost
        });
        sent
    }
}

/// One turn over `path`: client 0 polls and the path judges what that poll sent, then the links advance, the disk
/// ticks, the owner polls and the path judges what that poll sent toward client 0. Returns the datagrams client 0's
/// poll sent. The path judges each datagram once, in the action of the poll that sent it, so no receive takes a
/// datagram the path loses, in whichever order the round runs its actions.
fn turn(scene: &mut Scene<'_, '_>, path: &Path) -> Vec<Datagram> {
    let mut sent = Vec::new();
    // Datagrams in flight toward the client that the path judged when they were sent: the client's poll takes from
    // them and the owner's poll queues behind them.
    let judged = Cell::new(scene.nets[0].borrow().pending(TOWARD_CLIENT));
    scene.turn_then(
        &mut [(Actor::Client(0), &mut |clients, nets, now| {
            let from = nets[0].borrow().pending(TOWARD_OWNER);
            let _ = clients[0].poll(now);
            sent = path.carry(&nets[0], TOWARD_OWNER, from);
            judged.set(nets[0].borrow().pending(TOWARD_CLIENT));
        })],
        &mut |_, nets| {
            path.carry(&nets[0], TOWARD_CLIENT, judged.get());
        },
    );
    sent
}

/// Turns the scene over `path` until `done` holds.
///
/// # Panics
///
/// When `done` does not hold within `turns` turns.
fn until(
    scene: &mut Scene<'_, '_>,
    path: &Path,
    turns: u64,
    mut done: impl FnMut(&mut Scene<'_, '_>) -> bool,
) {
    for _ in 0..turns {
        if done(scene) {
            return;
        }
        turn(scene, path);
    }
    assert!(done(scene), "the scene settled within {turns} turns");
}

/// Starts client 0's upload of `object` under key `name`, ending `wait_us` from now, and prepares it once the
/// owner's authority arrived.
fn begin(
    scene: &mut Scene<'_, '_>,
    path: &Path,
    name: u8,
    object: &[u8],
    wait_us: u64,
) -> RequestId {
    let id = scene.clients[0]
        .put(key(name), CacheVersion(0), scene.turn * 100, wait_us)
        .expect("premise: the client begins the upload");
    let mut prepared = Err(PrepareRefused::Phase);
    until(scene, path, 400, |scene| {
        prepared = scene.clients[0].prepare(id, 0, object.len() as u32, 60_000);
        prepared != Err(PrepareRefused::Phase)
    });
    assert_eq!(prepared, Ok(()), "premise: the upload reaches PREPARE");
    id
}

/// Retires client 0's decided request `id`, turning the scene until its CANCEL left and the device returned its
/// source slots.
fn retire(scene: &mut Scene<'_, '_>, path: &Path, id: RequestId) {
    until(scene, path, 400, |scene| scene.clients[0].retire(id));
}

/// Uploads `object` under key `name` from client 0 over `path` and retires the upload once it published.
fn publish(scene: &mut Scene<'_, '_>, path: &Path, name: u8, object: &[u8]) {
    let id = begin(scene, path, name, object, 30_000_000);
    let mut next = 0;
    until(scene, path, 400, |scene| {
        supply(scene, id, object, &mut next);
        scene.clients[0].put_outcome(id).is_some()
    });
    assert_eq!(
        scene.clients[0].put_outcome(id),
        Some(UploadOutcome::Published),
        "the upload of key {name} published"
    );
    retire(scene, path, id);
}

#[unit_fixture]
/// The owner and client 0 under eight session slots. The owner keeps sixteen request slots, eight a peer, so it
/// admits eight GETs of client 0 at once, and client 0 keeps a GET window of one fragment, so its eight live GETs
/// reserve eight of its sixteen receive boxes.
fn eight_slots() -> (OwnerConfig, ClientConfig) {
    let caps = Caps {
        slots: 8,
        window: 4,
    };
    let owner = OwnerConfig {
        caps,
        request_slots: 16,
        peer_requests: 8,
        serve: ServeConfig {
            slots: 8,
            ..OWNER.serve
        },
        ..OWNER
    };
    let base = client_config(0);
    let client = ClientConfig {
        caps,
        fetch: FetchConfig {
            window: 1,
            ..base.fetch
        },
        ..base
    };
    (owner, client)
}

#[unit_fixture]
/// [`eight_slots`]' scene over a storage of sixteen read operation records, with client 0's template GET ended.
fn eight_slot_scene(body: impl FnOnce(Scene<'_, '_>, ClientConfig)) {
    let (owner, client) = eight_slots();
    let storage = storage_windowed(8, 16);
    let settings = (owner, true);
    scene_built(
        storage,
        settings,
        client,
        SOURCES,
        &PRINCIPALS,
        None,
        |mut scene| {
            quiet(&mut scene);
            body(scene, client);
        },
    );
}

/// What `count` GETs admitted at one time showed.
struct Burst {
    /// When the GETs were admitted, in microseconds.
    at_us: u64,
    ids: Vec<RequestId>,
    /// The request each GET's frames name, sorted.
    wires: Vec<u64>,
    /// The bytes each GET handed out.
    bytes: Vec<Vec<u8>>,
    /// Each datagram client 0 sent with a GET frame, in send order: its length, the request of each of its GET
    /// frames in frame order, and whether the path lost it.
    gets: Vec<(usize, Vec<u64>, bool)>,
}

#[unit_fixture]
/// Admits `count` GETs of key 1 at client 0 at one time, each ending 30 seconds later, and turns the scene over
/// `path` until each has an outcome.
fn burst(scene: &mut Scene<'_, '_>, path: &Path, count: usize) -> Burst {
    let at_us = scene.turn * 100;
    let ids: Vec<RequestId> = (0..count)
        .map(|_| {
            scene.clients[0]
                .get(key(1), 0, 1 << 20, at_us, 30_000_000)
                .expect("premise: the client admits the GET")
        })
        .collect();
    let mut wires: Vec<u64> = ids
        .iter()
        .map(|id| scene.clients[0].get_wire(*id).unwrap())
        .collect();
    wires.sort_unstable();
    let mut bytes = vec![Vec::new(); count];
    let mut gets = Vec::new();
    for _ in 0..20_000 {
        for datagram in turn(scene, path) {
            let requests: Vec<u64> = datagram
                .frames
                .iter()
                .filter(|frame| frame.kind == Kind::Get)
                .map(|frame| frame.request)
                .collect();
            if !requests.is_empty() {
                gets.push((datagram.len, requests, datagram.lost));
            }
        }
        take(&mut scene.clients[0], &ids, &mut bytes);
        if ids.iter().all(|id| scene.clients[0].outcome(*id).is_some()) {
            return Burst {
                at_us,
                ids,
                wires,
                bytes,
                gets,
            };
        }
    }
    panic!("the GETs ended within 20,000 turns");
}

#[unit_fixture]
/// `requests` in ascending order.
fn sorted(requests: &[u64]) -> Vec<u64> {
    let mut requests = requests.to_vec();
    requests.sort_unstable();
    requests
}

/// Seven GETs admitted in one poll leave in one 1,344-byte datagram, which a path that carries 1,472 bytes toward
/// the owner delivers: the path loses nothing, the owner admits seven requests, and each GET completes with the
/// object's exact bytes. This is the sibling of the eight-GET case below without its loss.
#[test]
fn seven_gets_packed_under_the_path_limit_complete() {
    eight_slot_scene(|mut scene, _| {
        let path = Path::default();
        path.lower(TOWARD_OWNER, PATH_LIMIT);
        let requests = scene.owner.serve_report().requests;
        let seven = burst(&mut scene, &path, 7);
        assert_eq!(seven.gets.len(), 1, "one datagram carried every GET frame");
        let (len, named, lost) = &seven.gets[0];
        assert_eq!((*len, *lost), (7 * HEADER_LEN, false));
        assert_eq!(sorted(named), seven.wires);
        assert!(path.lost(TOWARD_OWNER).is_empty() && path.lost(TOWARD_CLIENT).is_empty());
        assert_eq!(scene.owner.serve_report().requests - requests, 7);
        for (id, bytes) in seven.ids.iter().zip(&seven.bytes) {
            assert_eq!(scene.clients[0].outcome(*id), Some(Outcome::Complete));
            assert_eq!(*bytes, small());
        }
    });
}

/// Eight GETs admitted in one poll leave in one 1,536-byte datagram, which a path that carries 1,472 bytes toward
/// the owner loses. GETs admitted together retry together, so each of the client's retries sends the same eight
/// GETs in one 1,536-byte datagram again, and the path loses every one: the owner receives no GET frame. Each GET
/// ends `Failed(OwnerUnavailable)` when its retries run out, inside its deadline, with no byte handed out. Once the
/// path carries every length, the client retires the eight and eight fresh GETs, packed the same way, complete with
/// the object's exact bytes.
#[test]
fn eight_gets_packed_over_the_path_limit_are_lost_on_every_retry_and_end_owner_unavailable() {
    eight_slot_scene(|mut scene, client| {
        let path = Path::default();
        path.lower(TOWARD_OWNER, PATH_LIMIT);
        let (served, frames) = (
            scene.owner.serve_report().requests,
            scene.owner.report().get_frames,
        );
        let retries = scene.clients[0].fetch_report().get_retries;
        let eight = burst(&mut scene, &path, 8);

        let sends = 1 + client.fetch.attempts as usize;
        assert_eq!(
            eight.gets.len(),
            sends,
            "the first send and one datagram a retry"
        );
        for (len, named, lost) in &eight.gets {
            assert_eq!((*len, *lost), (8 * HEADER_LEN, true));
            assert_eq!(
                sorted(named),
                eight.wires,
                "each retry names the same eight"
            );
        }
        assert_eq!(path.lost(TOWARD_OWNER), vec![8 * HEADER_LEN; sends]);
        assert!(path.lost(TOWARD_CLIENT).is_empty());
        assert_eq!(
            scene.clients[0].fetch_report().get_retries - retries,
            8 * u64::from(client.fetch.attempts)
        );
        assert_eq!(
            (
                scene.owner.serve_report().requests - served,
                scene.owner.report().get_frames - frames
            ),
            (0, 0),
            "no GET frame reached the owner"
        );
        for (id, bytes) in eight.ids.iter().zip(&eight.bytes) {
            let terminal = scene.clients[0].terminal(*id).unwrap();
            assert_eq!(terminal.outcome, Outcome::Failed(Status::OwnerUnavailable));
            assert_eq!(terminal.decided_by, Decider::Wait);
            assert!(terminal.decided_us < eight.at_us + 30_000_000);
            assert!(bytes.is_empty(), "a failed GET handed out no byte");
        }

        path.restore();
        for id in &eight.ids {
            retire(&mut scene, &path, *id);
        }
        let fresh = burst(&mut scene, &path, 8);
        assert_eq!(fresh.gets.len(), 1, "one datagram carried every GET frame");
        let (len, named, lost) = &fresh.gets[0];
        assert_eq!((*len, *lost), (8 * HEADER_LEN, false));
        assert_eq!(sorted(named), fresh.wires);
        assert_eq!(scene.owner.serve_report().requests - served, 8);
        for (id, bytes) in fresh.ids.iter().zip(&fresh.bytes) {
            assert_eq!(scene.clients[0].outcome(*id), Some(Outcome::Complete));
            assert_eq!(*bytes, small());
        }
    });
}

/// What a GET of a six-fragment object showed when the path's limit fell after its first bytes.
struct LargeGet {
    object: Vec<u8>,
    /// The GET's deadline, in microseconds.
    deadline_us: u64,
    /// Bytes the GET had handed out when the limit fell.
    before: usize,
    /// Every byte the GET handed out, in order.
    taken: Vec<u8>,
    terminal: Terminal,
    /// The terminal and the bytes of a GET of key 1 admitted when the limit fell.
    beside: (Terminal, Vec<u8>),
}

#[unit_fixture]
/// Publishes a six-fragment object under key 6 and starts a GET of it at client 0 that ends [`WAIT_US`] later. Once
/// the GET handed out its first bytes, the path's limit toward end `toward` falls to [`PATH_LIMIT`] and client 0
/// admits a GET of key 1. Turns the scene until both GETs have an outcome and the client retired them.
fn large_get(scene: &mut Scene<'_, '_>, path: &Path, toward: usize) -> LargeGet {
    let object = large(91);
    publish(scene, path, 6, &object);
    let at_us = scene.turn * 100;
    let get = scene.clients[0]
        .get(key(6), 0, 1 << 20, at_us, WAIT_US)
        .expect("premise: the client admits the GET");
    let mut bytes = [Vec::new(), Vec::new()];
    let mut lowered = None;
    until(scene, path, 20_000, |scene| {
        let (taken, beside) = bytes.split_at_mut(1);
        take(&mut scene.clients[0], &[get], taken);
        match lowered {
            Some((_, small)) => take(&mut scene.clients[0], &[small], beside),
            None if !taken[0].is_empty() => {
                path.lower(toward, PATH_LIMIT);
                let small = scene.clients[0]
                    .get(key(1), 0, 1 << 20, scene.turn * 100, WAIT_US)
                    .expect("premise: the client admits a GET beside the large one");
                lowered = Some((taken[0].len(), small));
            }
            None => {}
        }
        let client = &scene.clients[0];
        client.outcome(get).is_some()
            && lowered.is_some_and(|(_, small)| client.outcome(small).is_some())
    });
    let (before, small) = lowered.expect("the limit fell");
    let terminals = [get, small].map(|id| scene.clients[0].terminal(id).unwrap());
    for id in [get, small] {
        retire(scene, path, id);
    }
    let [taken, beside] = bytes;
    LargeGet {
        object,
        deadline_us: at_us + WAIT_US,
        before,
        taken,
        terminal: terminals[0],
        beside: (terminals[1], beside),
    }
}

/// A GET whose DATA the path stops carrying ends at its deadline without a complete object. The limit toward the
/// client falls after the GET handed out its first fragments: every later DATA datagram of the object is 8,384 bytes
/// and is lost, while the 192-byte frames of both directions arrive. A GET of the one-fragment key 1 admitted then
/// completes with exact bytes. The large GET ends `Incomplete(TimedOut)` at its deadline, decided by the client's
/// wait, having handed out a strict prefix of the object; the owner then ends its read and holds no request. Once
/// the path carries every length, a fresh GET of the object completes with its exact bytes.
#[test]
fn a_get_whose_data_the_path_stops_carrying_ends_incomplete_at_its_deadline() {
    scene(&PRINCIPALS, |mut scene| {
        quiet(&mut scene);
        let path = Path::default();
        let seen = large_get(&mut scene, &path, TOWARD_CLIENT);
        assert!(
            0 < seen.before && seen.before < seen.object.len(),
            "premise: the limit fell after the first bytes and before the last"
        );
        let lost = path.lost(TOWARD_CLIENT);
        assert!(!lost.is_empty() && lost.iter().all(|len| *len == MAX_DATAGRAM));
        assert!(path.lost(TOWARD_OWNER).is_empty());

        let (beside, bytes) = &seen.beside;
        assert_eq!(beside.outcome, Outcome::Complete);
        assert_eq!(*bytes, small());
        assert!(
            beside.decided_us < seen.deadline_us,
            "the small GET completed while the large one was stalled"
        );

        assert_eq!(seen.terminal.outcome, Outcome::Incomplete(Status::TimedOut));
        assert_eq!(seen.terminal.decided_by, Decider::Wait);
        assert_eq!(seen.terminal.decided_us, seen.deadline_us);
        assert!(
            seen.before <= seen.taken.len()
                && seen.taken.len() < seen.object.len()
                && seen.object.starts_with(&seen.taken),
            "the {} bytes handed out are a strict prefix of the object",
            seen.taken.len()
        );
        until(&mut scene, &path, 40, |scene| scene.live() == 0);

        path.restore();
        assert_eq!(scene.fetch(6), seen.object);
    });
}

/// A limit toward the owner leaves a large GET to complete: the GET, ACK and CANCEL frames the client sends the
/// owner are 192 bytes each, so a path that carries 1,472 bytes toward the owner loses nothing, and the GET and the
/// small GET beside it complete with exact bytes. This is the sibling of the test above with the limit on the other
/// direction.
#[test]
fn a_get_completes_under_a_path_limit_toward_the_owner() {
    scene(&PRINCIPALS, |mut scene| {
        quiet(&mut scene);
        let path = Path::default();
        let seen = large_get(&mut scene, &path, TOWARD_OWNER);
        assert!(
            0 < seen.before && seen.before < seen.object.len(),
            "premise: the limit fell after the first bytes and before the last"
        );
        assert!(path.lost(TOWARD_OWNER).is_empty() && path.lost(TOWARD_CLIENT).is_empty());
        assert_eq!(seen.terminal.outcome, Outcome::Complete);
        assert_eq!(seen.taken, seen.object);
        assert_eq!(seen.beside.0.outcome, Outcome::Complete);
        assert_eq!(seen.beside.1, small());
    });
}

/// What an upload of a six-fragment object showed when the path's limit fell after the owner's first receipt.
struct LargePut {
    object: Vec<u8>,
    id: RequestId,
    /// The upload's deadline, in microseconds.
    deadline_us: u64,
    /// Fragments the owner's receipt covered when the limit fell.
    before: u32,
    /// The time of the client's poll that decided the upload, in microseconds, and the outcome it decided.
    decided: (u64, UploadOutcome),
    /// The outcome and the bytes of a GET of key 1 admitted when the limit fell.
    beside: (Option<Outcome>, Vec<u8>),
}

#[unit_fixture]
/// Starts client 0's upload of a six-fragment object under key 6, ending [`WAIT_US`] later, and supplies its
/// fragments as source slots free. Once the owner's receipt covers a fragment, the path's limit toward end `toward`
/// falls to [`PATH_LIMIT`] and client 0 admits a GET of key 1. Turns the scene until the upload has an outcome and
/// the GET beside it has one.
fn large_put(scene: &mut Scene<'_, '_>, path: &Path, toward: usize) -> LargePut {
    let object = large(92);
    let at_us = scene.turn * 100;
    let id = begin(scene, path, 6, &object, WAIT_US);
    let mut next = 0;
    let mut lowered = None;
    let mut decided = None;
    let mut beside = [Vec::new()];
    until(scene, path, 20_000, |scene| {
        if let Some((_, small)) = lowered {
            take(&mut scene.clients[0], &[small], &mut beside);
        }
        if decided.is_none()
            && let Some(outcome) = scene.clients[0].put_outcome(id)
        {
            // The poll of the turn before this check decided the upload.
            decided = Some(((scene.turn - 1) * 100, outcome));
        }
        if decided.is_some() {
            return lowered.is_some_and(|(_, small)| scene.clients[0].outcome(small).is_some());
        }
        supply(scene, id, &object, &mut next);
        let client = &mut scene.clients[0];
        let (_, base, _) = client.put_receipt(id).expect("a live upload");
        if lowered.is_none() && base > 0 {
            path.lower(toward, PATH_LIMIT);
            let small = client
                .get(key(1), 0, 1 << 20, scene.turn * 100, WAIT_US)
                .expect("premise: the client admits a GET beside the upload");
            lowered = Some((base, small));
        }
        false
    });
    let (before, small) = lowered.expect("the limit fell");
    let outcome = scene.clients[0].outcome(small);
    retire(scene, path, small);
    let [beside] = beside;
    LargePut {
        object,
        id,
        deadline_us: at_us + WAIT_US,
        before,
        decided: decided.expect("the upload was decided"),
        beside: (outcome, beside),
    }
}

/// An upload whose DATA the path stops carrying ends by its deadline, unpublished. The limit toward the owner falls
/// after the owner's receipt covered the upload's first fragments: every later DATA datagram of the object is 8,384
/// bytes and is lost, while the 192-byte frames of both directions arrive. A GET of the one-fragment key 1 admitted
/// then completes with exact bytes. The client decides the upload no later than its deadline, as `Unknown` or as the
/// `Failed(TimedOut)` of the owner's PUT ERROR, and that PUT ERROR settles it as `Failed(TimedOut)`: the owner
/// counts one upload timed out and none published, and its storage holds no object under the key. With the limit
/// still in force, an upload of a one-fragment object publishes. Once the path carries every length, a GET of the
/// key answers `Missing`, a fresh upload of the same object publishes, and both objects read back exactly.
/// While the upload is stalled, each datagram the path loses toward the owner carries one DATA frame of the upload,
/// with a fragment index at or above the receipt base recorded when the limit fell.
#[test]
fn an_upload_whose_data_the_path_stops_carrying_ends_unpublished_by_its_deadline() {
    scene(&PRINCIPALS, |mut scene| {
        quiet(&mut scene);
        let path = Path::default();
        let before = scene.owner.put_report();
        let seen = large_put(&mut scene, &path, TOWARD_OWNER);
        assert!(
            0 < seen.before && seen.before < 6,
            "premise: the limit fell after the first receipt and before the last"
        );
        let lost = path.lost(TOWARD_OWNER);
        assert!(!lost.is_empty() && lost.iter().all(|len| *len == MAX_DATAGRAM));
        let wire = scene.clients[0].put_wire(seen.id).unwrap();
        let frames = path.lost_frames(TOWARD_OWNER);
        assert_eq!(frames.len(), lost.len(), "each lost datagram is one frame");
        for frame in &frames {
            assert_eq!((frame.kind, frame.request), (Kind::PutData, wire));
            assert!(
                seen.before <= frame.index,
                "fragment {} is lost, and the receipt's base was {}",
                frame.index,
                seen.before
            );
        }
        if legacy() {
            let of = |index| frames.iter().filter(|frame| frame.index == index).count();
            assert_eq!(
                (seen.before, lost.len(), of(4), of(5)),
                (4, 268, 134, 134),
                "the receipt's base when the limit fell, the DATA datagrams lost after it, and how many carried \
                 fragment 4 and fragment 5"
            );
        }
        assert!(path.lost(TOWARD_CLIENT).is_empty());

        assert_eq!(seen.beside.0, Some(Outcome::Complete));
        assert_eq!(seen.beside.1, small());

        let (decided_us, outcome) = seen.decided;
        assert!(
            decided_us <= seen.deadline_us,
            "decided at {decided_us}, deadline {}",
            seen.deadline_us
        );
        assert!(
            matches!(
                outcome,
                UploadOutcome::Unknown | UploadOutcome::Failed(Status::TimedOut)
            ),
            "{outcome:?}"
        );
        until(&mut scene, &path, 40, |scene| {
            scene.clients[0].put_outcome(seen.id) == Some(UploadOutcome::Failed(Status::TimedOut))
        });
        retire(&mut scene, &path, seen.id);
        let after = scene.owner.put_report();
        assert_eq!(
            (
                after.published - before.published,
                after.failed_timed_out - before.failed_timed_out
            ),
            (0, 1)
        );
        assert!(!scene.visible(6), "the owner bound no object to the key");

        let tiny = payload(1000, 93);
        publish(&mut scene, &path, 7, &tiny);
        assert_eq!(
            path.lost(TOWARD_OWNER),
            lost,
            "the small upload lost nothing"
        );

        path.restore();
        assert_eq!(scene.read(0, 6, 0).0, Some(Outcome::Missing));
        publish(&mut scene, &path, 6, &seen.object);
        assert_eq!(scene.fetch(6), seen.object);
        assert_eq!(scene.fetch(7), tiny);
    });
}

/// A limit toward the client leaves a large upload to publish: the owner answers an upload with PUT frames of 192
/// bytes each, so a path that carries 1,472 bytes toward the client loses nothing, the upload publishes, and the
/// object reads back exactly once the path carries every length. This is the sibling of the test above with the
/// limit on the other direction.
#[test]
fn an_upload_publishes_under_a_path_limit_toward_the_client() {
    scene(&PRINCIPALS, |mut scene| {
        quiet(&mut scene);
        let path = Path::default();
        let seen = large_put(&mut scene, &path, TOWARD_CLIENT);
        assert!(
            0 < seen.before && seen.before < 6,
            "premise: the limit fell after the first receipt and before the last"
        );
        assert!(path.lost(TOWARD_OWNER).is_empty() && path.lost(TOWARD_CLIENT).is_empty());
        assert_eq!(seen.decided.1, UploadOutcome::Published);
        assert_eq!(seen.beside.0, Some(Outcome::Complete));
        assert_eq!(seen.beside.1, small());
        retire(&mut scene, &path, seen.id);

        path.restore();
        assert_eq!(scene.fetch(6), seen.object);
    });
}

crate::sim::round::generated_corpus!(generated_orders_keep_every_listed_outcome:
    seven_gets_packed_under_the_path_limit_complete,
    eight_gets_packed_over_the_path_limit_are_lost_on_every_retry_and_end_owner_unavailable,
    a_get_whose_data_the_path_stops_carrying_ends_incomplete_at_its_deadline,
    a_get_completes_under_a_path_limit_toward_the_owner,
    an_upload_whose_data_the_path_stops_carrying_ends_unpublished_by_its_deadline,
    an_upload_publishes_under_a_path_limit_toward_the_client,
);
