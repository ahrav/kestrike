//! The probe runs the parent's power-cut sweep across simulated disk cache modes.
//!
//! - `N`: the disk operates in uncached mode.
//! - `C`: the disk reports a cache and delivers a write's completion once a flush step covers the write.
//! - `M`: the disk reports a cache and delivers a metadata-prefix write's completion once a flush step covers the
//!   write; it delivers a payload write's completion when the write executes.
//! - `B`: as `M`, and a metadata-prefix write executes once a flush step has covered every write that executed
//!   before the disk accepted it.
//! - `E`: the disk reports a cache and delivers every completion when its write executes; flush steps run on
//!   its turns.
//! - `H<bytes>`: the disk hides a cache of `<bytes>` from its facts, delivers every completion when its write
//!   executes, and writes back its oldest write when the cache is full.

use std::collections::BTreeMap;

use super::*;
use crate::storage::device::OUTSIDE_COVERED;
use crate::storage::device::sim::{
    CacheSetting, Delivery, OUTSIDE_BARRIER, OUTSIDE_COUNT_BELOW, OUTSIDE_EARLY_FROM,
    OUTSIDE_WRITES, REPORTED,
};
use crate::storage::volume_fixture::OUTSIDE_REPORTS_CACHE;

struct Formed;

impl Formed {
    /// `cost` is a flush step's duration in rounds: with a positive `cost` the disk's clock advances one microsecond a round.
    fn hold(form: &str, cost: u64) -> Self {
        let prefix = layout().units * IO_UNIT as u64;
        let reporting = |delivery| CacheSetting {
            delivery,
            cost,
            ..REPORTED
        };
        let (reports, tenure, early) = match form {
            "N" => (false, None, u64::MAX),
            "C" => (true, Some(reporting(Delivery::Covered)), u64::MAX),
            "M" | "B" => (true, Some(reporting(Delivery::Covered)), prefix),
            "E" => (true, Some(reporting(Delivery::Early)), u64::MAX),
            hidden => {
                let bytes = hidden
                    .strip_prefix('H')
                    .and_then(|bytes| bytes.parse().ok());
                let setting = CacheSetting {
                    delivery: Delivery::Hidden,
                    journal_bytes: bytes.unwrap_or_else(|| panic!("form {form}")),
                    cost: 0,
                };
                (false, Some(setting), u64::MAX)
            }
        };
        OUTSIDE_REPORTS_CACHE.set(reports);
        OUTSIDE_COVERED.set(reports);
        OUTSIDE_CUT_CACHE.set(tenure);
        OUTSIDE_CUT_CLOCK.set(u64::from(cost > 0));
        OUTSIDE_EARLY_FROM.set(early);
        OUTSIDE_BARRIER.set(form == "B");
        Self
    }
}

impl Drop for Formed {
    fn drop(&mut self) {
        OUTSIDE_REPORTS_CACHE.set(false);
        OUTSIDE_COVERED.set(false);
        OUTSIDE_CUT_CACHE.set(None);
        OUTSIDE_CUT_CLOCK.set(0);
        OUTSIDE_EARLY_FROM.set(u64::MAX);
        OUTSIDE_BARRIER.set(false);
    }
}

/// Each entry holds a sweep's name, seed, prior tenures, cut draws, shape and base.
fn sweeps() -> Vec<(&'static str, u64, usize, u64, Shape, Base)> {
    let two = Shape {
        body: 6000,
        ..PLAIN
    };
    let covering = Shape {
        cover: true,
        ..PLAIN
    };
    vec![
        ("warm-1-0", 1, 0, 4, PLAIN, Base::Warm),
        ("warm-2-0", 2, 0, 4, PLAIN, Base::Warm),
        ("warm-1-1", 1, 1, 4, PLAIN, Base::Warm),
        ("warm-3-2", 3, 2, 4, PLAIN, Base::Warm),
        ("sealed", 1, 1, 8, PLAIN, Base::Sealed),
        ("two-unit", 1, 1, 8, two, Base::Warm),
        ("covered-1", 1, 0, 4, covering, Base::Warm),
        ("covered-2", 2, 0, 4, covering, Base::Warm),
        ("dropped", 1, 0, 4, PLAIN, Base::Dropped),
        ("grown", GROWN_SEED, 0, GROWN_DRAWS, GROWN, Base::Warm),
    ]
}

