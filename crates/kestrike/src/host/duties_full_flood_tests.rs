//! A chain of journaled tenures on a full pool. The storage runs under headroom watermarks, and the flood fills a
//! distinct key each time, so each fill past the headroom needs a victim. Each tenure restarts on the preceding
//! tenure's volume. GETs read a set of hot keys through the chain. Each turn, the chain identifies eviction victims
//! by comparing successive eviction queues. A case prints its rows when `OUTSIDE_FLOOD` is set.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::Ordering;

use super::Open;
use super::capture::nanos;
use super::capture_tests::{published, shard_record};
use super::cover_tests::pages;
use super::roll_flood_tests::{From, Shape, absent, flood_duties, printing};
use super::tests::Filling;
use crate::host::recover_tests::{Identity, own_holds};
use crate::host::serve::loop_tests::{TestOwner, staged_restart_made_as};
use crate::host::serve::tests::warm_volume_certified;
use crate::host::{Exit, Rerun};
use crate::net::{Outcome as Fetched, RequestId, SessionState};
use crate::storage::device::sim::Media;
use crate::storage::owner_fixture::{
    TestPlatform, carry_eviction_queue, eviction_queue, set_clock,
};
use crate::storage::store::sim::Shared;
use crate::storage::warm_sim::{object_key, region, storage_changed};
use crate::storage::{CacheVersion, Decision, Storage, VolumeWatermarks, WorkBudget};

#[derive(Debug, Clone, Copy)]
struct Full {
    flood: Shape,
    low_units: u64,
    retired_units: u64,
    /// The chain's first `hot` fills are its hot keys.
    hot: u64,
    /// A GET of the next hot key starts `hit_gap` turns after the last one started, or when that one ends if it
    /// runs longer.
    hit_gap: u64,
    /// The chain stops offering fills once it acknowledged `fills`.
    fills: u64,
    carry: bool,
    stop_fills: u64,
}

impl Full {
    fn new(flood: Shape) -> Self {
        Self {
            flood,
            low_units: 25,
            retired_units: 16,
            hot: 8,
            hit_gap: 4,
            fills: u64::MAX,
            carry: false,
            stop_fills: u64::MAX,
        }
    }
}

thread_local! {
    static MARKS: Cell<Option<VolumeWatermarks>> = const { Cell::new(None) };
}

