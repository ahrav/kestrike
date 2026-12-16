//! One fill in progress and the GETs that wait on it, in the two-peer PUT scene. Peer 1 is the producer.
//! Client 0 issues GETs that join the fill or hit the cache, alongside PUTs. Each case counts owner turns
//! and prints its rows when `OUTSIDE_FLOOD` is set.

use crate::sim::round::Actor;
use crate::storage::owner_fixture::{TestPlatform, storage, storage_filling};
use crate::storage::{CacheVersion, Storage};

use super::adapters::FRAGMENT;
use super::client::ClientConfig;
use super::fetch::{FetchConfig, Outcome};
use super::frame::{Header, Kind, Status};
use super::owner::OwnerConfig;
use super::owner_tests::{OWNER, PRINCIPALS, client_config, key, payload};
use super::parked::FollowConfig;
use super::put::PutConfig;
use super::put_tests::{
    SOURCES, Scene, cancel, fragmentable_storage, pin_holes, prepare, request, scene_built,
};
use super::requests::RequestId;
use super::serve::ServeConfig;
use super::session::Caps;
use super::upload::{PrepareRefused, UploadConfig, UploadOutcome};

fn printing() -> bool {
    std::env::var_os("OUTSIDE_FLOOD").is_some()
}

const PRODUCER: usize = 1;
const HOT: u8 = 5;
const RESIDENT: u8 = 1;
const OTHER: u8 = 60;
const WINDOW: usize = 4;

/// The caps a row varies; every other value is the fixture's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shape {
    request_slots: u32,
    peer_requests: u32,
    puts: u32,
    peer_puts: u32,
    followers: u32,
    fill_followers: u32,
    peer_followers: u32,
    wake: u32,
    get_backlog: u32,
    /// The session's slot cap at both ends.
    session_slots: u32,
    /// Fragments of client 0's receive window.
    window: u32,
    /// Resends of a silent GET before client 0 ends it.
    attempts: u32,
}

const FIXTURE: Shape = Shape {
    request_slots: 4,
    peer_requests: 2,
    puts: 2,
    peer_puts: 1,
    followers: 4,
    fill_followers: 2,
    peer_followers: 2,
    wake: 4,
    get_backlog: u32::MAX,
    session_slots: 4,
    window: 4,
    attempts: 30,
};

fn owner(shape: Shape) -> OwnerConfig {
    OwnerConfig {
        caps: Caps {
            slots: shape.session_slots,
            ..OWNER.caps
        },
        serve: ServeConfig {
            slots: shape.session_slots,
            ..OWNER.serve
        },
        request_slots: shape.request_slots,
        peer_requests: shape.peer_requests,
        put: PutConfig {
            puts: shape.puts,
            peer_puts: shape.peer_puts,
            get_backlog: shape.get_backlog,
            ..OWNER.put
        },
        follow: FollowConfig {
            followers: shape.followers,
            fill_followers: shape.fill_followers,
            peer_followers: shape.peer_followers,
            wake: shape.wake,
        },
        ..OWNER
    }
}

/// The fixture's storage, with a read operation record for each request slot of a shape above the fixture's.
fn storage_for(shape: Shape) -> Storage<TestPlatform> {
    if shape.request_slots <= FIXTURE.request_slots {
        storage(8)
    } else {
        storage_filling(shape.request_slots, shape.puts as usize)
    }
}

fn client(shape: Shape) -> ClientConfig {
    let fixture = client_config(0);
    ClientConfig {
        caps: Caps {
            slots: shape.session_slots,
            ..fixture.caps
        },
        fetch: FetchConfig {
            window: shape.window,
            attempts: shape.attempts,
            ..fixture.fetch
        },
        ..fixture
    }
}

struct Fill {
    at: u64,
    serial: u64,
    name: u8,
    object: Vec<u8>,
}

/// One turn: client 0's poll, then the links, the device and the owner.
fn turn(scene: &mut Scene<'_, '_>) {
    scene.turn_with(&mut [(Actor::Client(0), &mut |clients, _, now| {
        let _ = clients[0].poll(now);
    })]);
}

fn send_fragment(scene: &mut Scene<'_, '_>, fill: &Fill, index: u32) {
    let (header, body) = scene.fragment_from(
        PRODUCER,
        fill.at,
        fill.serial,
        fill.name,
        &fill.object,
        index,
    );
    scene.inject_edited(PRODUCER, &header, &body, |_| {});
}

/// Peer 1's upload of `name` at READY on wire slot `slot`: its fragments from index 1 up to the window are
/// delivered and fragment 0 is withheld, so the fill stays open until [`send_fragment`] delivers index 0.
fn open_fill(
    scene: &mut Scene<'_, '_>,
    name: u8,
    slot: u16,
    fragments: usize,
    wait_ms: u32,
) -> Fill {
    let at = request(slot, 1);
    let object = payload(fragments * FRAGMENT, 41 + u64::from(name));
    let begin = scene.frame(PRODUCER, Kind::PutBegin, at, name, |header| {
        header.remaining_ms = wait_ms;
    });
    let serial = scene.one(PRODUCER, &begin).allocation;
    let shape = prepare(serial, object.len() as u32, 60_000);
    let header = scene.frame(PRODUCER, Kind::PutPrepare, at, name, shape);
    assert_eq!(scene.one(PRODUCER, &header).kind, Kind::PutReady);
    let fill = Fill {
        at,
        serial,
        name,
        object,
    };
    for index in 1..fragments.min(WINDOW) as u32 {
        send_fragment(scene, &fill, index);
    }
    for _ in 0..8 {
        turn(scene);
    }
    scene.sent(PRODUCER);
    fill
}

fn stop_fill(scene: &mut Scene<'_, '_>, fill: &Fill) {
    let stop = scene.frame(
        PRODUCER,
        Kind::PutCancel,
        fill.at,
        fill.name,
        cancel(fill.serial),
    );
    scene.inject(PRODUCER, &stop);
}

/// Peer 1's CANCEL of its GET `at` of key `name`.
fn cancel_get(scene: &mut Scene<'_, '_>, at: u64, name: u8) {
    let get = scene.get(PRODUCER, at, name);
    let cancel = Header {
        sequence: get.sequence,
        status: Status::Cancelled as u16,
        principal: get.principal,
        key_epoch: get.key_epoch,
        owner_nonce: get.owner_nonce,
        client_nonce: get.client_nonce,
        epoch: get.epoch,
        ..super::serve::header(Kind::Cancel, get.request, get.key)
    };
    scene.inject(PRODUCER, &cancel);
}

