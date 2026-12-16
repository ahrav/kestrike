//! INVALIDATE floods on one serving tenure's coverage duty: held pairs, page writes and acknowledgments through
//! the store lane, beside the tenure's views and suffix steps. A case prints its rows when `OUTSIDE_FLOOD` is set.

use std::cell::Cell;
use std::collections::{BTreeMap, VecDeque};
use std::num::{NonZeroU16, NonZeroU32};
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::capture_tests::GetRun;
use super::cover_tests::pages;
use super::tests::{periods, records};
use super::{Duties, Open};
use crate::failover::records::{CoveragePage, Namespace, Record, ShardRecord};
use crate::host::lane::Lane;
use crate::host::lane::tests::bounds;
use crate::host::serve::loop_tests::{ROUND_US, Stage, staged_over, staged_over_on};
use crate::host::serve::tests::warm_volume;
use crate::host::{Exit, HostGate};
use crate::net::Outcome as Fetched;
use crate::storage::device::sim::Media;
use crate::storage::gate_fixture::Control;
use crate::storage::owner_fixture::try_reserve_at;
use crate::storage::page_coverage::{Entry, Interval, page_of};
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Client, Item, Key, Outcome, Store, Unavailable, Write};
use crate::storage::store_tests::shard;
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{object_key, storage};
use crate::storage::{CacheVersion, WorkBudget};

fn printing() -> bool {
    std::env::var_os("OUTSIDE_FLOOD").is_some()
}

/// The stage's store, counting each coverage page request and its value bytes. Clones share the counts.
#[derive(Clone)]
struct Counted {
    inner: Shared,
    /// Page reads, their bytes, page writes and their bytes.
    pages: Rc<Cell<[u64; 4]>>,
}

impl Counted {
    fn over(inner: &Shared) -> Self {
        Self {
            inner: inner.clone(),
            pages: Rc::default(),
        }
    }

    fn add(&self, at: usize, bytes: usize) {
        let mut counts = self.pages.get();
        counts[at] += 1;
        counts[at + 1] += bytes as u64;
        self.pages.set(counts);
    }
}

impl Store for Counted {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        let item = self.inner.read(key)?;
        if matches!(key, Key::Page(..)) {
            self.add(0, item.as_ref().map_or(0, |item| item.value.len()));
        }
        Ok(item)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let (Write::Create(value) | Write::Exact { value, .. }) = write;
        if matches!(key, Key::Page(..)) {
            self.add(2, value.len());
        }
        self.inner.write(key, write)
    }

    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }
}

type FloodDuties<'w> = Duties<'w, Counted, MemLog, TestPlatform>;

fn flood_duties<'w>(stage: &Stage<'w>) -> (FloodDuties<'w>, Counted) {
    let store = Counted::over(&stage.store);
    let lane = Lane::inline(
        Client::open(store.clone(), MemLog::default()).unwrap(),
        stage.storage,
    );
    let gates = (
        &HostGate::qualified(),
        crate::failover::reconcile::StandbyGate::qualified(),
    );
    let duties = Duties::new(gates, lane, records(), None, bounds(), periods());
    (duties, store)
}

/// The warm volume with its shard record rewritten to `pages` pages of `page_cap` bytes, and each page above the
/// fixture's two created empty, each by a write to the store itself.
fn reshaped(pages: u16, page_cap: u32) -> (Shared, Media) {
    let (store, media) = warm_volume();
    let key = Key::Shard(shard());
    let item = store.0.borrow().current(&key).cloned().unwrap();
    let mut record = ShardRecord::decode(&item.value).unwrap();
    let had = record.pages.get();
    record.pages = NonZeroU16::new(pages).unwrap();
    record.page_cap = NonZeroU32::new(page_cap).unwrap();
    let mut raw = store.clone();
    let write = Write::Exact {
        expect: item.version,
        value: record.encode(),
    };
    assert!(matches!(raw.write(&key, &write), Outcome::Committed(_)));
    for page in had..pages {
        let empty = Write::Create(CoveragePage::default().encode());
        let created = raw.write(&Key::Page(shard(), page), &empty);
        assert!(matches!(created, Outcome::Committed(_)), "page {page}");
    }
    (store, media)
}

