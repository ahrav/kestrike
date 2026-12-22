//! The simulation counts the checkpoint units of a pool's capture under several row encodings.

super::super::binding::head_form! {
use super::*;
use super::outside_joined_fills_tests::{
    JOIN_SEED, Law, Phase, Probe, mix, record_of, run, setting,
};
use crate::storage::device::BlockWrite;
use crate::storage::{CaptureEntry, IO_UNIT};
use std::collections::{BTreeMap, BTreeSet};

/// Field widths in mask-bit order: session, cache version, deadline, lifetime, tail, extent index, extent count.
const WIDTHS: [usize; 7] = [8, 8, 8, 4, 2, 2, 2];
const NAMES: [&str; 7] = ["session", "version", "deadline", "lifetime", "tail", "index", "count"];
const ALL: u8 = 0x7f;
const CHARGED: usize = 41;
/// A compact row stores the key, the allocation and the locator in 48 bytes.
const KEYED: usize = 48;
/// With the key's 64-bit fingerprint replacing the key, the same three fields take 24 bytes.
const PRINTED: usize = 24;
const NANOS_PER_MILLI: u64 = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Row {
    slot: u32,
    incarnation: u32,
    fields: [u64; 7],
}

impl Row {
    fn columns(&self) -> [u64; 9] {
        let [a, b, c, d, e, f, g] = self.fields;
        [u64::from(self.slot), u64::from(self.incarnation), a, b, c, d, e, f, g]
    }
}

fn rows_of(entries: &[CaptureEntry]) -> Vec<Row> {
    let rows = entries.iter().flat_map(|entry| {
        let count = entry.extents.len() as u64;
        (0..count).map(move |index| Row {
            slot: (entry.allocation >> 32) as u32,
            incarnation: entry.allocation as u32,
            fields: [
                entry.session,
                entry.version,
                entry.deadline_ns,
                u64::from(entry.lifetime_ms),
                u64::from(entry.tail),
                index,
                count,
            ],
        })
    });
    rows.collect()
}

fn room(write: BlockWrite) -> usize {
    match write {
        BlockWrite::Atomic => IO_UNIT - 128,
        BlockWrite::Sealed => IO_UNIT - 128 - 7 * 16,
    }
}

fn stated(mask: u8) -> usize {
    (0..7).filter(|bit| mask >> bit & 1 == 1).map(|bit| WIDTHS[bit]).sum()
}

fn capacity(write: BlockWrite, own: usize, mask: u8) -> usize {
    (room(write) - 8 - stated(mask)) / (own + stated(!mask & ALL))
}

/// Each `(mask, held)` represents one data unit: `held` counts its rows, and `mask` marks the fields all of them
/// share.
fn ruled(write: BlockWrite, own: usize, rows: &[Row]) -> Vec<(u8, usize)> {
    let (mut plan, mut at) = (Vec::new(), 0);
    while at < rows.len() {
        let first = rows[at];
        let (mut mask, mut held) = (ALL, 1);
        while let Some(row) = rows.get(at + held) {
            let differs = (0..7).filter(|&bit| row.fields[bit] != first.fields[bit]);
            let next = differs.fold(mask, |mask, bit| mask & !(1 << bit));
            if capacity(write, own, next) < held + 1 {
                break;
            }
            (mask, held) = (next, held + 1);
        }
        plan.push((mask, held));
        at += held;
    }
    plan
}

fn bytes_of(span: u64) -> usize {
    (64 - span.leading_zeros() as usize).div_ceil(8)
}

/// `framed` returns the row count for each frame-of-reference data unit. A unit states the least value of each of
/// nine columns (the slot, the incarnation and the seven fields) with one width byte a column, and a row stores
/// each column's difference in the fewest whole bytes that hold the unit's greatest difference. `own` counts the
/// row's bytes outside the columns.
fn framed(write: BlockWrite, own: usize, rows: &[Row]) -> Vec<usize> {
    const FIXED: usize = 8 + 8 + 34 + 9;
    let (mut plan, mut at) = (Vec::new(), 0);
    while at < rows.len() {
        let (mut low, mut high) = (rows[at].columns(), rows[at].columns());
        let mut held = 1;
        while let Some(row) = rows.get(at + held) {
            let (mut least, mut most) = (low, high);
            for (column, value) in row.columns().into_iter().enumerate() {
                least[column] = least[column].min(value);
                most[column] = most[column].max(value);
            }
            let spans = least.iter().zip(&most).map(|(least, most)| bytes_of(most - least));
            if FIXED + (held + 1) * (own + spans.sum::<usize>()) > room(write) {
                break;
            }
            (low, high, held) = (least, most, held + 1);
        }
        plan.push(held);
        at += held;
    }
    plan
}

/// A stable sort by session keeps slot order inside each session.
fn by_session(entries: &[CaptureEntry]) -> Vec<CaptureEntry> {
    let mut ordered = entries.to_vec();
    ordered.sort_by_key(|entry| entry.session);
    ordered
}

fn sorted(entries: &[CaptureEntry]) -> Vec<CaptureEntry> {
    let mut sorted = entries.to_vec();
    sorted.sort_by_key(|entry| {
        let pair = (entry.deadline_ns, entry.lifetime_ms);
        (entry.session, entry.version, pair, entry.extents.len())
    });
    sorted
}

/// `coarse` floors each deadline to a multiple of `granule` nanoseconds and gives every entry of one granule the
/// lifetime that keeps the granule's latest writer reading: the floored deadline less the greatest
/// `deadline_ns - lifetime_ms` of its entries, in whole milliseconds. An entry keeps its own pair when its
/// lifetime is zero or its granule's lifetime would be zero. Returns the entries changed and the entries kept.
fn coarse(entries: &[CaptureEntry], granule: u64) -> (Vec<CaptureEntry>, (usize, usize)) {
    let reading = |entry: &CaptureEntry| {
        let span = u64::from(entry.lifetime_ms).checked_mul(NANOS_PER_MILLI)?;
        (entry.lifetime_ms > 0).then_some(())?;
        entry.deadline_ns.checked_sub(span)
    };
    let mut latest: BTreeMap<u64, u64> = BTreeMap::new();
    for entry in entries {
        if let Some(reading) = reading(entry) {
            let held = latest.entry(entry.deadline_ns / granule).or_insert(reading);
            *held = (*held).max(reading);
        }
    }
    let (mut changed, mut kept) = (0, 0);
    let coarse = entries.iter().map(|entry| {
        let floor = entry.deadline_ns / granule * granule;
        let pair = reading(entry)
            .and_then(|_| latest.get(&(entry.deadline_ns / granule)))
            .and_then(|latest| floor.checked_sub(*latest))
            .map(|span| span / NANOS_PER_MILLI)
            .filter(|&lifetime| lifetime > 0 && lifetime <= u64::from(u32::MAX));
        match pair {
            Some(lifetime) => {
                changed += 1;
                CaptureEntry {
                    deadline_ns: floor,
                    lifetime_ms: lifetime as u32,
                    ..entry.clone()
                }
            }
            None => {
                kept += 1;
                entry.clone()
            }
        }
    });
    (coarse.collect(), (changed, kept))
}

fn units(plan: &[(u8, usize)]) -> String {
    let rows: usize = plan.iter().map(|(_, held)| held).sum();
    format!("{}/{:.2}", plan.len(), rows as f64 / plan.len().max(1) as f64)
}

fn counted(plan: &[usize]) -> String {
    let rows: usize = plan.iter().sum();
    format!("{}/{:.2}", plan.len(), rows as f64 / plan.len().max(1) as f64)
}

/// `line` prints the data units and the rows a unit of each encoding over `entries` in their order.
fn line(name: &str, order: &str, write: BlockWrite, entries: &[CaptureEntry]) {
    let rows = rows_of(entries);
    let keyed = ruled(write, KEYED, &rows);
    let built = crate::storage::compact_test_slot(
        write,
        crate::storage::test_checkpoint(5),
        entries,
        &keyed,
    );
    assert_eq!(built.len(), keyed.len() + 1, "the test writer's units");
    let mut masks: BTreeMap<u8, usize> = BTreeMap::new();
    for (mask, _) in &keyed {
        *masks.entry(*mask).or_default() += 1;
    }
    println!(
        "ROW {name} order={order} write={write:?} entries={} rows={} form0={} ruled={} framed={} \
         printed={} printed_framed={} masks={}",
        entries.len(),
        rows.len(),
        rows.len().div_ceil(CHARGED),
        units(&keyed),
        counted(&framed(write, KEYED - 8, &rows)),
        units(&ruled(write, PRINTED, &rows)),
        counted(&framed(write, PRINTED - 8, &rows)),
        masks
            .iter()
            .map(|(mask, count)| format!("{mask:#04x}:{count}"))
            .collect::<Vec<_>>()
            .join(","),
    );
}

/// `fields` prints, for each field, its distinct values and the share of windows of 81 rows whose rows all agree.
fn fields(name: &str, entries: &[CaptureEntry]) {
    let rows = rows_of(entries);
    let rising = rows.windows(2).filter(|pair| pair[0].slot <= pair[1].slot).count();
    println!(
        "FIELD {name} rows={} slots_rising={:.4}",
        rows.len(),
        rising as f64 / rows.len().saturating_sub(1).max(1) as f64
    );
    for (bit, field) in NAMES.iter().enumerate() {
        let distinct: BTreeSet<u64> = rows.iter().map(|row| row.fields[bit]).collect();
        let windows = rows.chunks(81);
        let agree = windows.clone().filter(|window| {
            window.iter().all(|row| row.fields[bit] == window[0].fields[bit])
        });
        let (least, most) = (distinct.first().copied(), distinct.last().copied());
        println!(
            "FIELD {name} field={field} distinct={} least={least:?} most={most:?} agree_81={:.4}",
            distinct.len(),
            agree.count() as f64 / windows.count().max(1) as f64
        );
    }
}
#[test]
fn the_writer_s_rule_fills_a_load_s_units_and_the_test_writer_builds_each_of_them() {
    let (atomic, sealed) = (BlockWrite::Atomic, BlockWrite::Sealed);
    assert_eq!((capacity(atomic, KEYED, ALL), capacity(atomic, KEYED, 0)), (81, 48));
    assert_eq!((capacity(sealed, KEYED, ALL), capacity(sealed, KEYED, 0)), (79, 46));
    let probe = Probe {
        mib: 64,
        record: None,
        flight: 8,
        classes: mix("3072,6000,12000"),
        headroom: true,
        seed: JOIN_SEED,
        batch: 1,
        slot_units: 2,
        every: 1,
        widen: 0,
        later: Vec::new(),
        deadlines: None,
        capture: true,
    };
    let load = Phase {
        name: "load",
        law: Law::Fresh,
        fills: 4000,
        place: None,
    };
    let ran = run(&probe, &[load]);
    assert_eq!(ran.entries.len() as u64, ran.windows[0].acked, "{:?}", ran.windows[0]);
    let rows = rows_of(&ran.entries);
    assert!(rows.windows(2).all(|pair| pair[0].slot < pair[1].slot), "slot order");
    for write in [atomic, sealed] {
        let plan = ruled(write, KEYED, &rows);
        assert_eq!(plan.iter().map(|(_, held)| held).sum::<usize>(), rows.len());
        let (last, before) = plan.split_last().expect("a data unit");
        assert!(last.1 >= 1 && last.1 <= capacity(write, KEYED, last.0));
        for &(mask, held) in before {
            assert!(capacity(write, KEYED, 0) <= held && held <= capacity(write, KEYED, mask));
        }
        let checkpoint = crate::storage::test_checkpoint(5);
        let built = crate::storage::compact_test_slot(write, checkpoint, &ran.entries, &plan);
        assert_eq!(built.len(), plan.len() + 1);
        assert!(plan.len() < rows.len().div_ceil(CHARGED), "{} units", plan.len());
    }
}

#[test]
fn outside_probe_prints_the_checkpoint_units_of_a_pool_s_capture() {
    let mib: u64 = setting("OUTSIDE_ROW_MIB", 64);
    let flight: usize = setting("OUTSIDE_ROW_FLIGHT", 8);
    let turnovers: f64 = setting("OUTSIDE_ROW_TURNS", 1.0);
    let pace: u64 = setting("OUTSIDE_ROW_FILLS_A_SECOND", 0);
    let lifetime: u64 = setting("OUTSIDE_ROW_LIFETIME_S", 86_400);
    let later: String = setting("OUTSIDE_ROW_LATER", String::new());
    let granules: String = setting("OUTSIDE_ROW_GRANULES", String::new());
    let numbers = |text: &str| -> Vec<u64> {
        let parts = text.split(',').filter(|part| !part.is_empty());
        parts.map(|part| part.parse().expect("a number")).collect()
    };
    let second = 1_000_000_000u64;
    let probe = Probe {
        mib,
        record: None,
        flight,
        classes: mix(&setting("OUTSIDE_ROW_MIX", "3072,12000,40000,200000".to_owned())),
        headroom: true,
        seed: setting("OUTSIDE_ROW_SEED", JOIN_SEED),
        batch: 1,
        slot_units: setting("OUTSIDE_ROW_SLOT_UNITS", 6),
        every: 1,
        widen: 0,
        later: numbers(&later).into_iter().map(|at| at as usize).collect(),
        deadlines: (pace > 0).then(|| ((1_000_000 + lifetime) * second, second / pace)),
        capture: true,
    };
    let charge = |class: &Class| ((class.metadata + class.body + 600) as u64).div_ceil(IO_UNIT as u64);
    let mean = probe.classes.iter().map(charge).sum::<u64>() * IO_UNIT as u64
        / probe.classes.len() as u64;
    let fit = (mib << 20) / mean;
    let recent = Law::Recent {
        fresh: setting("OUTSIDE_ROW_FRESH", 7000),
        span: (fit as f64 * 1.6) as u64,
        skew: 3,
    };
    let turn = (fit as f64 * turnovers) as u64;
    let order: String = setting("OUTSIDE_ROW_PHASES", "load".to_owned());
    let phase = |name: &str| match name {
        "load" => ("load", Law::Fresh, fit * 8 / 10),
        "churn" => ("churn", Law::Fresh, turn),
        "stream" => ("stream", recent, turn),
        other => panic!("OUTSIDE_ROW_PHASES: {other}"),
    };
    let phases: Vec<Phase> = order
        .split(',')
        .map(|name| {
            let (name, law, fills) = phase(name);
            Phase {
                name,
                law,
                fills,
                place: None,
            }
        })
        .collect();
    let mut ran = run(&probe, &phases);
    if setting("OUTSIDE_ROW_ONE_VERSION", 0u8) == 1 {
        ran.entries.iter_mut().for_each(|entry| entry.version = 1);
    }
    let tenures = numbers(&setting("OUTSIDE_ROW_TENURES", String::new()));
    for entry in &mut ran.entries {
        let phase = ran.filled.get(&entry.key).copied().expect("a filled entry") as u64;
        entry.session += 2 * tenures.iter().filter(|&&cut| cut <= phase).count() as u64;
    }
    let name = format!(
        "mib={mib} mix={} phases={order} later={later} tenures={tenures:?} pace={pace} lifetime={lifetime} seed={} fit={fit}",
        probe.classes.len(),
        probe.seed
    );
    for (phase, window) in phases.iter().zip(&ran.windows) {
        println!(
            "PHASE {name} phase={} acked={} hits={} misses={} evicted={} dropped={}",
            phase.name, window.acked, window.hits, window.misses, window.evicted, window.dropped
        );
    }
    fields(&name, &ran.entries);
    let orders = |label: &str, entries: &[CaptureEntry]| {
        for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
            line(&name, label, write, entries);
            line(&name, &format!("{label}-sorted"), write, &sorted(entries));
            line(&name, &format!("{label}-sessions"), write, &by_session(entries));
        }
    };
    orders("capture", &ran.entries);
    for granule in numbers(&granules) {
        let (coarse, (changed, kept)) = coarse(&ran.entries, granule * second);
        println!("COARSE {name} granule_s={granule} changed={changed} kept={kept}");
        orders(&format!("coarse{granule}"), &coarse);
    }
}
#[test]
fn outside_probe_times_the_key_hash_of_a_row() {
    let keys: usize = setting("OUTSIDE_ROW_HASH_KEYS", 0);
    let mut draws = crate::storage::seeded::SplitMix64::new(JOIN_SEED);
    let names: Vec<crate::index::Key> = (0..keys)
        .map(|_| {
            let mut key = [0; 32];
            for word in key.as_chunks_mut::<8>().0 {
                word.copy_from_slice(&draws.next_u64().to_le_bytes());
            }
            key
        })
        .collect();
    let hasher = crate::index::KeyHasher::seeded();
    for run in 0..3 {
        let started = std::time::Instant::now();
        let mut folded = 0u64;
        for key in &names {
            let mut words = [0; crate::index::LANES];
            hasher.fingerprints(std::slice::from_ref(key), &mut words);
            folded ^= words[0];
        }
        let nanos = started.elapsed().as_nanos();
        println!(
            "HASH run={run} keys={keys} nanos={nanos} a_key={:.2} folded={folded:#x}",
            nanos as f64 / keys.max(1) as f64
        );
    }
}
#[test]
fn outside_probe_times_the_order_of_a_cut_s_entries() {
    let count: usize = setting("OUTSIDE_ROW_SORT_ENTRIES", 0);
    let mut draws = crate::storage::seeded::SplitMix64::new(JOIN_SEED);
    type Fields = (u64, u64, u64, u32, u32);
    let fields: Vec<Fields> = (0..count)
        .map(|_| {
            let (tenure, version) = (draws.next_u64() % 4, 1 + draws.next_u64() % 20);
            let filled = draws.next_u64() % 86_400_000;
            let deadline = 1_700_000_000_000_000_000 + filled * NANOS_PER_MILLI;
            (12_884_901_894 + 2 * tenure, version, deadline, 86_400_000, 1)
        })
        .collect();
    for run in 0..3 {
        let started = std::time::Instant::now();
        let mut places: Vec<u32> = (0..count as u32).collect();
        places.sort_unstable_by_key(|&place| fields[place as usize]);
        let by_place = started.elapsed().as_micros();
        let started = std::time::Instant::now();
        let mut pairs: Vec<(Fields, u32)> = fields.iter().copied().zip(0..).collect();
        pairs.sort_unstable();
        let by_pair = started.elapsed().as_micros();
        assert!(places.iter().zip(&pairs).all(|(place, pair)| fields[*place as usize] == pair.0));
        println!(
            "SORT run={run} entries={count} places_us={by_place} places_bytes={} pairs_us={by_pair} \
             pairs_bytes={}",
            size_of_val(&places[..]),
            size_of_val(&pairs[..]),
        );
    }
}
}
