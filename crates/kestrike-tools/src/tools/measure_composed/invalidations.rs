//! `found` reads a composed run's acknowledged steady-phase invalidations from `held`'s files and reports counts of judged, served, and unjudged gets. `beside` compares steady-phase hit and fill bytes against a run using the same workload file with `invalidate_share` set to 0.

use std::collections::HashMap;

use super::command::{Held, Unread, held, named};
use super::member::{MEMBER, Member, split};
use super::record::{OPEN, Record};
use super::tape::scale;
use super::third::{ACKED, Composed, Phase};
use crate::json;
use crate::measure::bounds::{P50, P90, P99};
use crate::measure::judge;
use crate::measure::samples::{Op, Outcome, PhaseName, Samples};
use crate::measure::sha256;
use crate::measure::tape::quoted;

const MICROS: u128 = 1_000_000;
const INVALIDATE: usize = 2;
const REFUSED: usize = 3;
const ERROR: usize = 4;
const SHARE: &str = "invalidate_share";
const ZEROS_MAX: usize = 9;

pub(super) struct Found {
    pub(super) lines: String,
    pub(super) short: Vec<String>,
}

fn decimal(value: Option<u128>, digits: usize) -> String {
    let scale = 10u128.pow(digits as u32);
    match value {
        Some(value) => format!("{}.{:0digits$}", value / scale, value % scale),
        None => "null".to_owned(),
    }
}

fn line(phase: &Phase, journal: &str, gets: &Covered) -> String {
    let acked = |row: &&super::third::Row| !row.replace && row.outcome == ACKED;
    let mut times: Vec<u64> = (phase.rows.iter().filter(acked))
        .map(|row| row.end_us.saturating_sub(row.intended_us))
        .collect();
    times.sort_unstable();
    let ranked = |rank: u64| {
        let at = usize::try_from(rank).ok()?.checked_sub(1)?;
        times.get(at).map(|&us| u128::from(us))
    };
    let n = times.len() as u64;
    let ended = phase.ended[INVALIDATE];
    let span = phase.elapsed_us.filter(|&us| us > 0);
    let rate = span.map(|us| u128::from(ended[ACKED]) * MICROS * MICROS / u128::from(us));
    let covered = gets.covered();
    let unjudged = u128::from(gets.unjudged) * MICROS;
    let share = unjudged.checked_div(u128::from(covered));
    let causes: Vec<String> = (phase.causes.iter())
        .map(|(cause, times)| format!("{}: {times}", quoted(cause)))
        .collect();
    format!(
        "INVALIDATIONS {{\"phase\": \"steady\", \"issued\": {}, \"acked\": {}, \"refused\": {}, \"error\": {}, \"held\": {}, \"absent\": {}, \"acked_a_second\": {}, \"p50_ms\": {}, \"p90_ms\": {}, \"p99_ms\": {}, \"longest_ms\": {}, \"refusals\": {{{}}}, \"history\": {}, \"evicted\": {}, \"journal\": {}, \"covered\": {}, \"judged\": {}, \"served\": {}, \"unjudged\": {}, \"unjudged_share\": {}}}\n",
        phase.issued[INVALIDATE],
        ended[ACKED],
        ended[REFUSED],
        ended[ERROR],
        phase.held,
        phase.absent,
        decimal(rate, 6),
        decimal(ranked(P50.nearest_rank(n)), 3),
        decimal(ranked(P90.nearest_rank(n)), 3),
        decimal(ranked(P99.nearest_rank(n)), 3),
        decimal(ranked(n), 3),
        causes.join(", "),
        phase.history,
        phase.evicted,
        quoted(journal),
        covered,
        gets.judged,
        gets.served,
        gets.unjudged,
        decimal(share, 6)
    )
}

/// `invalidations` holds `(end_us, start_us, line)` of one key's acknowledged invalidations in ascending order. `latest[i]` is the index of the entry with the greatest `start_us` among `invalidations[0..=i]`. `writes` holds the `start_us` of the key's acknowledged fills and replaces in ascending order.
#[derive(Default)]
struct Ended {
    invalidations: Vec<(u64, u64, usize)>,
    latest: Vec<usize>,
    writes: Vec<u64>,
}

