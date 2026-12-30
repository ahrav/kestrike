//! The judge of one cut's records.
//!
//! Invariants:
//!
//! - VOID-FIRST-READ: a record that cannot state the full table at the cut, that states another run, cycle or
//!   workload than the load's log, or that leaves a rule unread is void.
//! - FAIL-OVER-VOID: a broken promise is a failure under its point, also in a record that is void, and the
//!   reason then states both.
//! - ACKED-AHEAD: a former-owner GET hit returns a version whose fill's `sent` row precedes the hit's end. That
//!   version is at least as recent as every fill version acknowledged and every version served, and strictly
//!   newer than every invalidation version acknowledged, before the GET's `sent` row. The comparisons use log
//!   order.
//! - LOSS-BOUND: the next owner answers with a fill's version only when that fill's `sent` row precedes the
//!   first lost fill's acknowledgment. The lost fills and the acknowledged or served fills whose `sent` row
//!   follows that acknowledgment number at most [`most_lost`] together.
//! - BYTES-DERIVED: a GET's end keeps its line's word only where the line's `took` equals the length and the
//!   SHA-256 of bytes the judge generates from the profile, the key and the line's version: the class's whole
//!   length for a `hit`, and for every other word zero bytes or the opening bytes of a version that
//!   [`Key::sent`] holds for that key. Every other GET end reads `mismatched`.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use super::super::super::cell::ops::{STAGED_LIMIT, content};
use super::super::super::cell::tools::sha256_of;
use super::super::covered::REFUSED_AS;
use super::super::sizing::CUT_BOUNDS;
use super::load::{Ended, FORM, Line, Profile};
use super::ring::{Held, Named, Stated, UNSET};
use crate::failover::evidence::PREEMPT_ABORTED;
use crate::storage::{DeviceStatus, delta_room};

/// The most nanoseconds between the count a cut is credited with and the cut: a kill's look and its signal, a
/// takeover's entry ahead of the shut-out and the shut-out's entry.
const COUNT_AGE_NS: u64 = 1_000_000;
/// `BLOCK_HEAD` is the payload bytes of a journal block ahead of its first part, `PART` a part's header, and
/// `FILL_BODY` the least body of a fill's record: an INSERT of 72 bytes with one extent of 8.
const BLOCK_HEAD: usize = 10;
const PART: usize = 16;
const FILL_BODY: usize = 80;

