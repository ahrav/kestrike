use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, VecDeque};
use std::hash::Hasher;

use super::budget::WorkBudget;
use super::config::{StorageConfig, ValidatedConfig};
use super::layout::AllocationLayout;
use super::owner::Storage;
use super::placement::PlacementConfig;
use super::publish_tests::{PAGE, RETRIES, TRIES, index_config, storage_config};
use super::recovery::CaptureEntry;
use super::recovery::checkpoint::{Checkpoint, UNIT_LEN, encode};
use super::reserve::ReserveError;
use super::test_platform::TestPlatform;
use super::volume::VolumeWatermarks;
use super::{LookupError, Maintained};
use crate::index::{IndexConfig, Key};
use crate::net::ownership::Shard;
use crate::storage::IO_UNIT;
use crate::storage::record::Crc32c;

const METADATA_CAP: usize = 48;
const BODY_CAP: usize = super::geometry::EXTENT_PAYLOAD as usize - METADATA_CAP;
const ROW: usize = 96;
const ROWS: usize = 41;
const ROWS_AT: usize = 8;
const SESSION: u64 = super::volume_fixture::SESSION;

pub(super) fn number(name: &str, default: u64) -> u64 {
    std::env::var(name).map_or(default, |text| text.parse().expect("a number"))
}

pub(super) fn word(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.to_owned())
}

pub(super) fn generous() -> WorkBudget {
    WorkBudget::new(1 << 16)
}

fn config(units: usize, slots: usize, marks: Option<VolumeWatermarks>) -> StorageConfig {
    let mut volume = crate::storage::test_volume(units * IO_UNIT, slots);
    volume.maintenance = marks;
    volume.alloc_search_words = crate::storage::work_bound(units as u64, slots, 64);
    StorageConfig {
        lease_limit: 64,
        body_cap: BODY_CAP,
        metadata_cap: Some(METADATA_CAP),
        engine_budget: 1 << 36,
        volume,
        ..storage_config(slots)
    }
}

pub(super) fn validated(units: usize, slots: usize) -> ValidatedConfig {
    let unwatched = config(units, slots, None)
        .validate()
        .expect("the unwatched config");
    let first = VolumeWatermarks {
        low_units: unwatched.placeable_ceiling(),
        min_free_slots: 1,
        retired_units: 2 * unwatched.largest_geometry().total_units() + 1,
    };
    let low_units = config(units, slots, Some(first))
        .validate()
        .expect("the config at the ceiling")
        .structural_floor(1)
        .expect("a floor");
    let marks = VolumeWatermarks { low_units, ..first };
    config(units, slots, Some(marks))
        .validate()
        .expect("the config at the floor")
}

pub(super) fn storage(validated: &ValidatedConfig, slots: usize) -> Storage<TestPlatform> {
    let limits = [slots];
    let fills = [4usize];
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&limits, (1, 1), 1)
    };
    let index = index.validate(validated).expect("the index config");
    let placement = PlacementConfig { control_home: 0 };
    let storage =
        match Storage::initialize_indexed(validated, index, &placement, TestPlatform::heap(PAGE)) {
            Ok(storage) => storage,
            Err(failure) => panic!("storage: {:?}", failure.error),
        };
    storage.platform.ticks(&[Some(1)]);
    storage
}

pub(super) fn bodies(validated: &ValidatedConfig, metadata: usize) -> Vec<usize> {
    let units_of = |body: usize| {
        validated
            .layout(Some(metadata), Some(body))
            .expect("a layout")
            .units()
    };
    let mut bodies = vec![0usize; 64];
    for (units, slot) in bodies.iter_mut().enumerate().skip(1) {
        let (mut low, mut high) = (0usize, BODY_CAP);
        while low < high {
            let middle = (low + high).div_ceil(2);
            if units_of(middle) <= units {
                low = middle
            } else {
                high = middle - 1
            }
        }
        assert_eq!(units_of(low), units, "a body of {units} units");
        *slot = low;
    }
    bodies
}

