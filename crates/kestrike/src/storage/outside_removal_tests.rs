use std::collections::{HashMap, HashSet};
use std::io::Read;

use super::budget::WorkBudget;
use super::layout::AllocationLayout;
use super::outside_pass_tests::{
    Leaves, bodies, draw, generous, key_of, number, storage, validated, walk, whole_rank, word,
};
use super::owner::Storage;
use super::publish_tests::{RETRIES, TRIES};
use super::reserve::ReserveError;
use super::test_platform::TestPlatform;
use super::{LookupError, Maintained};
use crate::index::Key;

const ROWS: usize = 41;
const PAYLOAD: usize = 8 + ROWS * 96;
/// A plain map unit has room for one leaf per 12 payload bytes.
const MAP_PLAIN: u64 = (PAYLOAD / 12) as u64;
/// A marked map unit has room for one leaf per 18 payload bytes.
const MAP_MARKED: u64 = (PAYLOAD / 18) as u64;
/// A list unit has room for one removed row per 4 payload bytes.
const LIST: u64 = (PAYLOAD / 4) as u64;
const EXTENT: u32 = 253_952;
const BODY_MOST: usize = super::geometry::EXTENT_PAYLOAD as usize - 48;
const NANOS: u64 = 1_000_000_000;
const KINDS: usize = 4;
const EVICTED: usize = 0;
const EXPIRED: usize = 1;
const REPLACED: usize = 2;
const INVALIDATED: usize = 3;

struct Leaf {
    id: u64,
    rows: Vec<u64>,
    pending: Vec<(u64, u32)>,
}

#[derive(Default)]
struct Passed {
    removed: [u64; KINDS],
    touched: [usize; KINDS],
    touched_any: usize,
    rewritten: usize,
    kept: usize,
    held: usize,
    map_rewritten: usize,
    map_marked: usize,
    map_kept: usize,
    listed: u64,
    listed_unexpired: u64,
    forced: usize,
    list_again: u64,
    chain_held: u64,
    list_written: u64,
    list_held: u64,
    dead_rows: u64,
    map_plain_held: u64,
    map_marked_held: u64,
}

struct Ways {
    least: usize,
    last: u64,
    next: u64,
    pass: u64,
    cap: u64,
    chain: u64,
    leaves: Vec<Leaf>,
    lists: HashMap<u64, (u64, u64)>,
}

impl Ways {
    fn settle(lists: &mut HashMap<u64, (u64, u64)>, pending: &mut Vec<(u64, u32)>) {
        for (pass, rows) in pending.drain(..) {
            let list = lists.get_mut(&pass).expect("a list a pass");
            list.0 -= u64::from(rows);
            if list.0 == 0 {
                lists.remove(&pass);
            }
        }
    }