/// `most_lost` returns the maximum number of fill records that can end in the nondurable suffix, which contains
/// at most `queue_blocks` journal blocks. The first block opens with the last body byte of a record begun
/// ahead of it. Each block packs whole records and begins one more when a header and a body byte fit.
pub(crate) fn most_lost() -> u64 {
    let (record, mut ends, mut carried) = (PART + FILL_BODY, 0, 1);
    for _ in 0..CUT_BOUNDS.limits.queue_blocks {
        let opening = if carried > 0 { PART + carried } else { 0 };
        let room = (delta_room() - BLOCK_HEAD).saturating_sub(opening);
        ends += usize::from(carried > 0) + room / record;
        carried = (room % record)
            .checked_sub(PART + 1)
            .map_or(0, |body| FILL_BODY - 1 - body);
    }
    ends as u64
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

/// Acknowledged fills, acknowledged invalidations and hits, at [`FILLS`], [`INVALIDATIONS`] and [`HITS`].
pub(crate) type Counts = [u64; 3];
pub(crate) const FILLS: usize = 0;
pub(crate) const INVALIDATIONS: usize = 1;
pub(crate) const HITS: usize = 2;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Judged {
    pub(crate) open: Option<Held>,
    pub(crate) look_to_signal_ns: Option<u64>,
    pub(crate) ahead_to_shut_ns: Option<u64>,
    pub(crate) told_to_shut_ns: Option<u64>,
    /// What the former owner acknowledged and served over the whole load, and from the burst's start on.
    pub(crate) acked: Counts,
    pub(crate) burst: Counts,
    /// Each entry records the lost fill's key and version, the version returned for that key (0 for a miss),
    /// and the elapsed nanoseconds from the fill's acknowledgment to the load's last `acked`, `hit` or `miss`.
    pub(crate) lost: Vec<(u64, u64, u64, u64)>,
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
    let held = match &evidence.cut {
        Cut::Kill { .. } => {
            if ring.shut.is_some() {
                return Err("the ring of a kill states a shut-out".to_owned());
            }
            let (look, held, signal) = ring.end.ok_or("the ring states no end of the owner")?;
            if ring.entries.last() != Some(&(look, held)) {
                return Err("the end's look and count are not the ring's last entry".to_owned());
            }
            let took = signal
                .checked_sub(look)
                .ok_or("the signal's time stands ahead of the look's")?;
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
            let told = ring.told.filter(|told| told.0 < at);
            let (_, told_ns, told) =
                told.ok_or("the ring states no word of the former owner ahead of its shut-out")?;
            if !told.holds(full) {
                return Err(format!(
                    "the former owner's word stands at {told:?}, below the full load"
                ));
            }
            judged.told_to_shut_ns = shut_ns.checked_sub(told_ns);
            judged.ahead_to_shut_ns = ahead_ns
                .checked_sub(told_ns)
                .and(shut_ns.checked_sub(ahead_ns));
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

fn read(log: &str, end: &str) -> Result<(Profile, Vec<Line>), String> {
    let parsed = |(at, line): (usize, &str)| {
        serde_json::from_str(line).map_err(|error| format!("log line {}: {error}", at + 1))
    };
    let mut rows: Vec<Line> = (log.lines().enumerate().map(parsed)).collect::<Result<_, _>>()?;
    match rows.pop() {
        Some(Line::Boundary { word }) if word == end => {}
        last => {
            return Err(format!(
                "log ends with {last:?} and not with the boundary {end}"
            ));
        }
    }
    match (!rows.is_empty()).then(|| rows.remove(0)) {
        Some(Line::Profile(profile)) if profile.form == FORM => Ok((profile, rows)),
        Some(Line::Profile(profile)) => Err(format!(
            "log is of form {} and the judge reads form {FORM}",
            profile.form
        )),
        _ => Err("log opens with no profile".to_owned()),
    }
}

fn paired<'l>(
    (rows, keys, closed): (&'l [Line], u64, bool),
    mut each: impl FnMut(&'l Line) -> Result<(), String>,
) -> Result<(), String> {
    let mut open = BTreeMap::new();
    for row in rows {
        let paired = match row {
            Line::Sent(sent) => sent.key < keys && open.insert(sent.seq, Some(sent)).is_none(),
            Line::Ended(end) => {
                (open.get_mut(&end.seq).and_then(Option::take)).is_some_and(|sent| {
                    (&sent.op, sent.key) == (&end.op, end.key)
                        && (end.op == "get" || sent.version == end.version)
                })
            }
            Line::Burst { .. } => true,
            Line::Profile(_) | Line::Boundary { .. } => false,
        };
        if !paired {
            return Err(format!(
                "log row {row:?} names a key beyond the profile's or pairs with no row"
            ));
        }
        if let Line::Ended(end) = row
            && (end.op == "get") != end.took.is_some()
        {
            return Err(format!(
                "log row {row:?} is a GET's end that states no bytes taken, or another end that states them"
            ));
        }
        each(row)?;
    }
    let open = open.into_values().flatten().next().filter(|_| closed);
    open.map_or(Ok(()), |sent| Err(format!("log row {sent:?} has no end")))
}

struct Fill {
    version: u64,
    behind: u64,
    acked: Option<(u64, u64)>,
    refused: bool,
    served: bool,
}

#[derive(Default)]
struct Key {
    fills: Vec<Fill>,
    filled: u64,
    invalidated: u64,
    asked: u64,
}

impl Key {
    fn sent(&self, version: u64) -> bool {
        (self.fills.iter()).any(|fill| fill.version == version && !fill.refused)
    }
}

/// `digests` maps a key, a version and a length to the SHA-256 of that version's first `length` generated
/// bytes. Each digest cache miss charges `length` against the judgment's [`STAGED_LIMIT`] byte budget.
struct Generated<'p> {
    profile: &'p Profile,
    digests: BTreeMap<(u64, u64, u64), String>,
    left: u64,
}

impl<'p> Generated<'p> {
    fn of(profile: &'p Profile) -> Self {
        Self {
            profile,
            digests: BTreeMap::new(),
            left: STAGED_LIMIT as u64,
        }
    }

    /// `word` returns `end.out`, or `mismatched` for a GET's end whose `took` fails BYTES-DERIVED. `told`
    /// holds fills for `end.key` that the log records as sent before `end`.
    fn word<'e>(&mut self, told: &Key, end: &'e Ended) -> Result<&'e str, String> {
        let Some((length, digest)) = &end.took else {
            return Ok(&end.out);
        };
        let (metadata, body) = self.profile.class;
        let class = metadata.saturating_add(body) as u64;
        let hit = end.out == "hit";
        let derived = match *length {
            length if length > class || (hit && length < class) => false,
            0 => *digest == sha256_of(&[]),
            length => {
                (hit || told.sent(end.version))
                    && self.digest((end.key, end.version, length))? == digest
            }
        };
        Ok(if derived { &end.out } else { "mismatched" })
    }

    fn digest(&mut self, of: (u64, u64, u64)) -> Result<&String, String> {
        let (key, version, length) = of;
        match self.digests.entry(of) {
            Entry::Occupied(held) => Ok(held.into_mut()),
            Entry::Vacant(free) => {
                let left = self.left.checked_sub(length).ok_or_else(|| {
                    format!(
                        "log's GETs state more bytes than the {STAGED_LIMIT} that the judge generates"
                    )
                })?;
                self.left = left;
                let bytes = content(self.profile.seed, key, version, length as usize);
                Ok(free.insert(sha256_of(&bytes)))
            }
        }
    }
}

#[derive(Default)]
struct Load {
    keys: BTreeMap<u64, Key>,
    acked: Counts,
    burst: Option<Counts>,
    unsettled: bool,
    last_reply: u64,
    fail: Option<(u8, String)>,
}

fn walked(rows: &[Line], generated: &mut Generated<'_>) -> Result<Load, String> {
    let (mut load, keys) = (Load::default(), generated.profile.keys);
    // `floors` records each GET's minimum valid hit version by sequence number at send time.
    let mut floors = BTreeMap::new();
    paired((rows, keys, false), |row| {
        let end = match row {
            Line::Sent(sent) => {
                let told = load.keys.entry(sent.key).or_default();
                load.unsettled |= sent.op == "invalidate" && load.burst.is_some();
                match sent.op.as_str() {
                    "fill" => told.fills.push(Fill {
                        version: sent.version,
                        behind: load.acked[FILLS],
                        acked: None,
                        refused: false,
                        served: false,
                    }),
                    "invalidate" => told.asked = told.asked.max(sent.version),
                    _ => drop(floors.insert(
                        sent.seq,
                        told.filled.max(told.invalidated.saturating_add(1)),
                    )),
                }
                return Ok(());
            }
            Line::Ended(end) => end,
            Line::Burst { .. } if load.burst.is_none() => {
                load.burst = Some(Counts::default());
                load.unsettled |= (load.keys.values()).any(|told| told.asked > told.invalidated);
                return Ok(());
            }
            _ => return Err("log holds a second burst".to_owned()),
        };
        let (key, version) = (end.key, end.version);
        let told = load.keys.entry(key).or_default();
        let out = generated.word(told, end)?;
        let fill = (told.fills.iter_mut().rev()).find(|fill| fill.version == version);
        let (mut counted, floor) = (None, floors.remove(&end.seq));
        let served = |how| format!("the former owner served key {key} at version {version}, {how}");
        match (end.op.as_str(), out, fill) {
            ("fill", "acked", Some(fill)) => {
                counted = Some(FILLS);
                fill.acked = Some((load.acked[FILLS] + 1, end.at_ns));
                told.filled = told.filled.max(version);
            }
            ("fill", "refused" | "unsent", Some(fill)) => fill.refused = true,
            ("invalidate", "acked", _) => {
                counted = Some(INVALIDATIONS);
                told.invalidated = told.invalidated.max(version);
            }
            ("get", "hit", fill) => {
                counted = Some(HITS);
                fill.into_iter().for_each(|fill| fill.served = true);
                told.filled = told.filled.max(version);
                if !told.sent(version) {
                    let why = served("which no fill sent ahead of that hit");
                    load.fail.get_or_insert((5, why));
                }
                if floor.is_some_and(|floor| version < floor) {
                    let why = served("below what it acknowledged or served ahead of that GET");
                    load.fail.get_or_insert((4, why));
                }
            }
            ("get", "mismatched", _) => {
                load.fail
                    .get_or_insert((5, served("with bytes of no whole version")));
            }
            _ => {}
        }
        if let Some(at) = counted {
            load.acked[at] += 1;
            load.burst.iter_mut().for_each(|burst| burst[at] += 1);
        }
        if matches!(end.out.as_str(), "acked" | "hit" | "miss") {
            load.last_reply = load.last_reply.max(end.at_ns);
        }
        Ok(())
    })?;
    let refused = |fill: &&Fill| fill.served && fill.refused;
    let served = |(key, told): (&u64, &Key)| Some((*key, told.fills.iter().find(refused)?.version));
    if let Some((key, version)) = load.keys.iter().find_map(served) {
        let why = format!(
            "the former owner served key {key} at version {version}, whose fill it refused or the client \
             never sent"
        );
        load.fail.get_or_insert((5, why));
    }
    Ok(load)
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
    let (profile, rows) = match read(evidence.load, "silent") {
        Ok(read) => read,
        Err(why) => return found.void(format!("the load's {why}")),
    };
    let mut generated = Generated::of(&profile);
    let mut load = match walked(&rows, &mut generated) {
        Ok(load) => load,
        Err(why) => return found.void(format!("the load's {why}")),
    };
    let (named, burst) = (
        (profile.run.clone(), profile.cycle),
        load.burst.unwrap_or_default(),
    );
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
    let unsettled = match evidence.cut {
        Cut::Kill { .. } => burst[INVALIDATIONS] == 0,
        Cut::Takeover { .. } => {
            load.acked[INVALIDATIONS] == 0 || load.unsettled || burst[INVALIDATIONS] > 0
        }
    };
    if burst[FILLS] == 0 || burst[HITS] == 0 || unsettled {
        let why = "the load holds no burst, or behind it no acknowledged fill, no hit or, for a kill, no \
                   acknowledged invalidation; or a takeover's invalidations are not each sent and acknowledged ahead of it";
        found.void(why.to_owned());
    }
    let (most, acked) = (most_lost(), load.acked[FILLS]);
    if acked <= most {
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
    let rows = match read(evidence.verify, "verified") {
        Ok((told, rows)) if told == profile => rows,
        Ok((told, _)) => {
            return found.void(format!(
                "the verification's log states {told:?} and the load's another"
            ));
        }
        Err(why) => return found.void(format!("the verification's {why}")),
    };
    let (unsent, mut kept, mut lost) = (Key::default(), 0, Vec::new());
    let mut answers = BTreeMap::<u64, Vec<(&str, &str, u64)>>::new();
    let answered = paired((&rows, profile.keys, true), |row| {
        if let Line::Ended(end) = row {
            let told = load.keys.get(&end.key).unwrap_or(&unsent);
            let out = match end.refused_as.as_deref() {
                Some(REFUSED_AS) if end.out == "refused" => "covered",
                _ => generated.word(told, end)?,
            };
            let rows = answers.entry(end.key).or_default();
            rows.push((end.op.as_str(), out, end.version));
        }
        Ok(())
    });
    if let Err(why) = answered {
        return found.void(format!("the verification's {why}"));
    }
    for key in 0..profile.keys {
        let told = load.keys.get(&key).unwrap_or(&unsent);
        let below = told.invalidated;
        let fenced = |top: &u64| *top == below && below > 0;
        let at = match answers.get(&key).map_or(&[][..], Vec::as_slice) {
            rows if rows.iter().any(|row| row.1 == "mismatched") => {
                Err((5, "bytes of no whole version".to_owned()))
            }
            [("get", "hit", at)] if *at > below && told.sent(*at) => Ok(*at),
            [("get", "hit", at)] if *at > below => {
                Err((5, format!("version {at}, which no fill sent")))
            }
            [("get", "hit", at)] => Err((4, format!("version {at}"))),
            [("get", "miss", _)] if below == 0 => Ok(0),
            [("get", "miss", _), ("fill", put, top), ("get", after, _)] if fenced(top) => {
                let how = "a miss, with a fill of that version and the GET behind it ending";
                match (*put, *after) {
                    ("covered", "miss") => Ok(0),
                    ends @ (("acked", _) | (_, "hit")) => Err((4, format!("{how} {ends:?}"))),
                    ends => Err((0, format!("{how} {ends:?}"))),
                }
            }
            other => Err((0, format!("{other:?}"))),
        };
        let at = match at {
            Ok(at) => at,
            Err((0, how)) => {
                found.void(format!("key {key}: the next owner's rows read {how}"));
                continue;
            }
            Err((point, how)) => {
                found.fail(
                    point,
                    format!("key {key}, invalidated through {below}, answers {how}"),
                );
                continue;
            }
        };
        let floor = if at == 0 { told.asked } else { at };
        for fill in &told.fills {
            match fill.acked {
                _ if fill.version == at => kept = kept.max(fill.behind),
                Some((order, at_ns)) if fill.version > floor => {
                    let since = load.last_reply.saturating_sub(at_ns);
                    lost.push((order, fill.behind, (key, fill.version, at, since)));
                }
                Some(_) | None => {}
            }
        }
    }
    if let Some(first) = lost.iter().map(|(order, ..)| *order).min() {
        if kept >= first {
            let why =
                "an acknowledged fill is missing and a fill sent behind its acknowledgment is kept";
            found.fail(4, why.to_owned());
        }
        let behind = |fill: &&Fill| (fill.acked.is_some() || fill.served) && fill.behind >= first;
        let fills = load.keys.values().flat_map(|told| &told.fills);
        let ahead = lost.iter().filter(|(_, behind, _)| *behind < first);
        let tail = (fills.filter(behind).count() + ahead.count()) as u64;
        if tail > most {
            let why = format!(
                "{tail} fills are lost or were sent behind the first lost fill's acknowledgment and \
                 acknowledged or served, more than the {most} a cut can take"
            );
            found.fail(4, why);
        }
    }
    judged.lost = lost.iter().map(|lost| lost.2).collect();
    if let Some((_, open)) = &evidence.open
        && *open != "warm"
    {
        found.fail(4, format!("the next owner's open reads {open}"));
    }
}