/// Returns the swept rows, or the text of the sweep's failure or panic.
fn swept_under(form: &str, cost: u64, at: usize) -> Result<Swept, String> {
    let (_, seed, prior, draws, shape, over) = sweeps()[at];
    let _formed = Formed::hold(form, cost);
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        crate::host::serve::tests::inline(|| sweep(seed, prior, draws, shape, over))
    }));
    match ran {
        Ok(swept) => swept,
        Err(panic) => {
            let text = (panic.downcast_ref::<String>().cloned())
                .or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()));
            Err(format!("panicked: {}", text.unwrap_or_default()))
        }
    }
}

/// Counts the cuts that carry a mark of each rule, by the rule's name.
fn by_rule(swept: &Swept) -> BTreeMap<String, usize> {
    let mut rules = BTreeMap::new();
    for row in &swept.rows {
        let mut named: Vec<&str> = (row.marks.iter())
            .map(|mark| mark.split(':').next().unwrap_or(mark))
            .collect();
        named.sort_unstable();
        named.dedup();
        for rule in named {
            *rules.entry(rule.to_owned()).or_insert(0) += 1;
        }
    }
    rules
}

/// Under `OUTSIDE_PROBE`, prints one line for each form of `OUTSIDE_CUT_FORMS` and each sweep of
/// `OUTSIDE_CUT_SWEEPS`, with the flush step's duration from `OUTSIDE_CUT_COST`; `OUTSIDE_CUT_LINES` adds each
/// marked cut's line.
#[test]
fn outside_probe_sweeps_power_cuts_across_cache_modes() {
    if std::env::var("OUTSIDE_PROBE").is_err() {
        return;
    }
    let text =
        |name: &str, default: &str| std::env::var(name).unwrap_or_else(|_| default.to_owned());
    let forms = text("OUTSIDE_CUT_FORMS", "N,C,M,B,E,H4096,H65536,H1048576");
    let wanted = text("OUTSIDE_CUT_SWEEPS", "");
    let cost: u64 = text("OUTSIDE_CUT_COST", "0").parse().expect("a cost");
    let lines = std::env::var("OUTSIDE_CUT_LINES").is_ok();
    for form in forms.split(',') {
        for (at, sweep) in sweeps().iter().enumerate() {
            let name = sweep.0;
            if !wanted.is_empty() && !wanted.split(',').any(|wanted| wanted == name) {
                continue;
            }
            match swept_under(form, cost, at) {
                Ok(swept) => {
                    let rules: Vec<String> = (by_rule(&swept).iter())
                        .map(|(rule, cuts)| format!("{rule}={cuts}"))
                        .collect();
                    let floor = |line: &&String| {
                        line.contains(" durable ") && !line.contains(" durable 0 ")
                    };
                    let floored = swept.lines.iter().filter(floor).count();
                    let covering = swept.rows.iter().filter(|row| row.covered > 0).count();
                    println!(
                        "CUTS form={form} cost={cost} sweep={name} cuts={} marked={} floored={floored} covering={covering} {}",
                        swept.cuts,
                        swept.marked,
                        rules.join(" ")
                    );
                    if lines {
                        for line in swept.lines.iter().filter(|line| line.contains("MARKS")) {
                            println!("CUTLINE form={form} cost={cost} sweep={name} {line}");
                        }
                    }
                }
                Err(failure) => {
                    println!("CUTS form={form} cost={cost} sweep={name} failed {failure}");
                }
            }
        }
    }
}

/// Runs one uncut tenure of `shape` over the warm volume under `form` and returns its acknowledged mutations,
/// its rounds, its publications and the disk's [`OUTSIDE_WRITES`].
fn counted(
    form: &str,
    cost: u64,
    seed: u64,
    shape: Shape,
) -> Result<(usize, u64, u64, [u64; 5]), String> {
    let _formed = Formed::hold(form, cost);
    OUTSIDE_COUNT_BELOW.set(layout().units * IO_UNIT as u64);
    OUTSIDE_WRITES.set([0; 5]);
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        crate::host::serve::tests::inline(|| {
            let base = warm_volume_certified(0);
            let mut choices = Choices::of(seed);
            tenure(
                base,
                &warm_objects(),
                &mut choices,
                &mut 0,
                shape,
                &Start::Owner,
                None,
            )
        })
    }));
    let writes = OUTSIDE_WRITES.get();
    OUTSIDE_COUNT_BELOW.set(0);
    match ran {
        Ok(left) => left.map(|left| {
            (
                left.acked.len(),
                left.rounds - left.first,
                left.publications,
                writes,
            )
        }),
        Err(_) => Err("panicked".to_owned()),
    }
}

