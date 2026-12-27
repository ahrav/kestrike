use std::collections::BTreeSet;

use super::tests::{SESSION, entries, entry, layout, load_limits, prefix};
use super::*;
use crate::failover::records::{
    FIRST_SLOT_UNIT, Layout, NamedCheckpoint, Suffix, UNIT_ENTRIES, delta_blocks,
};
use crate::storage::recovery::CaptureEntry;
use crate::storage::recovery::checkpoint::{Checkpoint, SlotLoad, Work, rows, run, units};
use crate::storage::recovery::checkpoint_tests::{canonical, routing};
use crate::storage::recovery::delta::{Block, Record};
use crate::storage::recovery::delta_tests::packed_as;
use crate::storage::recovery::key_pair_tests::{keyed, writer};
use crate::storage::store_tests::shard;

const UNIT: u64 = IO_UNIT as u64;

const STEPS: usize = 20_000;

const PATHS: usize = 120;

struct Slot {
    entries: Vec<CaptureEntry>,
    fresh: Vec<CaptureEntry>,
    layout: Layout,
    ck: NamedCheckpoint,
    ancestry: Vec<Suffix>,
    bytes: Vec<u8>,
    limits: LoadLimits,
    read_len: u64,
}

fn slot(data_units: u64, suffix: bool, read_len: u64) -> Slot {
    let count = (UNIT_ENTRIES * data_units) as usize;
    let entries = entries(count);
    assert_eq!(rows(&entries), count as u64, "premise: one row an entry");
    let slot_units = units(rows(&entries)) as u32;
    assert_eq!(u64::from(slot_units), data_units + 1, "premise: full units");
    let fresh: Vec<CaptureEntry> = (count..count + 20)
        .filter(|_| suffix)
        .map(|at| entry(at, 2, 8 * at as u64))
        .collect();
    let records: Vec<Record> = fresh.iter().cloned().map(Record::Insert).collect();
    let first = Block {
        shard: shard(),
        session: SESSION,
        lsn: 0,
    };
    let blocks = match suffix {
        true => packed_as(first, &records),
        false => Vec::new(),
    };
    let mut layout = layout(slot_units);
    layout.units += blocks.len() as u64;
    let checkpoint = Checkpoint {
        shard: shard(),
        session: SESSION,
        capture: 6,
    };
    let encoded = keyed(BlockWrite::Atomic, checkpoint, &entries, writer());
    let ck = NamedCheckpoint {
        slot: 0,
        session: SESSION,
        capture: 6,
        units: slot_units,
    };
    let mut bytes = prefix(&layout, 0, &encoded);
    let delta = (layout.units - delta_blocks(&layout)) as usize * IO_UNIT;
    for (at, block) in blocks.iter().enumerate() {
        bytes[delta + at * IO_UNIT..delta + (at + 1) * IO_UNIT].copy_from_slice(&block[..]);
    }
    let end = blocks.len() as u64;
    let ancestry: Vec<Suffix> = (suffix.then_some(Suffix {
        session: SESSION,
        start: 0,
        certified: end,
        end,
    }))
    .into_iter()
    .collect();
    Slot {
        limits: load_limits(count + fresh.len()),
        entries,
        fresh,
        layout,
        ck,
        ancestry,
        bytes,
        read_len,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Script {
    Unreadable,
    Covering,
    Once,
    Fails,
    Mixed,
    Torn,
    Damaged,
}

const SCRIPTS: [Script; 7] = [
    Script::Unreadable,
    Script::Covering,
    Script::Once,
    Script::Fails,
    Script::Mixed,
    Script::Torn,
    Script::Damaged,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Jobs {
    AtOnce,
    HeldBack,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Order {
    Each,
    Newest,
    Alternating,
}

#[derive(Clone, Debug)]
struct Config {
    scripts: Vec<(u32, Script)>,
    retries: Option<u32>,
    windows: usize,
    jobs: Jobs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Bytes,
    Unreadable,
    Failed,
}

struct Device<'a> {
    slot: &'a Slot,
    scripts: Vec<Option<Script>>,
    touched: Vec<u32>,
    delivered: Vec<bool>,
    alone: Vec<Vec<End>>,
    slot_reads: usize,
}

impl<'a> Device<'a> {
    fn new(slot: &'a Slot, config: &Config) -> Self {
        let units = slot.ck.units as usize;
        let mut scripts = vec![None; units];
        for &(unit, script) in &config.scripts {
            scripts[unit as usize] = Some(script);
        }
        Self {
            slot,
            scripts,
            touched: vec![0; units],
            delivered: vec![false; units],
            alone: vec![Vec::new(); units],
            slot_reads: 0,
        }
    }

    fn end_of(&mut self, unit: usize) -> End {
        let touch = self.touched[unit];
        self.touched[unit] += 1;
        match self.scripts[unit] {
            Some(Script::Unreadable) => End::Unreadable,
            Some(Script::Covering) if touch == 0 => End::Unreadable,
            Some(Script::Once) if touch <= 1 => End::Unreadable,
            Some(Script::Fails) if touch == 0 => End::Unreadable,
            Some(Script::Fails) if touch == 1 => End::Failed,
            Some(Script::Mixed) if touch == 1 => End::Failed,
            Some(Script::Mixed) => End::Unreadable,
            _ => End::Bytes,
        }
    }

    fn read(&mut self, reader: &mut SlotReader, range: DeviceRange) -> Taken {
        let slot = self.slot;
        let mut bytes = slot.bytes[range.start() as usize..range.end() as usize].to_vec();
        let delta = (slot.layout.units - delta_blocks(&slot.layout)) * UNIT;
        if range.start() >= delta {
            return reader.completed(range, bytes);
        }
        self.slot_reads += 1;
        let first = (range.start() / UNIT - FIRST_SLOT_UNIT) as usize;
        let count = range.byte_len() as usize / IO_UNIT;
        let mut end = End::Bytes;
        for unit in first..first + count {
            end = match (end, self.end_of(unit)) {
                (End::Unreadable, _) | (_, End::Unreadable) => End::Unreadable,
                (End::Failed, _) | (_, End::Failed) => End::Failed,
                (End::Bytes, End::Bytes) => End::Bytes,
            };
        }
        if count == 1 {
            self.alone[first].push(end);
        }
        match end {
            End::Unreadable => reader.unreadable(range),
            End::Failed => reader.failed(range),
            End::Bytes => {
                for (place, unit) in (first..first + count).enumerate() {
                    let torn = match self.scripts[unit] {
                        Some(Script::Torn) => !self.delivered[unit],
                        Some(Script::Damaged) => true,
                        _ => false,
                    };
                    if torn {
                        bytes[place * IO_UNIT + IO_UNIT - 1] ^= 1;
                    }
                    self.delivered[unit] = true;
                }
                reader.completed(range, bytes)
            }
        }
    }
}

struct Path {
    order: Order,
    choices: Vec<usize>,
    arity: Vec<usize>,
    at: usize,
}

impl Path {
    fn of(order: Order) -> Self {
        Self {
            order,
            choices: Vec::new(),
            arity: Vec::new(),
            at: 0,
        }
    }

    fn choose(&mut self, outstanding: usize) -> usize {
        let at = self.at;
        self.at += 1;
        match self.order {
            Order::Newest => outstanding - 1,
            Order::Alternating => (at % 2) * (outstanding - 1),
            Order::Each => {
                if at == self.choices.len() {
                    self.choices.push(0);
                    self.arity.push(outstanding);
                }
                self.choices[at].min(outstanding - 1)
            }
        }
    }

    fn advance(&mut self) -> bool {
        self.at = 0;
        while let (Some(last), Some(arity)) = (self.choices.pop(), self.arity.pop()) {
            if last + 1 < arity {
                self.choices.push(last + 1);
                self.arity.push(arity);
                return true;
            }
        }
        false
    }
}

struct Played {
    load: SlotLoad,
    alone: Vec<Vec<End>>,
    slot_reads: usize,
}

fn play(slot: &Slot, config: &Config, path: &mut Path) -> Result<Played, String> {
    let unlimited = EngineBudget::unlimited();
    let reader = SlotReader::with_read_len(
        (Crc32c::detect(), BlockWrite::Atomic),
        &slot.layout,
        shard(),
        (slot.ck, 0, &slot.ancestry),
        SESSION,
        (slot.limits, &unlimited),
        routing(4),
        (slot.read_len, config.windows),
    );
    let reader = reader.map_err(|refusal| format!("premise: {refusal:?}"))?;
    let mut reader = match config.retries {
        Some(retries) => reader.reading_units(retries),
        None => reader,
    };
    let mut device = Device::new(slot, config);
    let (mut flight, mut jobs, mut steps) = (Vec::new(), Vec::<Work>::new(), 0);
    loop {
        flight.extend(std::iter::from_fn(|| reader.next_read()));
        let mut ran = false;
        while config.jobs == Jobs::AtOnce || flight.is_empty() {
            let job = (jobs.pop())
                .or_else(|| reader.resume())
                .or_else(|| reader.decode().work());
            let Some(job) = job else {
                break;
            };
            reader.decode().landed(run(job));
            ran = true;
            steps += 1;
            if steps > STEPS {
                return Err("the jobs never end".to_owned());
            }
        }
        if ran {
            continue;
        }
        if flight.is_empty() {
            break;
        }
        steps += 1;
        if steps > STEPS {
            return Err("the reads never end".to_owned());
        }
        let range = flight.remove(path.choose(flight.len()));
        jobs.extend(device.read(&mut reader, range).job());
    }
    if !reader.done() || reader.waits() {
        let (done, waits) = (reader.done(), reader.waits());
        return Err(format!(
            "the reader stops with nothing to read or run: done={done} waits={waits}"
        ));
    }
    let load = reader.finish().ok_or("a helper failed")?;
    Ok(Played {
        load,
        alone: device.alone,
        slot_reads: device.slot_reads,
    })
}

fn window_of(slot: &Slot, unit: u32) -> u64 {
    (FIRST_SLOT_UNIT + u64::from(unit)) * UNIT / slot.read_len
}

fn alone_in_its_window(slot: &Slot, unit: u32) -> bool {
    let same = |other: &u32| window_of(slot, *other) == window_of(slot, unit);
    (0..slot.ck.units).filter(same).count() == 1
}

#[derive(Debug, PartialEq, Eq)]
struct Expect {
    hold: bool,
    lost: BTreeSet<u32>,
    failed: BTreeSet<u32>,
}

fn expect(slot: &Slot, config: &Config) -> Expect {
    let (mut hold, mut lost, mut failed) = (false, BTreeSet::new(), BTreeSet::new());
    for &(unit, script) in &config.scripts {
        let single = alone_in_its_window(slot, unit);
        let beside = |other: &(u32, Script)| {
            other.0 != unit
                && window_of(slot, other.0) == window_of(slot, unit)
                && matches!(other.1, Script::Unreadable | Script::Once)
        };
        let loses = match (config.retries, script) {
            (_, Script::Damaged) if config.scripts.iter().any(beside) => None,
            (_, Script::Damaged) => {
                failed.insert(unit);
                Some(false)
            }
            (None, _) | (_, Script::Torn) => None,
            (Some(_), Script::Unreadable) => Some(true),
            (Some(retries), Script::Covering) => match single {
                true => (retries == 0).then_some(true),
                false => Some(false),
            },
            (Some(retries), Script::Once) => (retries < 1 + u32::from(single)).then_some(true),
            (Some(retries), Script::Fails | Script::Mixed) => {
                (single && retries == 0).then_some(true)
            }
        };
        match loses {
            None => hold = true,
            Some(true) if unit == 0 => hold = true,
            Some(true) => _ = lost.insert(unit),
            Some(false) => {}
        }
    }
    hold |= lost.len() as u64 > slot.read_len / UNIT;
    let gone = lost.len() + failed.iter().filter(|unit| **unit > 0).count();
    hold |= !lost.is_empty() && gone == slot.ck.units as usize - 1;
    Expect { hold, lost, failed }
}

fn judged(slot: &Slot, config: &Config, played: &Played) -> Result<(), String> {
    let (expect, load) = (expect(slot, config), &played.load);
    let set = |units: &[u32]| units.iter().copied().collect::<BTreeSet<u32>>();
    let (unread, failed) = match &load.damage {
        Some(damage) => (set(&damage.unread), set(&damage.failed)),
        None => (BTreeSet::new(), BTreeSet::new()),
    };
    let lost = set(&load.lost);
    let budget = config.retries.map_or(0, |retries| retries as usize + 1);
    for &unit in &lost {
        let alone = &played.alone[unit as usize];
        let failed_each = alone.len() == budget && alone.iter().all(|end| *end == End::Unreadable);
        if unit == 0 || config.retries.is_none() || !failed_each {
            return Err(format!("unit {unit} is lost behind the reads {alone:?}"));
        }
    }
    if lost.len() as u64 > slot.read_len / UNIT {
        return Err(format!("{} units are lost", lost.len()));
    }
    let gone = |at: usize| {
        let unit = (at as u64 / UNIT_ENTRIES) as u32 + 1;
        lost.contains(&unit) || unread.contains(&unit) || failed.contains(&unit)
    };
    let kept = (slot.entries.iter().enumerate()).filter(|(at, _)| !gone(*at));
    let kept = kept.map(|(_, entry)| entry.clone());
    let kept = canonical(kept.chain(slot.fresh.iter().cloned()).collect());
    let chunks = load.shards.iter().flatten();
    let held = canonical(
        chunks
            .flat_map(|chunk| chunk.captured())
            .map(|held| held.0)
            .collect(),
    );
    if held != kept {
        let (held, kept) = (held.len(), kept.len());
        return Err(format!(
            "the load holds {held} entries where its units leave {kept}"
        ));
    }
    let windows: BTreeSet<u64> = (0..slot.ck.units)
        .map(|unit| window_of(slot, unit))
        .collect();
    let most = 2 * windows.len() + slot.ck.units as usize * budget.max(1);
    if played.slot_reads > most {
        return Err(format!(
            "{} slot reads, the bound is {most}",
            played.slot_reads
        ));
    }
    let whole = unread.is_empty() && failed == expect.failed && load.installable();
    let refused = failed.is_empty() && load.verdict != Ok(());
    match expect.hold {
        true if load.installable() => Err(format!(
            "an installable load where the rule holds: {lost:?}"
        )),
        false if !whole || lost != expect.lost || refused => Err(format!(
            "lost {lost:?} unread {unread:?} failed {failed:?} verdict {:?}, the rule gives {expect:?}",
            load.verdict
        )),
        _ => Ok(()),
    }
}

#[derive(Debug, Default)]
struct Tally {
    configs: usize,
    sequences: usize,
    held: usize,
    lost_units: usize,
}

fn configs(positions: &[u32], windows: &[usize]) -> Vec<Config> {
    let mut scripts: Vec<Vec<(u32, Script)>> = Vec::new();
    for (at, &unit) in positions.iter().enumerate() {
        scripts.extend(SCRIPTS.map(|script| vec![(unit, script)]));
        for &other in &positions[at + 1..] {
            for first in SCRIPTS {
                scripts.extend(SCRIPTS.map(|second| vec![(unit, first), (other, second)]));
            }
        }
    }
    let mut configs = Vec::new();
    for scripts in &scripts {
        for retries in [None, Some(0), Some(1), Some(2)] {
            for &windows in windows {
                for jobs in [Jobs::AtOnce, Jobs::HeldBack] {
                    configs.push(Config {
                        scripts: scripts.clone(),
                        retries,
                        windows,
                        jobs,
                    });
                }
            }
        }
    }
    configs
}

fn series(slot: &Slot, positions: &[u32], windows: &[usize]) -> Tally {
    let (mut tally, mut broken) = (Tally::default(), Vec::new());
    for config in configs(positions, windows) {
        let expect = expect(slot, &config);
        tally.configs += 1;
        tally.held += usize::from(expect.hold);
        tally.lost_units += expect.lost.len() * usize::from(!expect.hold);
        let mut path = Path::of(Order::Each);
        let mut paths = 0;
        let mut sequence = |path: &mut Path| {
            let played = play(slot, &config, path);
            if let Err(why) = played.and_then(|played| judged(slot, &config, &played)) {
                broken.push(format!("{why}: {config:?} {:?}", path.choices));
            }
        };
        loop {
            paths += 1;
            sequence(&mut path);
            if paths == PATHS || !path.advance() {
                break;
            }
        }
        for order in [Order::Newest, Order::Alternating] {
            sequence(&mut Path::of(order));
        }
        tally.sequences += paths + 2;
    }
    let shown: Vec<&String> = broken.iter().take(6).collect();
    assert!(
        broken.is_empty(),
        "{} of {} sequences: {shown:#?}",
        broken.len(),
        tally.sequences
    );
    tally
}

const SHORT: u64 = 4 * UNIT;

#[test]
fn two_short_windows_with_units_the_device_cannot_read_end_in_every_order() {
    let tally = series(&slot(5, false, SHORT), &[0, 1, 2, 3, 5], &[1, 2, 32]);
    assert_eq!(
        (tally.configs, tally.held, tally.lost_units),
        (12_600, 10_674, 1_152)
    );
}

#[test]
fn two_short_windows_and_a_suffix_with_units_the_device_cannot_read_end_in_every_order() {
    let tally = series(&slot(5, true, SHORT), &[0, 1, 2, 3, 5], &[1, 2, 32]);
    assert_eq!(
        (tally.configs, tally.held, tally.lost_units),
        (12_600, 10_674, 1_152)
    );
}

#[test]
fn three_short_windows_with_units_the_device_cannot_read_end_in_every_order() {
    let tally = series(&slot(9, false, SHORT), &[0, 1, 3, 9], &[1, 2, 3, 32]);
    assert_eq!(
        (tally.configs, tally.held, tally.lost_units),
        (10_304, 8_672, 928)
    );
}

#[test]
fn three_windows_of_one_unit_with_units_the_device_cannot_read_end_in_every_order() {
    let tally = series(&slot(2, false, UNIT), &[0, 1, 2], &[1, 2, 32]);
    assert_eq!(
        (tally.configs, tally.held, tally.lost_units),
        (4_032, 3_696, 192)
    );
}

#[test]
fn three_windows_of_one_unit_and_a_suffix_with_units_the_device_cannot_read_end_in_every_order() {
    let tally = series(&slot(2, true, UNIT), &[0, 1, 2], &[1, 2, 32]);
    assert_eq!(
        (tally.configs, tally.held, tally.lost_units),
        (4_032, 3_696, 192)
    );
}

#[test]
fn four_windows_of_one_unit_with_units_the_device_cannot_read_end_in_every_order() {
    let tally = series(&slot(3, false, UNIT), &[0, 1, 2, 3], &[1, 2, 32]);
    assert_eq!(
        (tally.configs, tally.held, tally.lost_units),
        (7_728, 6_912, 576)
    );
}
