//! Peer 1 holds GETs open while client 0 uploads through the production client. The owner refuses uploads when
//! open GETs exhaust the allowance.

use crate::sim::round::Actor;
use crate::storage::owner_fixture::{
    BODY_CAP, Shape, TestPlatform, set_clock, storage, storage_allowing,
};
use crate::storage::{CacheVersion, Storage, WorkBudget};

use super::adapters::FRAGMENT;
use super::fetch::Outcome;
use super::frame::{Header, Kind, Status};
use super::owner::OwnerConfig;
use super::owner_tests::{OWNER, PRINCIPALS, client_config, key, payload};
use super::put_tests::{SOURCES, Scene, request, scene_built};
use super::requests::RequestId;
use super::serve::ServeConfig;
use super::upload::{PrepareRefused, UploadOutcome};

fn printing() -> bool {
    std::env::var_os("OUTSIDE_FLOOD").is_some()
}

const READER: usize = 1;
const HOT: u8 = 5;
const PROBE: u8 = 60;
/// Turns between one probe's end and the next probe's start.
const PROBE_GAP: u64 = 20;

fn turn(scene: &mut Scene<'_, '_>, both: bool) {
    scene.turn_with(&mut [(Actor::Client(0), &mut |clients, _, now| {
        let _ = clients[0].poll(now);
        if both {
            let _ = clients[1].poll(now);
        }
    })]);
}

fn piece(object: &[u8], index: u32) -> &[u8] {
    let start = index as usize * FRAGMENT;
    &object[start..object.len().min(start + FRAGMENT)]
}

/// Client 0's upload in progress.
struct Upload {
    id: RequestId,
    object: Vec<u8>,
    ttl_ms: u32,
    prepared: bool,
}

fn begin_upload(
    scene: &mut Scene<'_, '_>,
    name: u8,
    object: Vec<u8>,
    ttl_ms: u32,
) -> Result<Upload, String> {
    let now = scene.turn * 100;
    scene.clients[0]
        .put(key(name), CacheVersion(0), now, 1_000_000)
        .map(|id| Upload {
            id,
            object,
            ttl_ms,
            prepared: false,
        })
        .map_err(|refused| format!("client:{refused:?}"))
}

/// `advance_upload` returns `None` while work remains, `Some(Ok(()))` for `Published`, and `Some(Err(...))` for
/// other outcomes or a `prepare` refusal other than `Phase`.
fn advance_upload(scene: &mut Scene<'_, '_>, upload: &mut Upload) -> Option<Result<(), String>> {
    let client = &mut scene.clients[0];
    if let Some(outcome) = client.put_outcome(upload.id) {
        let _ = client.abandon(upload.id);
        let _ = client.retire(upload.id);
        return Some(match outcome {
            UploadOutcome::Published => Ok(()),
            other => Err(format!("{other:?}")),
        });
    }
    if !upload.prepared {
        match client.prepare(upload.id, 0, upload.object.len() as u32, upload.ttl_ms) {
            Ok(()) => upload.prepared = true,
            Err(PrepareRefused::Phase) => {}
            Err(other) => return Some(Err(format!("prepare:{other:?}"))),
        }
    }
    if upload.prepared {
        for index in 0..upload.object.len().div_ceil(FRAGMENT) as u32 {
            let _ = client.supply(upload.id, index, piece(&upload.object, index));
        }
    }
    None
}