/// Under `OUTSIDE_PROBE`, prints the writes of one uncut tenure for each form of `OUTSIDE_CUT_FORMS`, by region and
/// by whether the write's completion waited for a flush step.
#[test]
fn outside_probe_counts_the_writes_that_wait_for_a_flush_step() {
    if std::env::var("OUTSIDE_PROBE").is_err() {
        return;
    }
    let forms = std::env::var("OUTSIDE_CUT_FORMS").unwrap_or_else(|_| "N,C,M,B,E".to_owned());
    let cost: u64 =
        (std::env::var("OUTSIDE_CUT_COST").ok()).map_or(0, |cost| cost.parse().expect("a cost"));
    let two = Shape {
        body: 6000,
        ..PLAIN
    };
    for form in forms.split(',') {
        for (name, shape) in [("plain", PLAIN), ("two-unit", two), ("grown", GROWN)] {
            for seed in [1, 2, 3, GROWN_SEED] {
                match counted(form, cost, seed, shape) {
                    Ok((acked, rounds, publications, writes)) => println!(
                        "WAITS form={form} cost={cost} shape={name} seed={seed} acked={acked} rounds={rounds} publications={publications} prefix_writes={} payload_writes={} prefix_waits={} payload_waits={} barred={}",
                        writes[0], writes[1], writes[2], writes[3], writes[4]
                    ),
                    Err(failure) => println!(
                        "WAITS form={form} cost={cost} shape={name} seed={seed} failed {failure}"
                    ),
                }
            }
        }
    }
}

fn named(name: &str) -> usize {
    (sweeps().iter())
        .position(|sweep| sweep.0 == name)
        .unwrap_or_else(|| panic!("sweep {name}"))
}

#[test]
fn every_completion_behind_a_flush_step_leaves_the_sweep_unmarked() {
    for cost in [0, 2] {
        let swept = swept_under("C", cost, named("warm-3-2")).expect("a judged sweep");
        assert!(swept.cuts > 0, "cost {cost}");
        assert_eq!(swept.marked, 0, "cost {cost}: {:#?}", swept.lines);
    }
}

#[test]
fn a_block_that_lands_ahead_of_its_payload_leaves_an_entry_whose_read_fails_its_check() {
    let swept = swept_under("M", 2, named("warm-3-2")).expect("a judged sweep");
    let rules = by_rule(&swept);
    assert!(rules.get("GET").is_some_and(|cuts| *cuts > 0), "{rules:?}");
    let other: Vec<&String> = (rules.keys())
        .filter(|rule| !matches!(rule.as_str(), "GET" | "PREFIX"))
        .collect();
    assert!(other.is_empty(), "{other:?}");
    for row in &swept.rows {
        for mark in row.marks.iter().filter(|mark| mark.starts_with("GET")) {
            assert!(mark.ends_with("ended Failed(IntegrityError)"), "{mark}");
        }
    }
    let landed = |row: &&Row| !row.marks.is_empty() && row.landed.contains("delta");
    assert!(
        swept.rows.iter().any(|row| landed(&row)),
        "{:#?}",
        swept.lines
    );
}

#[test]
fn a_block_that_executes_behind_a_flush_of_the_writes_before_it_leaves_the_sweep_unmarked() {
    for (cost, name) in [
        (0, "warm-3-2"),
        (2, "warm-3-2"),
        (2, "two-unit"),
        (4, "warm-1-1"),
    ] {
        let swept = swept_under("B", cost, named(name)).expect("a judged sweep");
        assert!(swept.cuts > 0, "cost {cost} {name}");
        assert_eq!(swept.marked, 0, "cost {cost} {name}: {:#?}", swept.lines);
    }
}

#[test]
fn a_hidden_cache_loses_acknowledged_mutations_and_serves_no_bytes_but_a_fill_s() {
    let swept = swept_under("H16384", 0, named("covered-1")).expect("a judged sweep");
    let rules = by_rule(&swept);
    assert!(
        rules.get("DURABLE").is_some_and(|cuts| *cuts > 0),
        "{rules:?}"
    );
    assert!(
        !rules.contains_key("BYTES") && !rules.contains_key("COVERED"),
        "{rules:?}"
    );
    assert!(
        swept
            .rows
            .iter()
            .any(|row| row.covered > 0 && !row.marks.is_empty())
    );
}