fn marked() -> Storage<TestPlatform> {
    let marks = MARKS.get();
    storage_changed(|config| config.volume.maintenance = marks)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Who {
    Warm(u8),
    Fresh(u64),
}

fn fresh(serial: u64) -> [u8; 32] {
    let mut key = [0x6b; 32];
    key[..8].copy_from_slice(&serial.to_le_bytes());
    key
}

fn payload(serial: u64, fill: u64) -> Vec<u8> {
    let mut bytes = [0xc3; 44];
    bytes[4..12].copy_from_slice(&serial.to_le_bytes());
    bytes[12..20].copy_from_slice(&fill.to_le_bytes());
    bytes.to_vec()
}

#[derive(Debug, Clone, Default)]
struct Life {
    /// The bytes of the key's last acknowledged fill.
    bytes: Vec<u8>,
    /// The chain's count of acknowledged fills at this key's last fill.
    filled_at: u64,
    /// The chain's count of acknowledged fills when the key last left the queue.
    evicted_at: Option<u64>,
    /// The tenure of the last fill and of the last eviction.
    tenures: (usize, Option<usize>),
    /// Completed GETs of the key since its last fill.
    hits: u64,
    /// Times the key left the queue.
    evictions: u64,
}

struct Chain {
    lives: BTreeMap<u64, Life>,
    names: HashMap<[u8; 32], Who>,
    acked: u64,
    next: u64,
    refills: VecDeque<u64>,
    covers_held: u64,
    hot_gets: (u64, u64),
    carried: Option<Carried>,
}

type Carried = (Vec<([u8; 32], bool)>, Option<[u8; 32]>);

impl Chain {
    fn new() -> Self {
        let names = (1..=4).map(|n| (object_key(n), Who::Warm(n))).collect();
        Self {
            lives: BTreeMap::new(),
            names,
            acked: 0,
            next: 0,
            refills: VecDeque::new(),
            covers_held: 0,
            hot_gets: (0, 0),
            carried: None,
        }
    }

    fn who(&self, key: &[u8; 32]) -> Who {
        *self.names.get(key).expect("a key the chain knows")
    }
}

type Member = (usize, Who, bool);

#[derive(Debug, Default, Clone)]
struct Seen {
    turns: u64,
    opened_at: Option<u64>,
    flood_at: Option<u64>,
    first_ack_at: Option<u64>,
    last_ack_at: Option<u64>,
    due_at: Option<u64>,
    rolling_at: Option<u64>,
    offered: u64,
    acked: u64,
    refused: BTreeMap<String, u64>,
    stalled: (u64, String),
    blocks: u64,
    captures: u64,
    roll_starts: u32,
    exit: Option<Exit>,
    attempts: (u32, u32),
    retired_peak: u64,
    at_allowance: u64,
    free_least: u64,
    hot_hits: u64,
    hot_missing: u64,
    other_gets: BTreeMap<String, u64>,
    covers_offered: u64,
    covers_held: u64,
    covers_acked: u64,
    first: Vec<Member>,
    first_hand: Option<usize>,
    last: Vec<Member>,
    last_hand: Option<usize>,
    victims: Vec<(u64, usize, Who, u64)>,
    evicted_total: u64,
    jumping: u64,
    jumped: u64,
    recent: u64,
}

fn fill_key<'w>(
    owner: &mut TestOwner<'w>,
    storage: &'w Storage<TestPlatform>,
    filling: &mut Filling<'w>,
    (key, bytes): (&[u8; 32], &[u8]),
) -> Option<Result<(), String>> {
    if filling.is_none() {
        let mut budget = WorkBudget::new(1 << 12);
        let attempt = match storage.begin_fill(key, CacheVersion(0), 2, &mut budget) {
            Ok(attempt) => attempt,
            Err(refused) => return Some(Err(format!("begin:{refused:?}"))),
        };
        let admitted = match storage.decide_admission(Some(4), Some(40)) {
            Decision::Admit(admitted) => admitted,
            other => return Some(Err(format!("admission:{other:?}"))),
        };
        let mut budget = WorkBudget::new(1 << 12);
        match attempt.reserve_storage(admitted, Some(4), Some(40), 2, &mut budget) {
            Ok(fill) => *filling = Some((fill, 0)),
            Err(refused) => return Some(Err(format!("reserve:{refused:?}"))),
        }
    }
    let (fill, taken) = filling.as_mut()?;
    if !owner.fill_progress(fill).is_ready() {
        let mut budget = WorkBudget::with_io(0, usize::MAX, usize::MAX);
        if *taken < bytes.len()
            && let Ok(more) = owner.receive_fill(fill, &bytes[*taken..], &mut budget)
        {
            *taken += more;
        }
        return None;
    }
    let (fill, _) = filling.take()?;
    let mut budget = WorkBudget::new(1024);
    let published = owner.publish_fill(fill, u64::MAX, 2, &mut budget);
    Some(
        published
            .map(drop)
            .map_err(|refused| format!("publish:{refused:?}")),
    )
}

fn listed(chain: &Chain, storage: &Storage<TestPlatform>) -> (Vec<Member>, Option<usize>) {
    let (queue, hand) = eviction_queue(storage);
    let members = (queue.iter().rev())
        .map(|(slot, key, visited)| (*slot, chain.who(key), *visited))
        .collect();
    (members, hand)
}

