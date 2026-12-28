//! `found` reads a composed run's acknowledged steady-phase invalidations from `held`'s files. `beside` compares steady-phase hit and fill bytes against a run using the same workload file with `invalidate_share` set to 0.

use std::collections::HashMap;

use super::command::{Held, Unread, restated};
use super::member::{MEMBER, Member};
use super::third::{ACKED, Composed, Phase, REFUSED};
use crate::json;
use crate::measure::bounds::{P50, P90, P99};
use crate::measure::judge;
use crate::measure::samples::{Op, Outcome, PhaseName, Samples};
use crate::measure::sha256;
use crate::measure::tape::quoted;

const MICROS: u128 = 1_000_000;
const INVALIDATE: usize = 2;
const ERROR: usize = 4;
const JOURNAL: &str = "journal";
const SHARE: &str = "invalidate_share";
const ZEROS_MAX: usize = 9;

/// `short` holds one message for each condition that makes the command exit 1 after it writes `lines`.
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

fn line(phase: &Phase) -> String {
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
    let causes: Vec<String> = (phase.causes.iter())
        .map(|(cause, times)| format!("{}: {times}", quoted(cause)))
        .collect();
    format!(
        "INVALIDATIONS {{\"phase\": \"steady\", \"issued\": {}, \"acked\": {}, \"refused\": {}, \"error\": {}, \"held\": {}, \"absent\": {}, \"acked_a_second\": {}, \"p50_ms\": {}, \"p90_ms\": {}, \"p99_ms\": {}, \"longest_ms\": {}, \"refusals\": {{{}}}, \"history\": {}, \"evicted\": {}}}\n",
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
        phase.evicted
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

/// `covered` reports the count and first occurrence of gets that ended `hit` and started strictly after an acknowledged invalidation's `end_us` for the same key. An acknowledged fill or replace of that key disqualifies the get if the write started in the inclusive interval from the invalidation's `start_us` through the get's `end_us`. `covered` returns `None` when the count is zero.
fn covered(sampled: &Samples, third: &Composed) -> Option<String> {
    let keys = ended(sampled, third);
    let (mut count, mut first) = (0u64, None);
    let mut opening = 2;
    for phase in sampled.phases() {
        let hits = phase.rows().iter().enumerate();
        let hits = hits.filter(|(_, row)| row.op() == Op::Get && row.outcome() == Outcome::Hit);
        for (at, row) in hits {
            let Some(of_key) = keys.get(&row.key()) else {
                continue;
            };
            let acked = of_key.invalidations.as_slice();
            let behind = acked.partition_point(|&(end_us, ..)| end_us < row.start_us());
            let Some(&latest) = behind.checked_sub(1).and_then(|at| of_key.latest.get(at)) else {
                continue;
            };
            let (end_us, start_us, line) = acked[latest];
            let newer = of_key.writes.partition_point(|&write| write < start_us);
            if (of_key.writes.get(newer)).is_some_and(|&write| write <= row.end_us()) {
                continue;
            }
            count += 1;
            first.get_or_insert((opening + 1 + at, row.key(), row.start_us(), end_us, line));
        }
        opening += phase.rows().len() + 2;
    }
    let (get, key, start_us, end_us, line) = first?;
    Some(format!(
        "{count} of the gets that ended hit started behind an acknowledged invalidation of their key, with no acknowledged fill or replace of the key started from the invalidation's start to the get's end; the first is line {get} of the samples file, a get of key {key} that started at {start_us}, behind the acknowledgment at {end_us} of the invalidation of line {line} of the composed file"
    ))
}

/// `unroomed` reports bounds on how many invalidations `phase` refused for want of journal room. It returns `None` if `phase` refused zero invalidations or the journal refusal count is zero. That count includes `history` and the counts of `refused` members whose names start with `journal`.
fn unroomed(phase: &Phase) -> Option<String> {
    let named = phase.causes.iter();
    let named = named.filter(|(cause, _)| cause.starts_with(JOURNAL));
    let history = ("history".to_owned(), phase.history);
    let causes =
        std::iter::once(history).chain(named.map(|(cause, times)| (quoted(cause), *times)));
    let causes: Vec<(String, u64)> = causes.filter(|(_, times)| *times > 0).collect();
    let sum = |counts: &mut dyn Iterator<Item = u64>| counts.fold(0u64, u64::saturating_add);
    let journal = sum(&mut causes.iter().map(|(_, times)| *times));
    let refused = phase.ended[INVALIDATE][REFUSED];
    let others = [0, 1, 3].map(|word| phase.ended[word][REFUSED]);
    let others = sum(&mut others.into_iter().chain([phase.restarted]));
    let (least, most) = (journal.saturating_sub(others), journal.min(refused));
    let causes: Vec<String> = causes
        .iter()
        .map(|(cause, times)| format!("{cause}: {times}"))
        .collect();
    (most > 0).then(|| {
        format!(
            "steady refused {refused} invalidations and counts {journal} refusals for want of journal room ({}); a phase line counts a cause over the four words together, so at least {least} and at most {most} of those refusals are invalidations",
            causes.join(", ")
        )
    })
}

pub(super) fn found(held: &Held) -> Found {
    let steady = (held.third.phases.iter()).find(|phase| phase.name == PhaseName::Steady);
    let Some(steady) = steady else {
        return Found {
            lines: String::new(),
            short: vec!["the composed file holds no steady phase".to_owned()],
        };
    };
    let mut short = Vec::new();
    short.extend(covered(&held.sampled, &held.third));
    short.extend(unroomed(steady));
    if steady.held == 0 {
        short.push("steady acknowledged no invalidation of a held key".to_owned());
    }
    if steady.evicted == 0 {
        short.push("steady evicted nothing".to_owned());
    }
    Found {
        lines: line(steady),
        short,
    }
}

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
    Ok(zeros
        .map(|zero| sha256::hex(format!("{ahead}{zero}{behind}").as_bytes()))
        .collect())
}

fn steady_bytes(sampled: &Samples) -> Option<(u128, u128, u128)> {
    let phase = sampled.phase(PhaseName::Steady)?;
    let bytes = |op: Op, outcome: Outcome| {
        let rows = phase.rows().iter();
        let rows = rows.filter(|row| row.op() == op && row.outcome() == outcome);
        rows.map(|row| u128::from(row.bytes())).sum::<u128>()
    };
    let span = phase.end_us().saturating_sub(phase.begin_us());
    Some((
        bytes(Op::Get, Outcome::Hit),
        bytes(Op::Fill, Outcome::Acked),
        u128::from(span),
    ))
}

pub(super) fn beside(held: &Held, workload: &[u8], other: &mut [u8]) -> Result<String, String> {
    let digests = unshared(&held.member, workload)?;
    let named = |problem: String| format!("the samples file beside: {problem}");
    let sampled = restated(other, &digests, &held.read).map_err(|unread| match unread {
        Unread::Line(problem) | Unread::Rows(problem) => named(problem),
        Unread::Digest => named(format!(
            "its workload_sha256 is not the SHA-256 of this workload file with {SHARE} at 0: it is a run of another shape, or of another share than 0"
        )),
    })?;
    let (seed, own) = (sampled.header().seed(), held.third.run.seed);
    if seed != own {
        return Err(named(format!(
            "it names seed {seed}, and this run seed {own}"
        )));
    }
    judge::judge(&held.read, &sampled).map_err(|why| named(why.to_string()))?;
    let absent = || named("it holds no steady phase".to_owned());
    let (hits, fills, span) = steady_bytes(&held.sampled).ok_or_else(absent)?;
    let (other_hits, other_fills, other_span) = steady_bytes(&sampled).ok_or_else(absent)?;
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
    Ok(format!(
        "BESIDE {{\"phase\": \"steady\", \"run\": {}, \"beside_run\": {}, \"hit_bytes_a_second\": {}, \"beside_hit_bytes_a_second\": {}, \"hit_ratio\": {}, \"fill_bytes_a_second\": {}, \"beside_fill_bytes_a_second\": {}, \"fill_ratio\": {}}}\n",
        quoted(held.sampled.header().run()),
        quoted(sampled.header().run()),
        whole(rate(hits, span)),
        whole(rate(other_hits, other_span)),
        decimal(ratio(hits, other_hits), 6),
        whole(rate(fills, span)),
        whole(rate(other_fills, other_span)),
        decimal(ratio(fills, other_fills), 6)
    ))
}

#[cfg(test)]
#[path = "invalidations_tests.rs"]
mod tests;
