//! Indexed page writes produce the same page values and acknowledgments as writes that scan the whole page. When
//! the index lookup returns `Err(Unindexed)`, the write scans the whole page.
//!
//! The same histories are also judged by what the store holds ([`Judgment`]): each entry of a batch whose own reply
//! ended `Cover::Done` is blocked by the stored pages, by the fencing's coverage and by a successor that fenced
//! every page, and no committed page value lies below the value it replaced.

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::panic::{AssertUnwindSafe, catch_unwind};

use super::super::super::seeded::SplitMix64;
use super::super::super::store::sim::{Arm, MemLog, Shared};
use super::super::super::store::{Client, ITEM_LIMIT, Key, Read};
use super::super::super::store_tests::{client, page, record, seeded, shard};
use super::tests::{interval, key_among};
use super::{
    Cover, Coverage, Entry, FenceRefused, Fencing, INDEX_PLANT, IndexPlant, Interval, KeyHash,
    KeyIndex, LOOKUPS, Limits, Next, Op, PageReply, PageRequest, Progress, SHRINKS, Unindexed,
    Withdraw, decode_entries, encode_entries, home_slot, merged, page_len, page_of,
};
use crate::failover::records::{CoveragePage, Record, ShardRecord};
use crate::storage::{CacheVersion, session_at};

const SEEDS: [u64; 5] = [
    0x243F_6A88_85A3_08D3,
    0x1319_8A2E_0370_7344,
    0xA409_3822_299F_31D0,
    0x082E_FA98_EC4E_6C89,
    0x4528_21E6_38D0_1377,
];

struct Planted;

impl Planted {
    fn new(plant: IndexPlant) -> Self {
        INDEX_PLANT.with(|cell| cell.set(plant));
        LOOKUPS.with(|lookups| *lookups.borrow_mut() = Some(Vec::new()));
        Self
    }

    fn lookups(&self) -> Vec<Result<(), Unindexed>> {
        LOOKUPS.with(|lookups| lookups.borrow().clone().unwrap_or_default())
    }
}

impl Drop for Planted {
    fn drop(&mut self) {
        INDEX_PLANT.with(|cell| cell.set(IndexPlant::Used));
        LOOKUPS.with(|lookups| *lookups.borrow_mut() = None);
    }
}

fn mark(key: &[u8; 32]) -> u32 {
    KeyHash::of(&SEEDS, key).mark()
}

/// Three keys of page 1: a counted key, its twin in the last bit, and a second counted key. The twin shares the
/// first key's first 8 bytes, the word a page pass compares ahead of whole keys, so a pass that told keys apart by
/// that word alone would take the one's chunks for the other's. The three marks differ, as the cases of the index
/// ask.
fn twinned_keys() -> [[u8; 32]; 3] {
    let pages = record().pages;
    let twin = |mut key: [u8; 32]| {
        key[31] ^= 1;
        key
    };
    let key = super::keys_on(1, pages)
        .find(|key| page_of(&twin(*key), pages) == 1 && mark(key) != mark(&twin(*key)))
        .expect("a counted key of page 1 whose twin lies on the page");
    let other = twin(key);
    let beside = super::keys_on(1, pages)
        .find(|beside| ![mark(&key), mark(&other)].contains(&mark(beside)))
        .expect("a second counted key of page 1");
    [key, other, beside]
}

fn fenced(client: &mut Client<Shared, MemLog>, record: &ShardRecord, intervals: usize) -> Fencing {
    let mut fencing = Fencing::new(record, &session_at(3, 0), intervals).unwrap();
    std::sync::Arc::make_mut(&mut fencing.coverage).seeds = SEEDS;
    for _ in 0..4 {
        if fencing.fence_all(client) == Ok(Progress::Done) {
            return fencing;
        }
    }
    panic!("the fence did not complete");
}

#[derive(Debug, Clone)]
enum Step {
    Write(Vec<Entry>),
    Raced(Vec<Entry>, Vec<Entry>),
    Foreign(Entry),
    Arm(Arm),
    RereadUnavailable,
    Limit(usize),
    /// Empties the fencing's coverage and leaves the stored pages as they are. [`history`] draws no such step.
    Emptied,
    /// Commits the entries over page 0, saturated or not, as [`plant_page`] does. [`history`] draws no such step.
    PlantPage(bool, Vec<Entry>),
}

#[derive(Debug, Clone)]
struct History {
    intervals: usize,
    page_cap: u32,
    steps: Vec<Step>,
}

impl History {
    /// The shard record a tenure of the history fences under: [`record`] with the history's page cap.
    fn record(&self) -> ShardRecord {
        ShardRecord {
            page_cap: NonZeroU32::new(self.page_cap).unwrap(),
            ..record()
        }
    }
}

type Trace = Vec<String>;