fn tenure(
    volume: (Shared, Media),
    shape: Full,
    at: usize,
    chain: &mut Chain,
) -> Result<((Shared, Media), Seen), String> {
    let identity = Identity::owner();
    MARKS.set(Some(VolumeWatermarks {
        low_units: shape.low_units,
        min_free_slots: 4,
        retired_units: shape.retired_units,
    }));
    staged_restart_made_as(identity, (volume, own_holds()), marked, |mut stage| {
        let attempts = shard_record(&stage.store).attempts;
        super::roll_tests::reset();
        let mut duties = flood_duties(&stage, shape.flood, identity);
        if shape.flood.round_trip > 0 {
            duties.lane.inline_mut().hold();
        }
        let storage = stage.storage;
        let evicted_before = storage.maintain_totals().evicted;
        let chain = RefCell::new(chain);
        let seen = RefCell::new(Seen {
            free_least: u64::MAX,
            ..Seen::default()
        });
        let failure = RefCell::new(None::<String>);
        let ended = Cell::new(false);
        let in_flight = Cell::new(None::<u64>);
        let mut hit: Option<(u64, RequestId, Vec<u8>)> = None;
        let (mut hit_started, mut next_hot) = (0_u64, 0_u64);
        let mut landing: VecDeque<u64> = VecDeque::new();
        let mut filling: Filling<'_> = None;
        let mut target: Option<(u64, Vec<u8>)> = None;
        let mut stalled = 0_u64;
        let mut before: Option<Vec<Member>> = None;
        let mut abandoned: Vec<u64> = Vec::new();
        let mut turn = 0_u64;
        let (served, _) = stage.serve_until(
            |rounds, round, stop| {
                let active = rounds.client.borrow().state() == SessionState::Active;
                let mut guard = chain.borrow_mut();
                let chain: &mut Chain = &mut guard;
                let due = round >= hit_started + shape.hit_gap;
                if active && hit.is_none() && due && shape.hot > 0 {
                    let known = (0..shape.hot)
                        .map(|step| (next_hot + step) % shape.hot)
                        .find(|serial| chain.lives.contains_key(serial));
                    if let Some(serial) = known
                        && let Ok(id) = rounds.try_get_key(fresh(serial))
                    {
                        hit = Some((serial, id, Vec::new()));
                        hit_started = round;
                        next_hot = (serial + 1) % shape.hot;
                    }
                }
                if let Some((serial, id, bytes)) = hit.as_mut()
                    && let Some(outcome) = rounds.fetched(*id, bytes)
                {
                    let serial = *serial;
                    let mut seen = seen.borrow_mut();
                    let life = chain.lives.get_mut(&serial).expect("a filled hot key");
                    match outcome {
                        Fetched::Complete if *bytes == life.bytes => {
                            life.hits += 1;
                            seen.hot_hits += 1;
                            chain.hot_gets.0 += 1;
                        }
                        Fetched::Complete => {
                            let held = life.bytes.clone();
                            (failure.borrow_mut()).get_or_insert(format!(
                                "key {serial}: served {bytes:?}, held {held:?}"
                            ));
                        }
                        Fetched::Missing if bytes.is_empty() => {
                            seen.hot_missing += 1;
                            chain.hot_gets.1 += 1;
                            let queued = chain.refills.contains(&serial);
                            if !queued && in_flight.get() != Some(serial) {
                                chain.refills.push_back(serial);
                            }
                        }
                        other => {
                            *seen.other_gets.entry(format!("{other:?}")).or_default() += 1;
                        }
                    }
                    hit = None;
                }
                if ended.get() || failure.borrow().is_some() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                turn += 1;
                while (landing.front()).is_some_and(|&at| turn - at >= shape.flood.round_trip) {
                    duties.lane.inline_mut().release();
                    landing.pop_front();
                }
                let exit = duties.turn(owner, now);
                while landing.len() < duties.lane.inline_mut().held() {
                    landing.push_back(turn);
                }
                let mut seen = seen.borrow_mut();
                let mut guard = chain.borrow_mut();
                let chain: &mut Chain = &mut guard;
                seen.turns = turn;
                seen.covers_acked += duties.acknowledged().len() as u64;
                if duties.open == Open::Opened {
                    seen.opened_at.get_or_insert(turn);
                }
                if duties.roll_due() {
                    seen.due_at.get_or_insert(turn);
                }
                if duties.roll_active() {
                    seen.rolling_at.get_or_insert(turn);
                }
                let (mut members, mut hand) = listed(chain, storage);
                if turn == 1 {
                    (seen.first, seen.first_hand) = (members.clone(), hand);
                    if shape.carry
                        && let Some((order, named)) = chain.carried.take()
                    {
                        carry_eviction_queue(storage, &order, named);
                        (members, hand) = listed(chain, storage);
                    }
                }
                let (queue, named) = eviction_queue(storage);
                let order = (queue.iter().rev())
                    .map(|(_, key, visited)| (*key, *visited))
                    .collect();
                let named = named.and_then(|slot| {
                    (queue.iter())
                        .find(|(member, _, _)| *member == slot)
                        .map(|(_, key, _)| *key)
                });
                chain.carried = Some((order, named));
                let acked = chain.acked;
                for (slot, who, _) in before.iter().flatten() {
                    let stays = members.iter().any(|(_, other, _)| other == who);
                    let unpublished =
                        matches!(who, Who::Fresh(serial) if in_flight.get() == Some(*serial));
                    if stays || unpublished {
                        continue;
                    }
                    if let Who::Fresh(serial) = who
                        && let Some(position) =
                            abandoned.iter().position(|dropped| dropped == serial)
                    {
                        abandoned.swap_remove(position);
                        continue;
                    }
                    let filled = match who {
                        Who::Warm(_) => None,
                        Who::Fresh(serial) => chain.lives.get(serial).map(|life| life.filled_at),
                    };
                    let older = (before.iter().flatten())
                        .filter(|(_, other, _)| match other {
                            Who::Warm(_) => filled.is_some(),
                            Who::Fresh(serial) => chain.lives.get(serial).is_some_and(|life| {
                                in_flight.get() != Some(*serial)
                                    && life.hits == 0
                                    && life.evicted_at.is_none()
                                    && filled.is_some_and(|filled| life.filled_at < filled)
                            }),
                        })
                        .count() as u64;
                    let mut hits = 0;
                    if let Who::Fresh(serial) = who
                        && let Some(life) = chain.lives.get_mut(serial)
                    {
                        hits = life.hits;
                        seen.recent += u64::from(life.tenures.0 + 1 >= at && at > 0);
                        life.evicted_at = Some(acked);
                        life.tenures.1 = Some(at);
                        life.evictions += 1;
                    }
                    seen.jumping += u64::from(older > 0);
                    seen.jumped += older;
                    seen.victims.push((turn, *slot, *who, hits));
                }
                (seen.last, seen.last_hand) = (members.clone(), hand);
                before = Some(members);
                if let Some(report) = storage.domain_report() {
                    seen.retired_peak = seen.retired_peak.max(report.retired_units);
                    seen.at_allowance += u64::from(report.retired_units >= report.retired_limit);
                    seen.free_least = seen.free_least.min(report.free_units);
                }
                if exit.is_some() {
                    return exit;
                }
                if turn >= shape.flood.limit {
                    ended.set(true);
                    return None;
                }
                set_clock(storage, &[Some(nanos(now))]);
                if let Ok(blocks) = storage.with_suffix(|log| log.head() - log.recorded().start) {
                    seen.blocks = blocks;
                }
                let covering = shape.flood.covers.1 == From::Start || seen.due_at.is_some();
                for _ in 0..if covering { shape.flood.covers.0 } else { 0 } {
                    let (key, interval) = absent(chain.covers_held, u64::from(pages(owner).get()));
                    seen.covers_offered += 1;
                    let mut budget = WorkBudget::new(1024);
                    if owner
                        .invalidate_interval(&key, interval, 2, &mut budget)
                        .is_ok()
                    {
                        seen.covers_held += 1;
                        chain.covers_held += 1;
                    }
                }
                if duties.open != Open::Opened {
                    return None;
                }
                let since = turn - *seen.flood_at.get_or_insert(turn);
                if target.is_none() {
                    if chain.acked >= shape.fills || seen.acked >= shape.stop_fills {
                        ended.set(true);
                        return None;
                    }
                    if shape.flood.pace > 0 && seen.offered > since / shape.flood.pace {
                        return None;
                    }
                    let serial = chain.refills.pop_front().unwrap_or_else(|| {
                        chain.next += 1;
                        chain.next - 1
                    });
                    chain.names.insert(fresh(serial), Who::Fresh(serial));
                    target = Some((serial, payload(serial, chain.acked)));
                    in_flight.set(Some(serial));
                    seen.offered += 1;
                }
                let (serial, bytes) = target.clone().expect("a fill under way");
                let outcome = fill_key(owner, storage, &mut filling, (&fresh(serial), &bytes));
                let Some(outcome) = outcome else {
                    stalled = 0;
                    return None;
                };
                let retried = match outcome {
                    Ok(()) => {
                        let evictions = chain.lives.get(&serial).map_or(0, |life| life.evictions);
                        let life = Life {
                            bytes,
                            filled_at: chain.acked,
                            evicted_at: None,
                            tenures: (at, None),
                            hits: 0,
                            evictions,
                        };
                        chain.lives.insert(serial, life);
                        chain.acked += 1;
                        seen.acked += 1;
                        seen.first_ack_at.get_or_insert(turn);
                        seen.last_ack_at = Some(turn);
                        None
                    }
                    Err(refused) => {
                        *seen.refused.entry(refused.clone()).or_default() += 1;
                        let dropped = refused.starts_with("publish:")
                            || refused.contains("IndexFull")
                            || refused.contains("Layout");
                        (!dropped).then_some(refused)
                    }
                };
                let Some(refused) = retried else {
                    if !chain
                        .lives
                        .get(&serial)
                        .is_some_and(|life| life.evicted_at.is_none())
                    {
                        abandoned.push(serial);
                    }
                    (target, stalled) = (None, 0);
                    in_flight.set(None);
                    return None;
                };
                let open = owner.draining().is_none() && !duties.roll_due();
                stalled = if open && seen.blocks < region() {
                    stalled + 1
                } else {
                    0
                };
                if stalled > seen.stalled.0 {
                    seen.stalled = (stalled, refused);
                }
                None
            },
        );
        let mut seen = seen.into_inner();
        seen.exit = Some(served.exit);
        seen.captures = published(&duties);
        seen.roll_starts = super::roll_tests::starts();
        seen.attempts = (attempts, shard_record(&stage.store).attempts);
        seen.evicted_total = storage.maintain_totals().evicted - evicted_before;
        match failure.into_inner() {
            Some(failure) => Err(failure),
            None => Ok(((stage.store.clone(), stage.media.clone()), seen)),
        }
    })
}

