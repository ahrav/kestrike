//! The judge of one cut's records.
//!
//! Invariants:
//!
//! - VOID-FIRST-READ: a record that cannot state the full table at the cut, that states another run, cycle or
//!   workload than the load's log, or that leaves a rule unread is void.
//! - FAIL-OVER-VOID: a broken promise is a failure under its point, also in a record that is void, and the
//!   reason then states both.
//! - LOSS-BOUND: a cut takes at most [`most_lost`] acknowledged fills, and none whose acknowledgment the log
//!   holds ahead of the `sent` row of a fill that is kept.

use std::collections::BTreeMap;

use super::super::owner::BOUNDS;
use super::load::Line;
use super::ring::{Held, Named, Stated, UNSET};
use crate::failover::evidence::PREEMPT_ABORTED;
use crate::storage::{DeviceStatus, delta_room};

/// The most nanoseconds between the count a cut is credited with and the cut: a kill's look and its signal, a
/// takeover's entry ahead of the shut-out and the shut-out's entry.
const COUNT_AGE_NS: u64 = 1_000_000;
/// A fill's journal record at its least: a part header of 16 bytes and an INSERT body of 72 with one extent
/// of 8.
const FILL_RECORD: usize = 96;

/// The most acknowledged fills a cut can take. An acknowledged fill is lost where its record lies in a
/// journal block that is not durable, the suffix holds at most `queue_blocks` such blocks, and one record
/// more can end in the first of them.
pub(crate) fn most_lost() -> u64 {
    1 + (BOUNDS.limits.queue_blocks * delta_room() / FILL_RECORD) as u64
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Cut {
    /// The signal that ended the owner's unit, 0 for an end by none.
    Kill { signal: i32 },
    /// The went record's run and its `by`, and whether the successor's start was accepted.
    Takeover {
        went: Option<(Named, String)>,
        accepted: bool,
    },
}

pub(crate) struct Evidence<'e> {
    pub(crate) load: &'e str,
    pub(crate) verify: &'e str,
    pub(crate) ring: Result<Stated, String>,
    /// The full load that the former owner's `cell-cut` derives.
    pub(crate) full: Held,
    pub(crate) cut: Cut,
    /// The run and the `open` of the next owner's open record.
    pub(crate) open: Option<(Named, &'e str)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Verdict {
    Pass,
    Void(String),
    Fail(u8, String),
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Counts {
    pub(crate) fills: u64,
    pub(crate) invalidations: u64,
    pub(crate) hits: u64,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Judged {
    pub(crate) open: Option<Held>,
    pub(crate) look_to_signal_ns: Option<u64>,
    pub(crate) ahead_to_shut_ns: Option<u64>,
    pub(crate) told_to_shut_ns: Option<u64>,
    /// What the former owner acknowledged and served over the whole load, and from the burst's start on.
    pub(crate) acked: Counts,
    pub(crate) burst: Counts,
    /// Each lost fill's key and version, and the nanoseconds from its acknowledgment to the last reply.
    pub(crate) lost: Vec<(u64, u64, u64)>,
}

/// The first void reason and the first failure of one judgment.
#[derive(Default)]
struct Found {
    void: Option<String>,
    fail: Option<(u8, String)>,
}

impl Found {
    fn void(&mut self, why: String) {
        self.void.get_or_insert(why);
    }

    fn fail(&mut self, point: u8, why: String) {
        self.fail.get_or_insert((point, why));
    }
}

/// The open commands at the cut, where the ring states them at the full load `evidence.full`.
fn counted(ring: &Stated, evidence: &Evidence<'_>, judged: &mut Judged) -> Result<(), String> {
    let full = evidence.full;
    if ring.full != full {
        return Err(format!(
            "the ring states the full load {:?} and the declaration derives {full:?}",
            ring.full
        ));
    }
    let entry = |at: u64| {
        let kept = usize::try_from(at.checked_sub(ring.first)?).ok()?;
        (ring.entries.get(kept).copied()).filter(|(at_ns, _)| *at_ns != UNSET)
    };
    let since = |from: u64, to: u64| (to != UNSET).then(|| to.checked_sub(from)).flatten();
    let held = match &evidence.cut {
        Cut::Kill { .. } => {
            if ring.shut.is_some() {
                return Err("the ring of a kill states a shut-out".to_owned());
            }
            let (look, held, signal) = ring.end.ok_or("the ring states no end of the owner")?;
            if ring.entries.last() != Some(&(look, held)) {
                return Err("the end's look and count are not the ring's last entry".to_owned());
            }
            let took = since(look, signal).ok_or("the signal's time stands ahead of the look's")?;
            judged.look_to_signal_ns = Some(took);
            if took > COUNT_AGE_NS {
                return Err(format!("{took} ns lie between the look and the signal"));
            }
            held
        }
        Cut::Takeover { went, .. } => {
            let by = went.as_ref().map(|(_, by)| by.as_str());
            if by != Some("signal") {
                return Err(format!("the successor left its hold by {by:?}"));
            }
            let (at, status) = ring.shut.ok_or("the ring states no shut-out")?;
            let preempted = (u16::try_from(status).ok())
                .and_then(|raw| DeviceStatus::Nvme(raw).generic_code())
                == Some(PREEMPT_ABORTED);
            if !preempted {
                return Err(format!(
                    "the shut-out's status {status:#x} is no preempt abort"
                ));
            }
            let (shut_ns, _) = entry(at).ok_or("the shut-out's entry states no time")?;
            let ahead = at.checked_sub(1).and_then(entry);
            let (ahead_ns, held) = ahead.ok_or("the ring holds no entry ahead of the shut-out")?;
            let told = (ring.told.filter(|told| *told < at)).and_then(entry);
            let (told_ns, told) =
                told.ok_or("the ring holds no word of the former owner ahead of its shut-out")?;
            if !told.holds(full) {
                return Err(format!(
                    "the former owner's word stands at {told:?}, below the full load"
                ));
            }
            judged.told_to_shut_ns = since(told_ns, shut_ns);
            judged.ahead_to_shut_ns = since(told_ns, ahead_ns).and(since(ahead_ns, shut_ns));
            match judged.ahead_to_shut_ns {
                Some(age) if age <= COUNT_AGE_NS => held,
                age => {
                    return Err(format!(
                        "the entry ahead of the shut-out stands {age:?} ns ahead of it, behind the word"
                    ));
                }
            }
        }
    };
    judged.open = Some(held);
    match held.holds(full) {
        true => Ok(()),
        false => Err(format!("{held:?} open stand below the full load {full:?}")),
    }
}

/// A log's run, its seed, keys and class, and its rows between the profile and the boundary.
type Log = (Named, (u64, u64, (usize, usize)), Vec<Line>);

/// The log `log`, which opens with a profile and ends with the boundary `end`.
fn read(log: &str, end: &str) -> Result<Log, String> {
    let parsed = |(at, line): (usize, &str)| {
        serde_json::from_str(line).map_err(|error| format!("log line {}: {error}", at + 1))
    };
    let mut rows: Vec<Line> = (log.lines().enumerate().map(parsed)).collect::<Result<_, _>>()?;
    match rows.pop() {
        Some(Line::Boundary { word, .. }) if word == end => {}
        last => {
            return Err(format!(
                "log ends with {last:?} and not with the boundary {end}"
            ));
        }
    }
    let first = (!rows.is_empty()).then(|| rows.remove(0));
    let Some(Line::Profile {
        run,
        cycle,
        seed,
        keys,
        class,
        ..
    }) = first
    else {
        return Err("log opens with no profile".to_owned());
    };
    Ok(((run, cycle), (seed, keys, class), rows))
}

/// Calls `each` with every row whose pair stands: a `sent` row opens its sequence number once, and an
/// `ended` row closes the open row of its sequence number, operation and key, and for a fill or an
/// invalidation of its version.
fn paired<'l>(
    rows: &'l [Line],
    mut each: impl FnMut(&'l Line) -> Result<(), String>,
) -> Result<(), String> {
    let mut open = BTreeMap::new();
    for row in rows {
        let paired = match row {
            Line::Sent {
                seq,
                op,
                key,
                version,
                ..
            } => open.insert(*seq, (op, *key, *version)).is_none(),
            Line::Ended {
                seq,
                op,
                key,
                version,
                ..
            } => (open.remove(seq)).is_some_and(|sent| {
                (sent.0, sent.1) == (op, *key) && (op == "get" || sent.2 == *version)
            }),
            Line::Burst { .. } => true,
            Line::Profile { .. } | Line::Boundary { .. } => false,
        };
        if !paired {
            return Err(format!("log row {row:?} pairs with no row"));
        }
        each(row)?;
    }
    Ok(())
}

/// One fill of a key: the fill acknowledgments the log held at its `sent` row, and its end.
struct Fill {
    version: u64,
    behind: u64,
    /// The acknowledgment's order among the load's fill acknowledgments and its time.
    acked: Option<(u64, u64)>,
    refused: bool,
}

#[derive(Default)]
struct Key {
    fills: Vec<Fill>,
    /// The highest version of an acknowledged invalidation, and of one whose frame the client sent.
    invalidated: u64,
    asked: u64,
}

#[derive(Default)]
struct Load {
    keys: BTreeMap<u64, Key>,
    acked: Counts,
    burst: Option<Counts>,
    last_reply: u64,
    /// The first broken promise among the former owner's own answers.
    fail: Option<(u8, String)>,
}

fn walked(rows: &[Line]) -> Result<Load, String> {
    let mut load = Load::default();
    // The acknowledged invalidation of a GET's key at that GET's `sent` row, by sequence number.
    let mut levels = BTreeMap::new();
    paired(rows, |row| {
        let (seq, op, key, version) = match row {
            Line::Sent {
                seq,
                op,
                key,
                version,
                ..
            } => {
                let told = load.keys.entry(*key).or_default();
                match op.as_str() {
                    "fill" => told.fills.push(Fill {
                        version: *version,
                        behind: load.acked.fills,
                        acked: None,
                        refused: false,
                    }),
                    "invalidate" => told.asked = told.asked.max(*version),
                    _ => drop(levels.insert(*seq, told.invalidated)),
                }
                return Ok(());
            }
            Line::Ended {
                seq,
                op,
                key,
                version,
                ..
            } => (seq, op.as_str(), *key, *version),
            Line::Burst { .. } if load.burst.is_none() => {
                load.burst = Some(Counts::default());
                return Ok(());
            }
            _ => return Err("log holds a second burst".to_owned()),
        };
        let Line::Ended { out, at_ns, .. } = row else {
            return Ok(());
        };
        let told = load.keys.entry(key).or_default();
        let fill = (told.fills.iter_mut().rev()).find(|fill| fill.version == version);
        let mut counted = Counts::default();
        match (op, out.as_str(), fill) {
            ("fill", "acked", Some(fill)) => {
                counted.fills = 1;
                fill.acked = Some((load.acked.fills + 1, *at_ns));
            }
            ("fill", "refused", Some(fill)) => fill.refused = true,
            ("invalidate", "acked", _) => {
                counted.invalidations = 1;
                told.invalidated = told.invalidated.max(version);
            }
            ("get", "hit", fill) => {
                counted.hits = 1;
                let level = levels.remove(seq).unwrap_or(0);
                let broken = match fill {
                    _ if version <= level => Some((
                        4,
                        "at or below an invalidation acknowledged ahead of the GET",
                    )),
                    Some(fill) if !fill.refused => None,
                    _ => Some((5, "which no fill sent")),
                };
                if let Some((point, how)) = broken {
                    let why =
                        format!("the former owner served key {key} at version {version}, {how}");
                    load.fail.get_or_insert((point, why));
                }
            }
            ("get", "mismatched", _) => {
                let why =
                    format!("the former owner served key {key} with bytes of no whole version");
                load.fail.get_or_insert((5, why));
            }
            _ => {}
        }
        for counts in [Some(&mut load.acked), load.burst.as_mut()]
            .into_iter()
            .flatten()
        {
            counts.fills += counted.fills;
            counts.invalidations += counted.invalidations;
            counts.hits += counted.hits;
        }
        if matches!(out.as_str(), "acked" | "hit" | "miss") {
            load.last_reply = load.last_reply.max(*at_ns);
        }
        Ok(())
    })?;
    Ok(load)
}

/// Each key's one answer of the next owner: its outcome and its version.
fn answered(rows: &[Line]) -> Result<BTreeMap<u64, (&str, u64)>, String> {
    let mut answers = BTreeMap::new();
    paired(rows, |row| match row {
        Line::Ended {
            key, version, out, ..
        } if answers.insert(*key, (out.as_str(), *version)).is_some() => {
            Err(format!("log answers key {key} twice"))
        }
        _ => Ok(()),
    })?;
    Ok(answers)
}

pub(crate) fn judge(evidence: &Evidence<'_>) -> (Verdict, Judged) {
    let (mut judged, mut found) = (Judged::default(), Found::default());
    judged_of(evidence, &mut judged, &mut found);
    let verdict = match (found.fail, found.void) {
        (Some((point, why)), None) => Verdict::Fail(point, why),
        (Some((point, why)), Some(void)) => {
            Verdict::Fail(point, format!("{why}; the record is also void: {void}"))
        }
        (None, Some(void)) => Verdict::Void(void),
        (None, None) => Verdict::Pass,
    };
    (verdict, judged)
}

fn judged_of(evidence: &Evidence<'_>, judged: &mut Judged, found: &mut Found) {
    let ring = match &evidence.ring {
        Ok(ring) => {
            if let Err(why) = counted(ring, evidence, judged) {
                found.void(why);
            }
            Some(&ring.named)
        }
        Err(why) => {
            found.void(why.clone());
            None
        }
    };
    let read_load = read(evidence.load, "silent");
    let walked =
        read_load.and_then(|(named, workload, rows)| Ok((named, workload, walked(&rows)?)));
    let (named, workload, mut load) = match walked {
        Ok(load) => load,
        Err(why) => return found.void(format!("the load's {why}")),
    };
    let burst = load.burst.unwrap_or_default();
    (judged.acked, judged.burst) = (load.acked, burst);
    if let Some((point, why)) = load.fail.take() {
        found.fail(point, why);
    }
    let went = match &evidence.cut {
        Cut::Takeover { went, .. } => went.as_ref().map(|(named, _)| named),
        Cut::Kill { .. } => None,
    };
    let open = evidence.open.as_ref().map(|(named, _)| named);
    for (what, other) in [("ring", ring), ("went record", went), ("open record", open)] {
        if let Some(other) = other.filter(|other| **other != named) {
            found.void(format!(
                "the {what} states the run {other:?} and the load's log {named:?}"
            ));
        }
    }
    let invalidations = match evidence.cut {
        Cut::Kill { .. } => burst.invalidations,
        Cut::Takeover { .. } => load.acked.invalidations,
    };
    if burst.fills == 0 || burst.hits == 0 || invalidations == 0 {
        let why = "the load holds no burst, or behind its start no acknowledged fill, no hit or, for a kill, \
                   no acknowledged invalidation";
        found.void(why.to_owned());
    }
    let most = most_lost();
    if load.acked.fills <= most {
        let acked = load.acked.fills;
        found.void(format!(
            "the load acknowledged {acked} fills, no more than the {most} a cut can take"
        ));
    }
    match &evidence.cut {
        Cut::Kill { signal } if *signal != 9 => {
            found.fail(2, format!("the owner's unit ended by signal {signal}"));
        }
        Cut::Takeover {
            accepted: false, ..
        } => return found.fail(2, "the successor's start was refused".to_owned()),
        Cut::Kill { .. } | Cut::Takeover { .. } => {}
    }
    let verified = read(evidence.verify, "verified");
    let (told, rows) = match verified {
        Ok((other, stated, rows)) => ((other, stated), rows),
        Err(why) => return found.void(format!("the verification's {why}")),
    };
    if told != (named, workload) {
        return found.void(format!(
            "the verification's log states {told:?} and the load's another"
        ));
    }
    let answers = match answered(&rows) {
        Ok(answers) => answers,
        Err(why) => return found.void(format!("the verification's {why}")),
    };
    let (unsent, mut kept, mut lost) = (Key::default(), 0, Vec::new());
    for key in 0..workload.1 {
        let told = load.keys.get(&key).unwrap_or(&unsent);
        let sent =
            |version| (told.fills.iter()).any(|fill| fill.version == version && !fill.refused);
        let at = match answers.get(&key).copied() {
            Some(("miss", _)) => 0,
            Some(("hit", at)) if at <= told.invalidated => {
                let below = told.invalidated;
                let why = format!(
                    "key {key} answers version {at} at or below its acknowledged invalidation of {below}"
                );
                found.fail(4, why);
                continue;
            }
            Some(("hit", at)) if sent(at) => at,
            Some(("hit", at)) => {
                found.fail(
                    5,
                    format!("key {key} answers version {at}, which no fill sent"),
                );
                continue;
            }
            Some(("mismatched", _)) => {
                found.fail(5, format!("key {key} answers bytes of no whole version"));
                continue;
            }
            other => {
                found.void(format!(
                    "key {key}: the next owner's answer reads {other:?}"
                ));
                continue;
            }
        };
        // An invalidation that the client sent may have removed the key's versions at or below its own.
        let excused = told.invalidated.max(told.asked);
        for fill in &told.fills {
            match fill.acked {
                _ if fill.version == at => kept = kept.max(fill.behind),
                Some((order, at_ns)) if fill.version > at.max(excused) => {
                    lost.push((order, key, fill.version, at_ns));
                }
                Some(_) | None => {}
            }
        }
    }
    let first = lost.iter().map(|(order, ..)| *order).min();
    if first.is_some_and(|first| kept >= first) {
        let why =
            "an acknowledged fill is missing and a fill sent behind its acknowledgment is kept";
        found.fail(4, why.to_owned());
    }
    if lost.len() as u64 > most {
        let lost = lost.len();
        found.fail(
            4,
            format!("{lost} acknowledged fills are missing, more than the {most} a cut can take"),
        );
    }
    let since = |(_, key, version, at_ns): &(u64, u64, u64, u64)| {
        (*key, *version, load.last_reply.saturating_sub(*at_ns))
    };
    judged.lost = lost.iter().map(since).collect();
    match evidence.open {
        Some((_, "warm")) => {}
        Some((_, open)) => found.fail(4, format!("the next owner's open reads {open}")),
        None => found.void("the next owner left no open record".to_owned()),
    }
}