fn piece(object: &[u8], index: u32) -> &[u8] {
    let start = index as usize * FRAGMENT;
    &object[start..object.len().min(start + FRAGMENT)]
}

/// The owner's counts a row prints: the parked report, the GET refusals for request pressure by cause, and
/// the BEGIN refusals by the backlog, a fill in progress, the namespace and the peer's PUT share.
fn counts(scene: &Scene<'_, '_>) -> String {
    let parked = scene.owner.report().parked;
    let pressure = scene.owner.serve_report().refused_pressure;
    let put = scene.owner.put_report();
    format!(
        "joined={} woke={} ended={} detached={} total_saturated={} peer_saturated={} fill_saturated={} \
         high_water={} get_refused_busy={} get_refused_peer={} get_refused_table={} begin_refused_backlog={} \
         begin_refused_in_progress={} begin_refused_namespace={} begin_refused_peer_share={}",
        parked.joined,
        parked.woke,
        parked.ended,
        parked.detached,
        parked.total_saturated,
        parked.peer_saturated,
        parked.fill_saturated,
        parked.high_water,
        pressure.busy,
        pressure.peer,
        pressure.table,
        put.refused_get_backlog,
        put.refused_in_progress,
        put.refused_namespace,
        put.refused_peer_share,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Probe {
    /// A GET of the resident object.
    Hit,
    /// An upload of a fresh key of two fragments.
    Upload,
}

#[derive(Debug, Clone, Copy)]
struct Beside {
    shape: Shape,
    /// Peer 1 holds an open fill of the hot key.
    fill: bool,
    /// GETs of the hot key client 0 starts.
    gets: usize,
    get_wait_us: u64,
    probe: Probe,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BesideSeen {
    /// Each GET of the hot key 20 turns after it started.
    hot: Vec<String>,
    /// GETs the owner held parked at that turn.
    parked: u32,
    /// How the first probe ended.
    first: String,
    /// Probes started, one each 50 turns, until one was served.
    tries: u32,
    /// Turns from the first probe's start to the served probe's end.
    served_after: Option<u64>,
    /// Turns from the first probe's start until the owner held no parked GET.
    parked_for: Option<u64>,
    counts: String,
    /// BEGINs the GET backlog check refused.
    backlog_refusals: u64,
    /// GETs refused at the peer's request share.
    share_refusals: u64,
    /// Live request records 64 turns after every request of the row ended.
    live_after: u32,
}

enum Live {
    Hit(RequestId),
    Upload(RequestId, Vec<u8>, bool),
}

fn start_probe(scene: &mut Scene<'_, '_>, probe: Probe, tries: u32) -> Result<Live, String> {
    let now = scene.turn * 100;
    match probe {
        Probe::Hit => scene.clients[0]
            .get(key(RESIDENT), 0, 1 << 20, now, 100_000)
            .map(Live::Hit)
            .map_err(|refused| format!("refused at the client {refused:?}")),
        Probe::Upload => {
            let object = payload(2 * FRAGMENT, 71 + u64::from(tries));
            scene.clients[0]
                .put(key(OTHER + tries as u8), CacheVersion(0), now, 100_000)
                .map(|id| Live::Upload(id, object, false))
                .map_err(|refused| format!("refused at the client {refused:?}"))
        }
    }
}

/// Advances a live probe after a turn: `Some(Ok(()))` once it was served, `Some(Err(end))` once it ended
/// any other way.
fn advance_probe(scene: &mut Scene<'_, '_>, live: &mut Live) -> Option<Result<(), String>> {
    match live {
        Live::Hit(id) => {
            while scene.clients[0].take(*id).is_some() {}
            let outcome = scene.clients[0].outcome(*id)?;
            let _ = scene.clients[0].retire(*id);
            Some(match outcome {
                Outcome::Complete => Ok(()),
                other => Err(format!("{other:?}")),
            })
        }
        Live::Upload(id, object, prepared) => {
            if let Some(outcome) = scene.clients[0].put_outcome(*id) {
                let _ = scene.clients[0].abandon(*id);
                let _ = scene.clients[0].retire(*id);
                return Some(match outcome {
                    UploadOutcome::Published => Ok(()),
                    other => Err(format!("{other:?}")),
                });
            }
            if !*prepared {
                match scene.clients[0].prepare(*id, 0, object.len() as u32, 60_000) {
                    Ok(()) => *prepared = true,
                    Err(PrepareRefused::Phase) => {}
                    Err(other) => return Some(Err(format!("prepare {other:?}"))),
                }
            }
            if *prepared {
                for index in 0..2 {
                    let _ = scene.clients[0].supply(*id, index, piece(object, index));
                }
            }
            None
        }
    }
}

fn beside(row: Beside) -> BesideSeen {
    let mut seen = None;
    let (owner, client) = (owner(row.shape), client(row.shape));
    let settings = (owner, true);
    scene_built(
        storage_for(row.shape),
        settings,
        client,
        SOURCES,
        &PRINCIPALS,
        None,
        |mut scene| {
            let fill = row
                .fill
                .then(|| open_fill(&mut scene, HOT, 1, WINDOW, 30_000));
            let gets: Vec<_> = (0..row.gets)
                .map(|_| {
                    let now = scene.turn * 100;
                    scene.clients[0]
                        .get(key(HOT), 0, 1 << 20, now, row.get_wait_us)
                        .map_err(|refused| format!("refused at the client {refused:?}"))
                })
                .collect();
            for _ in 0..20 {
                turn(&mut scene);
            }
            let parked = scene.owner.parked_view().count;
            let hot = gets
                .iter()
                .map(|get| match get {
                    Err(refused) => refused.clone(),
                    Ok(id) => match scene.clients[0].outcome(*id) {
                        None => "waiting".to_string(),
                        Some(outcome) => format!("{outcome:?}"),
                    },
                })
                .collect();
            let cap = row.get_wait_us / 100 + 600;
            let (mut first, mut tries, mut served_after, mut parked_for) = (None, 0u32, None, None);
            let mut live = None;
            for elapsed in 0..cap {
                if parked_for.is_none() && scene.owner.parked_view().count == 0 {
                    parked_for = Some(elapsed);
                }
                if served_after.is_some() && parked_for.is_some() {
                    break;
                }
                if live.is_none() && served_after.is_none() && elapsed % 50 == 0 {
                    match start_probe(&mut scene, row.probe, tries) {
                        Ok(started) => live = Some(started),
                        Err(refused) => {
                            first.get_or_insert(refused);
                        }
                    }
                    tries += 1;
                }
                turn(&mut scene);
                if let Some(probe) = &mut live
                    && let Some(end) = advance_probe(&mut scene, probe)
                {
                    live = None;
                    match end {
                        Ok(()) => {
                            first.get_or_insert("served".to_string());
                            served_after = Some(elapsed + 1);
                        }
                        Err(end) => {
                            first.get_or_insert(end);
                        }
                    }
                }
            }
            let counts = counts(&scene);
            let backlog_refusals = scene.owner.put_report().refused_get_backlog;
            let share_refusals = scene.owner.serve_report().refused_pressure.peer;
            for id in gets.into_iter().flatten() {
                scene.clients[0].cancel(id);
            }
            if let Some(fill) = &fill {
                stop_fill(&mut scene, fill);
            }
            for _ in 0..64 {
                turn(&mut scene);
            }
            if let Err(census) = scene.owner.check_parked_census() {
                panic!("the parked GETs left the request census: {census}");
            }
            seen = Some(BesideSeen {
                hot,
                parked,
                first: first.unwrap_or_else(|| "none started".to_string()),
                tries,
                served_after,
                parked_for,
                counts,
                backlog_refusals,
                share_refusals,
                live_after: scene.live(),
            });
        },
    );
    seen.expect("the scene ran")
}

fn beside_row(label: &str, row: Beside) -> BesideSeen {
    let seen = beside(row);
    if printing() {
        println!(
            "row {label} {:?} fill={} gets={} get_wait_us={} probe={:?} | hot={:?} parked={} first={:?} \
             tries={} served_after={:?} parked_for={:?} live_after={} {}",
            row.shape,
            row.fill,
            row.gets,
            row.get_wait_us,
            row.probe,
            seen.hot,
            seen.parked,
            seen.first,
            seen.tries,
            seen.served_after,
            seen.parked_for,
            seen.live_after,
            seen.counts,
        );
    }
    seen
}

#[test]
fn outside_herd_hits_and_uploads_beside_a_followed_fill() {
    if !printing() {
        return;
    }
    for probe in [Probe::Hit, Probe::Upload] {
        for fill in [true, false] {
            for gets in 0..=2 {
                let row = Beside {
                    shape: FIXTURE,
                    fill,
                    gets,
                    get_wait_us: 100_000,
                    probe,
                };
                beside_row("fixture", row);
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ending {
    /// Peer 1 delivers fragment 0 and the fill publishes.
    Publish,
    /// Peer 1 cancels its upload.
    Cancel,
    /// Peer 1 sends nothing more and its BEGIN's wait of 100 ms passes.
    Deadline,
}

#[derive(Debug, Clone, Copy)]
struct Herd {
    shape: Shape,
    /// GETs of the hot key client 0 starts, each waiting 400 ms.
    gets: usize,
    fragments: usize,
    /// The GETs start ahead of the fill's end and park; otherwise they start 30 turns behind it.
    parked: bool,
    ending: Ending,
    /// Peer 1 sends a GET of the resident object in the turn the count starts.
    other_hit: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct HerdSeen {
    /// GETs client 0 started and GETs it refused at its own caps.
    started: (usize, usize),
    /// GETs the owner held parked ahead of the fill's end.
    parked: u32,
    /// Each started GET's outcome and the turns from the count's start to it, in start order.
    ends: Vec<(String, u64)>,
    /// GETs whose bytes equal the fill's object.
    exact: usize,
    /// Turns from the count's start to the first START and the first DATA the owner sent peer 1 for its GET.
    other: (Option<u64>, Option<u64>),
    counts: String,
    live_after: u32,
}

fn herd(row: Herd) -> HerdSeen {
    let mut seen = None;
    let (owner, client) = (owner(row.shape), client(row.shape));
    let settings = (owner, true);
    scene_built(
        storage_for(row.shape),
        settings,
        client,
        SOURCES,
        &PRINCIPALS,
        None,
        |mut scene| {
            let wait_ms = if row.ending == Ending::Deadline {
                100
            } else {
                30_000
            };
            let fill = open_fill(&mut scene, HOT, 1, row.fragments, wait_ms);
            let start = |scene: &mut Scene<'_, '_>| -> Vec<Result<RequestId, String>> {
                (0..row.gets)
                    .map(|_| {
                        let now = scene.turn * 100;
                        scene.clients[0]
                            .get(key(HOT), 0, 1 << 20, now, 400_000)
                            .map_err(|refused| format!("{refused:?}"))
                    })
                    .collect()
            };
            let mut gets = Vec::new();
            if row.parked {
                gets = start(&mut scene);
                for _ in 0..20 {
                    turn(&mut scene);
                }
            }
            let parked = scene.owner.parked_view().count;
            let published = scene.owner.put_report().published;
            match row.ending {
                Ending::Publish => send_fragment(&mut scene, &fill, 0),
                Ending::Cancel => stop_fill(&mut scene, &fill),
                Ending::Deadline => {}
            }
            if !row.parked {
                let ended = |scene: &Scene<'_, '_>| {
                    let put = scene.owner.put_report();
                    put.published > published || put.cancelled > 0 || put.failed_timed_out > 0
                };
                for _ in 0..2_000 {
                    if ended(&scene) {
                        break;
                    }
                    turn(&mut scene);
                }
                assert!(ended(&scene), "the fill ended");
                for _ in 0..30 {
                    turn(&mut scene);
                }
                gets = start(&mut scene);
            }
            scene.sent(PRODUCER);
            let other = request(2, 1);
            if row.other_hit {
                let header = scene.get(PRODUCER, other, RESIDENT);
                scene.inject(PRODUCER, &header);
            }
            let ids: Vec<RequestId> = gets.iter().filter_map(|get| get.clone().ok()).collect();
            let mut ends: Vec<Option<(String, u64)>> = vec![None; ids.len()];
            let mut bytes: Vec<Vec<u8>> = vec![Vec::new(); ids.len()];
            let (mut other_start, mut other_data) = (None, None);
            for elapsed in 1..=6_000u64 {
                turn(&mut scene);
                for header in scene.sent(PRODUCER) {
                    if header.request == other && header.kind == Kind::Start {
                        other_start.get_or_insert(elapsed);
                    }
                    if header.request == other && header.kind == Kind::Data {
                        other_data.get_or_insert(elapsed);
                    }
                }
                for (n, id) in ids.iter().enumerate() {
                    while let Some(fragment) = scene.clients[0].take(*id) {
                        bytes[n].extend_from_slice(fragment.bytes());
                    }
                    if ends[n].is_none()
                        && let Some(outcome) = scene.clients[0].outcome(*id)
                    {
                        ends[n] = Some((format!("{outcome:?}"), elapsed));
                    }
                }
                if ends.iter().all(Option::is_some) && (!row.other_hit || other_data.is_some()) {
                    break;
                }
            }
            let exact = bytes.iter().filter(|read| **read == fill.object).count();
            let counts = counts(&scene);
            for id in &ids {
                scene.clients[0].cancel(*id);
            }
            if row.other_hit {
                cancel_get(&mut scene, other, RESIDENT);
            }
            for _ in 0..64 {
                turn(&mut scene);
            }
            if let Err(census) = scene.owner.check_parked_census() {
                panic!("the parked GETs left the request census: {census}");
            }
            seen = Some(HerdSeen {
                started: (ids.len(), gets.len() - ids.len()),
                parked,
                ends: ends
                    .into_iter()
                    .map(|end| end.unwrap_or_else(|| ("undecided".to_string(), 6_000)))
                    .collect(),
                exact,
                other: (other_start, other_data),
                counts,
                live_after: scene.live(),
            });
        },
    );
    seen.expect("the scene ran")
}

fn herd_row(label: &str, row: Herd) -> HerdSeen {
    let seen = herd(row);
    if printing() {
        let mut turns: Vec<u64> = seen.ends.iter().map(|end| end.1).collect();
        turns.sort_unstable();
        let mut outcomes = std::collections::BTreeMap::new();
        for (outcome, _) in &seen.ends {
            *outcomes.entry(outcome.as_str()).or_insert(0u32) += 1;
        }
        println!(
            "herd {label} {:?} gets={} fragments={} parked_first={} ending={:?} other_hit={} | started={:?} \
             parked={} outcomes={:?} exact={} first={:?} median={:?} last={:?} other={:?} live_after={} {}",
            row.shape,
            row.gets,
            row.fragments,
            row.parked,
            row.ending,
            row.other_hit,
            seen.started,
            seen.parked,
            outcomes,
            seen.exact,
            turns.first(),
            turns.get(turns.len() / 2),
            turns.last(),
            seen.other,
            seen.live_after,
            seen.counts,
        );
    }
    seen
}

/// A shape whose caps admit `gets` parked GETs of one peer behind one fill.
fn wide(gets: u32, wake: u32) -> Shape {
    Shape {
        request_slots: 2 * (gets + 2),
        peer_requests: gets + 2,
        followers: gets,
        fill_followers: gets,
        peer_followers: gets,
        wake,
        session_slots: gets + 2,
        window: 1,
        ..FIXTURE
    }
}

#[test]
fn outside_herd_wakes_behind_a_publication() {
    if !printing() {
        return;
    }
    for (gets, wake) in [(2, 4), (8, 4), (14, 4), (14, 1), (14, 16)] {
        for parked in [true, false] {
            for other_hit in [false, true] {
                let row = Herd {
                    shape: wide(gets, wake),
                    gets: gets as usize,
                    fragments: WINDOW,
                    parked,
                    ending: Ending::Publish,
                    other_hit,
                };
                herd_row("wake", row);
            }
        }
    }
    for other_hit in [false, true] {
        let row = Herd {
            shape: wide(1, 4),
            gets: 0,
            fragments: WINDOW,
            parked: false,
            ending: Ending::Publish,
            other_hit,
        };
        herd_row("alone", row);
    }
}

#[test]
fn outside_herd_ends_with_the_producer() {
    if !printing() {
        return;
    }
    for ending in [Ending::Cancel, Ending::Deadline] {
        for (gets, wake) in [(2, 4), (14, 4), (14, 1)] {
            let row = Herd {
                shape: wide(gets, wake),
                gets: gets as usize,
                fragments: WINDOW,
                parked: true,
                ending,
                other_hit: false,
            };
            herd_row("ends", row);
        }
    }
}

#[test]
fn outside_herd_followers_against_the_get_backlog() {
    if !printing() {
        return;
    }
    let roomy = Shape {
        request_slots: 8,
        peer_requests: 4,
        window: 1,
        ..FIXTURE
    };
    for get_backlog in [u32::MAX, 2, 3, 4] {
        for fill in [true, false] {
            for gets in 0..=2 {
                for probe in [Probe::Upload, Probe::Hit] {
                    let row = Beside {
                        shape: Shape {
                            get_backlog,
                            ..roomy
                        },
                        fill,
                        gets,
                        get_wait_us: 100_000,
                        probe,
                    };
                    beside_row("backlog", row);
                }
            }
        }
    }
    for (get_backlog, gets) in [(8, 7), (8, 8), (8, 14), (16, 14), (u32::MAX, 14)] {
        for fill in [true, false] {
            let row = Beside {
                shape: Shape {
                    get_backlog,
                    ..wide(14, 4)
                },
                fill,
                gets,
                get_wait_us: 100_000,
                probe: Probe::Upload,
            };
            beside_row("backlog-wide", row);
        }
    }
}

/// Client 0 starts one GET of the hot key each turn for `turns` turns behind an open fill, each waiting
/// 20 ms, and the fill then publishes. Returns the GETs the client refused at its own caps, each outcome
/// with its count, the owner's counts, and the live request records 64 turns after the last GET ended.
fn churn(shape: Shape, turns: u64) -> (u64, std::collections::BTreeMap<String, u64>, String, u32) {
    let mut seen = None;
    let settings = (owner(shape), true);
    let (storage, client) = (storage_for(shape), client(shape));
    scene_built(
        storage,
        settings,
        client,
        SOURCES,
        &PRINCIPALS,
        None,
        |mut scene| {
            let fill = open_fill(&mut scene, HOT, 1, WINDOW, 30_000);
            let (mut refused, mut outcomes) = (0u64, std::collections::BTreeMap::new());
            let mut live: Vec<RequestId> = Vec::new();
            for elapsed in 0..turns + 600 {
                if elapsed < turns {
                    let now = scene.turn * 100;
                    match scene.clients[0].get(key(HOT), 0, 1 << 20, now, 20_000) {
                        Ok(id) => live.push(id),
                        Err(_) => refused += 1,
                    }
                }
                if elapsed == turns {
                    send_fragment(&mut scene, &fill, 0);
                }
                turn(&mut scene);
                live.retain(|id| {
                    while scene.clients[0].take(*id).is_some() {}
                    match scene.clients[0].outcome(*id) {
                        None => true,
                        Some(outcome) => {
                            *outcomes.entry(format!("{outcome:?}")).or_insert(0) += 1;
                            !scene.clients[0].retire(*id)
                        }
                    }
                });
            }
            assert!(live.is_empty(), "every GET ended and retired");
            let counts = counts(&scene);
            for _ in 0..64 {
                turn(&mut scene);
            }
            if let Err(census) = scene.owner.check_parked_census() {
                panic!("the parked GETs left the request census: {census}");
            }
            seen = Some((refused, outcomes, counts, scene.live()));
        },
    );
    seen.expect("the scene ran")
}

#[test]
fn outside_herd_gets_past_the_caps_each_turn() {
    if !printing() {
        return;
    }
    let roomy = Shape {
        request_slots: 8,
        peer_requests: 4,
        window: 1,
        ..FIXTURE
    };
    let shapes = [
        ("fixture", FIXTURE),
        ("roomy", roomy),
        ("wide", wide(14, 4)),
        (
            "wide-fill-cap",
            Shape {
                fill_followers: 4,
                ..wide(14, 4)
            },
        ),
        (
            "wide-total-cap",
            Shape {
                followers: 6,
                ..wide(14, 4)
            },
        ),
    ];
    for (label, shape) in shapes {
        let (refused, outcomes, counts, live_after) = churn(shape, 2_000);
        println!(
            "churn {label} {shape:?} | refused_at_the_client={refused} outcomes={outcomes:?} \
             live_after={live_after} {counts}"
        );
    }
    for (label, shape, get_wait_us) in [
        ("fixture", FIXTURE, 5_000_000),
        ("fixture", FIXTURE, 30_000_000),
        ("fixture", FIXTURE, 60_000_000),
    ] {
        let row = Beside {
            shape,
            fill: true,
            gets: 2,
            get_wait_us,
            probe: Probe::Hit,
        };
        beside_row(label, row);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Followed {
    /// Each GET's outcome with the turns from its start.
    ends: Vec<(String, u64)>,
    /// Turns from the GETs' start to the publication.
    published_at: Option<u64>,
    /// Turns from the GETs' start until the owner held no parked GET.
    parked_until: Option<u64>,
    /// GET frames the owner received from the GETs' start until both had ended at the client.
    get_frames: u64,
}

/// Two GETs of the hot key, each waiting `wait_us`, park behind an open fill that publishes `publish_after`
/// turns later.
fn follow(shape: Shape, wait_us: u64, publish_after: u64) -> Followed {
    let mut seen = None;
    let settings = (owner(shape), true);
    let (storage, client) = (storage_for(shape), client(shape));
    scene_built(
        storage,
        settings,
        client,
        SOURCES,
        &PRINCIPALS,
        None,
        |mut scene| {
            let fill = open_fill(&mut scene, HOT, 1, WINDOW, 30_000);
            let published = scene.owner.put_report().published;
            let ids: Vec<RequestId> = (0..2)
                .map(|_| {
                    let now = scene.turn * 100;
                    scene.clients[0]
                        .get(key(HOT), 0, 1 << 20, now, wait_us)
                        .expect("the GET starts")
                })
                .collect();
            let mut ends: Vec<Option<(String, u64)>> = vec![None; ids.len()];
            let (mut published_at, mut parked_until, mut get_frames) = (None, None, None);
            let frames_before = scene.owner.report().get_frames;
            for elapsed in 1..=publish_after + 600 {
                if elapsed == publish_after {
                    send_fragment(&mut scene, &fill, 0);
                }
                turn(&mut scene);
                if published_at.is_none() && scene.owner.put_report().published > published {
                    published_at = Some(elapsed);
                }
                for (n, id) in ids.iter().enumerate() {
                    while scene.clients[0].take(*id).is_some() {}
                    if ends[n].is_none()
                        && let Some(outcome) = scene.clients[0].outcome(*id)
                    {
                        ends[n] = Some((format!("{outcome:?}"), elapsed));
                    }
                }
                if parked_until.is_none() && elapsed > 20 && scene.owner.parked_view().count == 0 {
                    parked_until = Some(elapsed);
                }
                if get_frames.is_none() && ends.iter().all(Option::is_some) {
                    get_frames = Some(scene.owner.report().get_frames - frames_before);
                }
            }
            let ends = ends
                .into_iter()
                .map(|end| end.unwrap_or_else(|| ("undecided".to_string(), publish_after + 600)))
                .collect();
            seen = Some(Followed {
                ends,
                published_at,
                parked_until,
                get_frames: get_frames.unwrap_or(0),
            });
        },
    );
    seen.expect("the scene ran")
}

#[test]
fn outside_herd_follows_for_the_clients_resends() {
    if !printing() {
        return;
    }
    for attempts in [30, 10, 100, 300] {
        for publish_after in [1_000, 5_000, 6_800, 7_000, 10_000, 20_000] {
            for wait_us in [5_000_000, 30_000_000] {
                let shape = Shape {
                    attempts,
                    ..FIXTURE
                };
                let seen = follow(shape, wait_us, publish_after);
                println!(
                    "follow attempts={attempts} wait_us={wait_us} publish_after={publish_after} | \
                     ends={:?} published_at={:?} parked_until={:?} get_frames={}",
                    seen.ends, seen.published_at, seen.parked_until, seen.get_frames,
                );
            }
        }
    }
}

fn roomy(get_backlog: u32) -> Shape {
    Shape {
        request_slots: 8,
        peer_requests: 4,
        get_backlog,
        window: 1,
        ..FIXTURE
    }
}

fn served() -> String {
    "served".to_string()
}

#[test]
fn gets_parked_behind_a_fill_count_as_the_backlog_that_refuses_their_peers_begin() {
    let upload = |fill: bool, gets: usize| {
        beside(Beside {
            shape: roomy(2),
            fill,
            gets,
            get_wait_us: 100_000,
            probe: Probe::Upload,
        })
    };
    let followed = upload(true, 2);
    assert_eq!(followed.parked, 2, "both GETs of the hot key parked");
    assert_eq!(followed.first, "Failed(RequestPressure)");
    assert!(followed.backlog_refusals >= 1, "{followed:?}");
    assert!(
        followed.served_after >= followed.parked_for,
        "an upload of another key published only once the parked GETs ended: {followed:?}"
    );
    assert_eq!(followed.live_after, 0);
    let one = upload(true, 1);
    assert_eq!(
        (one.parked, one.first, one.backlog_refusals),
        (1, served(), 0)
    );
    let quiet = upload(false, 2);
    assert_eq!(quiet.hot, ["Missing", "Missing"]);
    assert_eq!((quiet.first, quiet.backlog_refusals), (served(), 0));
    let hit = beside(Beside {
        shape: roomy(2),
        fill: true,
        gets: 2,
        get_wait_us: 100_000,
        probe: Probe::Hit,
    });
    assert_eq!(hit.first, served(), "the backlog check refuses no GET");
}

#[test]
fn gets_parked_at_the_peers_share_refuse_its_hits_until_they_end() {
    let hit = |shape: Shape, gets: usize| {
        beside(Beside {
            shape,
            fill: true,
            gets,
            get_wait_us: 100_000,
            probe: Probe::Hit,
        })
    };
    let full = hit(FIXTURE, 2);
    assert_eq!(full.parked, 2);
    assert_eq!(full.first, "Pressure(RequestPressure)");
    assert!(full.share_refusals >= 1, "{full:?}");
    assert!(full.served_after >= full.parked_for, "{full:?}");
    assert_eq!(full.live_after, 0);
    let below = hit(FIXTURE, 1);
    assert_eq!((below.parked, below.first), (1, served()));
    let wider = hit(roomy(u32::MAX), 2);
    assert_eq!(
        (wider.parked, wider.first, wider.share_refusals),
        (2, served(), 0),
        "a share above the follow cap keeps slots for hits"
    );
}

#[test]
fn a_follower_ends_at_the_clients_resends_ahead_of_a_later_publication() {
    let unanswered = ("Failed(OwnerUnavailable)".to_string(), 6_931);
    for wait_us in [5_000_000, 30_000_000] {
        let late = follow(FIXTURE, wait_us, 7_000);
        assert_eq!(
            late.ends,
            [unanswered.clone(), unanswered.clone()],
            "{wait_us}"
        );
        assert_eq!(late.published_at, Some(7_001));
        assert!(
            late.parked_until.is_some_and(|turn| turn < 7_000),
            "the owner held no follower when the fill published: {late:?}"
        );
    }
    let early = follow(FIXTURE, 30_000_000, 6_800);
    let complete = ("Complete".to_string(), 6_809);
    assert_eq!(early.ends, [complete.clone(), complete]);
    assert_eq!(early.published_at, Some(6_801));
    let patient = Shape {
        attempts: 100,
        ..FIXTURE
    };
    let followed = follow(patient, 30_000_000, 7_000);
    let complete = ("Complete".to_string(), 7_009);
    assert_eq!(followed.ends, [complete.clone(), complete]);
}

#[test]
fn a_herd_wakes_within_the_objects_rights_and_ends_with_its_producer() {
    let run = |ending: Ending| {
        herd(Herd {
            shape: wide(14, 4),
            gets: 14,
            fragments: WINDOW,
            parked: true,
            ending,
            other_hit: ending == Ending::Publish,
        })
    };
    let count =
        |seen: &HerdSeen, outcome: &str| seen.ends.iter().filter(|end| end.0 == outcome).count();
    let woken = run(Ending::Publish);
    assert_eq!((woken.started, woken.parked), ((14, 0), 14));
    assert_eq!(count(&woken, "Complete"), 7, "{woken:?}");
    assert_eq!(count(&woken, "Pressure(ObjectPressure)"), 7, "{woken:?}");
    assert_eq!(woken.exact, 7, "each completed GET read the fill's object");
    assert!(
        woken.ends.iter().all(|end| end.1 <= 20),
        "every follower ended within 20 turns of the last fragment: {woken:?}"
    );
    assert_eq!(
        woken.other.0,
        Some(2),
        "the other peer's hit starts beside the wake"
    );
    assert_eq!(woken.live_after, 0);
    let cancelled = run(Ending::Cancel);
    assert_eq!(count(&cancelled, "Missing"), 14, "{cancelled:?}");
    assert!(cancelled.ends.iter().all(|end| end.1 <= 8), "{cancelled:?}");
    let expired = run(Ending::Deadline);
    assert_eq!(count(&expired, "Failed(TimedOut)"), 14, "{expired:?}");
    assert_eq!((cancelled.live_after, expired.live_after), (0, 0));
}

/// The lengths of an object of three extents on [`fragmentable_storage`]: its metadata and its body.
const THREE_EXTENTS: (u32, u32) = (2 * 253_952, 1);

#[derive(Debug, Clone, PartialEq, Eq)]
struct RunWaited {
    /// The first upload's outcome with the turns from its start.
    first: (String, u64),
    /// Placing PUTs the owner held waiting for a run at that turn.
    waiting_then: u32,
    /// A second upload of the same key, started the turn after the first ended: its outcome with the turns
    /// from the first upload's start.
    again: Option<(String, u64)>,
    /// Turns from the first upload's start until the owner held no request record.
    owner_released: Option<u64>,
    /// The owner's PUTs published, timed out and failed any other way.
    ends: (u64, u64, u64),
}

/// Client 0 uploads an object of three extents, waiting `wait_us`, on a volume whose free runs hold no
/// extent of it. With `unpin_after`, three pins return that many turns later and runs form.
fn run_wait(attempts: u32, wait_us: u64, unpin_after: Option<u64>) -> RunWaited {
    let mut seen = None;
    let client = ClientConfig {
        upload: UploadConfig {
            attempts,
            ..client_config(0).upload
        },
        ..client_config(0)
    };
    let settings = (OWNER, true);
    let storage = fragmentable_storage();
    scene_built(
        storage,
        settings,
        client,
        SOURCES,
        &PRINCIPALS,
        None,
        |mut scene| {
            let mut pins = pin_holes(scene.storage, 8);
            let (metadata, body) = THREE_EXTENTS;
            let object = payload((metadata + body) as usize, 77);
            let count = object.len().div_ceil(FRAGMENT) as u32;
            let start = |scene: &mut Scene<'_, '_>| {
                let now = scene.turn * 100;
                scene.clients[0]
                    .put(key(10), CacheVersion(0), now, wait_us)
                    .map_err(|refused| format!("refused at the client {refused:?}"))
            };
            let mut live = start(&mut scene).ok();
            let (mut first, mut again, mut waiting_then) = (None, None, 0);
            let (mut prepared, mut next, mut owner_released) = (false, 0u32, None);
            let cap = wait_us / 100 + 600;
            for elapsed in 1..=cap {
                if unpin_after == Some(elapsed) {
                    for pin in pins.drain(..3) {
                        pin.cancel().unwrap();
                    }
                }
                if let Some(id) = live {
                    if !prepared {
                        prepared = scene.clients[0].prepare(id, metadata, body, 60_000).is_ok();
                    }
                    while prepared
                        && next < count
                        && scene.clients[0]
                            .supply(id, next, piece(&object, next))
                            .is_ok()
                    {
                        next += 1;
                    }
                }
                turn(&mut scene);
                if owner_released.is_none() && elapsed > 10 && scene.live() == 0 {
                    owner_released = Some(elapsed);
                }
                let Some(id) = live else { continue };
                let Some(outcome) = scene.clients[0].put_outcome(id) else {
                    continue;
                };
                let end = (format!("{outcome:?}"), elapsed);
                let _ = scene.clients[0].abandon(id);
                let _ = scene.clients[0].retire(id);
                (live, prepared, next) = (None, false, 0);
                if first.is_none() {
                    first = Some(end);
                    waiting_then = scene.owner.put_report().run_waiters;
                    match start(&mut scene) {
                        Ok(id) => live = Some(id),
                        Err(refused) => again = Some((refused, elapsed)),
                    }
                } else {
                    again = Some(end);
                }
            }
            let put = scene.owner.put_report();
            drop(pins);
            seen = Some(RunWaited {
                first: first.unwrap_or_else(|| ("undecided".to_string(), cap)),
                waiting_then,
                again,
                owner_released,
                ends: (put.published, put.failed_timed_out, put.failed_other),
            });
        },
    );
    seen.expect("the scene ran")
}

#[test]
fn outside_herd_uploads_wait_for_a_run() {
    if !printing() {
        return;
    }
    for attempts in [20, 100, 2_000] {
        for (wait_us, unpin_after) in [
            (2_000_000, None),
            (2_000_000, Some(300)),
            (2_000_000, Some(1_000)),
            (2_000_000, Some(5_000)),
            (30_000_000, None),
        ] {
            let seen = run_wait(attempts, wait_us, unpin_after);
            println!(
                "runwait attempts={attempts} wait_us={wait_us} unpin_after={unpin_after:?} | {seen:?}"
            );
        }
    }
}

/// One turn in which the device completes no command: client 0's poll, then the links and the owner.
fn stalled_turn(scene: &mut Scene<'_, '_>) {
    let now = scene.turn * 100;
    let _ = scene.clients[0].poll(now);
    scene.polls(1);
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Orphaned {
    /// The first upload's outcome with the turns from its start.
    first: (String, u64),
    /// The uploads of two fragments that did not publish, and how the first of them ended.
    refused: u32,
    first_refusal: Option<String>,
    /// Turns from the first upload's start to the end of the upload that published.
    published_after: Option<u64>,
    /// Turns from the first upload's start until the owner held no request record.
    owner_released: Option<u64>,
}

/// What the first upload meets at the owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Silence {
    /// The volume's free runs hold no extent of an object of three extents.
    NoRun,
    /// The device completes no command for this many turns from the upload's start.
    Stall(u64),
}

/// Client 0 starts an upload that waits `wait_us` under `silence`. Behind its end the client starts an upload
/// of two fragments under another key each 100 turns until one publishes.
fn orphan(silence: Silence, wait_us: u64) -> Orphaned {
    let mut seen = None;
    let settings = (OWNER, true);
    let storage = match silence {
        Silence::NoRun => fragmentable_storage(),
        Silence::Stall(_) => storage(8),
    };
    scene_built(
        storage,
        settings,
        client_config(0),
        SOURCES,
        &PRINCIPALS,
        None,
        |mut scene| {
            let pins = match silence {
                Silence::NoRun => pin_holes(scene.storage, 8),
                Silence::Stall(_) => Vec::new(),
            };
            let (metadata, body) = match silence {
                Silence::NoRun => THREE_EXTENTS,
                Silence::Stall(_) => (0, 2 * FRAGMENT as u32),
            };
            let large = payload((metadata + body) as usize, 77);
            let small = payload(2 * FRAGMENT, 79);
            let now = scene.turn * 100;
            let id = scene.clients[0]
                .put(key(10), CacheVersion(0), now, wait_us)
                .expect("the upload starts");
            let mut live = Some((id, false));
            let (mut first, mut refused, mut first_refusal) = (None, 0u32, None);
            let (mut published_after, mut owner_released, mut tries) = (None, None, 0u32);
            let cap = wait_us / 100 + 1_000;
            for elapsed in 1..=cap {
                if published_after.is_some() && owner_released.is_some() {
                    break;
                }
                if live.is_none() && published_after.is_none() && elapsed % 100 == 0 {
                    let now = scene.turn * 100;
                    tries += 1;
                    let name = 20 + (tries % 200) as u8;
                    if let Ok(id) = scene.clients[0].put(key(name), CacheVersion(0), now, 100_000) {
                        live = Some((id, false));
                    } else {
                        refused += 1;
                        first_refusal.get_or_insert("refused at the client".to_string());
                    }
                }
                if let Some((id, prepared)) = &mut live {
                    let (object, lengths) = match first {
                        None => (&large, (metadata, body)),
                        Some(_) => (&small, (0, small.len() as u32)),
                    };
                    if !*prepared {
                        *prepared = scene.clients[0]
                            .prepare(*id, lengths.0, lengths.1, 60_000)
                            .is_ok();
                    }
                    if *prepared {
                        for index in 0..object.len().div_ceil(FRAGMENT).min(WINDOW) as u32 {
                            let _ = scene.clients[0].supply(*id, index, piece(object, index));
                        }
                    }
                }
                match silence {
                    Silence::Stall(turns) if elapsed <= turns => stalled_turn(&mut scene),
                    _ => turn(&mut scene),
                }
                if owner_released.is_none() && first.is_some() && scene.live() == 0 {
                    owner_released = Some(elapsed);
                }
                let Some((id, _)) = live else { continue };
                let Some(outcome) = scene.clients[0].put_outcome(id) else {
                    continue;
                };
                let _ = scene.clients[0].abandon(id);
                let _ = scene.clients[0].retire(id);
                live = None;
                if first.is_none() {
                    first = Some((format!("{outcome:?}"), elapsed));
                } else if outcome == UploadOutcome::Published {
                    published_after = Some(elapsed);
                } else {
                    refused += 1;
                    first_refusal.get_or_insert(format!("{outcome:?}"));
                }
            }
            drop(pins);
            seen = Some(Orphaned {
                first: first.unwrap_or_else(|| ("undecided".to_string(), cap)),
                refused,
                first_refusal,
                published_after,
                owner_released,
            });
        },
    );
    seen.expect("the scene ran")
}

#[test]
fn outside_herd_orphans_hold_the_peers_put_share() {
    if !printing() {
        return;
    }
    let rows = [
        (Silence::NoRun, 2_000_000),
        (Silence::NoRun, 30_000_000),
        (Silence::Stall(0), 2_000_000),
        (Silence::Stall(300), 2_000_000),
        (Silence::Stall(600), 2_000_000),
        (Silence::Stall(700), 2_000_000),
        (Silence::Stall(700), 30_000_000),
        (Silence::Stall(3_000), 30_000_000),
    ];
    for (silence, wait_us) in rows {
        let seen = orphan(silence, wait_us);
        println!("orphan silence={silence:?} wait_us={wait_us} | {seen:?}");
    }
}

#[test]
fn an_upload_waiting_for_a_run_ends_at_the_clients_resends_and_the_owner_keeps_its_share() {
    let seen = orphan(Silence::NoRun, 2_000_000);
    assert_eq!(seen.first, ("Unknown".to_string(), 633));
    assert_eq!(
        seen.first_refusal.as_deref(),
        Some("Failed(RequestPressure)")
    );
    assert!(seen.refused >= 190, "{seen:?}");
    assert_eq!(
        seen.owner_released,
        Some(20_001),
        "the owner held the waiting PUT to its BEGIN's wait"
    );
    assert!(
        seen.published_after.is_some_and(|turn| turn > 20_001),
        "{seen:?}"
    );
    let early = run_wait(20, 2_000_000, Some(300));
    assert_eq!(early.first.0, "Published", "{early:?}");
    let late = run_wait(20, 2_000_000, Some(1_000));
    assert_eq!(late.first, ("Unknown".to_string(), 633));
    assert_eq!(
        (late.waiting_then, late.ends),
        (1, (0, 1, 0)),
        "the runs formed for a PUT whose client had ended it: {late:?}"
    );
    let patient = run_wait(100, 2_000_000, Some(1_000));
    assert_eq!(patient.first.0, "Published", "{patient:?}");
}

#[test]
fn an_upload_through_a_device_stall_keeps_its_client() {
    let seen = orphan(Silence::Stall(700), 2_000_000);
    assert_eq!(seen.first, ("Published".to_string(), 702));
    assert_eq!((seen.refused, seen.owner_released), (0, Some(703)));
}

/// Client 0's GET of the resident object, waiting `wait_us`, while the device completes no command for the
/// first `stall` turns. Returns the GET's outcome with the turns from its start, and the turns until the
/// owner held no request record.
fn stalled_hit(stall: u64, wait_us: u64) -> ((String, u64), Option<u64>) {
    let mut seen = None;
    let settings = (OWNER, true);
    scene_built(
        storage(8),
        settings,
        client_config(0),
        SOURCES,
        &PRINCIPALS,
        None,
        |mut scene| {
            let now = scene.turn * 100;
            let id = scene.clients[0]
                .get(key(RESIDENT), 0, 1 << 20, now, wait_us)
                .expect("the GET starts");
            let (mut end, mut released) = (None, None);
            for elapsed in 1..=stall + 600 {
                if elapsed <= stall {
                    stalled_turn(&mut scene);
                } else {
                    turn(&mut scene);
                }
                while scene.clients[0].take(id).is_some() {}
                if end.is_none()
                    && let Some(outcome) = scene.clients[0].outcome(id)
                {
                    end = Some((format!("{outcome:?}"), elapsed));
                }
                if released.is_none() && elapsed > 2 && scene.live() == 0 {
                    released = Some(elapsed);
                }
            }
            let end = end.unwrap_or_else(|| ("undecided".to_string(), stall + 600));
            seen = Some((end, released));
        },
    );
    seen.expect("the scene ran")
}

#[test]
fn outside_herd_hits_through_a_device_stall() {
    if !printing() {
        return;
    }
    for stall in [0, 300, 3_000, 6_800, 7_000, 10_000] {
        for wait_us in [5_000_000, 30_000_000] {
            let (end, released) = stalled_hit(stall, wait_us);
            println!(
                "stallhit stall={stall} wait_us={wait_us} | end={end:?} owner_released={released:?}"
            );
        }
    }
}

#[test]
fn a_hit_through_a_device_stall_past_the_clients_resends_ends_at_the_resends() {
    let (end, released) = stalled_hit(7_000, 30_000_000);
    assert_eq!(end, ("Failed(OwnerUnavailable)".to_string(), 6_931));
    assert_eq!(
        released,
        Some(7_001),
        "the owner's read ends with the device's first completion"
    );
    let (end, _) = stalled_hit(6_800, 30_000_000);
    assert_eq!(end, ("Complete".to_string(), 6_803));
}