    fn pass(&mut self, live: &[u64], mut kind: impl FnMut(u64) -> usize) -> Passed {
        self.pass += 1;
        let mut out = Passed::default();
        let mut gone = vec![0u32; self.leaves.len()];
        let mut unexpired = vec![0u32; self.leaves.len()];
        let mut rewritten = vec![false; self.leaves.len()];
        let mut kept = vec![false; self.leaves.len()];
        for (at, leaf) in self.leaves.iter_mut().enumerate() {
            let mut seen = [false; KINDS];
            let before = leaf.rows.len();
            let expired_before = out.removed[EXPIRED];
            leaf.rows.retain(|&sequence| {
                if live.binary_search(&sequence).is_ok() {
                    return true;
                }
                let class = kind(sequence);
                out.removed[class] += 1;
                seen[class] = true;
                false
            });
            gone[at] = (before - leaf.rows.len()) as u32;
            unexpired[at] = gone[at] - (out.removed[EXPIRED] - expired_before) as u32;
            rewritten[at] = gone[at] > 0;
            out.touched_any += usize::from(gone[at] > 0);
            for (touched, seen) in out.touched.iter_mut().zip(seen) {
                *touched += usize::from(seen);
            }
        }
        let from = live.partition_point(|&sequence| sequence <= self.last);
        for &sequence in &live[from..] {
            match self.leaves.last_mut() {
                Some(leaf) if leaf.rows.len() < ROWS => {
                    leaf.rows.push(sequence);
                    *rewritten.last_mut().expect("a flag a leaf") = true;
                    *kept.last_mut().expect("a flag a leaf") = true;
                }
                _ => {
                    self.leaves.push(Leaf {
                        id: self.next,
                        rows: vec![sequence],
                        pending: Vec::new(),
                    });
                    self.next += 1;
                    gone.push(0);
                    unexpired.push(0);
                    rewritten.push(true);
                    kept.push(true);
                }
            }
        }
        self.last = live.last().copied().unwrap_or(self.last).max(self.last);
        let mut cleared: Vec<u64> = Vec::new();
        let mut merged: Vec<(Leaf, bool, bool, u32, u32)> = Vec::new();
        let leaves = std::mem::take(&mut self.leaves);
        for (at, mut leaf) in leaves.into_iter().enumerate() {
            if leaf.rows.is_empty() {
                Self::settle(&mut self.lists, &mut leaf.pending);
                cleared.push(leaf.id);
                continue;
            }
            match merged.last_mut() {
                Some((before, again, whole, ..))
                    if (before.rows.len() < self.least || leaf.rows.len() < self.least)
                        && before.rows.len() + leaf.rows.len() <= ROWS =>
                {
                    before.rows.append(&mut leaf.rows);
                    Self::settle(&mut self.lists, &mut leaf.pending);
                    cleared.push(leaf.id);
                    *again = true;
                    *whole = true;
                }
                _ => merged.push((leaf, rewritten[at], kept[at], gone[at], unexpired[at])),
            }
        }
        let mut plain_rewritten: HashSet<u64> = cleared.iter().map(|id| id / MAP_PLAIN).collect();
        let mut plain_kept = plain_rewritten.clone();
        let mut marked: HashSet<u64> = cleared.iter().map(|id| id / MAP_MARKED).collect();
        for (leaf, again, whole, removed, standing) in &mut merged {
            if *again {
                out.rewritten += 1;
                plain_rewritten.insert(leaf.id / MAP_PLAIN);
            }
            if *whole {
                out.kept += 1;
                Self::settle(&mut self.lists, &mut leaf.pending);
                plain_kept.insert(leaf.id / MAP_PLAIN);
                marked.insert(leaf.id / MAP_MARKED);
            } else if *removed > 0 {
                out.listed += u64::from(*removed);
                out.listed_unexpired += u64::from(*standing);
                leaf.pending.push((self.pass, *removed));
                marked.insert(leaf.id / MAP_MARKED);
            }
        }
        if out.listed > 0 {
            out.list_written = out.listed.div_ceil(LIST);
            self.lists.insert(self.pass, (out.listed, out.list_written));
        }
        self.leaves = merged.into_iter().map(|(leaf, ..)| leaf).collect();
        while self.cap > 0 && self.lists.values().map(|list| list.1).sum::<u64>() > self.cap {
            let oldest = *self.lists.keys().min().expect("a list");
            for leaf in &mut self.leaves {
                if leaf.pending.iter().any(|&(pass, _)| pass == oldest) {
                    Self::settle(&mut self.lists, &mut leaf.pending);
                    out.forced += 1;
                    plain_kept.insert(leaf.id / MAP_PLAIN);
                }
            }
            assert!(
                !self.lists.contains_key(&oldest),
                "a compacted list is void"
            );
        }
        out.held = self.leaves.len();
        let needed = self
            .lists
            .values()
            .map(|list| list.0)
            .sum::<u64>()
            .div_ceil(LIST);
        self.chain += out.list_written;
        if self.chain > 2 * needed + 1 {
            out.list_again = needed;
            self.chain = needed;
        }
        out.chain_held = self.chain;
        out.map_rewritten = plain_rewritten.len();
        out.map_kept = plain_kept.len();
        out.map_marked = marked.len();
        out.list_held = self.lists.values().map(|list| list.1).sum();
        out.dead_rows = self.lists.values().map(|list| list.0).sum();
        let span = match (self.leaves.first(), self.leaves.last()) {
            (Some(first), Some(last)) => last.id - first.id + 1,
            _ => 0,
        };
        out.map_plain_held = span.div_ceil(MAP_PLAIN);
        out.map_marked_held = span.div_ceil(MAP_MARKED);
        out
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Act {
    Get,
    Replace,
    Invalidate,
}

#[derive(Clone, Copy)]
struct Asked {
    id: u64,
    body: usize,
    lifetime_s: u64,
    now: u64,
    act: Act,
    cacheable: bool,
}

enum Lifetime {
    One(u64),
    Two(u64, u64, u64),
    Spread(u64, u64),
}

struct Made {
    kind: String,
    keys: u64,
    fresh_ppb: u64,
    seed: u64,
    fresh: u64,
    most_units: u64,
    bodies: Vec<usize>,
    step: u64,
    lifetime: Option<Lifetime>,
    lifetime_ppb: u64,
    replace_ppb: u64,
    invalidate_ppb: u64,
    at: u64,
}

impl Made {
    fn lifetime_of(&self, id: u64) -> u64 {
        let Some(rule) = &self.lifetime else { return 0 };
        if draw(self.seed, 5, id) % 1_000_000_000 >= self.lifetime_ppb {
            return 0;
        }
        match *rule {
            Lifetime::One(seconds) => seconds,
            Lifetime::Two(short, long, ppb) => {
                if draw(self.seed, 7, id) % 1_000_000_000 < ppb {
                    short
                } else {
                    long
                }
            }
            Lifetime::Spread(least, most) => {
                let share = (draw(self.seed, 7, id) >> 11) as f64 / (1u64 << 53) as f64;
                (least as f64 * (most as f64 / least as f64).powf(share)) as u64
            }
        }
    }

    fn next(&mut self) -> Asked {
        let at = self.at;
        self.at += 1;
        let fresh = self.kind == "fresh" || draw(self.seed, 1, at) % 1_000_000_000 < self.fresh_ppb;
        let id = if fresh {
            self.fresh += 1;
            self.keys + self.fresh - 1
        } else if self.kind == "law" {
            whole_rank(self.seed, at, self.keys)
        } else {
            draw(self.seed, 2, at) % self.keys
        };
        let units = 1 + (draw(self.seed, 4, id) % self.most_units) as usize;
        let chance = draw(self.seed, 6, at) % 1_000_000_000;
        let act = if chance < self.replace_ppb {
            Act::Replace
        } else if chance < self.replace_ppb + self.invalidate_ppb {
            Act::Invalidate
        } else {
            Act::Get
        };
        Asked {
            id,
            body: self.bodies[units],
            lifetime_s: self.lifetime_of(id),
            now: NANOS + at * self.step,
            act,
            cacheable: true,
        }
    }
}

struct Recorded {
    lines: Vec<(u64, u64, u32, u32)>,
    at: usize,
    honored: bool,
}

impl Recorded {
    fn read(path: &str, sample: u64, honored: bool) -> Self {
        let mut file = std::fs::File::open(path).expect("the packed record");
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).expect("a read");
        let word = |line: &[u8; 24], at: usize| {
            u32::from_le_bytes(line[at..at + 4].try_into().expect("four bytes"))
        };
        let long = |line: &[u8; 24], at: usize| {
            u64::from_le_bytes(line[at..at + 8].try_into().expect("eight bytes"))
        };
        let lines = bytes
            .as_chunks::<24>()
            .0
            .iter()
            .map(|line| {
                (
                    long(line, 0),
                    long(line, 8),
                    word(line, 16) & 0x00FF_FFFF,
                    word(line, 20) & 0x3FFF_FFFF,
                )
            })
            .filter(|&(_, key, object, _)| object > 0 && object <= EXTENT && key % sample == 0)
            .collect();
        Self {
            lines,
            at: 0,
            honored,
        }
    }

    fn next(&mut self) -> Option<Asked> {
        let &(stamp, key, object, lifetime) = self.lines.get(self.at)?;
        self.at += 1;
        let first = self.lines[0].0;
        Some(Asked {
            id: key,
            body: (object as usize).min(BODY_MOST),
            lifetime_s: if self.honored { u64::from(lifetime) } else { 0 },
            now: NANOS + (stamp - first) * 1_000_000,
            act: Act::Get,
            cacheable: !self.honored || lifetime > 0,
        })
    }
}

#[derive(Default, Clone, Copy)]
struct Tally {
    requests: u64,
    hits: u64,
    fills: u64,
    unfilled: u64,
    stale: u64,
    evicted: u64,
    expired: u64,
    replaced: u64,
    invalidated: u64,
    refused: u64,
    given: u64,
}

impl Tally {
    fn changes(&self) -> u64 {
        self.fills + self.evicted + self.expired + self.replaced + self.invalidated
    }
}

struct Pool<'s> {
    storage: &'s Storage<TestPlatform>,
    order: HashMap<Key, u64>,
    ends: HashMap<u64, u64>,
    replaced: HashSet<u64>,
    invalidated: HashSet<u64>,
    filled: u64,
    budget: usize,
    tally: Tally,
    now: u64,
}