fn ended(sampled: &Samples, third: &Composed) -> HashMap<u64, Ended> {
    let mut keys: HashMap<u64, Ended> = HashMap::new();
    let mutations = || third.phases.iter().flat_map(|phase| &phase.rows);
    for row in mutations().filter(|row| !row.replace && row.outcome == ACKED) {
        let invalidated = (row.end_us, row.start_us, row.line);
        keys.entry(row.key)
            .or_default()
            .invalidations
            .push(invalidated);
    }
    let replaces = mutations().filter(|row| row.replace && row.outcome == ACKED);
    let replaces = replaces.map(|row| (row.key, row.start_us));
    let fills = sampled.phases().iter().flat_map(|phase| phase.rows());
    let fills = fills.filter(|row| row.op() == Op::Fill && row.outcome() == Outcome::Acked);
    for (key, start_us) in replaces.chain(fills.map(|row| (row.key(), row.start_us()))) {
        if let Some(of_key) = keys.get_mut(&key) {
            of_key.writes.push(start_us);
        }
    }
    for of_key in keys.values_mut() {
        of_key.invalidations.sort_unstable();
        of_key.writes.sort_unstable();
        let mut latest = 0;
        for (at, &(_, start_us, _)) in of_key.invalidations.iter().enumerate() {
            if start_us >= of_key.invalidations[latest].1 {
                latest = at;
            }
            of_key.latest.push(latest);
        }
    }
    keys
}

#[derive(Default)]
struct Covered {
    judged: u64,
    served: u64,
    unjudged: u64,
    /// `stale` counts the served gets that ended `mismatched`.
    stale: u64,
    /// `uncovered` counts `mismatched` gets whose key has zero acknowledged invalidations with `end_us <= get.start_us`.
    uncovered: u64,
    first_served: Option<(usize, u64, u64, u64, usize)>,
    first_unjudged: Option<usize>,
}

impl Covered {
    fn covered(&self) -> u64 {
        (self.judged.saturating_add(self.served)).saturating_add(self.unjudged)
    }
}

fn covered(sampled: &Samples, third: &Composed) -> Covered {
    let keys = ended(sampled, third);
    let mut gets = Covered::default();
    let mut opening = 2;
    for phase in sampled.phases() {
        let read = phase.rows().iter().enumerate();
        for (at, row) in read.filter(|(_, row)| row.op() == Op::Get) {
            let outcome = row.outcome();
            if !matches!(outcome, Outcome::Hit | Outcome::Miss | Outcome::Mismatched) {
                continue;
            }
            let acked = keys.get(&row.key()).map(|of_key| {
                let acked = of_key.invalidations.as_slice();
                let all = acked.partition_point(|&(end_us, ..)| end_us <= row.start_us());
                let behind = acked.partition_point(|&(end_us, ..)| end_us < row.start_us());
                (of_key, all, behind)
            });
            let Some((of_key, all, behind)) = acked.filter(|&(_, all, _)| all > 0) else {
                gets.uncovered += u64::from(outcome == Outcome::Mismatched);
                continue;
            };
            let latest = |count: usize| of_key.invalidations[of_key.latest[count - 1]];
            let explained = |(_, start_us, _): (u64, u64, usize)| {
                let newer = of_key.writes.partition_point(|&write| write < start_us);
                (of_key.writes.get(newer)).is_some_and(|&write| write <= row.end_us())
            };
            let line = opening + 1 + at;
            let served = |gets: &mut Covered, (end_us, _, of): (u64, u64, usize)| {
                gets.served = gets.served.saturating_add(1);
                let first = (line, row.key(), row.start_us(), end_us, of);
                gets.first_served.get_or_insert(first);
            };
            match outcome {
                Outcome::Miss => gets.judged = gets.judged.saturating_add(1),
                Outcome::Mismatched => {
                    gets.stale = gets.stale.saturating_add(1);
                    served(&mut gets, latest(all));
                }
                _ if explained(latest(all)) => gets.judged = gets.judged.saturating_add(1),
                _ if behind > 0 && !explained(latest(behind)) => served(&mut gets, latest(behind)),
                _ => {
                    gets.unjudged = gets.unjudged.saturating_add(1);
                    gets.first_unjudged.get_or_insert(line);
                }
            }
        }
        opening += phase.rows().len() + 2;
    }
    gets
}

fn served(gets: &Covered) -> Option<String> {
    let (get, key, start_us, end_us, line) = gets.first_served?;
    Some(format!(
        "{} of the {} covered gets are served: {} ended mismatched, and {} ended hit where no acknowledged fill or replace of the key started from the invalidation's start to the get's end; the first is line {get} of the samples file, a get of key {key} that started at {start_us}, behind the acknowledgment at {end_us} of the invalidation of line {line} of the composed file",
        gets.served,
        gets.covered(),
        gets.stale,
        gets.served.saturating_sub(gets.stale)
    ))
}