fn splitmix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// The keys a flood names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keys {
    /// Sixteen keys of page 0 in turn, each round of them at the next version.
    OnePage,
    /// The pages in turn, sixteen keys a page, each round of them at the next version.
    EveryPage,
    /// A distinct key each INVALIDATE, on the page a seeded draw gives.
    Drawn,
}

impl Keys {
    fn entry(self, n: u64, pages: NonZeroU16, draw: &mut u64) -> Entry {
        let b = u64::from(pages.get());
        let (head, version) = match self {
            Self::OnePage => (b * (1 + n % 16), 10 + n / 16),
            Self::EveryPage => (n % b + b * (1 + (n / b) % 16), 10 + n / (16 * b)),
            Self::Drawn => (splitmix(draw), 1),
        };
        let mut key = [0x5a; 32];
        key[..8].copy_from_slice(&head.to_le_bytes());
        if self == Self::Drawn {
            key[8..16].copy_from_slice(&n.to_le_bytes());
        }
        let version = CacheVersion(version);
        (key, Interval::new(version, version).unwrap())
    }
}

#[derive(Debug, Clone, Copy)]
struct Flood {
    /// The shard's pages and page cap; `None` keeps the fixture's 2 pages of 4,096 bytes.
    shape: Option<(u16, u32)>,
    keys: Keys,
    /// The turns from a lane job's submission to the turn that adopts its completion.
    round_trip: u64,
    /// INVALIDATEs offered at each offering turn, and the turns from one offering turn to the next.
    offer: (u32, u64),
    turns: u64,
}

#[derive(Debug, Default)]
struct Seen {
    turns: u64,
    offered: u64,
    held: u64,
    refused: BTreeMap<String, u64>,
    acked: u64,
    unacked: usize,
    most_held: usize,
    /// The turns from each INVALIDATE's hold to its acknowledgment.
    waits: Vec<u64>,
    /// Page reads, their bytes, page writes and their bytes, while the flood ran.
    page: [u64; 4],
    views: u64,
    steps: u64,
    /// The most turns a view, and a suffix step after the tenure's first, was submitted past its due time.
    late: (u64, u64),
    exit: Option<Exit>,
}

impl Seen {
    fn wait(&self, share: f64) -> u64 {
        let mut waits = self.waits.clone();
        waits.sort_unstable();
        let at = ((waits.len() as f64 * share) as usize).min(waits.len().saturating_sub(1));
        waits.get(at).copied().unwrap_or(0)
    }

    fn print(&self, flood: Flood) {
        if !printing() {
            return;
        }
        let shape = flood.shape.unwrap_or((2, 4096));
        println!(
            "OUTSIDE pages={} cap={} keys={:?} round_trip={} offer={}/{} turns={} offered={} held={} refused={:?} \
             acked={} unacked={} acked_a_turn={:.4} most_held={} wait_p50={} wait_p99={} wait_max={} \
             page_writes={} page_write_bytes={} page_reads={} views={} steps={} view_late={} step_late={} exit={:?}",
            shape.0,
            shape.1,
            flood.keys,
            flood.round_trip,
            flood.offer.0,
            flood.offer.1,
            self.turns,
            self.offered,
            self.held,
            self.refused,
            self.acked,
            self.unacked,
            self.acked as f64 / self.turns.max(1) as f64,
            self.most_held,
            self.wait(0.5),
            self.wait(0.99),
            self.wait(1.0),
            self.page[2],
            self.page[3],
            self.page[0],
            self.views,
            self.steps,
            self.late.0,
            self.late.1,
            self.exit,
        );
    }
}

