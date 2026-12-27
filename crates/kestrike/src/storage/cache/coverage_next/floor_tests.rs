use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU16;

use crate::failover::records::{CoveragePage, Record};
use crate::storage::cache::coverage::{ENTRY_LEN, SHRINKS, page_of};
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Client, Key, Outcome, Read, Store, StoreError, Write};
use crate::storage::store_tests::shard;

type KeyBytes = [u8; 32];
const TOP: u64 = u64::MAX;
const MARK: KeyBytes = [0xFF; 32];

fn mix(n: u64) -> u64 {
    let mut z = n.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(1);
        mix(self.0)
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }
}

fn key_of(n: u64) -> KeyBytes {
    let mut key = [0_u8; 32];
    for (at, word) in key.as_chunks_mut::<8>().0.iter_mut().enumerate() {
        *word = mix(n.wrapping_mul(4).wrapping_add(at as u64)).to_le_bytes();
    }
    key[31] &= 0x7F;
    key
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum AtCap {
    Saturate,
    Floor { keep: usize },
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
struct Floored {
    floor: u64,
    entries: BTreeMap<KeyBytes, (u64, u64)>,
}

impl Floored {
    fn decode(bytes: &[u8]) -> Self {
        let (chunks, rest) = bytes.as_chunks::<ENTRY_LEN>();
        assert!(rest.is_empty(), "whole entries");
        let mut page = Self::default();
        for chunk in chunks {
            let key: KeyBytes = chunk[..32].try_into().expect("a key");
            let low = u64::from_le_bytes(chunk[32..40].try_into().expect("a bound"));
            let high = u64::from_le_bytes(chunk[40..48].try_into().expect("a bound"));
            if key == MARK && low == TOP {
                page.floor = high;
            } else {
                page.entries.insert(key, (low, high));
            }
        }
        page
    }

    fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity((self.entries.len() + 1) * ENTRY_LEN);
        if self.floor != 0 {
            bytes.extend_from_slice(&MARK);
            bytes.extend(TOP.to_le_bytes());
            bytes.extend(self.floor.to_le_bytes());
        }
        for (key, (low, high)) in &self.entries {
            bytes.extend_from_slice(key);
            bytes.extend(low.to_le_bytes());
            bytes.extend(high.to_le_bytes());
        }
        bytes
    }

    fn blocks(&self, key: &KeyBytes, version: u64) -> bool {
        version <= self.floor
            || (self.entries.get(key))
                .is_some_and(|(low, high)| *low <= version && version <= *high)
    }

    fn covers(&self, key: &KeyBytes, low: u64, high: u64) -> bool {
        let from = low.max(self.floor.saturating_add(1));
        from > high
            || (self.entries.get(key))
                .is_some_and(|(held_low, held_high)| *held_low <= from && high <= *held_high)
    }

    fn raise(&mut self, floor: u64, plant: u8) {
        self.floor = self.floor.max(floor);
        let floor = self.floor;
        self.entries.retain(|_, (_, high)| *high > floor);
        if plant == 1 && floor != TOP {
            self.entries.pop_last();
        }
    }

    fn merge(
        &mut self,
        key: KeyBytes,
        low: u64,
        high: u64,
        cap: usize,
        at_cap: AtCap,
        plant: u8,
    ) -> bool {
        if high <= self.floor {
            return false;
        }
        let (held_low, held_high) = self.entries.get(&key).copied().unwrap_or((low, high));
        self.entries
            .insert(key, (held_low.min(low), held_high.max(high)));
        if self.entries.len() <= cap {
            return false;
        }
        match at_cap {
            AtCap::Saturate => self.raise(TOP, plant),
            AtCap::Floor { keep } => {
                let mut highs: Vec<u64> = self.entries.values().map(|(_, high)| *high).collect();
                highs.sort_unstable();
                self.raise(highs[highs.len() - keep - 1], plant);
            }
        }
        true
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Stop {
    Cut,
    Deposed,
}

#[derive(Default, Clone, Copy, Debug)]
struct Count {
    writes: u64,
    reads: u64,
    bytes_out: u64,
    units: u64,
    raises: u64,
    free: u64,
}

struct Tenure {
    client: Client<Shared, MemLog>,
    pages: u16,
    session: u64,
    cap: usize,
    at_cap: AtCap,
    plant: u8,
    known: Vec<Option<Read<CoveragePage>>>,
    budget: u64,
    behind: bool,
    count: Count,
}

fn page_number(key: &KeyBytes, pages: u16) -> u16 {
    page_of(key, NonZeroU16::new(pages).expect("pages"))
}

impl Tenure {
    fn new(store: &Shared, pages: u16, session: u64, cap: usize, at_cap: AtCap, plant: u8) -> Self {
        Self {
            client: Client::open(store.clone(), MemLog::default()).expect("the log reloads"),
            pages,
            session,
            cap,
            at_cap,
            plant,
            known: vec![None; usize::from(pages)],
            budget: u64::MAX,
            behind: false,
            count: Count::default(),
        }
    }

    fn read(&mut self, page: u16) -> Result<Read<CoveragePage>, Stop> {
        if self.budget == 0 {
            return Err(Stop::Cut);
        }
        self.budget -= 1;
        self.count.reads += 1;
        Ok(self
            .client
            .read::<CoveragePage>(Key::Page(shard(), page))
            .expect("a read the double answers"))
    }

    fn write(
        &mut self,
        read: &Read<CoveragePage>,
        next: CoveragePage,
    ) -> Result<Option<Read<CoveragePage>>, Stop> {
        if self.budget == 0 && !self.behind {
            return Err(Stop::Cut);
        }
        let len = next.encoded_len().max(read.value().encoded_len());
        self.count.writes += 1;
        self.count.bytes_out += next.encoded_len() as u64;
        self.count.units += len.max(1).div_ceil(1024) as u64;
        let outcome = match self.client.replace(read, next) {
            Ok(written) => Some(written),
            Err(StoreError::Refused(_)) => None,
            Err(other) => panic!("a write ended {other:?}"),
        };
        if self.budget == 0 {
            return Err(Stop::Cut);
        }
        self.budget -= 1;
        Ok(outcome)
    }

    fn fence_all(&mut self) -> Result<(), Stop> {
        for page in 0..self.pages {
            let read = self.read(page)?;
            if read.value().fence > self.session {
                return Err(Stop::Deposed);
            }
            let mut held = Floored::decode(&read.value().entries);
            if self.plant == 2 {
                held.floor = 0;
            }
            let next = CoveragePage {
                fence: self.session,
                entries: held.encode(),
                ..read.value().clone()
            };
            match self.write(&read, next)? {
                Some(written) => self.known[usize::from(page)] = Some(written),
                None => return Err(Stop::Deposed),
            }
        }
        Ok(())
    }

    fn page(&self, page: u16) -> Floored {
        Floored::decode(
            &self.known[usize::from(page)]
                .as_ref()
                .expect("a fenced page")
                .value()
                .entries,
        )
    }

    fn covers(&self, key: &KeyBytes, low: u64, high: u64) -> bool {
        self.page(page_number(key, self.pages))
            .covers(key, low, high)
    }

    fn cover(&mut self, entries: &[(KeyBytes, u64, u64)]) -> Result<(), Stop> {
        let page = page_number(&entries[0].0, self.pages);
        let read = self.known[usize::from(page)]
            .clone()
            .expect("a fenced page");
        let held = Floored::decode(&read.value().entries);
        let mut next = held.clone();
        let mut raised = false;
        for (key, low, high) in entries {
            raised |= next.merge(*key, *low, *high, self.cap, self.at_cap, self.plant);
        }
        if next == held {
            self.count.free += 1;
            return Ok(());
        }
        if self.plant == 5 && !raised {
            next.floor = 0;
        }
        self.count.raises += u64::from(raised);
        let value = CoveragePage {
            fence: self.session,
            entries: next.encode(),
            ..read.value().clone()
        };
        match self.write(&read, value)? {
            Some(written) => {
                self.known[usize::from(page)] = Some(written);
                Ok(())
            }
            None => Err(Stop::Deposed),
        }
    }
}

fn create_pages(store: &Shared, pages: u16) {
    let mut raw = store.clone();
    for page in 0..pages {
        let created = raw.write(
            &Key::Page(shard(), page),
            &Write::Create(CoveragePage::default().encode()),
        );
        assert!(matches!(created, Outcome::Committed(_)), "{created:?}");
    }
}

fn stored(store: &Shared, pages: u16) -> Vec<Floored> {
    let mut client = Client::open(store.clone(), MemLog::default()).expect("the log reloads");
    (0..pages)
        .map(|page| {
            let read = client
                .read::<CoveragePage>(Key::Page(shard(), page))
                .expect("a stored page");
            Floored::decode(&read.value().entries)
        })
        .collect()
}

fn fields(name: &str) -> Vec<(String, u64)> {
    let text = std::env::var(name).unwrap_or_default();
    let parts = text.split(',').filter(|part| !part.is_empty());
    parts
        .map(|part| {
            let (field, value) = part.split_once('=').expect("name=value");
            (field.to_owned(), value.parse().expect("a number"))
        })
        .collect()
}

#[derive(Default, Debug)]
struct Sweep {
    tenures: u64,
    cuts_ahead: u64,
    cuts_behind: u64,
    acks: u64,
    free: u64,
    raises: u64,
    zombies: u64,
    zombies_free: u64,
    checks: u64,
    floored: u64,
    left: u64,
}

struct Oracle {
    pool: Vec<KeyBytes>,
    pages: u16,
    vmax: u64,
    prior: Vec<BTreeSet<(usize, u64)>>,
    acked: Vec<(KeyBytes, u64, u64)>,
}

impl Oracle {
    fn check(&mut self, store: &Shared, sweep: &mut Sweep) -> Result<(), &'static str> {
        let now = stored(store, self.pages);
        sweep.checks += 1;
        for (page, held) in now.iter().enumerate() {
            let mut blocked = BTreeSet::new();
            for (at, key) in self.pool.iter().enumerate() {
                if usize::from(page_number(key, self.pages)) == page {
                    blocked.extend(
                        (1..=self.vmax)
                            .filter(|version| held.blocks(key, *version))
                            .map(|v| (at, v)),
                    );
                }
            }
            if !self.prior[page].is_subset(&blocked) {
                return Err("a commit shrank a page's blocked set");
            }
            self.prior[page] = blocked;
        }
        for (key, low, high) in &self.acked {
            let held = &now[usize::from(page_number(key, self.pages))];
            if !held.covers(key, *low, *high) {
                return Err("an acknowledged pair is not blocked by its stored page");
            }
        }
        Ok(())
    }
}

fn history(seed: u64, plant: u8, sweep: &mut Sweep) -> Result<(), &'static str> {
    let mut rng = Rng(seed.wrapping_mul(1_000_003));
    let (pages, cap, at_cap) = (2_u16, 8_usize, AtCap::Floor { keep: 4 });
    let pool: Vec<KeyBytes> = (0..24).map(|n| key_of(seed * 100 + n)).collect();
    let store = Shared::new();
    create_pages(&store, pages);
    let prior = vec![BTreeSet::new(); usize::from(pages)];
    let mut oracle = Oracle {
        pool: pool.clone(),
        pages,
        vmax: 130,
        prior,
        acked: Vec::new(),
    };
    let tenures = 2 + rng.below(3);
    let mut clock = 1_u64;
    let mut zombie: Option<Tenure> = None;
    for session in 1..=tenures {
        let mut tenure = Tenure::new(&store, pages, session, cap, at_cap, plant);
        sweep.tenures += 1;
        if session != tenures {
            tenure.budget = 1 + rng.below(40);
            tenure.behind = rng.below(2) == 1;
        }
        let mut ended = tenure.fence_all();
        oracle.check(&store, sweep)?;
        if ended.is_ok() {
            for (key, low, high) in &oracle.acked {
                if !tenure.covers(key, *low, *high) {
                    return Err("a complete tenure does not block an earlier acknowledged pair");
                }
            }
            if let Some(mut old) = zombie.take() {
                let key = pool[rng.below(24) as usize];
                if old.known[usize::from(page_number(&key, pages))].is_some() {
                    (old.budget, old.behind) = (4, false);
                    let (writes, free) = (old.count.writes, old.count.free);
                    sweep.zombies += 1;
                    match old.cover(&[(key, 1, clock)]) {
                        Ok(()) if old.count.free > free => sweep.zombies_free += 1,
                        Ok(()) => return Err("a deposed tenure committed a coverage write"),
                        Err(_) => assert!(old.count.writes > writes, "a refused write was sent"),
                    }
                    oracle.check(&store, sweep)?;
                }
            }
        }
        for _ in 0..30 {
            if ended.is_err() {
                break;
            }
            clock += rng.below(2);
            let first = pool[rng.below(24) as usize];
            let page = page_number(&first, pages);
            let mut entries = Vec::new();
            for n in 0..1 + rng.below(3) {
                let key = if n == 0 {
                    first
                } else {
                    pool[rng.below(24) as usize]
                };
                if page_number(&key, pages) != page {
                    continue;
                }
                entries.push(match rng.below(20) {
                    0..=11 => (key, 1, clock),
                    12..=16 => (key, clock, clock),
                    _ => (key, 1, 1 + rng.below(clock)),
                });
            }
            let (free, raises) = (tenure.count.free, tenure.count.raises);
            ended = tenure.cover(&entries);
            if ended.is_ok() {
                sweep.acks += entries.len() as u64;
                sweep.free += tenure.count.free - free;
                sweep.raises += tenure.count.raises - raises;
                if !entries
                    .iter()
                    .all(|(key, low, high)| tenure.covers(key, *low, *high))
                {
                    return Err("a tenure does not block the pair it acknowledged");
                }
                oracle.acked.extend(entries);
            }
            oracle.check(&store, sweep)?;
        }
        match ended {
            Err(Stop::Deposed) => return Err("a tenure with no successor was deposed"),
            Err(Stop::Cut) if tenure.behind => sweep.cuts_behind += 1,
            Err(Stop::Cut) => sweep.cuts_ahead += 1,
            Ok(()) => {}
        }
        zombie = Some(tenure);
    }
    let end = stored(&store, pages);
    sweep.floored += end
        .iter()
        .filter(|page| page.floor != 0 && page.floor != TOP)
        .count() as u64;
    for (key, _, high) in &oracle.acked {
        let held = &end[usize::from(page_number(key, pages))];
        sweep.left += u64::from(!held.entries.contains_key(key) && *high <= held.floor);
    }
    Ok(())
}

#[test]
fn floor_sweep() {
    SHRINKS.with(|held| held.set(true));
    let unset = std::env::var_os("OEIC_FLOOR").is_none();
    let (mut seeds, mut plant) = (if unset { 100_u64 } else { 2000_u64 }, 0_u64);
    for (field, value) in fields("OEIC_FLOOR") {
        match field.as_str() {
            "seeds" => seeds = value,
            "plant" => plant = value,
            other => panic!("unknown field {other}"),
        }
    }
    let mut sweep = Sweep::default();
    let mut kinds: BTreeMap<&'static str, (u64, u64)> = BTreeMap::new();
    for seed in 1..=seeds {
        if let Err(kind) = history(seed, plant as u8, &mut sweep) {
            let entry = kinds.entry(kind).or_insert((0, seed));
            entry.0 += 1;
        }
    }
    let failed: u64 = kinds.values().map(|(count, _)| count).sum();
    println!("SWEEP plant={plant} seeds={seeds} failed={failed} {sweep:?}");
    for (kind, (count, first)) in &kinds {
        println!("SWEEP-KIND plant={plant} count={count} first_seed={first} kind={kind}");
    }
    if plant == 0 {
        assert_eq!(failed, 0, "the rule lost a pair");
    } else {
        assert!(failed > 0, "the planted form passed every seed");
    }
}

#[test]
fn floor_life() {
    if std::env::var_os("OEIC_FLOOR").is_none() {
        return;
    }
    SHRINKS.with(|held| held.set(true));
    let (mut form, mut keep, mut cap_bytes, mut count, mut batch) =
        (1_u64, 0_u64, 409_600_u64, 85_320_u64, 64_u64);
    for (field, value) in fields("OEIC_FLOOR") {
        match field.as_str() {
            "form" => form = value,
            "keep" => keep = value,
            "cap" => cap_bytes = value,
            "count" => count = value,
            "batch" => batch = value,
            other => panic!("unknown field {other}"),
        }
    }
    let fixed = CoveragePage::default().encoded_len();
    let room = (cap_bytes as usize - fixed) / ENTRY_LEN - 1;
    let keep = if keep == 0 { room / 2 } else { keep as usize };
    let at_cap = if form == 0 {
        AtCap::Saturate
    } else {
        AtCap::Floor { keep }
    };
    let store = Shared::new();
    create_pages(&store, 1);
    let mut tenure = Tenure::new(&store, 1, 1, room, at_cap, 0);
    tenure.fence_all().expect("a first fence");
    let (mut acked, mut next_admitted, mut now_admitted, mut one_admitted, mut probes) =
        (0_u64, 0_u64, 0_u64, 0_u64, 0_u64);
    let (mut max_bytes, mut sum_bytes, mut sampled) = (0_u64, 0_u64, 0_u64);
    let mut at = 0_u64;
    while at < count {
        let upto = (at + batch).min(count);
        let entries: Vec<(KeyBytes, u64, u64)> =
            (at..upto).map(|n| (key_of(n), 1, n + 1)).collect();
        tenure.cover(&entries).expect("a live tenure's write");
        acked += entries.len() as u64;
        let page = tenure.page(0);
        assert!(
            entries
                .iter()
                .all(|(key, low, high)| page.covers(key, *low, *high)),
            "an acknowledged pair"
        );
        next_admitted += entries
            .iter()
            .filter(|(key, _, high)| !page.blocks(key, high + 1))
            .count() as u64;
        let other = key_of(1 << 40 | at);
        probes += 1;
        now_admitted += u64::from(!page.blocks(&other, upto + 1));
        one_admitted += u64::from(!page.blocks(&other, 1));
        let bytes = tenure.known[0]
            .as_ref()
            .expect("a known page")
            .value()
            .encoded_len() as u64;
        (max_bytes, sum_bytes, sampled) = (max_bytes.max(bytes), sum_bytes + bytes, sampled + 1);
        at = upto;
    }
    let end = stored(&store, 1).remove(0);
    let count_of = tenure.count;
    println!(
        "LIFE form={form} keep={keep} room={room} count={count} batch={batch} acked={acked} next_admitted={next_admitted} \
         probes={probes} probe_now_admitted={now_admitted} probe_one_admitted={one_admitted} writes={} free={} raises={} \
         bytes_out={} units={} max_bytes={max_bytes} mean_bytes={} end_floor={} end_entries={}",
        count_of.writes,
        count_of.free,
        count_of.raises,
        count_of.bytes_out,
        count_of.units,
        sum_bytes / sampled.max(1),
        end.floor,
        end.entries.len(),
    );
}

#[derive(Default, Clone, Copy)]
struct Tally {
    reads: u64,
    hits: u64,
    puts: u64,
    refused: u64,
    saves: u64,
    next_ok: u64,
}

#[test]
fn floor_service() {
    if std::env::var_os("OEIC_FLOOR").is_none() {
        return;
    }
    let (mut way, mut form, mut zipf, mut keys, mut room) =
        (2_u64, 1_u64, 0_u64, 34_128_u64, 8_532_u64);
    let (mut saves, mut reads, mut keep, mut seed) = (85_320_u64, 10_u64, 0_u64, 1_u64);
    let (mut ttl, mut clock) = (0_u64, 0_u64);
    for (field, value) in fields("OEIC_FLOOR") {
        match field.as_str() {
            "way" => way = value,
            "form" => form = value,
            "zipf" => zipf = value,
            "keys" => keys = value,
            "room" => room = value,
            "saves" => saves = value,
            "reads" => reads = value,
            "keep" => keep = value,
            "seed" => seed = value,
            "ttl" => ttl = value,
            "clock" => clock = value,
            other => panic!("unknown field {other}"),
        }
    }
    let room = room as usize;
    let keep = if keep == 0 { room / 2 } else { keep as usize };
    let at_cap = if form == 0 {
        AtCap::Saturate
    } else {
        AtCap::Floor { keep }
    };
    let names: Vec<KeyBytes> = (0..keys).map(key_of).collect();
    let mut cumulative = Vec::with_capacity(keys as usize);
    let mut total = 0.0_f64;
    for rank in 0..keys {
        total += if zipf == 0 {
            1.0
        } else {
            1.0 / (rank + 1) as f64
        };
        cumulative.push(total);
    }
    let mut rng = Rng(seed.wrapping_mul(7_919));
    let pick = |rng: &mut Rng| {
        let point = (rng.next() >> 11) as f64 / (1_u64 << 53) as f64 * total;
        cumulative
            .partition_point(|sum| *sum <= point)
            .min(keys as usize - 1)
    };
    let mut count = vec![1_u64; keys as usize];
    let mut saved: Vec<u64> = (1..=keys).collect();
    let mut resident: Vec<Option<u64>> = vec![None; keys as usize];
    let mut put_at = vec![0_u64; keys as usize];
    let (mut lost, mut expired) = (0_u64, 0_u64);
    let mut seq = keys;
    let mut page = Floored::default();
    let (mut all, mut last) = (Tally::default(), Tally::default());
    let (mut raises, mut max_entries, mut sum_entries) = (0_u64, 0_usize, 0_u64);
    let current = |way: u64, count: &[u64], saved: &[u64], seq: u64, key: usize| match way {
        0 | 3 => count[key],
        1 => saved[key],
        _ => seq,
    };
    for save in 0..saves {
        let tail = save >= saves - saves / 10;
        let key = pick(&mut rng);
        seq += 1;
        let high = if way == 2 {
            seq - 1
        } else {
            current(way, &count, &saved, seq, key)
        };
        if clock == 1 && seq > ttl + 1 {
            page.raise(seq - ttl - 1, 0);
        }
        raises += u64::from(page.merge(names[key], 1, high, room, at_cap, 0));
        assert!(
            page.covers(&names[key], 1, high),
            "an acknowledged interval"
        );
        resident[key] = resident[key].filter(|version| *version > high);
        (count[key], saved[key]) = (count[key] + 1, seq);
        let next_ok = !page.blocks(&names[key], current(way, &count, &saved, seq, key));
        (max_entries, sum_entries) = (
            max_entries.max(page.entries.len()),
            sum_entries + page.entries.len() as u64,
        );
        for tally in [Some(&mut all), tail.then_some(&mut last)]
            .into_iter()
            .flatten()
        {
            tally.saves += 1;
            tally.next_ok += u64::from(next_ok);
        }
        for _ in 0..reads {
            let key = pick(&mut rng);
            let live = resident[key].is_some() && (ttl == 0 || seq - put_at[key] <= ttl);
            let admitted = resident[key].is_some_and(|version| !page.blocks(&names[key], version));
            let hit = live && admitted;
            lost += u64::from(live && !admitted);
            expired += u64::from(resident[key].is_some() && !live);
            let version = current(way, &count, &saved, seq, key);
            let refused = !hit && page.blocks(&names[key], version);
            if !hit {
                resident[key] = (!refused).then_some(version);
                put_at[key] = seq;
            }
            if refused && way == 3 && page.floor != TOP {
                count[key] = page.floor + 1;
            }
            for tally in [Some(&mut all), tail.then_some(&mut last)]
                .into_iter()
                .flatten()
            {
                tally.reads += 1;
                tally.hits += u64::from(hit);
                tally.puts += u64::from(!hit);
                tally.refused += u64::from(refused);
            }
        }
    }
    let blocked = (0..keys as usize)
        .filter(|key| page.blocks(&names[*key], current(way, &count, &saved, seq, *key)))
        .count();
    println!(
        "SERVICE way={way} form={form} zipf={zipf} keys={keys} room={room} keep={keep} seed={seed} saves={} next_ok={} \
         reads={} hits={} puts={} refused={} last_saves={} last_next_ok={} last_reads={} last_hits={} last_puts={} \
         last_refused={} blocked_keys={blocked} raises={raises} max_entries={max_entries} mean_entries={} floor={} seq={seq} \
         ttl={ttl} clock={clock} lost_hits={lost} expired={expired}",
        all.saves,
        all.next_ok,
        all.reads,
        all.hits,
        all.puts,
        all.refused,
        last.saves,
        last.next_ok,
        last.reads,
        last.hits,
        last.puts,
        last.refused,
        sum_entries / saves.max(1),
        page.floor,
    );
}