fn history(case: u64) -> History {
    let mut rng = SplitMix64::new(0x1821_1000 ^ case);
    let pages = record().pages;
    let twin_of = |mut key: [u8; 32]| {
        key[31] ^= 0x80;
        key
    };
    let pool: Vec<Vec<[u8; 32]>> = (0..pages.get())
        .map(|page| {
            // The first three keys each have a twin on the page: a key that shares their first 8 bytes, the word a
            // merge compares ahead of whole keys.
            let mut keys: Vec<[u8; 32]> = (0..4096)
                .map(|_| key_among(&mut rng, pages, page))
                .filter(|&key| page_of(&twin_of(key), pages) == page)
                .take(3)
                .collect();
            assert_eq!(
                keys.len(),
                3,
                "three drawn keys of page {page} with a twin on it"
            );
            keys.extend((0..4).map(|_| key_among(&mut rng, pages, page)));
            for at in 0..3 {
                keys.push(twin_of(keys[at]));
            }
            assert!(keys.iter().all(|key| page_of(key, pages) == page));
            keys
        })
        .collect();
    let mut drawn: Vec<Entry> = Vec::new();
    let mut entries = |rng: &mut SplitMix64, page: u16| -> Vec<Entry> {
        let count = 1 + rng.below(6);
        (0..count)
            .map(|_| {
                let on_page: Vec<Entry> = (drawn.iter())
                    .filter(|(key, _)| page_of(key, pages) == page)
                    .copied()
                    .collect();
                let entry = if !on_page.is_empty() && rng.below(3) == 0 {
                    let (key, was) = on_page[rng.below(on_page.len() as u64) as usize];
                    let low = was.low().0.saturating_sub(rng.below(3));
                    (key, interval(low, was.high().0 + rng.below(3)))
                } else {
                    let keys = &pool[usize::from(page)];
                    let low = rng.below(24);
                    (
                        keys[rng.below(keys.len() as u64) as usize],
                        interval(low, low + rng.below(4)),
                    )
                };
                drawn.push(entry);
                entry
            })
            .collect()
    };
    let mut steps = Vec::new();
    for _ in 0..48 {
        let page = rng.below(u64::from(pages.get())) as u16;
        let step = match rng.below(21) {
            0 => Step::Arm(Arm::Timeout { commit: true }),
            1 => Step::Arm(Arm::Timeout { commit: false }),
            2 => Step::Arm(Arm::Unavailable),
            3 => Step::Limit(match rng.below(3) {
                0 => page_len(6),
                _ => ITEM_LIMIT,
            }),
            4 => Step::Foreign(entries(&mut rng, page)[0]),
            5 | 6 => {
                let other = rng.below(u64::from(pages.get())) as u16;
                Step::Raced(entries(&mut rng, page), entries(&mut rng, other))
            }
            7 => Step::RereadUnavailable,
            _ => Step::Write(entries(&mut rng, page)),
        };
        steps.push(step);
    }
    History {
        intervals: rng.below(4) as usize,
        page_cap: [page_len(12) as u32, 65536][rng.below(2) as usize],
        steps,
    }
}

fn outcome(result: &Result<Cover, Withdraw>) -> String {
    match result {
        Ok(Cover::Done) => "done".to_owned(),
        Ok(Cover::Unresolved) => "unresolved".to_owned(),
        Ok(Cover::Throttled) => "throttled".to_owned(),
        Ok(Cover::Rebased) => "rebased".to_owned(),
        Ok(Cover::Next(_)) => "next".to_owned(),
        Err(withdraw) => format!("{withdraw:?}"),
    }
}

struct Replay {
    store: Shared,
    client: Client<Shared, MemLog>,
    fencing: Fencing,
    trace: Trace,
    armed: Option<Arm>,
    reread_fault: bool,
    /// The entries of the current step's batches whose own reply ended `Cover::Done`.
    done: Vec<Entry>,
}

impl Replay {
    fn run(&mut self, request: PageRequest) -> PageReply {
        if let Some(arm) = self.armed.take() {
            self.store.schedule(arm);
        } else if matches!(request.op, Op::Reread { .. }) && self.reread_fault {
            self.reread_fault = false;
            self.store.schedule(Arm::Unavailable);
        }
        request.run(&mut self.client)
    }

    /// The caller supplies the `batch` belonging to the request that produced `reply`.
    fn end(&mut self, reply: PageReply, batch: &[Entry]) -> Option<PageRequest> {
        let result = self.fencing.cover_end(reply);
        self.trace.push(outcome(&result));
        match result {
            Ok(Cover::Next(next)) => Some(next),
            Ok(Cover::Done) => {
                self.done.extend_from_slice(batch);
                None
            }
            _ => None,
        }
    }

    fn finish(&mut self, request: PageRequest, batch: &[Entry]) {
        let mut next = Some(request);
        while let Some(request) = next {
            let reply = self.run(request);
            next = self.end(reply, batch);
        }
    }

    fn begun(&mut self, entries: &[Entry]) -> Option<PageRequest> {
        match self.fencing.cover_begin(entries) {
            Ok(Some(request)) => {
                self.trace.push(format!("{:?}", self.fencing.partial()));
                Some(request)
            }
            Ok(None) => {
                self.trace.push("unfenced".to_owned());
                None
            }
            Err(withdraw) => {
                self.trace.push(format!("{withdraw:?}"));
                None
            }
        }
    }
}

/// The entries of one step's batches whose own reply ended `Cover::Done`, with the pages as the store held them
/// behind that step. `Cover::Done` is the acknowledged commit of a page write; a replay delivers no acknowledgment
/// to a client.
struct Acknowledged {
    entries: Vec<Entry>,
    stored: Vec<CoveragePage>,
    /// For each entry, whether the fencing's coverage left a version of it uncovered behind this step or behind a
    /// later one.
    uncovered: Vec<bool>,
}