impl Pool<'_> {
    fn fill(&mut self, asked: &Asked, valid: bool) -> Result<(), ReserveError> {
        let key = key_of(asked.id);
        let (live, root) = self.storage.live().ok_or(ReserveError::TornDown)?;
        let layout = AllocationLayout::new(
            Some(4),
            Some(asked.body),
            root.metadata_cap,
            root.body_cap,
            &self.storage.record,
        )
        .expect("a layout");
        let fingerprint = self.storage.route(&key).expect("a route").fingerprint();
        let mut allocation =
            self.storage
                .reserve_layout(live, layout, Some(fingerprint), &mut generous())?;
        allocation.mark_written();
        let deadline = match asked.lifetime_s {
            0 => u64::MAX,
            seconds => asked.now + seconds * NANOS,
        };
        let completed = match allocation.complete(key, deadline, &mut generous()) {
            Ok(completed) => completed,
            Err((_, error)) => panic!("complete: {error:?}"),
        };
        let replaced = match completed.replace(TRIES, &mut generous()) {
            Ok(replacement) => replacement.replaced.is_some(),
            Err((_, error)) => panic!("replace: {error:?}"),
        };
        self.filled += 1;
        self.tally.fills += 1;
        if let Some(before) = self.order.insert(key, self.filled)
            && replaced
            && valid
        {
            self.tally.replaced += 1;
            self.replaced.insert(before);
        }
        if deadline != u64::MAX {
            self.ends.insert(self.filled, deadline / NANOS * NANOS);
        }
        Ok(())
    }

    fn maintain(&mut self) {
        for _ in 0..8 {
            let report = match self.storage.maintain(&mut WorkBudget::new(self.budget)) {
                Ok(Maintained::Open(report)) => report,
                other => panic!("maintain: {other:?}"),
            };
            self.tally.evicted += report.evicted as u64;
            self.tally.expired += report.expired as u64;
            if report.expired == 0 {
                break;
            }
        }
    }

    fn request(&mut self, reader: &mut super::Registration<'_, TestPlatform>, asked: &Asked) {
        self.storage.platform.ticks(&[Some(asked.now)]);
        self.now = asked.now;
        self.tally.requests += 1;
        let key = key_of(asked.id);
        if asked.act == Act::Invalidate {
            match self.storage.invalidate(&key, TRIES, &mut generous()) {
                Ok(done) if done.removed.is_some() => {
                    self.tally.invalidated += 1;
                    if let Some(sequence) = self.order.remove(&key) {
                        self.invalidated.insert(sequence);
                    }
                }
                Ok(_) => {}
                Err(error) => panic!("invalidate: {error:?}"),
            }
            return;
        }
        let valid = match reader.lookup(&key, RETRIES, &mut generous()) {
            Ok(lease) => {
                drop(lease);
                if asked.act == Act::Get {
                    self.tally.hits += 1;
                    return;
                }
                true
            }
            Err(LookupError::Missing) => false,
            Err(LookupError::Expired) => {
                self.tally.stale += 1;
                false
            }
            Err(other) => panic!("lookup: {other:?}"),
        };
        if !asked.cacheable {
            self.tally.unfilled += 1;
            return;
        }
        for attempt in 0..4 {
            match self.fill(asked, valid) {
                Ok(()) => return,
                Err(_) => {
                    self.tally.refused += u64::from(attempt == 0);
                    self.maintain();
                }
            }
        }
        self.tally.given += 1;
    }
}