fn splitmix(state: u64) -> u64 {
    let mut z = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

pub(super) fn draw(seed: u64, c: u64, i: u64) -> u64 {
    let counter = (c << 40).wrapping_add(i);
    splitmix(splitmix(counter) ^ splitmix(seed))
}

fn high(a: u64, b: u64) -> u64 {
    ((u128::from(a) * u128::from(b)) >> 64) as u64
}

pub(super) fn whole_rank(seed: u64, at: u64, keys: u64) -> u64 {
    let least = (0..3)
        .map(|turn| draw(seed, 2, at * 3 + turn))
        .min()
        .expect("a draw");
    let cube = high(high(least, least), least);
    let root = (u128::from((u128::from(least) << 64).isqrt() as u64) << 64).isqrt() as u64;
    high(high(cube, root), keys)
}

pub(super) fn key_of(id: u64) -> Key {
    let mut key = [0u8; 32];
    for (part, bytes) in key.as_chunks_mut::<8>().0.iter_mut().enumerate() {
        *bytes = draw(0x006b_6579, part as u64, id).to_le_bytes();
    }
    key
}

struct Object {
    id: u64,
    metadata: usize,
    body: usize,
}

struct Stream {
    kind: String,
    keys: u64,
    fresh_ppb: u64,
    seed: u64,
    fresh: u64,
    most_units: u64,
    bodies: Vec<usize>,
}

impl Stream {
    fn next(&mut self, at: u64) -> Object {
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
        Object {
            id,
            metadata: 4,
            body: self.bodies[units],
        }
    }
}

#[derive(Default, Clone, Copy)]
struct Counts {
    requests: u64,
    hits: u64,
    fills: u64,
    refused: u64,
    given: u64,
    evicted: u64,
}

struct Pool<'s> {
    storage: &'s Storage<TestPlatform>,
    placed: bool,
    order: HashMap<Key, u64>,
    counts: Counts,
}

impl Pool<'_> {
    fn fill(&mut self, object: &Object) -> Result<(), ReserveError> {
        let key = key_of(object.id);
        let mut allocation = if self.placed {
            let (live, root) = self.storage.live().ok_or(ReserveError::TornDown)?;
            let layout = AllocationLayout::new(
                Some(object.metadata),
                Some(object.body),
                root.metadata_cap,
                root.body_cap,
                &self.storage.record,
            )
            .expect("a layout");
            let fingerprint = self.storage.route(&key).expect("a route").fingerprint();
            self.storage
                .reserve_layout(live, layout, Some(fingerprint), &mut generous())?
        } else {
            self.storage
                .reserve(Some(object.metadata), Some(object.body), &mut generous())?
        };
        allocation.mark_written();
        let completed = match allocation.complete(key, u64::MAX, &mut generous()) {
            Ok(completed) => completed,
            Err((_, error)) => panic!("complete: {error:?}"),
        };
        match completed.publish(TRIES, &mut generous()) {
            Ok(_) => {
                self.counts.fills += 1;
                self.order.insert(key, self.counts.fills);
                Ok(())
            }
            Err((_, error)) => panic!("publish: {error:?}"),
        }
    }

    fn maintain(&mut self) {
        let report = match self.storage.maintain(&mut generous()) {
            Ok(Maintained::Open(report)) => report,
            other => panic!("maintain: {other:?}"),
        };
        self.counts.evicted += report.evicted as u64;
    }

    fn request(&mut self, reader: &mut super::Registration<'_, TestPlatform>, object: &Object) {
        self.counts.requests += 1;
        match reader.lookup(&key_of(object.id), RETRIES, &mut generous()) {
            Ok(lease) => {
                drop(lease);
                self.counts.hits += 1;
                return;
            }
            Err(LookupError::Missing) => {}
            Err(other) => panic!("lookup: {other:?}"),
        }
        for attempt in 0..4 {
            match self.fill(object) {
                Ok(()) => return,
                Err(_) => {
                    self.counts.refused += u64::from(attempt == 0);
                    self.maintain();
                }
            }
        }
        self.counts.given += 1;
    }
}

pub(super) fn walk(storage: &Storage<TestPlatform>, slots: usize) -> (Vec<CaptureEntry>, Vec<u64>) {
    let counter = storage
        .start_capture(slots, true, slots)
        .expect("a pass starts");
    let mut entries = Vec::new();
    loop {
        let visited = storage
            .capture_visit(counter, 4096, |entry| entries.push(entry.clone()))
            .expect("a visit");
        if visited == 0 {
            break;
        }
    }
    assert!(
        storage
            .capture_saved(counter)
            .expect("the side list")
            .is_empty()
    );
    let mut held = storage.pool().capture_lock().expect("the capture lock");
    drop(held.finish());
    let steps = entries
        .iter()
        .map(|entry| {
            storage
                .pool()
                .capture_step(&held, (entry.allocation >> 32) as usize)
        })
        .collect();
    drop(held);
    (entries, steps)
}