fn named(who: Who, hot: u64) -> String {
    match who {
        Who::Warm(n) => format!("w{n}"),
        Who::Fresh(serial) if serial < hot => format!("h{serial}"),
        Who::Fresh(serial) => format!("f{serial}"),
    }
}

fn order(members: &[Member], hot: u64) -> String {
    let rows: Vec<String> = (members.iter())
        .map(|(slot, who, visited)| {
            let mark = if *visited { "*" } else { "" };
            format!("{slot}:{}{mark}", named(*who, hot))
        })
        .collect();
    rows.join(",")
}

impl Seen {
    fn row(&self) -> String {
        let at = |turn: Option<u64>| turn.map_or("-".to_owned(), |turn| turn.to_string());
        format!(
            "turns={} opened={} flood={} first_ack={} last_ack={} due={} rolling={} offered={} acked={} \
             refused={:?} stalled={:?} blocks={} captures={} roll_starts={} victims={} jumping={} jumped={} recent={} evicted={} \
             retired_peak={} at_allowance={} free_least={} hot={}/{} other_gets={:?} covers={}/{}/{} attempts={}->{} exit={:?}",
            self.turns,
            at(self.opened_at),
            at(self.flood_at),
            at(self.first_ack_at),
            at(self.last_ack_at),
            at(self.due_at),
            at(self.rolling_at),
            self.offered,
            self.acked,
            self.refused,
            self.stalled,
            self.blocks,
            self.captures,
            self.roll_starts,
            self.victims.len(),
            self.jumping,
            self.jumped,
            self.recent,
            self.evicted_total,
            self.retired_peak,
            self.at_allowance,
            self.free_least,
            self.hot_hits,
            self.hot_missing,
            self.other_gets,
            self.covers_offered,
            self.covers_held,
            self.covers_acked,
            self.attempts.0,
            self.attempts.1,
            self.exit,
        )
    }
}