/// The text [`sweep`] adds to a cut's line: what a scan of `media`'s payload area finds valid, compared with the
/// cut's ledger and with the objects the restart `served`.
///
/// - `torn_header`: the scan's candidates that failed a header check or reached past the media. `torn_chunk`: its
///   candidates that passed header verification and failed chunk verification.
/// - `standing`: of the objects that stand after the whole ledger, those a valid record holds with their bytes.
/// - `served`: of the objects the restart served, those a valid record holds with the served bytes.
/// - `beyond`: standing objects that a valid record holds and the restart did not serve with those bytes.
/// - `removed`: keys that the whole ledger leaves with no object and that a valid record names; `covered` counts
///   those whose INVALIDATE the tenure acknowledged behind its coverage page.
/// - `twice_slot` and `twice_open`: keys with valid records of two or more payloads, in one slot and in several.
/// - `pending`: whether a valid record holds the FILL that awaited publication.
pub(super) fn scanned(
    media: &Media,
    left: &Left,
    start: &Held,
    served: Option<&BTreeMap<u8, Got>>,
) -> String {
    let first = layout().units * IO_UNIT as u64;
    let read = crate::storage::outside_scan::read(&media.borrow(), first, 8192);
    let of = |n: u8| -> Vec<&crate::storage::outside_scan::Found> {
        let key = object_key(n);
        (read.found.iter())
            .filter(|found| found.identity.key == key)
            .collect()
    };
    let holds = |n: u8, bytes: &[u8]| of(n).iter().any(|found| found.payload == bytes);
    let standing = state_after(start, &left.acked, left.acked.len());
    let stands = standing
        .iter()
        .filter(|(n, bytes)| holds(**n, bytes))
        .count();
    let (mut shown, mut shown_found, mut beyond) = (0, 0, 0);
    if let Some(served) = served {
        for (n, got) in served {
            if let Got::Bytes(bytes) = got {
                shown += 1;
                shown_found += usize::from(holds(*n, bytes));
            }
        }
        for (n, bytes) in &standing {
            let same = matches!(served.get(n), Some(Got::Bytes(shown)) if shown == bytes);
            beyond += usize::from(holds(*n, bytes) && !same);
        }
    }
    let (mut removed, mut covered, mut twice_slot, mut twice_open) = (0, 0, 0, 0);
    for n in KEYS {
        let records = of(n);
        if !standing.contains_key(&n) && !records.is_empty() {
            removed += 1;
            covered += usize::from(left.covers[..left.covers_acked].contains(&n));
        }
        let mut payloads: Vec<&[u8]> = records.iter().map(|found| &found.payload[..]).collect();
        payloads.sort_unstable();
        payloads.dedup();
        if payloads.len() > 1 {
            let mut slots: Vec<u64> = (records.iter())
                .map(|found| found.identity.allocation >> 32)
                .collect();
            slots.sort_unstable();
            slots.dedup();
            match slots.len() {
                1 => twice_slot += 1,
                _ => twice_open += 1,
            }
        }
    }
    let pending = (left.pending.as_ref()).map(|(n, bytes)| usize::from(holds(*n, bytes)));
    format!(
        " SCAN valid={} torn_header={} torn_chunk={} standing={stands}/{} served={shown_found}/{shown} beyond={beyond} removed={removed} covered={covered} twice_slot={twice_slot} twice_open={twice_open} pending={}/{}",
        read.found.len(),
        read.header + read.truncated,
        read.chunk,
        standing.len(),
        pending.unwrap_or(0),
        usize::from(pending.is_some()),
    )
}