/// Runs `flood` on one tenure from the turn its open completes, then lets the held pairs drain for at most 2,000
/// turns more. Each lane completion from that turn on is held `round_trip` turns.
fn flooded(flood: Flood) -> Seen {
    let volume = match flood.shape {
        Some((pages, page_cap)) => reshaped(pages, page_cap),
        None => warm_volume(),
    };
    staged_over(volume, |mut stage| {
        let (mut duties, store) = flood_duties(&stage);
        let mut seen = Seen::default();
        let mut held_at: BTreeMap<Entry, u64> = BTreeMap::new();
        let mut pending: VecDeque<u64> = VecDeque::new();
        let (mut turn, mut opened_at, mut issued, mut draw) = (0_u64, None, 0_u64, 1_u64);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                while (pending.front()).is_some_and(|&at| turn - at >= flood.round_trip) {
                    duties.lane.inline_mut().release();
                    pending.pop_front();
                }
                let before = (
                    duties.view_at,
                    duties.step_at,
                    duties.views,
                    duties.stepping,
                );
                let exit = duties.turn(owner, now);
                while pending.len() < duties.lane.inline_mut().held() {
                    pending.push_back(turn);
                }
                if exit.is_some() {
                    return exit;
                }
                if duties.open != Open::Opened {
                    return None;
                }
                let since = turn
                    - *opened_at.get_or_insert_with(|| {
                        duties.lane.inline_mut().hold();
                        store.pages.set([0; 4]);
                        turn
                    });
                for entry in duties.acknowledged() {
                    let at = held_at
                        .remove(entry)
                        .expect("an acknowledged entry was held");
                    seen.waits.push(turn - at);
                    seen.acked += 1;
                }
                if since >= flood.turns {
                    seen.unacked = owner.held_invalidations();
                    let drained = seen.unacked == 0 || since >= flood.turns + 2_000;
                    return drained.then_some(Exit::Stopped);
                }
                if duties.views > before.2 {
                    seen.views += 1;
                    seen.late.0 = (seen.late.0).max(now.saturating_sub(before.0) / ROUND_US);
                }
                if duties.stepping && !before.3 {
                    seen.steps += 1;
                    if seen.steps > 1 {
                        seen.late.1 = (seen.late.1).max(now.saturating_sub(before.1) / ROUND_US);
                    }
                }
                let offers = if since % flood.offer.1 == 0 {
                    flood.offer.0
                } else {
                    0
                };
                for _ in 0..offers {
                    let entry = flood.keys.entry(issued, pages(owner), &mut draw);
                    seen.offered += 1;
                    let mut budget = WorkBudget::new(1024);
                    match owner.invalidate_interval(&entry.0, entry.1, 2, &mut budget) {
                        Ok(_) => {
                            seen.held += 1;
                            issued += 1;
                            held_at.insert(entry, turn);
                        }
                        Err(refused) => {
                            *seen.refused.entry(format!("{refused:?}")).or_default() += 1;
                        }
                    }
                }
                seen.most_held = seen.most_held.max(owner.held_invalidations());
                seen.turns = since + 1;
                seen.page = store.pages.get();
                None
            },
        );
        seen.exit = Some(served.exit);
        seen.print(flood);
        seen
    })
}

const FIXTURE: Flood = Flood {
    shape: None,
    keys: Keys::EveryPage,
    round_trip: 1,
    offer: (64, 1),
    turns: 600,
};

/// A flood of 64 INVALIDATEs a turn on the fixture's two pages: the owner holds 64 pairs at most, each refusal
/// reads `Contended`, every held pair is acknowledged once the flood ends, and the tenure ends as the case stops it.
#[test]
fn a_flood_of_invalidates_holds_64_pairs_and_refuses_the_rest_contended() {
    let seen = flooded(FIXTURE);
    assert_eq!(seen.exit, Some(Exit::Stopped));
    assert_eq!(seen.most_held, 64);
    assert_eq!(seen.refused.keys().collect::<Vec<_>>(), ["Contended"]);
    assert_eq!(seen.offered, seen.held + seen.refused["Contended"]);
    assert_eq!((seen.acked, seen.unacked), (seen.held, 0));
}