fn upload(
    scene: &mut Scene<'_, '_>,
    name: u8,
    object: Vec<u8>,
    ttl_ms: u32,
    both: bool,
) -> Result<(), String> {
    let mut live = begin_upload(scene, name, object, ttl_ms)?;
    for _ in 0..4_000 {
        turn(scene, both);
        if let Some(end) = advance_upload(scene, &mut live) {
            return end;
        }
    }
    Err("no outcome in 4000 turns".to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Removal {
    None,
    Invalidate,
    Refill,
    Expiry,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reader {
    Absent,
    Silent,
    Trickle { every: u64, hold: u32 },
    Prompt,
    Full,
    Stalled,
}

struct Open {
    at: u64,
    name: u8,
    start: Option<Header>,
    held_mask: u64,
    base: u32,
    acked: bool,
    acked_at: u64,
    end: Option<(u64, String)>,
}

struct Peer {
    reader: Reader,
    opens: Vec<Open>,
    stalled: Vec<(RequestId, Option<(u64, String)>)>,
    frames: u64,
}

impl Peer {
    fn new(reader: Reader) -> Self {
        Self {
            reader,
            opens: Vec::new(),
            stalled: Vec::new(),
            frames: 0,
        }
    }

    fn both(&self) -> bool {
        self.reader == Reader::Stalled
    }

    fn get(
        &mut self,
        scene: &mut Scene<'_, '_>,
        at: u64,
        name: u8,
        wait_ms: u32,
    ) -> Result<(), String> {
        match self.reader {
            Reader::Absent => {}
            Reader::Stalled => {
                let now = scene.turn * 100;
                let id = scene.clients[READER]
                    .get(key(name), 0, 1 << 20, now, u64::from(wait_ms) * 1_000)
                    .map_err(|refused| format!("reader:{refused:?}"))?;
                self.stalled.push((id, None));
            }
            Reader::Silent | Reader::Trickle { .. } | Reader::Prompt | Reader::Full => {
                let mut get = scene.get(READER, at, name);
                get.remaining_ms = wait_ms;
                scene.inject(READER, &get);
                self.frames += 1;
                self.opens.push(Open {
                    at,
                    name,
                    start: None,
                    held_mask: 0,
                    base: 0,
                    acked: false,
                    acked_at: 0,
                    end: None,
                });
            }
        }
        Ok(())
    }

    fn ack(scene: &mut Scene<'_, '_>, open: &Open, base: u32, grant: u32) {
        let session = scene.get(READER, open.at, open.name);
        let start = open.start.expect("a START arrived");
        let ack = Header {
            sequence: session.sequence,
            principal: session.principal,
            key_epoch: session.key_epoch,
            owner_nonce: session.owner_nonce,
            client_nonce: session.client_nonce,
            epoch: session.epoch,
            allocation: start.allocation,
            total: start.total,
            metadata_len: start.metadata_len,
            body_len: start.body_len,
            count: start.count,
            index: base,
            grant,
            ..super::serve::header(Kind::Ack, open.at, key(open.name))
        };
        scene.inject(READER, &ack);
    }

    fn cancel(&mut self, scene: &mut Scene<'_, '_>) {
        for (id, _) in &self.stalled {
            scene.clients[READER].cancel(*id);
        }
        for open in self.opens.iter().filter(|open| open.end.is_none()) {
            let session = scene.get(READER, open.at, open.name);
            let cancel = Header {
                sequence: session.sequence,
                status: Status::Cancelled as u16,
                principal: session.principal,
                key_epoch: session.key_epoch,
                owner_nonce: session.owner_nonce,
                client_nonce: session.client_nonce,
                epoch: session.epoch,
                ..super::serve::header(Kind::Cancel, open.at, key(open.name))
            };
            scene.inject(READER, &cancel);
            self.frames += 1;
        }
    }

    fn after_turn(&mut self, scene: &mut Scene<'_, '_>) {
        let turn = scene.turn;
        if self.reader == Reader::Stalled {
            for (id, end) in &mut self.stalled {
                if end.is_none()
                    && let Some(outcome) = scene.clients[READER].outcome(*id)
                {
                    *end = Some((turn, format!("{outcome:?}")));
                }
            }
            return;
        }
        for header in scene.sent(READER) {
            let Some(open) = self.opens.iter_mut().find(|open| open.at == header.request) else {
                continue;
            };
            match header.kind {
                Kind::Start => open.start = Some(header),
                Kind::Data => open.held_mask |= 1 << header.index,
                Kind::Complete if open.end.is_none() => {
                    open.end = Some((turn, "Complete".to_string()));
                }
                Kind::Error if open.end.is_none() => {
                    let status = Status::from_wire(header.status);
                    open.end = Some((turn, format!("Error({status:?})")));
                }
                _ => {}
            }
        }
        for at in 0..self.opens.len() {
            let open = &self.opens[at];
            if open.end.is_some() || open.start.is_none() {
                continue;
            }
            let contiguous = (!open.held_mask).trailing_zeros();
            let next = match self.reader {
                Reader::Trickle { every, hold } => {
                    let due = !open.acked || turn >= open.acked_at + every;
                    let step = u32::from(open.acked);
                    let base = (open.base + step).min(hold).min(contiguous);
                    (due && (!open.acked || base > open.base)).then_some((base, base + 4))
                }
                Reader::Prompt => {
                    (!open.acked || contiguous > open.base).then_some((contiguous, contiguous + 4))
                }
                Reader::Full => (!open.acked || contiguous > open.base).then_some((contiguous, 4)),
                Reader::Absent | Reader::Silent | Reader::Stalled => None,
            };
            if let Some((base, grant)) = next {
                Self::ack(scene, open, base, grant);
                self.frames += 1;
                let open = &mut self.opens[at];
                (open.base, open.acked, open.acked_at) = (base, true, turn);
            }
        }
    }

    fn ends(&self) -> Vec<Option<(u64, String)>> {
        let scripted = self.opens.iter().map(|open| open.end.clone());
        let stalled = self.stalled.iter().map(|(_, end)| end.clone());
        scripted.chain(stalled).collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Pool {
    units: usize,
    slots: usize,
    body_cap: usize,
    allowance: u64,
    read_ahead: u8,
    object_rights: usize,
    request_slots: u32,
    peer_requests: u32,
}

const FIXTURE_POOL: Pool = Pool {
    units: 128,
    slots: 8,
    body_cap: BODY_CAP as usize,
    allowance: 1,
    read_ahead: 0,
    object_rights: 8,
    request_slots: OWNER.request_slots,
    peer_requests: OWNER.peer_requests,
};

#[derive(Debug, Clone, Copy)]
struct Row {
    pool: Pool,
    removal: Removal,
    reader: Reader,
    objects: u8,
    len: usize,
    wait_ms: u32,
    cap: u64,
    retry_us: u64,
    attempts: u32,
    max_wait_us: u64,
    cancel_after: Option<u64>,
}

const FIXTURE_ROW: Row = Row {
    pool: FIXTURE_POOL,
    removal: Removal::Invalidate,
    reader: Reader::Silent,
    objects: 1,
    len: BODY_CAP as usize,
    wait_ms: 30_000,
    cap: 12_000,
    retry_us: OWNER.serve.retry_us,
    attempts: OWNER.serve.attempts,
    max_wait_us: OWNER.serve.max_wait_us,
    cancel_after: None,
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Seen {
    /// Each completed GET records `(turns since the GETs started, outcome)`.
    ends: Vec<Option<(u64, String)>>,
    charge_and_allowance: (u64, u64),
    charged_turns: Option<u64>,
    retired_turns: Option<u64>,
    hit_during: String,
    probes: u32,
    refused_pressure: u32,
    other: Vec<String>,
    published: u32,
    first_published_turns: Option<u64>,
    reader_frames: u64,
    free_before_and_after: (u64, u64),
    live_after: u32,
}

fn owner_of(row: Row) -> OwnerConfig {
    OwnerConfig {
        serve: ServeConfig {
            retry_us: row.retry_us,
            attempts: row.attempts,
            max_wait_us: row.max_wait_us,
            ..OWNER.serve
        },
        request_slots: row.pool.request_slots,
        peer_requests: row.pool.peer_requests,
        ..OWNER
    }
}

fn storage_of(row: Row) -> Storage<TestPlatform> {
    let pool = row.pool;
    if pool == FIXTURE_POOL {
        return storage(8);
    }
    let shape = Shape {
        units: pool.units,
        slots: pool.slots,
    };
    storage_allowing(
        shape,
        pool.request_slots,
        pool.body_cap,
        pool.read_ahead,
        pool.allowance,
        pool.object_rights,
    )
}

fn retired(scene: &Scene<'_, '_>) -> (u64, u64) {
    let domain = scene
        .storage
        .domain_report()
        .expect("a storage with watermarks");
    (domain.retired_units, domain.retired_limit)
}

fn free(scene: &Scene<'_, '_>) -> u64 {
    scene
        .storage
        .domain_report()
        .expect("a storage with watermarks")
        .free_units
}

fn slow(row: Row) -> Seen {
    let mut seen = Seen::default();
    scene_built(
        storage_of(row),
        (owner_of(row), true),
        client_config(0),
        SOURCES,
        &PRINCIPALS,
        None,
        |mut scene| {
            let mut peer = Peer::new(row.reader);
            let both = peer.both();
            let ttl_ms = if row.removal == Removal::Expiry {
                1_000
            } else {
                60_000
            };
            for object in 0..row.objects {
                let bytes = payload(row.len, 31 + u64::from(object));
                upload(&mut scene, HOT + object, bytes, ttl_ms, both)
                    .expect("a hot object published");
            }
            seen.free_before_and_after.0 = free(&scene);
            let opened = scene.turn;
            for object in 0..row.objects {
                let at = request(u16::from(object), 1);
                let opened = peer.get(&mut scene, at, HOT + object, row.wait_ms);
                seen.other.extend(opened.err());
            }
            for _ in 0..12 {
                turn(&mut scene, both);
                peer.after_turn(&mut scene);
            }
            match row.removal {
                Removal::None => {}
                Removal::Invalidate => {
                    for object in 0..row.objects {
                        let mut budget = WorkBudget::new(1 << 12);
                        scene
                            .owner
                            .invalidate(&key(HOT + object), 4, &mut budget)
                            .expect("the INVALIDATE removed");
                    }
                }
                Removal::Refill => {
                    for object in 0..row.objects {
                        let bytes = payload(row.len, 131 + u64::from(object));
                        let mut live = begin_upload(&mut scene, HOT + object, bytes, ttl_ms)
                            .expect("a refill began");
                        let end = loop {
                            turn(&mut scene, both);
                            peer.after_turn(&mut scene);
                            if let Some(end) = advance_upload(&mut scene, &mut live) {
                                break end;
                            }
                        };
                        end.expect("the refill published");
                    }
                }
                Removal::Expiry => set_clock(scene.storage, &[Some(5_000_000_000)]),
            }
            let removed = scene.turn;
            let mut live: Option<Upload> = None;
            let mut next_probe = 0;
            for elapsed in 0..row.cap {
                if live.is_none() && elapsed >= next_probe && seen.published < 3 {
                    let bytes = payload(FRAGMENT, 71 + u64::from(seen.probes));
                    seen.probes += 1;
                    match begin_upload(&mut scene, PROBE + seen.published as u8, bytes, 60_000) {
                        Ok(upload) => live = Some(upload),
                        Err(refused) => seen.other.push(refused),
                    }
                }
                turn(&mut scene, both);
                peer.after_turn(&mut scene);
                if elapsed == 0 {
                    seen.charge_and_allowance = retired(&scene);
                }
                if row.cancel_after == Some(elapsed) {
                    peer.cancel(&mut scene);
                }
                if elapsed == 60 {
                    let (outcome, bytes) = scene.read(0, 1, 0);
                    seen.hit_during = format!("{outcome:?}:{}", bytes.len());
                    peer.after_turn(&mut scene);
                }
                if let Some(upload) = &mut live
                    && let Some(end) = advance_upload(&mut scene, upload)
                {
                    live = None;
                    next_probe = elapsed + PROBE_GAP;
                    match end {
                        Ok(()) => {
                            seen.published += 1;
                            seen.first_published_turns
                                .get_or_insert(scene.turn - removed);
                        }
                        Err(end) if end == "Failed(StoragePressure)" => seen.refused_pressure += 1,
                        Err(end) => seen.other.push(end),
                    }
                }
                let (units, limit) = retired(&scene);
                if seen.charged_turns.is_none() && units < limit {
                    seen.charged_turns = Some(scene.turn - removed);
                }
                if seen.retired_turns.is_none() && units == 0 {
                    seen.retired_turns = Some(scene.turn - removed);
                }
                let ended = peer.ends().iter().all(Option::is_some);
                if ended && seen.retired_turns.is_some() && seen.published >= 3 && live.is_none() {
                    break;
                }
            }
            seen.ends = peer
                .ends()
                .into_iter()
                .map(|end| end.map(|(at, name)| (at - opened, name)))
                .collect();
            seen.reader_frames = peer.frames;
            seen.free_before_and_after.1 = free(&scene);
            peer.cancel(&mut scene);
            for _ in 0..64 {
                turn(&mut scene, both);
                peer.after_turn(&mut scene);
            }
            seen.live_after = scene.live();
        },
    );
    seen.other.sort();
    seen.other.dedup();
    seen
}

fn slow_row(label: &str, row: Row) -> Seen {
    let seen = slow(row);
    if printing() {
        println!("slow {label} {row:?} | {seen:?}");
    }
    seen
}

#[test]
fn outside_slow_fills_beside_one_open_get() {
    if !printing() {
        return;
    }
    for removal in [
        Removal::Invalidate,
        Removal::Refill,
        Removal::Expiry,
        Removal::None,
    ] {
        for reader in [
            Reader::Absent,
            Reader::Silent,
            Reader::Prompt,
            Reader::Stalled,
            Reader::Trickle {
                every: 7_000,
                hold: 1,
            },
        ] {
            slow_row(
                "fixture",
                Row {
                    removal,
                    reader,
                    ..FIXTURE_ROW
                },
            );
        }
    }
}

const LONG: usize = 15 * 16_384;

const LONG_POOL: Pool = Pool {
    units: 512,
    slots: 16,
    body_cap: LONG,
    allowance: 1,
    read_ahead: 0,
    object_rights: 8,
    request_slots: OWNER.request_slots,
    peer_requests: OWNER.peer_requests,
};

#[test]
fn outside_slow_how_long_one_get_stays_open() {
    if !printing() {
        return;
    }
    let base = Row {
        cap: 320_000,
        ..FIXTURE_ROW
    };
    for wait_ms in [1_000, 30_000] {
        for reader in [
            Reader::Silent,
            Reader::Trickle {
                every: 7_000,
                hold: 1,
            },
            Reader::Trickle {
                every: 7_000,
                hold: 2,
            },
            Reader::Stalled,
        ] {
            slow_row(
                "short",
                Row {
                    reader,
                    wait_ms,
                    ..base
                },
            );
        }
    }
    let long = Row {
        pool: LONG_POOL,
        len: LONG,
        ..base
    };
    for reader in [
        Reader::Absent,
        Reader::Prompt,
        Reader::Silent,
        Reader::Stalled,
        Reader::Trickle {
            every: 7_000,
            hold: 24,
        },
        Reader::Trickle {
            every: 7_000,
            hold: 25,
        },
        Reader::Trickle {
            every: 7_000,
            hold: 26,
        },
        Reader::Trickle {
            every: 7_000,
            hold: 30,
        },
    ] {
        slow_row("long", Row { reader, ..long });
    }
    for reader in [Reader::Full, Reader::Stalled] {
        for wait_ms in [1_000, 5_000, 30_000] {
            slow_row(
                "wait",
                Row {
                    reader,
                    wait_ms,
                    ..long
                },
            );
        }
        for removal in [Removal::Refill, Removal::Expiry, Removal::None] {
            slow_row(
                "removal",
                Row {
                    reader,
                    removal,
                    ..long
                },
            );
        }
        let cancel_after = Some(2_000);
        slow_row(
            "cancel",
            Row {
                reader,
                cancel_after,
                ..long
            },
        );
        for max_wait_us in [500_000, 5_000_000] {
            slow_row(
                "max_wait",
                Row {
                    reader,
                    max_wait_us,
                    ..long
                },
            );
        }
    }
    for (retry_us, attempts) in [(2_000, 10), (10_000, 8), (50_000, 4), (200_000, 50)] {
        let timing = Row {
            retry_us,
            attempts,
            ..long
        };
        for reader in [Reader::Silent, Reader::Full] {
            slow_row("retries", Row { reader, ..timing });
        }
    }
}

#[test]
fn outside_slow_which_lengths_hold_the_charge() {
    if !printing() {
        return;
    }
    let long = Row {
        pool: LONG_POOL,
        wait_ms: 1_000,
        cap: 12_000,
        ..FIXTURE_ROW
    };
    for read_ahead in [0, 1] {
        let pool = Pool {
            read_ahead,
            ..LONG_POOL
        };
        for reader in [Reader::Full, Reader::Stalled] {
            for fragments in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 16, 30] {
                let len = fragments * FRAGMENT;
                slow_row(
                    "length",
                    Row {
                        pool,
                        reader,
                        len,
                        ..long
                    },
                );
            }
        }
    }
}

const WIDE_POOL: Pool = Pool {
    units: 1_000,
    slots: 16,
    request_slots: 8,
    peer_requests: 4,
    ..LONG_POOL
};

#[test]
fn outside_slow_gets_against_a_wider_allowance() {
    if !printing() {
        return;
    }
    let wide = Row {
        len: LONG,
        wait_ms: 1_000,
        cap: 12_000,
        ..FIXTURE_ROW
    };
    for allowance in [1, 2, 4] {
        let pool = Pool {
            allowance,
            ..WIDE_POOL
        };
        for reader in [Reader::Full, Reader::Stalled, Reader::Absent] {
            for objects in [1, 2, 3, 4] {
                slow_row(
                    "allowance",
                    Row {
                        pool,
                        reader,
                        objects,
                        ..wide
                    },
                );
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Rights {
    pool: Pool,
    reader: Reader,
    gets: u16,
    wait_ms: u32,
    cap: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct RightsSeen {
    ends: Vec<Option<(u64, String)>>,
    gets: u32,
    refused_object_pressure: u32,
    other: Vec<String>,
    complete: u32,
    first_complete_turns: Option<u64>,
    reader_frames: u64,
    live_after: u32,
}

fn rights(row: Rights) -> RightsSeen {
    let mut seen = RightsSeen::default();
    let shaped = Row {
        pool: row.pool,
        ..FIXTURE_ROW
    };
    scene_built(
        storage_of(shaped),
        (owner_of(shaped), true),
        client_config(0),
        SOURCES,
        &PRINCIPALS,
        None,
        |mut scene| {
            let mut peer = Peer::new(row.reader);
            let both = peer.both();
            upload(&mut scene, HOT, payload(LONG, 31), 60_000, both)
                .expect("the hot object published");
            let opened = scene.turn;
            for slot in 0..row.gets {
                let opened = peer.get(&mut scene, request(slot, 1), HOT, row.wait_ms);
                seen.other.extend(opened.err());
            }
            for _ in 0..12 {
                turn(&mut scene, both);
                peer.after_turn(&mut scene);
            }
            let asked = scene.turn;
            let mut live: Option<RequestId> = None;
            let mut next = 0;
            for elapsed in 0..row.cap {
                if live.is_none() && elapsed >= next && seen.complete < 3 {
                    seen.gets += 1;
                    let now = scene.turn * 100;
                    match scene.clients[0].get(key(HOT), 0, 1 << 20, now, 100_000) {
                        Ok(id) => live = Some(id),
                        Err(refused) => seen.other.push(format!("client:{refused:?}")),
                    }
                }
                turn(&mut scene, both);
                peer.after_turn(&mut scene);
                if let Some(id) = live {
                    while scene.clients[0].take(id).is_some() {}
                    if let Some(outcome) = scene.clients[0].outcome(id) {
                        let _ = scene.clients[0].retire(id);
                        live = None;
                        next = elapsed + PROBE_GAP;
                        match outcome {
                            Outcome::Complete => {
                                seen.complete += 1;
                                seen.first_complete_turns.get_or_insert(scene.turn - asked);
                            }
                            Outcome::Pressure(Status::ObjectPressure) => {
                                seen.refused_object_pressure += 1
                            }
                            other => seen.other.push(format!("{other:?}")),
                        }
                    }
                }
                let ended = peer.ends().iter().all(Option::is_some);
                if ended && seen.complete >= 3 && live.is_none() {
                    break;
                }
            }
            seen.ends = peer
                .ends()
                .into_iter()
                .map(|end| end.map(|(at, name)| (at - opened, name)))
                .collect();
            seen.reader_frames = peer.frames;
            peer.cancel(&mut scene);
            for _ in 0..64 {
                turn(&mut scene, both);
                peer.after_turn(&mut scene);
            }
            seen.live_after = scene.live();
        },
    );
    seen.other.sort();
    seen.other.dedup();
    seen
}

fn rights_row(row: Rights) -> RightsSeen {
    let seen = rights(row);
    if printing() {
        println!("rights {row:?} | {seen:?}");
    }
    seen
}

#[test]
fn outside_slow_gets_of_one_key_against_its_rights() {
    if !printing() {
        return;
    }
    for object_rights in [2, 3, 4] {
        let pool = Pool {
            object_rights,
            request_slots: 8,
            peer_requests: 4,
            ..LONG_POOL
        };
        for reader in [Reader::Full, Reader::Stalled, Reader::Prompt] {
            for gets in 1..=4 {
                rights_row(Rights {
                    pool,
                    reader,
                    gets,
                    wait_ms: 1_000,
                    cap: 12_000,
                });
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Sustained {
    reader: Reader,
    wait_ms: u32,
    turns: u64,
    every: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct SustainedSeen {
    gets: u32,
    refreshes_published_and_refused: (u32, u32),
    uploads_published_and_refused: (u32, u32),
    other: Vec<String>,
    charged_turns: u64,
    reader_frames: u64,
    live_after: u32,
}

fn sustained(row: Sustained) -> SustainedSeen {
    let mut seen = SustainedSeen::default();
    let shaped = Row {
        pool: LONG_POOL,
        ..FIXTURE_ROW
    };
    scene_built(
        storage_of(shaped),
        (owner_of(shaped), true),
        client_config(0),
        SOURCES,
        &PRINCIPALS,
        None,
        |mut scene| {
            let mut peer = Peer::new(row.reader);
            let both = peer.both();
            upload(&mut scene, HOT, payload(LONG, 31), 60_000, both)
                .expect("the hot object published");
            let mut live: Option<(bool, Upload)> = None;
            let (mut started, mut next) = (0u32, 20);
            for elapsed in 0..row.turns {
                if row.reader != Reader::Absent && peer.ends().iter().all(Option::is_some) {
                    for (id, _) in peer.stalled.drain(..) {
                        let _ = scene.clients[READER].retire(id);
                    }
                    seen.gets += 1;
                    let at = request(0, u64::from(seen.gets));
                    let opened = peer.get(&mut scene, at, HOT, row.wait_ms);
                    seen.other.extend(opened.err());
                }
                if live.is_none() && elapsed >= next {
                    let refresh = started % 2 == 0;
                    started += 1;
                    let (name, len) = if refresh {
                        (HOT, LONG)
                    } else {
                        let published = seen.uploads_published_and_refused.0;
                        (PROBE + (published % 120) as u8, FRAGMENT)
                    };
                    let bytes = payload(len, 171 + u64::from(started));
                    match begin_upload(&mut scene, name, bytes, 60_000) {
                        Ok(upload) => live = Some((refresh, upload)),
                        Err(refused) => seen.other.push(refused),
                    }
                }
                turn(&mut scene, both);
                peer.after_turn(&mut scene);
                if let Some((refresh, upload)) = &mut live
                    && let Some(end) = advance_upload(&mut scene, upload)
                {
                    let counts = if *refresh {
                        &mut seen.refreshes_published_and_refused
                    } else {
                        &mut seen.uploads_published_and_refused
                    };
                    match end {
                        Ok(()) => counts.0 += 1,
                        Err(end) if end == "Failed(StoragePressure)" => counts.1 += 1,
                        Err(end) => seen.other.push(end),
                    }
                    live = None;
                    next = elapsed + row.every;
                }
                let (units, limit) = retired(&scene);
                seen.charged_turns += u64::from(units >= limit);
            }
            seen.reader_frames = peer.frames;
            peer.cancel(&mut scene);
            for _ in 0..600 {
                turn(&mut scene, both);
                peer.after_turn(&mut scene);
                if let Some((_, upload)) = &mut live
                    && advance_upload(&mut scene, upload).is_some()
                {
                    live = None;
                }
            }
            seen.live_after = scene.live();
        },
    );
    seen.other.sort();
    seen.other.dedup();
    seen
}

#[test]
fn outside_slow_gets_across_the_refreshes_of_one_key() {
    if !printing() {
        return;
    }
    let print = |reader, wait_ms, every| {
        let row = Sustained {
            reader,
            wait_ms,
            turns: 50_000,
            every,
        };
        let seen = sustained(row);
        println!("sustained {row:?} | {seen:?}");
    };
    for every in [100, 1_000] {
        for reader in [Reader::Absent, Reader::Prompt] {
            print(reader, 1_000, every);
        }
        for wait_ms in [300, 1_000, 5_000] {
            for reader in [Reader::Silent, Reader::Full, Reader::Stalled] {
                print(reader, wait_ms, every);
            }
        }
    }
}

const SECOND: Row = Row {
    pool: LONG_POOL,
    len: LONG,
    wait_ms: 1_000,
    reader: Reader::Full,
    ..FIXTURE_ROW
};

fn end_of(seen: &Seen, get: usize) -> (u64, &str) {
    let (turns, name) = seen.ends[get].as_ref().expect("the GET ended");
    (*turns, name)
}

#[test]
fn a_silent_get_of_an_invalidated_object_refuses_uploads_until_the_owner_ends_it() {
    let seen = slow(FIXTURE_ROW);
    let (ended, end) = end_of(&seen, 0);
    assert_eq!(end, "Error(Some(TimedOut))", "{seen:?}");
    assert_eq!(seen.charge_and_allowance, (13, 13), "{seen:?}");
    assert_eq!(seen.reader_frames, 1, "{seen:?}");
    assert!(
        seen.refused_pressure >= 300 && seen.other.is_empty(),
        "{seen:?}"
    );
    let published = seen.first_published_turns.expect("an upload published");
    assert!(
        published + 12 > ended,
        "no upload published while the GET stood: {seen:?}"
    );
    assert!(
        published < ended + 40,
        "uploads publish once the GET ended: {seen:?}"
    );
    assert_eq!(seen.hit_during, "Some(Complete):1000", "{seen:?}");
    for control in [
        Row {
            reader: Reader::Absent,
            ..FIXTURE_ROW
        },
        Row {
            removal: Removal::None,
            ..FIXTURE_ROW
        },
        Row {
            reader: Reader::Prompt,
            ..FIXTURE_ROW
        },
    ] {
        let seen = slow(control);
        assert_eq!(
            (seen.refused_pressure, seen.published),
            (0, 3),
            "{control:?} {seen:?}"
        );
        assert_eq!(seen.charge_and_allowance.0, 0, "{control:?} {seen:?}");
    }
}

#[test]
fn a_get_with_a_full_window_holds_a_removed_objects_units_to_its_deadline() {
    let exhausted = slow(Row {
        reader: Reader::Silent,
        ..SECOND
    });
    let silent = end_of(&exhausted, 0).0;
    for (reader, frames) in [(Reader::Full, 4), (Reader::Stalled, 0)] {
        for removal in [Removal::Invalidate, Removal::Refill] {
            let row = Row {
                reader,
                removal,
                ..SECOND
            };
            let seen = slow(row);
            let (ended, end) = end_of(&seen, 0);
            assert!(end.contains("TimedOut"), "{row:?} {seen:?}");
            assert_eq!(
                ended, 10_001,
                "the GET stood to its deadline of one second: {row:?} {seen:?}"
            );
            assert!(
                silent + 2_000 < ended,
                "the retries ended the silent GET earlier: {silent} {seen:?}"
            );
            assert_eq!(seen.charge_and_allowance, (61, 61), "{row:?} {seen:?}");
            let charged = seen.charged_turns.expect("the units returned");
            assert!((9_900..10_040).contains(&charged), "{row:?} {seen:?}");
            assert!(
                seen.refused_pressure >= 400 && seen.other.is_empty(),
                "{row:?} {seen:?}"
            );
            assert_eq!(seen.reader_frames, frames, "{row:?} {seen:?}");
            let published = seen.first_published_turns.expect("an upload published");
            assert!(
                published >= charged && published < charged + 40,
                "{row:?} {seen:?}"
            );
        }
    }
}

#[test]
fn a_cancel_of_the_open_get_returns_the_units() {
    for reader in [Reader::Full, Reader::Stalled] {
        let row = Row {
            reader,
            wait_ms: 30_000,
            cancel_after: Some(2_000),
            ..SECOND
        };
        let seen = slow(row);
        assert_eq!(seen.charge_and_allowance, (61, 61), "{row:?} {seen:?}");
        let charged = seen.charged_turns.expect("the units returned");
        assert!((2_000..2_020).contains(&charged), "{row:?} {seen:?}");
        assert!(
            seen.refused_pressure >= 80 && seen.published == 3,
            "{row:?} {seen:?}"
        );
    }
}

#[test]
fn an_expired_object_under_an_open_get_stays_off_the_retired_charge() {
    for reader in [Reader::Full, Reader::Stalled] {
        let row = Row {
            reader,
            removal: Removal::Expiry,
            ..SECOND
        };
        let seen = slow(row);
        assert_eq!(seen.charge_and_allowance, (0, 61), "{row:?} {seen:?}");
        assert_eq!(
            (seen.refused_pressure, seen.published),
            (0, 3),
            "{row:?} {seen:?}"
        );
        assert_eq!(end_of(&seen, 0).0, 10_001, "{row:?} {seen:?}");
    }
}

#[test]
fn uploads_are_refused_once_the_open_gets_units_reach_the_allowance() {
    let wide = Row {
        cap: 12_000,
        ..SECOND
    };
    for (allowance, objects, refused) in [(2, 1, false), (2, 2, true), (4, 3, false), (4, 4, true)]
    {
        let row = Row {
            pool: Pool {
                allowance,
                ..WIDE_POOL
            },
            objects,
            ..wide
        };
        let seen = slow(row);
        let held = 61 * u64::from(objects);
        assert_eq!(
            seen.charge_and_allowance,
            (held, 61 * allowance),
            "{row:?} {seen:?}"
        );
        let retired = seen.retired_turns.expect("the units returned");
        assert!((9_900..10_040).contains(&retired), "{row:?} {seen:?}");
        if refused {
            assert!(seen.refused_pressure >= 400, "{row:?} {seen:?}");
            assert!(
                seen.first_published_turns >= Some(retired),
                "{row:?} {seen:?}"
            );
        } else {
            assert_eq!(
                (seen.refused_pressure, seen.published),
                (0, 3),
                "{row:?} {seen:?}"
            );
        }
    }
}

#[test]
fn open_gets_holding_every_right_of_a_key_refuse_the_other_peers_gets() {
    let pool = Pool {
        object_rights: 2,
        request_slots: 8,
        peer_requests: 4,
        ..LONG_POOL
    };
    for reader in [Reader::Full, Reader::Stalled] {
        let row = Rights {
            pool,
            reader,
            gets: 2,
            wait_ms: 1_000,
            cap: 12_000,
        };
        let seen = rights(row);
        assert!(
            seen.refused_object_pressure >= 400 && seen.other.is_empty(),
            "{row:?} {seen:?}"
        );
        let complete = seen.first_complete_turns.expect("a GET completed");
        assert!((10_000..10_060).contains(&complete), "{row:?} {seen:?}");
        let below = rights(Rights { gets: 1, ..row });
        assert_eq!(
            (below.refused_object_pressure, below.complete),
            (0, 3),
            "{row:?} {below:?}"
        );
        assert!(below.first_complete_turns < Some(60), "{row:?} {below:?}");
    }
}

#[test]
fn a_reader_alone_keeps_uploads_refused_across_the_refreshes_of_one_key() {
    let row = Sustained {
        reader: Reader::Full,
        wait_ms: 300,
        turns: 12_000,
        every: 100,
    };
    for reader in [Reader::Full, Reader::Stalled] {
        let seen = sustained(Sustained { reader, ..row });
        let (published, refused) = seen.uploads_published_and_refused;
        assert!(
            seen.gets >= 4 && seen.other.is_empty(),
            "{reader:?} {seen:?}"
        );
        assert!(
            refused >= 9 * published && refused >= 40,
            "{reader:?} {seen:?}"
        );
        assert_eq!(
            seen.refreshes_published_and_refused.0, seen.gets,
            "one refresh published under each GET: {reader:?} {seen:?}"
        );
        assert!(seen.charged_turns >= 10_800, "{reader:?} {seen:?}");
    }
    let control = sustained(Sustained {
        reader: Reader::Absent,
        ..row
    });
    let (published, refused) = control.uploads_published_and_refused;
    assert!(published >= 40 && refused == 0, "{control:?}");
    assert_eq!(control.refreshes_published_and_refused.1, 0, "{control:?}");
    assert_eq!(control.charged_turns, 0, "{control:?}");
}