fn unjudged(gets: &Covered) -> Option<String> {
    let get = gets.first_unjudged?;
    Some(format!(
        "{} of the {} covered gets are unjudged: each ended hit and started in the microsecond of the acknowledgment, and no acknowledged fill or replace of the key started from that invalidation's start to the get's end, so the files do not order the get and the acknowledgment; the first is line {get} of the samples file",
        gets.unjudged,
        gets.covered()
    ))
}

pub(super) const JUDGED_NONE: &str = "judged 0: no get that started at or behind an acknowledged invalidation of its key ended a miss, or a hit beside an acknowledged fill or replace of the key, so the run shows nothing of a get behind an invalidation";

fn unshown(gets: &Covered) -> Vec<String> {
    let mut short: Vec<String> = served(gets).into_iter().collect();
    short.extend(unjudged(gets));
    if gets.judged == 0 {
        short.push(JUDGED_NONE.to_owned());
    }
    short
}

pub(super) fn found(held: &Held, record: &Record) -> Result<Found, String> {
    for phase in &held.third.phases {
        let acked = phase.ended[INVALIDATE][ACKED];
        if phase.held.checked_add(phase.absent) != Some(acked) {
            return Err(format!(
                "the composed file counts {} held and {} absent keys in phase {} beside {acked} acknowledged invalidations, and a phase line states no count of an acknowledged invalidation whose lookup gave neither",
                phase.held,
                phase.absent,
                phase.name.word()
            ));
        }
    }
    let gets = covered(&held.sampled, &held.third);
    if gets.stale == 0 || gets.uncovered > 0 {
        let judged = judge::judge(&held.read, &held.sampled);
        judged.map_err(|why| format!("the samples file: {why}"))?;
    }
    let mut short = unshown(&gets);
    if record.journal != OPEN {
        short.push(format!(
            "the run's record states the journal {}, and the line counts for a run whose journal stood open alone",
            quoted(&record.journal)
        ));
    }
    let mut lines = String::new();
    let phases = held.third.phases.iter();
    for steady in phases.filter(|phase| phase.name == PhaseName::Steady) {
        lines.push_str(&line(steady, &record.journal, &gets));
        if steady.held == 0 {
            short.push("steady acknowledged no invalidation of a held key".to_owned());
        }
        if steady.evicted == 0 {
            short.push("steady evicted nothing".to_owned());
        }
    }
    Ok(Found { lines, short })
}

/// Each zero-share variant preserves every workload byte outside the `invalidate_share` value token.
fn unshared(member: &Member, workload: &[u8]) -> Result<Vec<String>, String> {
    if member.invalidate_share.0 == 0 {
        let none = "the workload's invalidate_share is 0, so no run of it stands beside this one with the share alone at 0";
        return Err(none.to_owned());
    }
    let unfound = || format!("the workload: the token of {MEMBER}.{SHARE} is not found");
    let text = std::str::from_utf8(workload).map_err(|_| unfound())?;
    let member = |at: usize, key: &str| {
        let spans = json::member_spans(text, at).ok()?;
        let mut named = spans.into_iter().filter(|(name, _)| *name == key);
        match (named.next(), named.next()) {
            (Some((_, span)), None) => Some(span),
            _ => None,
        }
    };
    let root = text.find('{').ok_or_else(unfound)?;
    let composition = member(root, MEMBER).ok_or_else(unfound)?;
    let share = member(composition.start, SHARE).ok_or_else(unfound)?;
    let (ahead, behind) = (&text[..share.start], &text[share.end..]);
    let zeros = (0..=ZEROS_MAX).map(|digits| match digits {
        0 => "0".to_owned(),
        _ => format!("0.{}", "0".repeat(digits)),
    });
    Ok(zeros.map(|zero| format!("{ahead}{zero}{behind}")).collect())
}

fn steady_bytes(sampled: &Samples) -> [u128; 3] {
    let phases = sampled.phases().iter();
    let steady = phases.filter(|phase| phase.name() == PhaseName::Steady);
    steady.fold([0; 3], |[hits, fills, span], phase| {
        let bytes = |op: Op, outcome: Outcome| {
            let rows = phase.rows().iter();
            let rows = rows.filter(|row| row.op() == op && row.outcome() == outcome);
            rows.map(|row| u128::from(row.bytes())).sum::<u128>()
        };
        [
            hits + bytes(Op::Get, Outcome::Hit),
            fills + bytes(Op::Fill, Outcome::Acked),
            span + u128::from(phase.end_us().saturating_sub(phase.begin_us())),
        ]
    })
}