struct Replayed {
    trace: Trace,
    lookups: Vec<Result<(), Unindexed>>,
    saturated: usize,
    /// The store as the last step left it.
    store: Shared,
    /// One element for each step that acknowledged entries, in step order.
    acknowledged: Vec<Acknowledged>,
}

fn stored_pages(store: &Shared) -> Vec<CoveragePage> {
    (0..record().pages.get())
        .map(|at| page(store, at))
        .collect()
}

fn replay(history: &History, plant: IndexPlant) -> Replayed {
    let planted = Planted::new(plant);
    let store = seeded();
    let mut client = Client::open(store.clone(), MemLog::default()).unwrap();
    let fencing = fenced(&mut client, &history.record(), history.intervals);
    let limits = Limits {
        intervals: history.intervals,
        page_bytes: history.page_cap as usize,
    };
    let mut replay = Replay {
        store: store.clone(),
        client,
        fencing,
        trace: Trace::new(),
        armed: None,
        reread_fault: false,
        done: Vec::new(),
    };
    let mut saturated = 0;
    let mut acknowledged = Vec::new();
    for step in &history.steps {
        match step {
            Step::Write(entries) => {
                if let Some(request) = replay.begun(entries) {
                    replay.finish(request, entries);
                }
            }
            Step::Raced(first, second) => {
                let (early, late) = (replay.begun(first), replay.begun(second));
                let early = early.map(|request| replay.run(request));
                if let Some(late) = late {
                    let reply = replay.run(late);
                    if let Some(early) = early {
                        replay.end(early, first);
                    }
                    if let Some(next) = replay.end(reply, second) {
                        replay.finish(next, second);
                    }
                }
            }
            Step::Foreign(entry) => {
                let mut other = Client::open(store.clone(), MemLog::default()).unwrap();
                let at = page_of(&entry.0, record().pages);
                if let Ok(read) = other.read::<CoveragePage>(Key::Page(shard(), at))
                    && let Some(next) = merged(read.value(), *entry, limits)
                {
                    let written = other.replace(&read, next).is_ok();
                    replay.trace.push(format!("foreign {written:?}"));
                }
            }
            Step::Arm(arm) => replay.armed = Some(*arm),
            Step::RereadUnavailable => replay.reread_fault = true,
            Step::Limit(limit) => store.0.borrow_mut().limit = *limit,
            Step::Emptied => {
                (replay.fencing).replace_coverage(replay.fencing.partial().emptied());
            }
            Step::PlantPage(saturated, entries) => {
                plant_page(&store, *saturated, entries);
            }
        }
        if !matches!(step, Step::Arm(_) | Step::RereadUnavailable) {
            replay.armed = None;
            replay.reread_fault = false;
        }
        for at in 0..record().pages.get() {
            let stored = page(&store, at);
            saturated += usize::from(stored.saturated);
            let known =
                (replay.fencing.known(at)).map(|read| (read.version(), read.value().clone()));
            replay
                .trace
                .push(format!("page {at}: {stored:?} known {known:?}"));
        }
        replay.trace.push(format!("{:?}", replay.fencing.partial()));
        let entries = std::mem::take(&mut replay.done);
        if !entries.is_empty() {
            let (stored, uncovered) = (stored_pages(&store), vec![false; entries.len()]);
            acknowledged.push(Acknowledged {
                entries,
                stored,
                uncovered,
            });
        }
        for step in &mut acknowledged {
            for (entry, uncovered) in step.entries.iter().zip(&mut step.uncovered) {
                *uncovered |= !covered(replay.fencing.partial(), entry);
            }
        }
    }
    Replayed {
        trace: replay.trace,
        lookups: planted.lookups(),
        saturated,
        store,
        acknowledged,
    }
}

/// For the same `case`, replay under `plant` must match the full page scan's trace.
#[track_caller]
fn assert_index_changes_nothing(case: u64, plant: IndexPlant) -> Replayed {
    let history = history(case);
    let without = replay(&history, IndexPlant::Unused);
    assert!(
        without.lookups.is_empty(),
        "the run without the index consulted one"
    );
    let with = replay(&history, plant);
    assert_eq!(
        with.trace, without.trace,
        "case {case}: the page bytes and acknowledgments with the index equal those without it"
    );
    with
}

#[derive(Debug, Default)]
struct Tally {
    used: usize,
    stale: usize,
    miss: usize,
    mismatch: usize,
    crowded: usize,
    saturated: usize,
}

fn tally(cases: std::ops::Range<u64>, plant: IndexPlant) -> Tally {
    let mut tally = Tally::default();
    for case in cases {
        let replayed = assert_index_changes_nothing(case, plant);
        tally.saturated += replayed.saturated;
        for lookup in replayed.lookups {
            match lookup {
                Ok(()) => tally.used += 1,
                Err(Unindexed::Stale) => tally.stale += 1,
                Err(Unindexed::Miss) => tally.miss += 1,
                Err(Unindexed::Mismatch) => tally.mismatch += 1,
                Err(Unindexed::Crowded) => tally.crowded += 1,
            }
        }
    }
    tally
}

#[test]
fn page_writes_and_acknowledgments_with_the_index_equal_those_without_it() {
    let tally = tally(0..300, IndexPlant::Used);
    assert!(
        tally.used > 2000 && tally.miss > 50 && tally.saturated > 50 && tally.mismatch == 0,
        "{tally:?}"
    );
}