fn tag(name: &str, shape: Full) -> String {
    format!(
        "case={name} carry={} stop={} low={} retired={} hot={} hit_gap={} pace={} flush_ns={} round_trip={} covers={:?} \
         region={}",
        shape.carry,
        shape.stop_fills,
        shape.low_units,
        shape.retired_units,
        shape.hot,
        shape.hit_gap,
        shape.flood.pace,
        shape.flood.flush_ns,
        shape.flood.round_trip,
        shape.flood.covers,
        region(),
    )
}

fn chained(name: &str, shape: Full) -> Result<(Vec<Seen>, Chain), String> {
    crate::host::serve::tests::inline(|| {
        let mut volume = warm_volume_certified(0);
        let mut chain = Chain::new();
        let mut tenures = Vec::new();
        for at in 0..shape.flood.tenures {
            let (next, seen) = tenure(volume, shape, at, &mut chain)
                .map_err(|failure| format!("{name} tenure {at}: {failure}"))?;
            if printing() {
                let tag = tag(name, shape);
                println!("OUTSIDE full-flood {tag} tenure={at} {}", seen.row());
                println!(
                    "OUTSIDE full-queue {tag} tenure={at} at=first hand={:?} tail_first={}",
                    seen.first_hand,
                    order(&seen.first, shape.hot),
                );
                println!(
                    "OUTSIDE full-queue {tag} tenure={at} at=last hand={:?} tail_first={}",
                    seen.last_hand,
                    order(&seen.last, shape.hot),
                );
                let victims: Vec<String> = (seen.victims.iter())
                    .map(|(turn, slot, who, hits)| {
                        format!("{turn}:{slot}:{}:{hits}", named(*who, shape.hot))
                    })
                    .collect();
                println!(
                    "OUTSIDE full-victims {tag} tenure={at} turn:slot:who:hits={}",
                    victims.join(",")
                );
            }
            volume = next;
            let rolled = seen.exit == Some(Exit::Rerun(Rerun::Planned));
            let stopped = seen.exit == Some(Exit::Stopped) && seen.acked >= shape.stop_fills;
            tenures.push(seen);
            if !rolled && !(stopped && chain.acked < shape.fills) {
                break;
            }
        }
        Ok((tenures, chain))
    })
}

struct Summed {
    acked: u64,
    turns: u64,
    victims: u64,
    jumping: u64,
    jumped: u64,
    recent: u64,
    hot: (u64, u64),
    hot_evictions: u64,
    hit_victims: u64,
    lived: Vec<u64>,
    alive: usize,
    oldest_alive: u64,
    outliving: usize,
    warm_alive: usize,
    members: usize,
    refused: BTreeMap<String, u64>,
    stalled: (u64, String),
    at_allowance: u64,
    retired_peak: u64,
    restarts_in_slot_order: (usize, usize),
    marks: (usize, usize),
}

fn ascending(members: &[Member]) -> bool {
    members.windows(2).all(|pair| pair[0].0 < pair[1].0)
}

fn marks(members: &[Member]) -> usize {
    members.iter().filter(|(_, _, visited)| *visited).count()
}