/// Under `OUTSIDE_PROBE`, runs each sweep of `OUTSIDE_CUT_SWEEPS` under each form of `OUTSIDE_CUT_FORMS` with the
/// scan of each cut's media on, and prints one `CUTSCAN` line a sweep with the sums of the cuts' counts;
/// `OUTSIDE_CUT_LINES` adds each cut's line.
#[test]
fn outside_probe_scans_the_media_of_each_cut() {
    if std::env::var("OUTSIDE_PROBE").is_err() {
        return;
    }
    let text =
        |name: &str, default: &str| std::env::var(name).unwrap_or_else(|_| default.to_owned());
    let forms = text("OUTSIDE_CUT_FORMS", "N");
    let wanted = text("OUTSIDE_CUT_SWEEPS", "");
    let cost: u64 = text("OUTSIDE_CUT_COST", "0").parse().expect("a cost");
    let lines = std::env::var("OUTSIDE_CUT_LINES").is_ok();
    for form in forms.split(',') {
        for (at, sweep) in sweeps().iter().enumerate() {
            let name = sweep.0;
            if !wanted.is_empty() && !wanted.split(',').any(|wanted| wanted == name) {
                continue;
            }
            OUTSIDE_CUT_SCAN.set(true);
            let swept = swept_under(form, cost, at);
            OUTSIDE_CUT_SCAN.set(false);
            match swept {
                Ok(swept) => {
                    let sums = summed(&swept.lines);
                    let sums: Vec<String> = (sums.iter())
                        .map(|(name, (found, of))| match of {
                            Some(of) => format!("{name}={found}/{of}"),
                            None => format!("{name}={found}"),
                        })
                        .collect();
                    println!(
                        "CUTSCAN form={form} cost={cost} sweep={name} cuts={} marked={} {}",
                        swept.cuts,
                        swept.marked,
                        sums.join(" ")
                    );
                    if lines {
                        for line in &swept.lines {
                            println!("SCANLINE form={form} cost={cost} sweep={name} {line}");
                        }
                    }
                }
                Err(failure) => {
                    println!("CUTSCAN form={form} cost={cost} sweep={name} failed {failure}");
                }
            }
        }
    }
}

/// Sums each count of the lines' scan texts by its name; a count written as a pair sums both parts.
fn summed(lines: &[String]) -> Vec<(String, (u64, Option<u64>))> {
    let mut sums: Vec<(String, (u64, Option<u64>))> = Vec::new();
    for line in lines {
        let Some((_, scan)) = line.split_once(" SCAN ") else {
            continue;
        };
        for token in scan.split(' ') {
            let Some((name, value)) = token.split_once('=') else {
                break;
            };
            let (found, of) = match value.split_once('/') {
                Some((found, of)) => (found.parse::<u64>(), of.parse::<u64>().ok()),
                None => (value.parse::<u64>(), None),
            };
            let Ok(found) = found else {
                break;
            };
            match sums.iter_mut().find(|(known, _)| known == name) {
                Some((_, (sum, pair))) => {
                    *sum += found;
                    *pair = pair.zip(of).map(|(pair, of)| pair + of);
                }
                None => sums.push((name.to_owned(), (found, of))),
            }
        }
    }
    sums
}

/// The sums of the scan counts of the sweep `name` on a disk with no cache.
fn scan_sums(name: &str) -> Vec<(String, (u64, Option<u64>))> {
    OUTSIDE_CUT_SCAN.set(true);
    let swept = swept_under("N", 0, named(name));
    OUTSIDE_CUT_SCAN.set(false);
    summed(&swept.expect("a judged sweep").lines)
}

fn sum_of(sums: &[(String, (u64, Option<u64>))], name: &str) -> (u64, u64) {
    let (_, (found, of)) = (sums.iter())
        .find(|(known, _)| known == name)
        .unwrap_or_else(|| panic!("no count {name}"));
    (*found, of.unwrap_or(0))
}

#[test]
fn a_scan_of_each_cut_s_media_holds_each_standing_object_and_each_served_object() {
    for name in ["warm-1-0", "two-unit", "covered-1"] {
        let sums = scan_sums(name);
        let (stands, standing) = sum_of(&sums, "standing");
        let (shown, served) = sum_of(&sums, "served");
        assert!(standing > 100 && served > 100, "{name}: {sums:?}");
        assert_eq!((stands, shown), (standing, served), "{name}: {sums:?}");
        assert!(sum_of(&sums, "beyond").0 > 0, "{name}: {sums:?}");
        assert!(sum_of(&sums, "removed").0 > 0, "{name}: {sums:?}");
    }
    let covered = sum_of(&scan_sums("covered-1"), "covered").0;
    assert!(covered > 0, "{covered}");
}

/// With the first sector of each payload unit flipped behind each cut, the scan finds no valid record.
#[test]
fn control_flipped_payload_bytes_leave_the_scan_no_valid_record() {
    let sums = planted(Planted::Payload, || scan_sums("warm-1-0"));
    let (stands, standing) = sum_of(&sums, "standing");
    assert!(standing > 100, "{sums:?}");
    assert_eq!((sum_of(&sums, "valid").0, stands), (0, 0), "{sums:?}");
}