fn scan(recorded: &Recorded, validated: &super::config::ValidatedConfig) {
    let units_of = |body: usize| {
        validated
            .layout(Some(4), Some(body))
            .expect("a layout")
            .units() as u64
    };
    let mut seen: HashMap<u64, u64> = HashMap::new();
    let bounds = [0u32, 60, 600, 3_600, 86_400, 604_800, u32::MAX];
    let (mut asked_units, mut bands) = (0u64, [0u64; 7]);
    for &(_, key, object, lifetime) in &recorded.lines {
        let units = units_of((object as usize).min(BODY_MOST));
        asked_units += units;
        seen.entry(key).or_insert(units);
        bands[bounds
            .iter()
            .position(|&bound| lifetime <= bound)
            .expect("a band")] += 1;
    }
    let span = match (recorded.lines.first(), recorded.lines.last()) {
        (Some(first), Some(last)) => (last.0 - first.0) / 1_000,
        _ => 0,
    };
    println!(
        "S requests {} keys {} key_units {} asked_units {} span_s {span} lifetimes by bound {bounds:?}: {bands:?}",
        recorded.lines.len(),
        seen.len(),
        seen.values().sum::<u64>(),
        asked_units,
    );
}

fn lifetime_rule(text: &str) -> Option<Lifetime> {
    let seconds = |part: &str| part.parse::<u64>().expect("seconds");
    match text.split(':').collect::<Vec<_>>()[..] {
        ["none"] => None,
        ["one", all] => Some(Lifetime::One(seconds(all))),
        ["two", short, long, ppb] => {
            Some(Lifetime::Two(seconds(short), seconds(long), seconds(ppb)))
        }
        ["spread", least, most] => Some(Lifetime::Spread(seconds(least), seconds(most))),
        _ => panic!("a lifetime rule"),
    }
}