fn hashed(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    hasher.write(bytes);
    hasher.finish()
}

fn checkpoint(capture: u32) -> Checkpoint {
    Checkpoint {
        shard: Shard::new(7).expect("a shard"),
        session: SESSION,
        capture,
    }
}

fn payload_start(crc: Crc32c, entries: &[CaptureEntry]) -> usize {
    let one = &entries[..1];
    let rows = one[0].extents.len() as u64;
    let first = encode(crc, checkpoint(1), one, u32::MAX).expect("an encode");
    let second = encode(crc, checkpoint(2), one, u32::MAX).expect("an encode");
    let mut pattern = Vec::new();
    pattern.extend_from_slice(&rows.to_le_bytes());
    pattern.extend_from_slice(&1u64.to_le_bytes());
    pattern.extend_from_slice(&2u32.to_le_bytes());
    let start = (0..UNIT_LEN - pattern.len())
        .find(|&at| first[0][at..at + pattern.len()] == pattern[..])
        .expect("unit 0 holds its counts");
    assert_eq!(
        first[0][start..],
        second[0][start..],
        "a payload names no pass"
    );
    assert_eq!(
        first[1][start..],
        second[1][start..],
        "a payload names no pass"
    );
    assert_ne!(
        first[1][..start],
        second[1][..start],
        "a header names its pass"
    );
    start
}

struct Forms {
    members: usize,
    rows: usize,
    present: Vec<u64>,
    tags: Vec<u64>,
    placed: Vec<Vec<u64>>,
    held: Vec<Vec<u32>>,
    timed: HashMap<u64, u64>,
    live: Vec<u64>,
    marks: Vec<u64>,
}

fn forms(
    crc: Crc32c,
    start: usize,
    capture: u32,
    (entries, steps): (&[CaptureEntry], &[u64]),
    (slots, groups): (usize, &[usize]),
    order: &HashMap<Key, u64>,
) -> Forms {
    let units = encode(crc, checkpoint(capture), entries, u32::MAX).expect("an encode");
    let present: Vec<u64> = units[1..]
        .iter()
        .map(|unit| hashed(&unit[start..]))
        .collect();
    let mut tags = vec![0u64; slots];
    let mut placed: Vec<Vec<u64>> = groups
        .iter()
        .map(|&group| vec![0u64; slots.div_ceil(group)])
        .collect();
    let mut held: Vec<Vec<u32>> = groups
        .iter()
        .map(|&group| vec![0u32; slots.div_ceil(group)])
        .collect();
    let mut live = Vec::with_capacity(entries.len());
    let mut marks = vec![0u64; slots];
    let mut stepped = Vec::with_capacity(entries.len());
    let (mut row, mut before) = (0usize, None);
    for (entry, &step) in entries.iter().zip(steps) {
        let slot = (entry.allocation >> 32) as usize;
        assert!(
            before.is_none_or(|before| before < slot),
            "a walk is in slot order"
        );
        before = Some(slot);
        tags[slot] = entry.allocation;
        let sequence = *order.get(&entry.key).expect("a member was filled");
        live.push(sequence);
        stepped.push((sequence, step));
        for extent in 0..entry.extents.len() {
            let unit = &units[1 + row / ROWS];
            let at = start + ROWS_AT + (row % ROWS) * ROW;
            let bytes = &unit[at..at + ROW];
            assert!(
                extent > 0 || bytes[..32] == entry.key,
                "a row starts with its key"
            );
            let hash = hashed(bytes);
            marks[slot] = splitmix(marks[slot] ^ hash);
            for (which, &group) in groups.iter().enumerate() {
                let place = slot / group;
                placed[which][place] = splitmix(placed[which][place] ^ hash);
                held[which][place] += 1;
            }
            row += 1;
        }
    }
    live.sort_unstable();
    stepped.sort_unstable();
    assert!(
        stepped.windows(2).all(|pair| pair[0].1 < pair[1].1),
        "the step words order the members as their fills came"
    );
    let mut timed = HashMap::new();
    for &sequence in &live {
        let group = timed.entry(sequence / ROWS as u64).or_insert(0u64);
        *group = splitmix(*group ^ sequence);
    }
    Forms {
        members: entries.len(),
        rows: row,
        present,
        tags,
        placed,
        held,
        timed,
        live,
        marks,
    }
}

