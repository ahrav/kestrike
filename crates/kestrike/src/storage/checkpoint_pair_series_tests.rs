use std::collections::BTreeSet;

use super::tests::{FAILED_READ, SESSION, entries, entry, layout, load_limits, prefix};
use super::*;
use crate::failover::records::{Layout, NamedCheckpoint, Suffix, UNIT_ENTRIES, delta_blocks};
use crate::index::{LANES, reduce};
use crate::storage::recovery::CaptureEntry;
use crate::storage::recovery::checkpoint::{Checkpoint, SlotLoad, Work, rows, run, units};
use crate::storage::recovery::checkpoint_tests::{canonical, routing};
use crate::storage::recovery::delta::{Block, Record};
use crate::storage::recovery::delta_tests::packed_as;
use crate::storage::recovery::key_pair_tests::{hasher_of, keyed, writer};
use crate::storage::store_tests::shard;

const SHORT: u64 = 4 * IO_UNIT as u64;

const STEPS: usize = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum First {
    Whole,
    Torn(u32),
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Second {
    Whole,
    Same,
    Other,
    Failed,
}

const SECONDS: [Second; 4] = [Second::Whole, Second::Same, Second::Other, Second::Failed];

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

fn reader(slot: &Slot) -> SlotReader {
    let unlimited = EngineBudget::unlimited();
    SlotReader::with_read_len(
        (Crc32c::detect(), BlockWrite::Atomic),
        &slot.layout,
        shard(),
        (slot.ck, 0, &slot.ancestry),
        SESSION,
        (slot.limits, &unlimited),
        routing(4),
        (slot.read_len, WINDOWS),
    )
    .unwrap()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Jobs {
    AtOnce,
    HeldBack,
    RouteLast,
}

#[derive(Clone, Debug)]
struct Sequence {
    order: Vec<usize>,
    firsts: Vec<First>,
    seconds: Vec<Second>,
    jobs: Jobs,
}

fn land(
    reader: &mut SlotReader,
    slot: &Slot,
    (windows, sequence): (&[DeviceRange], &Sequence),
    range: DeviceRange,
    again: &mut [bool],
) -> Taken {
    let mut bytes = slot.bytes[range.start() as usize..range.end() as usize].to_vec();
    let Some(at) = windows.iter().position(|window| *window == range) else {
        return reader.completed(range, bytes);
    };
    let mut tear = |unit: u32, back: usize| bytes[unit as usize * IO_UNIT + IO_UNIT - back] ^= 1;
    let second = std::mem::replace(&mut again[at], true);
    match (sequence.firsts[at], second) {
        (First::Whole, false) => {}
        (First::Failed, false) => return reader.failed(range, FAILED_READ),
        (First::Torn(unit), false) => tear(unit, 1),
        (First::Torn(unit), true) => match sequence.seconds[at] {
            Second::Whole => {}
            Second::Same => tear(unit, 1),
            Second::Other => tear(unit, 2),
            Second::Failed => return reader.failed(range, FAILED_READ),
        },
        (first, true) => panic!("a second read of window {at} behind {first:?}: {sequence:?}"),
    }
    reader.completed(range, bytes)
}

fn settle(
    reader: &mut SlotReader,
    slot: &Slot,
    read: (&[DeviceRange], &Sequence),
    (jobs, again, steps): (&mut Vec<Work>, &mut [bool], &mut usize),
) -> Result<(), String> {
    loop {
        let mut route = None;
        while let Some(job) = (jobs.pop())
            .or_else(|| reader.resume())
            .or_else(|| reader.decode().work())
        {
            *steps += 1;
            if *steps > STEPS {
                return Err("the jobs never end".to_owned());
            }
            if read.1.jobs == Jobs::RouteLast && matches!(job, Work::Route(_)) {
                route = Some(job);
                continue;
            }
            reader.decode().landed(run(job));
        }
        if let Some(job) = route {
            if reader.done() {
                return Err("the reader is done ahead of its Route job".to_owned());
            }
            reader.decode().landed(run(job));
            continue;
        }
        let Some(range) = reader.next_read() else {
            return Ok(());
        };
        if !read.0.contains(&range) {
            return Err(format!("a second read of the suffix at {range:?}"));
        }
        jobs.extend(land(reader, slot, read, range, again).job());
    }
}

fn ended(slot: &Slot, sequence: &Sequence) -> Result<(SlotLoad, Vec<(u32, u32)>), String> {
    let mut reader = reader(slot);
    let reads: Vec<DeviceRange> = std::iter::from_fn(|| reader.next_read()).collect();
    let delta = (slot.layout.units - delta_blocks(&slot.layout)) * IO_UNIT as u64;
    let mut windows: Vec<DeviceRange> = (reads.iter().copied())
        .filter(|range| range.start() < delta)
        .collect();
    windows.sort_by_key(DeviceRange::start);
    if (reads.len(), windows.len()) != (sequence.order.len(), sequence.firsts.len()) {
        return Err(format!(
            "premise: {} reads, {} windows",
            reads.len(),
            windows.len()
        ));
    }
    let (mut jobs, mut steps) = (Vec::new(), 0);
    let mut again = vec![false; windows.len()];
    for &at in &sequence.order {
        let taken = land(
            &mut reader,
            slot,
            (&windows, sequence),
            reads[at],
            &mut again,
        );
        jobs.extend(taken.job());
        if sequence.jobs != Jobs::HeldBack {
            let state = (&mut jobs, &mut again[..], &mut steps);
            settle(&mut reader, slot, (&windows, sequence), state)?;
        }
    }
    let state = (&mut jobs, &mut again[..], &mut steps);
    settle(&mut reader, slot, (&windows, sequence), state)?;
    if !reader.done() || reader.waits() || !reader.decode().settled() {
        return Err(format!(
            "the reader ended done={} waits={} settled={}",
            reader.done(),
            reader.waits(),
            reader.decode().settled()
        ));
    }
    let unit = |range: &DeviceRange| ((range.start() - windows[0].start()) / IO_UNIT as u64) as u32;
    let spans = (windows.iter())
        .map(|range| (unit(range), range.byte_len() / IO_UNIT as u32))
        .collect();
    let load = reader.finish().ok_or("a helper failed")?;
    Ok((load, spans))
}

#[derive(Debug, Default)]
struct Model {
    reader_routes: bool,
    unread: BTreeSet<u32>,
    failed: BTreeSet<u32>,
}

fn model(spans: &[(u32, u32)], sequence: &Sequence) -> Model {
    let mut model = Model::default();
    for (at, &(first, count)) in spans.iter().enumerate() {
        let all = first..first + count;
        match (sequence.firsts[at], sequence.seconds[at]) {
            (First::Whole, _) => {}
            (First::Failed, _) => {
                model.unread.extend(all);
                model.reader_routes |= at == 0;
            }
            (First::Torn(unit), second) => {
                let unit = first + unit;
                match second {
                    Second::Whole => _ = model.unread.insert(unit),
                    Second::Same => _ = model.failed.insert(unit),
                    Second::Other => _ = model.unread.insert(unit),
                    Second::Failed => model.unread.extend(all),
                }
                model.reader_routes |= unit == 0 && second != Second::Whole;
            }
        }
    }
    model
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Tally {
    sequences: usize,
    installable: usize,
    writer_routed: usize,
    second_reads: u64,
}

fn judged(slot: &Slot, sequence: &Sequence) -> Result<(bool, bool, u64), String> {
    let (load, spans) = ended(slot, sequence)?;
    let model = model(&spans, sequence);
    let stated = (!model.reader_routes).then(writer);
    if load.pair != stated {
        return Err(format!(
            "the load states {:?}, the model {stated:?}",
            load.pair
        ));
    }
    let hasher = match model.reader_routes {
        true => routing(4).0,
        false => hasher_of(writer()),
    };
    let lost = |at: usize| {
        let unit = (at as u64 / UNIT_ENTRIES) as u32 + 1;
        model.unread.contains(&unit) || model.failed.contains(&unit)
    };
    let kept = (slot.entries.iter().enumerate()).filter(|(at, _)| !lost(*at));
    let kept = kept.map(|(_, entry)| entry.clone());
    let kept = canonical(kept.chain(slot.fresh.iter().cloned()).collect());
    let mut routed = Vec::new();
    for (destination, chunks) in load.shards.iter().enumerate() {
        for (entry, stored) in chunks.iter().flat_map(|chunk| chunk.captured()) {
            let mut words = [0; LANES];
            hasher.fingerprints(std::slice::from_ref(&entry.key), &mut words);
            if (stored, destination) != (words[0], reduce(words[0], load.shards.len())) {
                return Err("an entry stands under another pair than the load's".to_owned());
            }
            routed.push(entry);
        }
    }
    let routed = canonical(routed);
    if routed != kept {
        return Err(format!(
            "the load holds {} entries, the model {}",
            routed.len(),
            kept.len()
        ));
    }
    let (unread, failed) = match &load.damage {
        Some(damage) => (
            damage.unread.iter().copied().collect(),
            damage.failed.iter().copied().collect(),
        ),
        None => (BTreeSet::new(), BTreeSet::new()),
    };
    if (&unread, &failed) != (&model.unread, &model.failed) {
        return Err(format!(
            "unread {unread:?} failed {failed:?}, the model {model:?}"
        ));
    }
    if load.installable() != model.unread.is_empty() {
        return Err(format!("installable {} over {model:?}", load.installable()));
    }
    if model.unread.is_empty() && model.failed.is_empty() && load.verdict != Ok(()) {
        return Err(format!("a whole load's verdict is {:?}", load.verdict));
    }
    Ok((
        load.installable(),
        !model.reader_routes,
        u64::from(load.second_reads),
    ))
}

fn orders(reads: usize) -> Vec<Vec<usize>> {
    let mut orders = vec![Vec::new()];
    for _ in 0..reads {
        let longer = orders.iter().flat_map(|order| {
            let left = (0..reads).filter(|at| !order.contains(at));
            left.map(|at| [&order[..], &[at]].concat())
        });
        orders = longer.collect();
    }
    orders
}

fn reads_of(window: usize) -> Vec<(First, Second)> {
    let torn: &[u32] = match window {
        0 => &[0, 1],
        _ => &[0],
    };
    let torn = torn
        .iter()
        .flat_map(|&unit| SECONDS.map(|second| (First::Torn(unit), second)));
    let plain = [First::Whole, First::Failed].map(|first| (first, Second::Whole));
    plain.into_iter().chain(torn).collect()
}

fn sequences(reads: usize, windows: usize) -> Vec<Sequence> {
    let modes: &[Jobs] = match reads > windows {
        true => &[Jobs::AtOnce, Jobs::HeldBack, Jobs::RouteLast],
        false => &[Jobs::AtOnce, Jobs::HeldBack],
    };
    let mut choices: Vec<Vec<(First, Second)>> = vec![Vec::new()];
    for window in 0..windows {
        let longer = choices.iter().flat_map(|chosen| {
            let next = reads_of(window).into_iter();
            next.map(|read| [&chosen[..], &[read]].concat())
        });
        choices = longer.collect();
    }
    let mut sequences = Vec::new();
    for order in orders(reads) {
        for chosen in &choices {
            for jobs in modes {
                sequences.push(Sequence {
                    order: order.clone(),
                    firsts: chosen.iter().map(|read| read.0).collect(),
                    seconds: chosen.iter().map(|read| read.1).collect(),
                    jobs: *jobs,
                });
            }
        }
    }
    sequences
}

fn series(slot: &Slot, windows: usize) -> Tally {
    let reads = windows + slot.ancestry.len();
    let (mut tally, mut broken) = (Tally::default(), Vec::new());
    for sequence in sequences(reads, windows) {
        tally.sequences += 1;
        match judged(slot, &sequence) {
            Ok((installable, writer_routed, second_reads)) => {
                tally.installable += usize::from(installable);
                tally.writer_routed += usize::from(writer_routed);
                tally.second_reads += second_reads;
            }
            Err(why) => broken.push(format!("{why}: {sequence:?}")),
        }
    }
    let shown: Vec<&String> = broken.iter().take(5).collect();
    assert!(
        broken.is_empty(),
        "{} of {} sequences: {shown:#?}",
        broken.len(),
        tally.sequences
    );
    tally
}

fn tally(sequences: usize, installable: usize, writer_routed: usize, second_reads: u64) -> Tally {
    Tally {
        sequences,
        installable,
        writer_routed,
        second_reads,
    }
}

#[test]
fn two_windows_of_the_reader_s_own_length_route_under_one_pair_in_every_order() {
    let got = series(&slot(70, false, READ_LEN), 2);
    assert_eq!(got, tally(240, 24, 144, 352));
}

#[test]
fn two_short_windows_route_under_one_pair_in_every_order() {
    let got = series(&slot(5, false, SHORT), 2);
    assert_eq!(got, tally(240, 24, 144, 352));
}

#[test]
fn three_short_windows_route_under_one_pair_in_every_order() {
    let got = series(&slot(9, false, SHORT), 3);
    assert_eq!(got, tally(4_320, 144, 2_592, 9_216));
}

#[test]
fn two_short_windows_and_a_suffix_route_under_one_pair_in_every_order() {
    let got = series(&slot(5, true, SHORT), 2);
    assert_eq!(got, tally(1_080, 108, 648, 1_584));
}

#[test]
fn three_short_windows_and_a_suffix_route_under_one_pair_in_every_order() {
    let got = series(&slot(9, true, SHORT), 3);
    assert_eq!(got, tally(25_920, 864, 15_552, 55_296));
}