#[test]
fn outside_probe_removals_off_the_road() {
    if std::env::var("OUTSIDE_RM").is_err() {
        return;
    }
    let slots = number("OUTSIDE_RM_SLOTS", 16_384) as usize;
    let units = number("OUTSIDE_RM_UNITS", 2 * slots as u64) as usize;
    let validated = validated(units, slots);
    let record = word("OUTSIDE_RM_RECORD", "");
    let honored = number("OUTSIDE_RM_LIFE", 1) == 1;
    let sample = number("OUTSIDE_RM_SAMPLE", 16);
    let mut recorded = (!record.is_empty()).then(|| Recorded::read(&record, sample, honored));
    if number("OUTSIDE_RM_SCAN", 0) == 1 {
        scan(recorded.as_ref().expect("a record to scan"), &validated);
        return;
    }
    let storage = storage(&validated, slots);
    let mut made = Made {
        kind: word("OUTSIDE_RM_STREAM", "fresh"),
        keys: number("OUTSIDE_RM_KEYS", 2 * slots as u64),
        fresh_ppb: number("OUTSIDE_RM_FRESH_PPB", 0),
        seed: number("OUTSIDE_RM_SEED", 22),
        fresh: 0,
        most_units: number("OUTSIDE_RM_MOST", 4),
        bodies: bodies(&validated, 4),
        step: number("OUTSIDE_RM_STEP_US", 1_000) * 1_000,
        lifetime: lifetime_rule(&word("OUTSIDE_RM_TTL", "none")),
        lifetime_ppb: number("OUTSIDE_RM_TTL_PPB", 1_000_000_000),
        replace_ppb: number("OUTSIDE_RM_REPLACE_PPB", 0),
        invalidate_ppb: number("OUTSIDE_RM_INVALIDATE_PPB", 0),
        at: 0,
    };
    assert!(
        ["fresh", "uniform", "law"].contains(&made.kind.as_str()),
        "a stream"
    );
    let every = number("OUTSIDE_RM_EVERY", 1_027);
    let every_s = number("OUTSIDE_RM_EVERY_S", 0);
    let passes = number("OUTSIDE_RM_PASSES", 12);
    let warm = number("OUTSIDE_RM_WARM", slots as u64);
    let warm_requests = number("OUTSIDE_RM_WARM_REQUESTS", 0);
    let least = number("OUTSIDE_RM_LEAST", 21) as usize;
    let mut reader = storage.register().expect("a reader");
    let mut pool = Pool {
        storage: &storage,
        order: HashMap::new(),
        ends: HashMap::new(),
        replaced: HashSet::new(),
        invalidated: HashSet::new(),
        filled: 0,
        budget: number("OUTSIDE_RM_BUDGET", 1 << 16) as usize,
        tally: Tally::default(),
        now: NANOS,
    };
    let mut next = |made: &mut Made| match recorded.as_mut() {
        Some(recorded) => recorded.next(),
        None => Some(made.next()),
    };
    loop {
        let warmed = match warm_requests {
            0 => pool.tally.evicted + pool.tally.expired >= warm,
            requests => pool.tally.requests >= requests,
        };
        if warmed {
            break;
        }
        let Some(asked) = next(&mut made) else { break };
        pool.request(&mut reader, &asked);
        pool.maintain();
        assert!(pool.tally.requests < 1 << 34, "the pool came into service");
    }
    let tally = pool.tally;
    println!(
        "P slots {slots} units {units} stream {} keys {} fresh_ppb {} most_units {} seed {} step_us {} ttl {} ttl_ppb {} replace_ppb {} invalidate_ppb {} record {} sample {sample} honored {honored} every {every} every_s {every_s} passes {passes} least {least} cap {} budget {} warm: t_s {} requests {} hits {} fills {} unfilled {} stale {} evicted {} expired {} replaced {} invalidated {} refused {} given {}",
        made.kind,
        made.keys,
        made.fresh_ppb,
        made.most_units,
        made.seed,
        made.step / 1_000,
        word("OUTSIDE_RM_TTL", "none"),
        made.lifetime_ppb,
        made.replace_ppb,
        made.invalidate_ppb,
        if record.is_empty() { "none" } else { "given" },
        number("OUTSIDE_RM_LIST_CAP", 0),
        pool.budget,
        (pool.now - NANOS) / NANOS,
        tally.requests,
        tally.hits,
        tally.fills,
        tally.unfilled,
        tally.stale,
        tally.evicted,
        tally.expired,
        tally.replaced,
        tally.invalidated,
        tally.refused,
        tally.given,
    );
    let mut legacy = Leaves {
        least,
        last: 0,
        leaves: Vec::new(),
    };
    let cap = number("OUTSIDE_RM_LIST_CAP", 0);
    let mut ways = Ways {
        least,
        last: 0,
        next: 0,
        pass: 0,
        cap,
        chain: 0,
        leaves: Vec::new(),
        lists: HashMap::new(),
    };
    let (mut last, mut last_now, mut ended) = (pool.tally, pool.now, false);
    for pass in 0..=passes {
        loop {
            if pass == 0 {
                break;
            }
            let due = match every_s {
                0 => pool.tally.changes() - last.changes() >= every,
                seconds => pool.now - last_now >= seconds * NANOS,
            };
            if due {
                break;
            }
            let Some(asked) = next(&mut made) else {
                ended = true;
                break;
            };
            pool.request(&mut reader, &asked);
            pool.maintain();
        }
        let (entries, steps) = walk(&storage, slots);
        let mut stepped: Vec<(u64, u64)> = entries
            .iter()
            .zip(&steps)
            .map(|(entry, &step)| {
                (
                    *pool.order.get(&entry.key).expect("a member was filled"),
                    step,
                )
            })
            .collect();
        stepped.sort_unstable();
        let ordered = stepped.windows(2).all(|pair| pair[0].1 < pair[1].1);
        let live: Vec<u64> = stepped.iter().map(|pair| pair.0).collect();
        let now = pool.now;
        let (invalidated, replaced, ends) =
            (&mut pool.invalidated, &mut pool.replaced, &mut pool.ends);
        let out = ways.pass(&live, |sequence| {
            let end = ends.remove(&sequence);
            if invalidated.remove(&sequence) {
                INVALIDATED
            } else if replaced.remove(&sequence) {
                REPLACED
            } else if end.is_some_and(|end| end <= now) {
                EXPIRED
            } else {
                EVICTED
            }
        });
        let (written, total) = legacy.pass(&live);
        assert_eq!(
            (out.rewritten, out.held),
            (written, total),
            "the two accounts of the leaves agree"
        );
        let stale = live
            .iter()
            .filter(|&sequence| pool.ends.get(sequence).is_some_and(|&end| end <= now))
            .count();
        let tally = pool.tally;
        println!(
            "D pass={pass} t_s={} ordered={} requests={} hits={} fills={} unfilled={} stale={} evicted={} expired={} replaced={} invalidated={} refused={} given={} members={} units={} rm.v={} rm.e={} rm.r={} rm.i={} lv.v={} lv.e={} lv.r={} lv.i={} lv.any={} A.leaves={} A.map={} B.leaves={} B.map={} C.map={} C.listed={} C.list={} C.forced={} C.again={} C.chain={} D.listed={} D.list={} held={} map.plain={} map.marked={} list.held={} dead={} expired.held={stale}",
            (now - NANOS) / NANOS,
            u8::from(ordered),
            tally.requests - last.requests,
            tally.hits - last.hits,
            tally.fills - last.fills,
            tally.unfilled - last.unfilled,
            tally.stale - last.stale,
            tally.evicted - last.evicted,
            tally.expired - last.expired,
            tally.replaced - last.replaced,
            tally.invalidated - last.invalidated,
            tally.refused - last.refused,
            tally.given - last.given,
            live.len(),
            live.len().div_ceil(ROWS),
            out.removed[EVICTED],
            out.removed[EXPIRED],
            out.removed[REPLACED],
            out.removed[INVALIDATED],
            out.touched[EVICTED],
            out.touched[EXPIRED],
            out.touched[REPLACED],
            out.touched[INVALIDATED],
            out.touched_any,
            out.rewritten,
            out.map_rewritten,
            out.kept,
            out.map_marked,
            out.map_kept,
            out.listed,
            out.list_written,
            out.forced,
            out.list_again,
            out.chain_held,
            out.listed_unexpired,
            out.listed_unexpired.div_ceil(LIST),
            out.held,
            out.map_plain_held,
            out.map_marked_held,
            out.list_held,
            out.dead_rows,
        );
        (last, last_now) = (tally, now);
        if ended {
            break;
        }
    }
}