fn differ(now: &[u64], then: &[u64]) -> usize {
    let shared = now.len().min(then.len());
    (0..shared).filter(|&at| now[at] != then[at]).count() + now.len().max(then.len()) - shared
}

fn differ_timed(now: &HashMap<u64, u64>, then: &HashMap<u64, u64>) -> usize {
    now.iter()
        .filter(|&(group, hash)| then.get(group) != Some(hash))
        .count()
}

pub(super) struct Leaves {
    pub(super) least: usize,
    pub(super) last: u64,
    pub(super) leaves: Vec<Vec<u64>>,
}

impl Leaves {
    pub(super) fn pass(&mut self, live: &[u64]) -> (usize, usize) {
        let mut dirty = vec![false; self.leaves.len()];
        for (leaf, dirty) in self.leaves.iter_mut().zip(dirty.iter_mut()) {
            let before = leaf.len();
            leaf.retain(|sequence| live.binary_search(sequence).is_ok());
            *dirty = leaf.len() != before;
        }
        let from = live.partition_point(|&sequence| sequence <= self.last);
        for &sequence in &live[from..] {
            match self.leaves.last_mut() {
                Some(leaf) if leaf.len() < ROWS => {
                    leaf.push(sequence);
                    *dirty.last_mut().expect("a flag a leaf") = true;
                }
                _ => {
                    self.leaves.push(vec![sequence]);
                    dirty.push(true);
                }
            }
        }
        self.last = live.last().copied().unwrap_or(self.last).max(self.last);
        let mut merged: Vec<(Vec<u64>, bool)> = Vec::new();
        for (leaf, dirty) in self.leaves.drain(..).zip(dirty) {
            if leaf.is_empty() {
                continue;
            }
            match merged.last_mut() {
                Some((before, flag))
                    if (before.len() < self.least || leaf.len() < self.least)
                        && before.len() + leaf.len() <= ROWS =>
                {
                    before.extend(leaf);
                    *flag = true;
                }
                _ => merged.push((leaf, dirty)),
            }
        }
        let written = merged.iter().filter(|(_, dirty)| *dirty).count();
        self.leaves = merged.into_iter().map(|(leaf, _)| leaf).collect();
        (written, self.leaves.len())
    }
}