fn paired(runs: [&str; 2], own: [u128; 3], other: [u128; 3]) -> String {
    let ([hits, fills, span], [other_hits, other_fills, other_span]) = (own, other);
    let rate = |bytes: u128, span: u128| (bytes * MICROS).checked_div(span);
    let ratio = |bytes: u128, other: u128| {
        let spans = other.checked_mul(span).filter(|_| other_span > 0);
        let over = spans.filter(|&over| over > 0)?;
        bytes
            .checked_mul(other_span)?
            .checked_mul(MICROS)?
            .checked_div(over)
    };
    let whole = |rate: Option<u128>| rate.map_or("null".to_owned(), |rate| rate.to_string());
    format!(
        "BESIDE {{\"phase\": \"steady\", \"run\": {}, \"beside_run\": {}, \"hit_bytes_a_second\": {}, \"beside_hit_bytes_a_second\": {}, \"hit_ratio\": {}, \"fill_bytes_a_second\": {}, \"beside_fill_bytes_a_second\": {}, \"fill_ratio\": {}}}\n",
        quoted(runs[0]),
        quoted(runs[1]),
        whole(rate(hits, span)),
        whole(rate(other_hits, other_span)),
        decimal(ratio(hits, other_hits), 6),
        whole(rate(fills, span)),
        whole(rate(other_fills, other_span)),
        decimal(ratio(fills, other_fills), 6)
    )
}

pub(super) struct Beside<'f> {
    pub(super) samples: &'f mut [u8],
    pub(super) composed: &'f [u8],
    pub(super) record: &'f [u8],
}

const OTHER_WORKLOAD: &str = "its samples name a workload_sha256 that is not the SHA-256 of this workload file with invalidate_share at 0: it is a run of another workload, or of another share than 0";

pub(super) fn beside(
    own: &Held,
    record: &Record,
    workload: &[u8],
    other: Beside,
) -> Result<String, String> {
    let texts = unshared(&own.member, workload)?;
    let refused = |problem: String| format!("the run beside: {problem}");
    let stated = named(other.samples).map_err(|unread| match unread {
        Unread::Line(problem) | Unread::Rows(problem) => {
            refused(format!("the samples file: {problem}"))
        }
        Unread::Digest => refused(OTHER_WORKLOAD.to_owned()),
    })?;
    let unshared = texts
        .iter()
        .find(|text| sha256::hex(text.as_bytes()).as_bytes() == stated);
    let unshared = unshared.ok_or_else(|| refused(OTHER_WORKLOAD.to_owned()))?;
    let drawn = split(unshared.as_bytes()).map(|split| scale(&split.member));
    let drawn = drawn.map_err(|why| refused(format!("the workload: {why}")))?;
    let own_drawn = scale(&own.member);
    if drawn != own_drawn {
        return Err(refused(format!(
            "its workload file writes invalidate_share so that its tape draws a row's word at a scale of {drawn}, and this run's tape at {own_drawn}: a share at 0 keeps this run's scale where it holds no more decimals than the longer of this run's two shares, and as many where invalidate_share is the longer"
        )));
    }
    let run = held(unshared.as_bytes(), other.samples, other.composed, false).map_err(refused)?;
    let (seed, own_seed) = (run.third.run.seed, own.third.run.seed);
    if seed != own_seed {
        return Err(refused(format!(
            "it names seed {seed}, and this run seed {own_seed}"
        )));
    }
    let (units, own_units) = (&run.third.run, &own.third.run);
    for (member, stated, own_stated) in [
        (
            "reserve_units",
            units.reserve_units,
            own_units.reserve_units,
        ),
        ("low_units", units.low_units, own_units.low_units),
    ] {
        if stated != own_stated {
            return Err(refused(format!(
                "its composed file states {member} {stated}, and this run's {own_stated}"
            )));
        }
    }
    let beside = Record::read(other.record, &run.third).map_err(refused)?;
    for (whose, read) in [("this run's", record), ("its", &beside)] {
        if let Some(member) = read.unshaped() {
            return Err(refused(format!(
                "{whose} record states no {member}, so the two runs' attach is not shown to be one"
            )));
        }
    }
    if let Some(member) = record.apart(&beside) {
        return Err(refused(format!(
            "its record states another {member} than this run's record"
        )));
    }
    let runs = [own.sampled.header().run(), run.sampled.header().run()];
    Ok(paired(
        runs,
        steady_bytes(&own.sampled),
        steady_bytes(&run.sampled),
    ))
}

#[cfg(test)]
#[path = "invalidations_tests.rs"]
mod tests;