#[test]
fn an_index_off_by_one_chunk_is_caught_by_the_key_check() {
    let tally = tally(0..100, IndexPlant::OffByOne);
    assert!(tally.used == 0 && tally.mismatch > 300, "{tally:?}");
}

#[test]
fn an_index_one_write_stale_is_refused_by_the_value_it_names() {
    let used = tally(0..100, IndexPlant::Used);
    let stale = tally(0..100, IndexPlant::Stale);
    assert!(
        stale.stale > 300 && stale.used * 4 < used.used && stale.mismatch == 0,
        "{stale:?} against {used:?}"
    );
}

#[test]
fn an_index_one_write_stale_under_the_current_version_fails_the_property() {
    let (mut failed, mut caught) = (0, 0);
    for case in 0..100 {
        let checked = catch_unwind(AssertUnwindSafe(|| {
            assert_index_changes_nothing(case, IndexPlant::Restamped)
        }));
        match checked {
            Ok(replayed) => {
                caught += usize::from(replayed.lookups.contains(&Err(Unindexed::Mismatch)));
            }
            Err(payload) => {
                let message =
                    (payload.downcast_ref::<String>()).expect("an assertion's formatted message");
                assert!(
                    message.contains("with the index equal those without it"),
                    "{message}"
                );
                failed += 1;
            }
        }
    }
    assert!(failed > 0 && caught > 0, "{failed} failed, {caught} caught");
}

/// What the stored pages, the fencing's coverage and a successor's fence hold of the entries that replays
/// acknowledged, summed over the replays read. An entry is lost to a coverage when the coverage leaves a version of
/// its interval uncovered. The entries acknowledged are those of each batch whose own reply ended `Cover::Done`: a
/// raced batch whose reply ended `Unpaired` and a foreign writer's entry are not among them, whether or not their
/// writes committed.
#[derive(Debug, Default, PartialEq, Eq)]
struct Judgment {
    acknowledged: usize,
    /// Acknowledged entries lost to the exact blocked set of the stored pages behind their own step.
    lost_at_once: usize,
    /// Acknowledged entries lost to the exact blocked set of the stored pages behind the last step.
    lost_at_end: usize,
    /// Acknowledged entries lost to the fencing's own coverage behind their own step or behind a later one, each
    /// counted once.
    lost_in_memory: usize,
    /// Acknowledged entries lost to the coverage of a successor that fenced every page.
    lost_at_successor: usize,
    /// Committed page values below the value they replaced.
    shrunk: usize,
    /// Committed page values that hold more intervals of one key than the tenure's interval bound, read as at least 1.
    past_bound: usize,
    /// Committed page values that encode past the page cap.
    past_cap: usize,
    /// Committed page values that read saturated beside entries, a form that a fence refuses as malformed and that
    /// `Coverage::of_pages` reads as blocking its whole page.
    saturated_beside_entries: usize,
    /// Successors whose fence withdrew on a malformed stored page. A refusal of another cause, a refused
    /// construction, a store error or a newer fence, has no source in these replays, and the judgment panics on one
    /// with its cause.
    refused: usize,
    /// Successors that left a page unfenced behind their passes. `Fencing::fenced` returns no fencing for them, so
    /// the judgment reads no coverage from them.
    unresolved: usize,
}

/// Whether `coverage` covers every version of `entry`'s interval.
fn covered(coverage: &Coverage, (key, interval): &Entry) -> bool {
    (interval.low().0..=interval.high().0)
        .all(|version| coverage.covers(key, CacheVersion(version)))
}

/// The count of `entries` that `coverage` leaves a version of uncovered.
fn lost(coverage: &Coverage, entries: &[Entry]) -> usize {
    (entries.iter())
        .filter(|entry| !covered(coverage, entry))
        .count()
}

/// Every committed value of page `at` in `store`, oldest first: the created page, the tenure's fence and each write
/// that committed, whatever its reply ended as, a raced batch's and a foreign writer's among them, and behind a
/// successor's fence the value that fence wrote.
fn committed(store: &Shared, at: u16) -> Vec<CoveragePage> {
    let store = store.0.borrow();
    (store.versions(&Key::Page(shard(), at)).iter())
        .map(|item| CoveragePage::decode(&item.value).expect("a committed page decodes"))
        .collect()
}

/// The most intervals `value` holds of one key.
fn most_intervals(value: &CoveragePage) -> usize {
    let entries = decode_entries(&value.entries).expect("a committed page's entries decode");
    let mut keys: Vec<[u8; 32]> = entries.into_iter().map(|(key, _)| key).collect();
    keys.sort_unstable();
    (keys.chunk_by(|a, b| a == b).map(<[_]>::len).max()).unwrap_or(0)
}

/// Whether `value`, a committed value of page `at`, lies below `was`, the value it replaced: a lower fence, a
/// dropped saturation, or a version that `was` blocked outside the exact blocked set of `value`.
fn below(at: u16, value: &CoveragePage, was: &CoveragePage) -> bool {
    let pages = record().pages;
    let mut alone = vec![CoveragePage::default(); usize::from(pages.get())];
    alone[usize::from(at)] = value.clone();
    let blocked = decode_entries(&was.entries).expect("a committed page's entries decode");
    value.fence < was.fence
        || (was.saturated && !value.saturated)
        || lost(&Coverage::of_pages(pages, &alone), &blocked) > 0
}