fn summed(tenures: &[Seen], chain: &Chain, hot: u64) -> Summed {
    let mut lived: Vec<u64> = (chain.lives.iter())
        .filter(|(serial, _)| **serial >= hot)
        .filter_map(|(_, life)| Some(life.evicted_at? - life.filled_at))
        .collect();
    lived.sort_unstable();
    let alive: Vec<u64> = (chain.lives.iter())
        .filter(|(serial, life)| **serial >= hot && life.evicted_at.is_none())
        .map(|(_, life)| chain.acked - life.filled_at)
        .collect();
    let last = tenures.last().map_or(&[][..], |seen| &seen.last[..]);
    let sum = |of: fn(&Seen) -> u64| tenures.iter().map(of).sum::<u64>();
    let mut refused = BTreeMap::new();
    for (cause, count) in tenures.iter().flat_map(|seen| seen.refused.iter()) {
        *refused.entry(cause.clone()).or_default() += count;
    }
    let later = tenures.get(1..).unwrap_or(&[]);
    Summed {
        acked: chain.acked,
        turns: sum(|seen| seen.turns),
        victims: sum(|seen| seen.victims.len() as u64),
        jumping: sum(|seen| seen.jumping),
        jumped: sum(|seen| seen.jumped),
        recent: sum(|seen| seen.recent),
        hot: chain.hot_gets,
        hot_evictions: (chain.lives.iter())
            .filter(|(serial, _)| **serial < hot)
            .map(|(_, life)| life.evictions)
            .sum(),
        hit_victims: (tenures.iter())
            .flat_map(|seen| seen.victims.iter())
            .filter(|(_, _, _, hits)| *hits > 0)
            .count() as u64,
        alive: alive.len(),
        oldest_alive: alive.iter().copied().max().unwrap_or(0),
        outliving: (alive.iter())
            .filter(|age| **age > 2 * last.len() as u64)
            .count(),
        warm_alive: (last.iter())
            .filter(|(_, who, _)| matches!(who, Who::Warm(_)))
            .count(),
        members: last.len(),
        lived,
        refused,
        stalled: (tenures.iter())
            .map(|seen| seen.stalled.clone())
            .max()
            .unwrap_or_default(),
        at_allowance: sum(|seen| seen.at_allowance),
        retired_peak: tenures
            .iter()
            .map(|seen| seen.retired_peak)
            .max()
            .unwrap_or(0),
        restarts_in_slot_order: (
            (later.iter())
                .filter(|seen| ascending(&seen.first) && seen.first_hand.is_none())
                .count(),
            later.len(),
        ),
        marks: (
            (tenures.iter().rev().skip(1))
                .map(|seen| marks(&seen.last))
                .sum(),
            later.iter().map(|seen| marks(&seen.first)).sum(),
        ),
    }
}

impl Summed {
    fn row(&self) -> String {
        let at = |share: usize| self.lived.get(self.lived.len() * share / 100).copied();
        format!(
            "acked={} turns={} acked_a_turn={:.4} victims={} jumping={} jumped={} recent={} hot_gets={}/{} \
             hot_evictions={} hit_victims={} lived_fills(min/p10/p50/p90/max)={:?}/{:?}/{:?}/{:?}/{:?} \
             evicted_keys={} members={} alive={} oldest_alive={} outliving={} warm_alive={} refused={:?} \
             stalled={:?} at_allowance={} retired_peak={} restarts_in_slot_order={}/{} marks_before/after={}/{}",
            self.acked,
            self.turns,
            self.acked as f64 / self.turns.max(1) as f64,
            self.victims,
            self.jumping,
            self.jumped,
            self.recent,
            self.hot.0,
            self.hot.1,
            self.hot_evictions,
            self.hit_victims,
            self.lived.first(),
            at(10),
            at(50),
            at(90),
            self.lived.last(),
            self.lived.len(),
            self.members,
            self.alive,
            self.oldest_alive,
            self.outliving,
            self.warm_alive,
            self.refused,
            self.stalled,
            self.at_allowance,
            self.retired_peak,
            self.restarts_in_slot_order.0,
            self.restarts_in_slot_order.1,
            self.marks.0,
            self.marks.1,
        )
    }
}