/// Prints floods of 64 INVALIDATEs a turn over lane round trips of 1, 2 and 4 turns, on the fixture's two pages
/// and on shards of 64 and 256 pages, beside a quiet tenure of each shape, and paced INVALIDATEs on 64 pages.
#[test]
fn outside_flood_runs_invalidates_through_the_coverage_duty() {
    if !printing() {
        return;
    }
    let turns = 2_000;
    for round_trip in [1, 2, 4] {
        let quiet = Flood {
            round_trip,
            offer: (0, 1),
            turns,
            ..FIXTURE
        };
        flooded(quiet);
        for keys in [Keys::OnePage, Keys::EveryPage] {
            flooded(Flood {
                keys,
                round_trip,
                turns,
                ..FIXTURE
            });
        }
        for pages in [64, 256] {
            let shape = Some((pages, 65_536));
            flooded(Flood { shape, ..quiet });
            for keys in [Keys::EveryPage, Keys::Drawn] {
                flooded(Flood {
                    shape,
                    keys,
                    round_trip,
                    turns,
                    ..FIXTURE
                });
            }
        }
    }
    for every in [1, 2, 4, 8, 16, 32] {
        flooded(Flood {
            shape: Some((64, 65_536)),
            keys: Keys::Drawn,
            round_trip: 4,
            offer: (1, every),
            turns: 4_000,
        });
    }
}

/// What the GETs of objects 1 to 4 read on a restart over `volume` and `registry`.
fn restart_serves(volume: (Shared, Media), registry: Control) -> Vec<Fetched> {
    staged_over_on(
        volume,
        registry,
        || storage(1),
        |mut stage| {
            let keys = [1, 2, 3, 4];
            let mut gets = GetRun::new(&keys);
            let served = stage.serve(
                |rounds, _, stop| {
                    if gets.turn(rounds) {
                        stop.store(true, Ordering::Release);
                    }
                },
                |_, _| {},
            );
            assert_eq!(served.exit, Exit::Stopped);
            gets.done.iter().map(|got| got.1).collect()
        },
    )
}

/// One tenure that acknowledges `count` INVALIDATEs of drawn keys and ends 40 turns later, and what its restart
/// reads for objects 1 to 4.
fn restart_behind(count: u64) -> Vec<Fetched> {
    let (volume, registry) = staged_over(warm_volume(), |mut stage| {
        let (mut duties, _) = flood_duties(&stage);
        let kept = (
            (stage.store.clone(), stage.media.clone()),
            stage.registry.clone(),
        );
        let (mut issued, mut draw, mut acked, mut rest) = (0_u64, 1_u64, 0_u64, 0_u32);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let exit = duties.turn(owner, now);
                if exit.is_some() || duties.open != Open::Opened {
                    return exit;
                }
                acked += duties.acknowledged().len() as u64;
                while issued < count {
                    let entry = Keys::Drawn.entry(issued, pages(owner), &mut draw);
                    let mut budget = WorkBudget::new(1024);
                    owner
                        .invalidate_interval(&entry.0, entry.1, 2, &mut budget)
                        .expect("a held INVALIDATE");
                    issued += 1;
                }
                rest += u32::from(acked == count);
                (rest > 40).then_some(Exit::Stopped)
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(acked, count);
        kept
    });
    restart_serves(volume, registry)
}

/// The restart behind a tenure that took no INVALIDATE serves objects 1 to 4, and so does the restart behind a
/// tenure that acknowledged 20 INVALIDATEs of other keys, which leave both pages under their cap.
#[test]
fn a_restart_behind_a_tenure_under_its_pages_cap_serves_its_residents() {
    assert_eq!(restart_behind(0), [Fetched::Complete; 4]);
    assert_eq!(restart_behind(20), [Fetched::Complete; 4]);
}