/// The fence of a successor over the pages `store` holds: the next attempt of the tenure's generation, under
/// `history`'s interval bound and page cap, through a client of its own, in at most four passes, the most the
/// tenure's own fence takes.
fn successor(store: &Shared, history: &History) -> Result<Fencing, FenceRefused> {
    // A lowered size limit is a fault that a step of the history injects, and it lies below the tenure's page cap.
    // Under it the store rejects the fence write of a page it holds above the limit, a refusal that says nothing of
    // what the page blocks or of whether the page is well formed.
    store.0.borrow_mut().limit = ITEM_LIMIT;
    let (record, session) = (history.record(), session_at(3, 1));
    Fencing::fenced(&mut client(store), &record, &session, history.intervals, 4)
}

impl Judgment {
    /// Adds what one replay of `history` left in the store and noted of the fencing's coverage behind each step, and
    /// what a successor that fences behind the last step covers. The exact blocked set of the stored pages and the
    /// successor's fence are two readings: a successor's fence also holds each stored value to the interval bound
    /// and the page cap. The committed versions are read behind the successor's fence, so the values that fence
    /// wrote are judged with the tenure's.
    fn read(&mut self, history: &History, replayed: Replayed) {
        let Replayed {
            store,
            acknowledged,
            ..
        } = replayed;
        let pages = record().pages;
        let mut entries = Vec::new();
        for step in acknowledged {
            let stored = Coverage::of_pages(pages, &step.stored);
            self.lost_at_once += lost(&stored, &step.entries);
            let uncovered = step.uncovered.iter().filter(|&&uncovered| uncovered);
            self.lost_in_memory += uncovered.count();
            entries.extend(step.entries);
        }
        self.acknowledged += entries.len();
        self.lost_at_end += lost(&Coverage::of_pages(pages, &stored_pages(&store)), &entries);
        match successor(&store, history) {
            Ok(successor) => {
                let coverage = (successor.coverage())
                    .expect("a fencing that fenced every page and did not withdraw answers");
                self.lost_at_successor += lost(coverage, &entries);
            }
            Err(FenceRefused::Unresolved { .. }) => self.unresolved += 1,
            Err(FenceRefused::Fence(Withdraw::Malformed { .. })) => self.refused += 1,
            Err(refusal) => panic!("a successor's fence was refused for {refusal:?}"),
        }
        let (bound, cap) = (history.intervals.max(1), history.page_cap as usize);
        for at in 0..pages.get() {
            let values = committed(&store, at);
            for value in &values {
                self.past_bound += usize::from(most_intervals(value) > bound);
                self.past_cap += usize::from(value.encoded_len() > cap);
                self.saturated_beside_entries +=
                    usize::from(value.saturated && !value.entries.is_empty());
            }
            for pair in values.windows(2) {
                self.shrunk += usize::from(below(at, &pair[1], &pair[0]));
            }
        }
    }
}

fn judged(cases: std::ops::Range<u64>, plant: IndexPlant) -> Judgment {
    let mut judgment = Judgment::default();
    for case in cases {
        let history = history(case);
        judgment.read(&history, replay(&history, plant));
    }
    judgment
}

/// Over the 300 histories, with the key index and without it, each acknowledged entry is blocked by the exact
/// blocked set of the stored pages behind its own step and behind the last step, is covered by the fencing's own
/// coverage behind its own step and each later one, and is covered by a successor that fenced every page; no
/// committed page value lies below the value it replaced, none passes the tenure's interval bound, read as at least
/// 1, or the page cap, none reads saturated beside entries, and every successor fences. Each history is judged
/// alone, so a history that fails its judgment is named by its case. Both runs acknowledge the same count of
/// entries, above zero.
#[test]
fn an_acknowledged_entry_stays_blocked_in_the_stored_pages_the_fencing_and_a_successor() {
    let [used, unused] = [IndexPlant::Used, IndexPlant::Unused].map(|plant| {
        let mut acknowledged = 0;
        for case in 0..300 {
            let judgment = judged(case..case + 1, plant);
            let nothing_lost = Judgment {
                acknowledged: judgment.acknowledged,
                ..Judgment::default()
            };
            assert_eq!(judgment, nothing_lost, "case {case} under {plant:?}");
            acknowledged += judgment.acknowledged;
        }
        acknowledged
    });
    assert!(
        used > 0 && used == unused,
        "{used} entries acknowledged with the key index, {unused} without it"
    );
}

/// Arms `SHRINKS`, the planted merge that keeps the new entry alone, on the calling thread until the guard drops, a
/// panic's unwinding included. [`Planted`] clears the index plant and the lookups only, and a fleet run on a thread
/// that holds `SHRINKS` armed refuses to start.
struct Shrinking;

impl Shrinking {
    fn armed() -> Self {
        SHRINKS.with(|plant| plant.set(true));
        Self
    }
}

impl Drop for Shrinking {
    fn drop(&mut self) {
        SHRINKS.with(|plant| plant.set(false));
    }
}