#[test]
fn outside_probe_units_a_pass_repeats() {
    if std::env::var("OUTSIDE_PASS").is_err() {
        return;
    }
    let slots = number("OUTSIDE_PASS_SLOTS", 16_384) as usize;
    let units = number("OUTSIDE_PASS_UNITS", 2 * slots as u64) as usize;
    let validated = validated(units, slots);
    let storage = storage(&validated, slots);
    let mut stream = Stream {
        kind: word("OUTSIDE_PASS_STREAM", "fresh"),
        keys: number("OUTSIDE_PASS_KEYS", 2 * slots as u64),
        fresh_ppb: number("OUTSIDE_PASS_FRESH_PPB", 0),
        seed: number("OUTSIDE_PASS_SEED", 22),
        fresh: 0,
        most_units: number("OUTSIDE_PASS_MOST", 4),
        bodies: bodies(&validated, 4),
    };
    assert!(
        ["fresh", "uniform", "law"].contains(&stream.kind.as_str()),
        "a stream"
    );
    let claim = word("OUTSIDE_PASS_CLAIM", "placed");
    assert!(["placed", "cursor"].contains(&claim.as_str()), "a claim");
    let every = number("OUTSIDE_PASS_EVERY", 1_027);
    let passes = number("OUTSIDE_PASS_PASSES", 12);
    let warm = number("OUTSIDE_PASS_WARM", slots as u64);
    let least = number("OUTSIDE_PASS_LEAST", 21) as usize;
    let groups: Vec<usize> = word("OUTSIDE_PASS_GROUPS", "41,48")
        .split(',')
        .map(|group| group.parse().expect("a group"))
        .collect();
    let crc = Crc32c::detect();
    let mut reader = storage.register().expect("a reader");
    let mut pool = Pool {
        storage: &storage,
        placed: claim == "placed",
        order: HashMap::new(),
        counts: Counts::default(),
    };
    let mut at = 0u64;
    while pool.counts.evicted < warm {
        let object = stream.next(at);
        pool.request(&mut reader, &object);
        pool.maintain();
        at += 1;
        assert!(at < 1 << 34, "the pool came into service");
    }
    let counts = pool.counts;
    println!(
        "P slots {slots} units {units} stream {} claim {claim} keys {} fresh_ppb {} most_units {} seed {} every {every} passes {passes} least {least} groups {groups:?} warm: requests {} hits {} fills {} evicted {} refused {} given {}",
        stream.kind,
        stream.keys,
        stream.fresh_ppb,
        stream.most_units,
        stream.seed,
        counts.requests,
        counts.hits,
        counts.fills,
        counts.evicted,
        counts.refused,
        counts.given,
    );
    let mut history: VecDeque<Forms> = VecDeque::new();
    let mut start = None;
    let mut last = pool.counts;
    let mut loose = Leaves {
        least: 0,
        last: 0,
        leaves: Vec::new(),
    };
    let mut merged = Leaves {
        least,
        last: 0,
        leaves: Vec::new(),
    };
    for pass in 0..=passes {
        if pass > 0 {
            while (pool.counts.fills - last.fills) + (pool.counts.evicted - last.evicted) < every {
                let object = stream.next(at);
                pool.request(&mut reader, &object);
                pool.maintain();
                at += 1;
            }
        }
        let counts = pool.counts;
        let (entries, steps) = walk(&storage, slots);
        let start = *start.get_or_insert_with(|| payload_start(crc, &entries));
        let now = forms(
            crc,
            start,
            pass as u32 + 1,
            (&entries, &steps),
            (slots, &groups),
            &pool.order,
        );
        let mut line = format!(
            "C pass={pass} requests={} hits={} fills={} evicted={} members={} rows={} data_units={} t41.groups={}",
            counts.requests - last.requests,
            counts.hits - last.hits,
            counts.fills - last.fills,
            counts.evicted - last.evicted,
            now.members,
            now.rows,
            now.present.len(),
            now.timed.len(),
        );
        for steps in [1usize, 2, 4] {
            if let Some(then) = history.len().checked_sub(steps).map(|at| &history[at]) {
                line += &format!(
                    " b{steps}.changed={} b{steps}.present={}",
                    differ(&now.tags, &then.tags),
                    differ(&now.present, &then.present),
                );
                for (which, group) in groups.iter().enumerate() {
                    line += &format!(
                        " b{steps}.g{group}={}",
                        differ(&now.placed[which], &then.placed[which])
                    );
                }
                line += &format!(" b{steps}.t41={}", differ_timed(&now.timed, &then.timed));
                let moved = (0..slots)
                    .filter(|&slot| {
                        now.tags[slot] != 0
                            && now.tags[slot] == then.tags[slot]
                            && now.marks[slot] != then.marks[slot]
                    })
                    .count();
                let stood = (0..slots)
                    .filter(|&slot| now.tags[slot] != 0 && now.tags[slot] == then.tags[slot])
                    .count();
                line += &format!(" b{steps}.stood={stood} b{steps}.rewritten={moved}");
            }
        }
        let (written, total) = loose.pass(&now.live);
        line += &format!(" leaves0.written={written} leaves0.total={total}");
        let (written, total) = merged.pass(&now.live);
        line += &format!(" leaves{least}.written={written} leaves{least}.total={total}");
        println!("{line}");
        if pass == passes {
            for (which, group) in groups.iter().enumerate() {
                let held = &now.held[which];
                println!(
                    "G group {group} units {} occupied {} most_rows {} over_41 {} over_48 {} rows_over_41 {}",
                    held.len(),
                    held.iter().filter(|&&rows| rows > 0).count(),
                    held.iter().copied().max().unwrap_or(0),
                    held.iter().filter(|&&rows| rows > 41).count(),
                    held.iter().filter(|&&rows| rows > 48).count(),
                    held.iter()
                        .map(|&rows| u64::from(rows.saturating_sub(41)))
                        .sum::<u64>(),
                );
            }
            let span =
                now.live.last().copied().unwrap_or(0) - now.live.first().copied().unwrap_or(0);
            println!(
                "T sequence span {span} runs_of_41 {} held {}",
                span / ROWS as u64 + 1,
                now.timed.len()
            );
        }
        history.push_back(now);
        if history.len() > 4 {
            history.pop_front();
        }
        last = counts;
    }
}