/// INVALIDATEs of drawn keys until both of the fixture's pages read saturated. The tenure then refuses a local
/// FILL of a fresh key before it takes a byte, and it serves a GET of object 1, whose key stands outside the
/// INVALIDATEs' keys. Its restart reads a miss for each of objects 1 to 4.
#[test]
fn a_tenure_whose_pages_saturated_refuses_a_fill_of_any_key_and_its_restart_serves_misses() {
    let (volume, registry) = staged_over(warm_volume(), |mut stage| {
        let (mut duties, store) = flood_duties(&stage);
        let kept = (
            (stage.store.clone(), stage.media.clone()),
            stage.registry.clone(),
        );
        let storage = stage.storage;
        let (mut issued, mut draw, mut acked) = (0_u64, 1_u64, 0_u64);
        let saturated = Cell::new(false);
        let got: Cell<Option<Fetched>> = Cell::new(None);
        let mut get = None;
        let mut refusal = None;
        let mut at_saturation = None;
        let (served, _) = stage.serve_until(
            |rounds, _, _| {
                if saturated.get() && got.get().is_none() {
                    let (id, bytes) = get.get_or_insert_with(|| (rounds.get(1), Vec::new()));
                    if let Some(outcome) = rounds.fetched(*id, bytes) {
                        got.set(Some(outcome));
                    }
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                if exit.is_some() || duties.open != Open::Opened {
                    return exit;
                }
                acked += duties.acknowledged().len() as u64;
                let census = owner.coverage_mut().unwrap().census().unwrap();
                if census.saturated < census.pages {
                    loop {
                        let entry = Keys::Drawn.entry(issued, pages(owner), &mut draw);
                        let mut budget = WorkBudget::new(1024);
                        if (owner.invalidate_interval(&entry.0, entry.1, 2, &mut budget)).is_err() {
                            break;
                        }
                        issued += 1;
                    }
                    return None;
                }
                at_saturation.get_or_insert((issued, acked, store.pages.get(), census));
                if owner.held_invalidations() > 0 {
                    return None;
                }
                saturated.set(true);
                if refusal.is_none() {
                    let key = object_key(40);
                    let mut fill = try_reserve_at(storage, &key, 4, 40).expect("a reserved fill");
                    let mut budget = WorkBudget::with_io(0, usize::MAX, usize::MAX);
                    let payload = crate::host::serve::tests::content(40, 40);
                    refusal = Some((
                        page_of(&key, pages(owner)),
                        owner.receive_fill(&mut fill, &payload, &mut budget),
                    ));
                    fill.abort();
                }
                got.get().is_some().then_some(Exit::Stopped)
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let (issued, acked_then, page, census) = at_saturation.unwrap();
        if printing() {
            println!(
                "OUTSIDE fixture saturated through the duties: held={issued} acked_then={acked_then} acked={acked} \
                 page_writes={} page_write_bytes={} census={census:?} fill={refusal:?} get_of_a_resident={:?}",
                page[2],
                page[3],
                got.get(),
            );
        }
        assert_eq!((census.saturated, census.pages), (2, 2));
        assert!(issued <= 2 * 85 + 2 * 64, "{issued} INVALIDATEs held");
        let (_, refused) = refusal.unwrap();
        assert_eq!(refused, Err(crate::storage::ReceiveError::Revoked));
        assert_eq!(got.get(), Some(Fetched::Complete));
        kept
    });
    let served = restart_serves(volume, registry);
    if printing() {
        println!(
            "OUTSIDE the restart behind the saturated tenure: gets of objects 1 to 4 read {served:?}"
        );
    }
    assert_eq!(served, [Fetched::Missing; 4]);
}

/// What a caller that resends each unanswered INVALIDATE saw.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Resent {
    frames: u64,
    refused_by_the_client: u64,
    answered: u64,
    /// The INVALIDATEDs read after the first sends alone, before any resend.
    answered_first: u64,
    turns: u64,
    most_held: usize,
    acknowledged: u64,
    page_writes: u64,
    page_write_bytes: u64,
    dropped_replies: u64,
    reply_capacity: u32,
}

/// Eighty wire INVALIDATEs of distinct keys, twenty a round, reach the owner while its lane holds the first page
/// write for twelve turns. The caller then resends each INVALIDATE still unanswered `patience` turns behind its
/// last send, twenty a round at most, until each is answered.
fn resent(patience: u64) -> Resent {
    staged_over(warm_volume(), |mut stage| {
        let (mut duties, store) = flood_duties(&stage);
        let opened = Cell::new(false);
        let done = Cell::new(false);
        let seen = Cell::new(Resent::default());
        let mut waiting: BTreeMap<[u8; 32], (u64, u64)> = BTreeMap::new();
        let (mut first, mut draw, mut resending) = (0_u64, 1_u64, false);
        let (mut turn, mut opened_at) = (0_u64, None);
        let (served, _) = stage.serve_until(
            |rounds, round, _| {
                let mut client = rounds.client.borrow_mut();
                let mut now = seen.get();
                while let Some(answer) = client.take_invalidated() {
                    if waiting
                        .get(&answer.key)
                        .is_some_and(|held| held.0 == answer.request)
                    {
                        waiting.remove(&answer.key);
                        now.answered += 1;
                        now.answered_first += u64::from(!resending);
                    }
                }
                let mut budget = if opened.get() { 20 } else { 0 };
                while budget > 0 && first < 80 {
                    let (key, _) = Keys::Drawn.entry(first, NonZeroU16::MIN, &mut draw);
                    match client.invalidate(key, 1, 1) {
                        Ok(request) => {
                            waiting.insert(key, (request, round));
                            now.frames += 1;
                        }
                        Err(_) => now.refused_by_the_client += 1,
                    }
                    (first, budget) = (first + 1, budget - 1);
                }
                for (key, held) in &mut waiting {
                    if budget == 0 || round < held.1 + patience {
                        continue;
                    }
                    resending = true;
                    if let Ok(request) = client.invalidate(*key, 1, 1) {
                        *held = (request, round);
                        now.frames += 1;
                    } else {
                        now.refused_by_the_client += 1;
                    }
                    budget -= 1;
                }
                seen.set(now);
                done.set(first == 80 && waiting.is_empty());
            },
            |owner, now| {
                turn += 1;
                let exit = duties.turn(owner, now);
                if exit.is_some() || duties.open != Open::Opened {
                    return exit;
                }
                let since = turn
                    - *opened_at.get_or_insert_with(|| {
                        duties.lane.inline_mut().hold();
                        store.pages.set([0; 4]);
                        opened.set(true);
                        turn
                    });
                if since == 12 {
                    duties.lane.inline_mut().release_all();
                }
                let (mut at, report) = (seen.get(), owner.serve_report());
                at.turns = since;
                at.most_held = at.most_held.max(owner.held_invalidations());
                at.acknowledged += duties.acknowledged().len() as u64;
                (at.page_writes, at.page_write_bytes) =
                    (store.pages.get()[2], store.pages.get()[3]);
                (at.dropped_replies, at.reply_capacity) =
                    (report.dropped_replies, report.reply_capacity);
                seen.set(at);
                (done.get() || since >= 8_000).then_some(Exit::Stopped)
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        if printing() {
            println!(
                "OUTSIDE wire INVALIDATEs resent after {patience} turns: {:?}",
                seen.get()
            );
        }
        seen.get()
    })
}

/// The owner holds 64 of the eighty pairs and commits their page writes. Its reply ring of eight takes eighteen of
/// the 64 INVALIDATEDs and drops the rest, so the caller reads eighteen answers to its first sends, and resends
/// carry the other 62 through further page writes.
#[test]
fn wire_invalidates_past_the_held_pairs_and_the_reply_ring_get_no_answer() {
    let seen = resent(50);
    assert_eq!(seen.refused_by_the_client, 0);
    assert_eq!((seen.most_held, seen.reply_capacity), (64, 8));
    assert_eq!(seen.answered_first, 18);
    assert_eq!(seen.answered, 80);
    assert!(seen.dropped_replies >= 46, "{seen:?}");
    assert!(seen.frames > 80 + 62, "{seen:?}");
}

#[test]
fn outside_flood_resends_unanswered_wire_invalidates() {
    if !printing() {
        return;
    }
    for patience in [10, 50, 200] {
        resent(patience);
    }
}