/// The control of the judgment. Under `SHRINKS` each merge keeps its new entry alone, so a write of several entries
/// stores the last one it merged and drops the others with what its page blocked. The judgment therefore reads
/// acknowledged entries lost in the stored pages behind their own step, behind the last step and at the successor,
/// and committed page values below the ones they replaced. A later write drops what an earlier step's write
/// stored, so more entries are lost behind the last step than behind their own step; the two counts are equal
/// where both readings read the same pages. The fencing's own coverage took each entry before its write and loses
/// none. Some writes drop nothing under the plant, a write of one entry over an empty page among them. A write over a
/// saturated page drops nothing either, and these histories reach no saturated page. So the control asserts each
/// count over the 20 histories as a whole and nothing of a single write.
#[test]
fn a_merge_that_keeps_the_new_entry_alone_loses_acknowledged_entries_in_the_stored_pages() {
    let shrinking = Shrinking::armed();
    let judgment = judged(0..20, IndexPlant::Used);
    drop(shrinking);
    assert!(
        !SHRINKS.with(std::cell::Cell::get),
        "the guard cleared the plant"
    );
    assert!(
        judgment.lost_at_once > 0
            && judgment.lost_at_once < judgment.lost_at_end
            && judgment.lost_at_successor > 0
            && judgment.shrunk > 0,
        "entries lost in the stored pages and at a successor, more behind the last step than behind their own \
         step, under page values below the ones they replaced: {judgment:?}"
    );
    assert_eq!(judgment.lost_in_memory, 0, "{judgment:?}");
}

/// Under an index one write stale that names the current version and chunk count, which changes the page bytes of
/// some histories, no acknowledged entry is lost to the stored pages, to the fencing's coverage or to a successor
/// that fenced, and no committed page value lies below the value it replaced, passes the page cap or reads saturated
/// beside entries. A refused successor covers nothing to judge, so the loss at a successor is read over the
/// successors that fenced. Every successor ends fenced or refused, at least one fences, and the run acknowledges
/// entries. Each history is judged alone, so a history that fails its judgment is named by its case. The test
/// prints, and does not assert, the count of histories that committed a page value past the interval bound and the
/// count of successors refused.
#[test]
fn an_index_one_write_stale_under_the_current_version_loses_no_acknowledged_entry() {
    let (mut acknowledged, mut histories_past_bound, mut refused, mut fenced) = (0, 0, 0, 0);
    for case in 0..100 {
        let judgment = judged(case..case + 1, IndexPlant::Restamped);
        let losses = (
            judgment.lost_at_once,
            judgment.lost_at_end,
            judgment.lost_in_memory,
            judgment.lost_at_successor,
        );
        assert_eq!(
            (
                losses,
                judgment.shrunk,
                judgment.past_cap,
                judgment.saturated_beside_entries,
                judgment.unresolved
            ),
            ((0, 0, 0, 0), 0, 0, 0, 0),
            "case {case}: {judgment:?}"
        );
        acknowledged += judgment.acknowledged;
        histories_past_bound += usize::from(judgment.past_bound > 0);
        refused += judgment.refused;
        fenced += usize::from(judgment.refused == 0);
    }
    println!(
        "histories with a page value past the interval bound: {histories_past_bound}, successors refused: {refused}"
    );
    assert!(acknowledged > 0, "no entry was acknowledged");
    assert!(
        fenced > 0,
        "no successor fenced, so no loss at a successor was read"
    );
}

/// Commits `entries` and `saturated` over page 0 of `store` under the fence the page holds, through a client of its
/// own.
fn plant_page(store: &Shared, saturated: bool, entries: &[Entry]) -> Read<CoveragePage> {
    let mut client = client(store);
    let read = client.read::<CoveragePage>(Key::Page(shard(), 0)).unwrap();
    let next = CoveragePage {
        saturated,
        entries: encode_entries(entries),
        ..read.value().clone()
    };
    client.replace(&read, next).unwrap()
}

/// The control of the six readings that every other case holds at 0 or leaves unasserted. Each state is built here,
/// each count is worked from it by hand, and each reading has an assertion of its own.
///
/// - `lost_in_memory` is 2: one write acknowledges the entries of two keys, and the next step empties the fencing's
///   coverage, which leaves both uncovered.
/// - `past_bound` is 1: the one planted value holds the intervals 1 to 1 and 3 to 3 of one key under a bound of 1.
/// - `past_cap` is 1: the one planted value holds two entries under a cap of the bytes of a page of one.
/// - `saturated_beside_entries` is 1: the one planted value reads saturated and holds one entry.
/// - `refused` is 1 over each of the three planted values: a successor's fence refuses each form as malformed.
/// - `unresolved` is 1: the history holds no step, and each of the eight page reads of its successor, two pages in
///   each of four passes, returns no value, which leaves both pages unfenced.
///
/// A planted value is the last its page commits, since the fence that refuses it writes no page, and the values the
/// page held before it are the created page and the tenure's fence, which hold no entry.
#[test]
fn the_judgment_counts_uncovered_entries_malformed_page_values_and_refused_successors() {
    let mut rng = SplitMix64::new(0x1821_3000);
    let [key, other] = [(); 2].map(|()| key_among(&mut rng, record().pages, 0));
    let two_keys = [(key, interval(1, 1)), (other, interval(1, 1))];
    let two_intervals = [(key, interval(1, 1)), (key, interval(3, 3))];
    let judge = |entries: usize, steps: Vec<Step>, unread: usize| {
        let history = History {
            intervals: 1,
            page_cap: page_len(entries) as u32,
            steps,
        };
        let replayed = replay(&history, IndexPlant::Used);
        for _ in 0..unread {
            replayed.store.schedule(Arm::Unavailable);
        }
        let mut judgment = Judgment::default();
        judgment.read(&history, replayed);
        judgment
    };
    let uncovered = judge(2, vec![Step::Write(two_keys.to_vec()), Step::Emptied], 0);
    let separate = judge(2, vec![Step::PlantPage(false, two_intervals.to_vec())], 0);
    let oversized = judge(1, vec![Step::PlantPage(false, two_keys.to_vec())], 0);
    let saturated = judge(1, vec![Step::PlantPage(true, vec![two_keys[0]])], 0);
    let unfenced = judge(1, Vec::new(), 8);

    assert_eq!(uncovered.lost_in_memory, 2, "lost_in_memory: {uncovered:?}");
    assert_eq!(separate.past_bound, 1, "past_bound: {separate:?}");
    assert_eq!(oversized.past_cap, 1, "past_cap: {oversized:?}");
    assert_eq!(
        saturated.saturated_beside_entries, 1,
        "saturated_beside_entries: {saturated:?}"
    );
    assert_eq!(
        [&separate, &oversized, &saturated].map(|judgment| judgment.refused),
        [1; 3],
        "refused: {separate:?}, {oversized:?}, {saturated:?}"
    );
    assert_eq!(unfenced.unresolved, 1, "unresolved: {unfenced:?}");
}