type Regime = (&'static str, u64);

fn keeping(
    name: &str,
    (pace, fills): (u64, u64),
    regimes: &[Regime],
    hits: &[(&str, u64, u64)],
) -> Vec<(String, Full)> {
    let mut cases = Vec::new();
    for (regime, flush_ns) in regimes {
        for (hit, hot, hit_gap) in hits {
            let flood = Shape {
                flush_ns: *flush_ns,
                ..Shape::plain(60, pace, 4)
            };
            let shape = Full {
                fills,
                hot: *hot,
                hit_gap: *hit_gap,
                retired_units: 22,
                ..Full::new(flood)
            };
            cases.push((format!("keep-{name}-{regime}-{hit}"), shape));
        }
    }
    cases
}

fn costing() -> Vec<(String, Full)> {
    let mut cases = Vec::new();
    let plain = |pace, round_trip, flush_ns| Full {
        hot: 0,
        ..Full::new(Shape {
            flush_ns,
            ..Shape::plain(6, pace, round_trip)
        })
    };
    for round_trip in [0, 4, 8] {
        for (name, pace) in [("x1", 167), ("x10", 17), ("x100", 2), ("max", 0)] {
            cases.push((format!("cost-{name}"), plain(pace, round_trip, 1)));
        }
        for (name, pace) in [("x10", 17), ("max", 0)] {
            let mut shape = plain(pace, round_trip, 1);
            shape.flood.covers = (64, From::Start);
            cases.push((format!("cost-covers-{name}"), shape));
        }
    }
    for flush_ns in [10_000_000, 100_000_000] {
        for retired_units in [1, 2, 4, 8, 16, 22] {
            for (name, pace) in [("x1", 167), ("x10", 17), ("max", 0)] {
                let shape = Full {
                    retired_units,
                    ..plain(pace, 4, flush_ns)
                };
                cases.push((format!("cost-allowance-{name}"), shape));
            }
        }
    }
    cases
}

fn cases() -> Vec<(String, Full)> {
    let mut cases = keeping(
        "x10",
        (17, 360),
        &[("tick", 1), ("10ms", 10_000_000), ("32ms", 32_000_000)],
        &[
            ("none", 0, 4),
            ("each4", 8, 4),
            ("each40", 8, 40),
            ("each80", 8, 80),
        ],
    );
    let slow = [
        ("none", 0, 4),
        ("each4", 8, 4),
        ("each40", 8, 40),
        ("each250", 8, 250),
    ];
    cases.extend(keeping(
        "x1",
        (167, 100),
        &[("tick", 1), ("100ms", 100_000_000)],
        &slow,
    ));
    cases.extend(keeping("x1long", (167, 600), &[("tick", 1)], &slow));
    cases.extend(keeping(
        "max",
        (0, 360),
        &[("tick", 1), ("8ms", 8_000_000)],
        &[("none", 0, 4), ("each4", 8, 4), ("each40", 8, 40)],
    ));
    cases.extend(keeping(
        "x10",
        (17, 360),
        &[
            ("2ms", 2_000_000),
            ("4ms", 4_000_000),
            ("6ms", 6_000_000),
            ("20ms", 20_000_000),
        ],
        &[("none", 0, 4), ("each40", 8, 40)],
    ));
    let stopped: Vec<(String, Full)> = (cases.iter())
        .filter(|(name, _)| name.starts_with("keep-x10-tick-") || name.starts_with("keep-x1-tick-"))
        .map(|(name, shape)| {
            let shape = Full {
                stop_fills: 10,
                ..*shape
            };
            (name.replacen("keep-", "stop-", 1), shape)
        })
        .collect();
    let carried: Vec<(String, Full)> = (cases.iter())
        .filter(|(name, _)| name.contains("-tick-") || name.contains("-10ms-"))
        .map(|(name, shape)| {
            let shape = Full {
                carry: true,
                ..*shape
            };
            (name.replacen("keep-", "carry-", 1), shape)
        })
        .collect();
    cases.extend(carried);
    cases.extend(stopped);
    cases.extend(costing());
    cases
}

#[test]
fn outside_flood_chains_tenures_on_a_full_pool() {
    if !printing() {
        return;
    }
    let only = std::env::var("OUTSIDE_ONLY").unwrap_or_default();
    for (name, shape) in cases() {
        if !name.starts_with(&only) {
            continue;
        }
        match chained(&name, shape) {
            Ok((tenures, chain)) => {
                let summed = summed(&tenures, &chain, shape.hot);
                println!(
                    "OUTSIDE full-chain {} tenures={} {}",
                    tag(&name, shape),
                    tenures.len(),
                    summed.row()
                );
            }
            Err(failure) => println!("OUTSIDE full-chain case={name} FAILED {failure}"),
        }
    }
}

fn run(name: &str, shape: Full) -> (Vec<Seen>, Summed) {
    let (tenures, chain) = chained(name, shape).unwrap_or_else(|failure| panic!("{failure}"));
    let summed = summed(&tenures, &chain, shape.hot);
    (tenures, summed)
}

#[test]
fn a_restart_rebuilds_the_eviction_queue_in_slot_order_with_every_mark_clear() {
    let shape = Full::new(Shape::plain(6, 17, 4));
    let (tenures, summed) = run("order", shape);
    assert_eq!(tenures.len(), 6);
    let first = &tenures[0];
    assert_eq!(marks(&first.last), 8, "{}", order(&first.last, shape.hot));
    assert!(!ascending(&first.last), "{}", order(&first.last, shape.hot));
    assert!(first.victims.is_empty(), "{}", first.row());
    for seen in &tenures[1..] {
        let queue = order(&seen.first, shape.hot);
        assert!(ascending(&seen.first), "{queue}");
        assert_eq!((marks(&seen.first), seen.first_hand), (0, None), "{queue}");
        let slots: Vec<usize> = seen.victims.iter().map(|(_, slot, _, _)| *slot).collect();
        assert!(!slots.is_empty(), "{}", seen.row());
        assert!(slots.windows(2).all(|pair| pair[0] < pair[1]), "{slots:?}");
    }
    assert_eq!(summed.hot.1, 0, "{}", summed.row());
    assert!(
        summed.jumping * 10 >= summed.victims * 9,
        "{}",
        summed.row()
    );
    assert!(summed.recent * 10 >= summed.victims * 7, "{}", summed.row());
    assert!(
        summed.oldest_alive > 2 * summed.members as u64,
        "{}",
        summed.row()
    );
}

#[test]
fn a_chain_that_carries_its_queue_across_each_restart_evicts_in_fill_order() {
    let present = Full {
        hit_gap: 40,
        fills: 200,
        ..Full::new(Shape::plain(60, 17, 4))
    };
    let carried = Full {
        carry: true,
        ..present
    };
    let (rolled, present) = run("present", present);
    let (_, carried) = run("carried", carried);
    assert!(rolled.len() >= 9, "{} tenures", rolled.len());
    assert_eq!((present.acked, carried.acked), (200, 200));
    assert!(
        present.hot.1 >= 10 && present.hot_evictions >= 10,
        "{}",
        present.row()
    );
    assert!(
        present.jumping * 10 >= present.victims * 9,
        "{}",
        present.row()
    );
    assert!(present.outliving > 0, "{}", present.row());
    assert_eq!(
        (carried.hot.1, carried.hot_evictions),
        (0, 0),
        "{}",
        carried.row()
    );
    assert_eq!(
        (carried.jumping, carried.outliving),
        (0, 0),
        "{}",
        carried.row()
    );
    assert_eq!(
        carried.lived.first(),
        carried.lived.last(),
        "{}",
        carried.row()
    );
}

#[test]
fn one_tenure_on_a_full_pool_evicts_in_fill_order_and_keeps_each_hit_key() {
    let flood = Shape {
        flush_ns: 100_000_000,
        ..Shape::plain(1, 167, 4)
    };
    let shape = Full {
        hit_gap: 250,
        fills: 100,
        retired_units: 22,
        ..Full::new(flood)
    };
    let (tenures, summed) = run("one", shape);
    assert_eq!((tenures.len(), summed.acked), (1, 100), "{}", summed.row());
    assert!(summed.victims >= 60, "{}", summed.row());
    assert_eq!(
        (summed.jumping, summed.hot.1, summed.hot_evictions),
        (0, 0, 0),
        "{}",
        summed.row()
    );
    assert!(
        summed.lived.last().copied() <= summed.lived.first().map(|least| least + 1),
        "{}",
        summed.row()
    );
    let rolling = Full {
        flood: Shape::plain(60, 167, 4),
        ..shape
    };
    let (tenures, summed) = run("rolling", rolling);
    assert!(
        tenures.len() >= 5 && summed.acked == 100,
        "{}",
        summed.row()
    );
    assert!(
        summed.hot_evictions >= 5 && summed.jumping >= 50,
        "{}",
        summed.row()
    );
}

fn ahead_of_slot_order(first: &[Member]) -> &[Member] {
    let mut split = first.len().saturating_sub(1);
    while split > 0 && first[split - 1].0 < first[split].0 {
        split -= 1;
    }
    &first[..split]
}

#[test]
fn a_restart_behind_a_stop_links_the_fills_since_the_checkpoint_at_the_tail() {
    let shape = Full {
        hot: 0,
        stop_fills: 10,
        fills: 80,
        ..Full::new(Shape::plain(60, 17, 4))
    };
    let (tenures, summed) = run("stopped", shape);
    assert_eq!(tenures.len(), 8, "{}", summed.row());
    let (mut tailed, mut early) = (0, 0);
    for (at, seen) in tenures.iter().enumerate().skip(1) {
        let queue = order(&seen.first, shape.hot);
        assert_eq!((marks(&seen.first), seen.first_hand), (0, None), "{queue}");
        let ahead = ahead_of_slot_order(&seen.first);
        let filled = 10 * at as u64;
        for (_, who, _) in ahead {
            let recent = matches!(who, Who::Fresh(serial) if serial + 20 >= filled);
            assert!(recent, "tenure {at}: {queue}");
        }
        tailed += usize::from(!ahead.is_empty());
        early += (seen.victims.iter())
            .filter(|(_, _, who, _)| ahead.iter().any(|(_, other, _)| other == who))
            .count();
    }
    assert!(
        tailed >= 5 && early >= 10,
        "{tailed} restarts, {early} victims"
    );
    assert!(
        summed.lived.first().is_some_and(|least| *least <= 5),
        "{}",
        summed.row()
    );
}