fn stored(entries: &[Entry]) -> Read<CoveragePage> {
    plant_page(&seeded(), false, entries)
}

fn asked(
    index: &KeyIndex,
    read: &Read<CoveragePage>,
    key: [u8; 32],
) -> Result<Vec<(u32, Interval)>, Unindexed> {
    let mut held = vec![Some(Vec::new())];
    let entries = [(key, interval(1, 1))];
    let page = &read.value().entries;
    index.found(page, read.version(), &entries, &[false], &mut held)?;
    Ok(held.pop().flatten().unwrap())
}

fn scanned(read: &Read<CoveragePage>, key: [u8; 32]) -> Vec<(u32, Interval)> {
    (0..)
        .zip(decode_entries(&read.value().entries).unwrap())
        .filter(|(_, (other, _))| *other == key)
        .map(|(position, (_, interval))| (position, interval))
        .collect()
}

#[test]
fn a_key_index_answers_as_a_scan_of_its_value_does() {
    let mut rng = SplitMix64::new(0x1821_2000);
    let mut keys = std::iter::repeat_with(move || {
        let mut key = [0; 32];
        for byte in &mut key {
            *byte = rng.next_u64() as u8;
        }
        key
    });
    let mut last = keys.by_ref().filter(|key| home_slot(mark(key), 16) == 15);
    let (wrap, wrapped) = (last.next().unwrap(), last.next().unwrap());
    let many = keys.next().unwrap();
    let mut seen = HashMap::new();
    let (twin, absent_twin) = keys
        .by_ref()
        .find_map(|key| seen.insert(mark(&key), key).map(|earlier| (earlier, key)))
        .unwrap();
    let absent = keys.find(|key| mark(key) != mark(&twin)).unwrap();
    assert!(twin != absent_twin && mark(&twin) == mark(&absent_twin));
    let value = [
        (many, interval(1, 1)),
        (wrap, interval(1, 2)),
        (many, interval(3, 3)),
        (twin, interval(1, 1)),
        (wrapped, interval(2, 2)),
        (many, interval(5, 5)),
        (keys.next().unwrap(), interval(1, 1)),
        (keys.next().unwrap(), interval(1, 1)),
    ];
    let read = stored(&value);
    let mut index = KeyIndex::new(SEEDS);
    assert_eq!(asked(&index, &read, many), Err(Unindexed::Stale));
    index.build(&read);
    assert_eq!(index.slots.len(), 16);
    let slot_of = |index: &KeyIndex, position: u64| {
        (index.slots.iter()).position(|&slot| slot != 0 && slot & 0xFFFF_FFFF == position)
    };
    assert!(slot_of(&index, 4).unwrap() < 15, "the second probe wrapped");
    for key in [many, wrap, wrapped, twin] {
        assert_eq!(asked(&index, &read, key), Ok(scanned(&read, key)));
    }
    assert_eq!(asked(&index, &read, absent), Err(Unindexed::Miss));
    assert_eq!(asked(&index, &read, absent_twin), Err(Unindexed::Mismatch));

    let mut descending = index.clone();
    let (first, second) = (slot_of(&index, 0).unwrap(), slot_of(&index, 2).unwrap());
    descending.slots.swap(first, second);
    assert_eq!(asked(&descending, &read, many), Err(Unindexed::Mismatch));

    let mut miscounted = index.clone();
    miscounted.of = miscounted.of.map(|(version, count)| (version, count + 1));
    assert_eq!(asked(&miscounted, &read, many), Err(Unindexed::Stale));

    let (chunks, _) = read.value().entries.as_chunks();
    assert_eq!(
        index.chunks(chunks, &many, &mut Vec::new(), &mut 1),
        Err(Unindexed::Crowded)
    );
    assert_eq!(
        index.chunks(chunks, &absent, &mut vec![(0, interval(1, 1))], &mut 99),
        Err(Unindexed::Miss)
    );
}

/// A build that spends its probe budget names no value, so no lookup reads its partial table. The `m` chunks of one
/// key share a home slot, so their build visits `m * (m - 1) / 2` occupied slots against a budget of `8 * m`: 136 of
/// 136 for 17 chunks, which completes, and 153 of 144 for 18, which stops.
#[test]
fn a_build_that_spends_its_probe_budget_names_no_value() {
    let key = [0x5A; 32];
    let chunks = |count: u64| -> Vec<Entry> {
        (1..=count)
            .map(|at| (key, interval(2 * at, 2 * at)))
            .collect()
    };
    let mut index = KeyIndex::new(SEEDS);

    let within = stored(&chunks(17));
    index.build(&within);
    assert_eq!(index.of, Some((within.version(), 17)));
    assert_eq!(asked(&index, &within, key), Ok(scanned(&within, key)));

    let past = stored(&chunks(18));
    index.build(&past);
    assert_eq!(index.of, None);
    assert_eq!(asked(&index, &past, key), Err(Unindexed::Stale));
}

#[test]
fn a_write_whose_index_answers_nothing_takes_its_chunks_from_the_page() {
    let store = seeded();
    let mut client = Client::open(store.clone(), MemLog::default()).unwrap();
    let mut fencing = fenced(&mut client, &record(), 4);
    let [key, other, beside] = twinned_keys();
    assert_ne!(mark(&key), mark(&other));

    let planted = Planted::new(IndexPlant::Used);
    assert_eq!(
        fencing.cover_page(
            &mut client,
            &[(beside, interval(1, 1)), (key, interval(5, 6))]
        ),
        Ok(Progress::Done)
    );
    assert_eq!(planted.lookups(), [], "a batch of new keys asks no index");
    let request = fencing
        .cover_begin(&[(key, interval(4, 9))])
        .unwrap()
        .unwrap();
    assert_eq!(planted.lookups(), [Ok(())]);
    assert!(
        matches!(
            &request.op,
            Op::Write {
                next: Next::Edited { dropped, .. },
                ..
            } if dropped == &[1]
        ),
        "the write drops the key's chunk and keeps the rest of the page: {:?}",
        request.op
    );
    assert!(matches!(
        fencing.cover_end(request.run(&mut client)),
        Ok(Cover::Done)
    ));
    assert_eq!(
        decode_entries(&page(&store, 1).entries).unwrap(),
        [(beside, interval(1, 1)), (key, interval(4, 9))]
    );
    drop(planted);

    let planted = Planted::new(IndexPlant::OffByOne);
    assert_eq!(
        fencing.cover_page(&mut client, &[(key, interval(3, 12))]),
        Ok(Progress::Done)
    );
    assert_eq!(planted.lookups(), [Err(Unindexed::Mismatch)]);
    assert_eq!(
        decode_entries(&page(&store, 1).entries).unwrap(),
        [(beside, interval(1, 1)), (key, interval(3, 12))],
        "the pass found the stored chunk the write drops"
    );
    drop(planted);

    let planted = Planted::new(IndexPlant::Used);
    store.schedule(Arm::Timeout { commit: true });
    assert_eq!(
        fencing.cover_page(&mut client, &[(other, interval(1, 2))]),
        Ok(Progress::Unresolved)
    );
    assert_eq!(
        fencing.cover_page(&mut client, &[(other, interval(1, 2))]),
        Ok(Progress::Unresolved),
        "the stale basis fails its condition and the re-read becomes the basis"
    );
    assert_eq!(planted.lookups(), [Err(Unindexed::Miss)]);
    assert_eq!(
        fencing.cover_page(&mut client, &[(other, interval(1, 2))]),
        Ok(Progress::Done)
    );
    assert_eq!(planted.lookups(), [Err(Unindexed::Miss), Ok(())]);
    assert_eq!(
        decode_entries(&page(&store, 1).entries).unwrap(),
        [
            (beside, interval(1, 1)),
            (key, interval(3, 12)),
            (other, interval(1, 2))
        ]
    );
}

#[test]
fn an_index_miss_ends_the_acknowledged_answer_for_its_key() {
    let store = seeded();
    let mut client = Client::open(store.clone(), MemLog::default()).unwrap();
    let mut fencing = fenced(&mut client, &record(), 4);
    let [key, other, beside] = twinned_keys();
    assert_ne!(mark(&key), mark(&beside));

    let planted = Planted::new(IndexPlant::Restamped);
    for entry in [(beside, interval(1, 1)), (key, interval(5, 6))] {
        assert_eq!(
            fencing.cover_page(&mut client, &[entry]),
            Ok(Progress::Done)
        );
    }
    assert_eq!(
        decode_entries(&page(&store, 1).entries).unwrap(),
        [(beside, interval(1, 1)), (key, interval(5, 6))],
        "premise: the page holds both entries, and the planted index lists the first alone"
    );
    assert!(fencing.acknowledged_blocks((beside, interval(1, 1))));
    assert!(
        !fencing.acknowledged_blocks((key, interval(5, 6))),
        "a miss of the index that names the known value answers false, with no pass over the page"
    );
    drop(planted);

    assert_eq!(
        fencing.cover_page(&mut client, &[(other, interval(1, 2))]),
        Ok(Progress::Done)
    );
    assert!(fencing.acknowledged_blocks((key, interval(5, 6))));
    assert!(!fencing.acknowledged_blocks((key, interval(5, 7))));
}
