//! The hold of the store lane at one of the two instants of an invalidation, the member of the owner's record that
//! shows it, the record of the coverage that the next start's recovery adopted, and what `check` rules behind one.
//!
//! Invariants:
//!
//! - PROVEN-BY-THE-PAGE: the lane's thread holds only behind a read of the page through the lane's own client. Ahead
//!   of the page job's store call the page does not exclude the invalidation's version. Behind it the page holds the
//!   tenure's fence and excludes that version. The first page job of the lane is the one that is judged so: where it
//!   fails, it goes on, and no later page job is read back or held.
//! - OWNER-SERVES: a hold stops the lane's thread and no turn of the owner.
//! - LANE-ENDS-HELD: the end of the tenure ends a hold ahead of the lane's join, and the held job then unwinds with
//!   no further store request. So a tenure that ends at `invalidation-unwritten` leaves the page as a kill there does.
//! - HOLD-STAYS-RECORDED: behind the hold's record the owner answers no ask, whose answer would replace that record.
//! - OWN-CYCLE: `check` takes an [`Adopted`] record only where it names the judged start, its session, and the hold's
//!   start, session, instant, page, key and version.
//! - UNWRITTEN-IS-UNJUDGED: where a start of the cycle was armed at `invalidation-unwritten`, `check` prints no
//!   `RESULT`, a passing one and a failing one alike, and its report holds a null `result`.

use std::io;
use std::num::NonZeroU16;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::super::cell::channel::Call;
use super::super::cell::exercise::{accepted_opens, acted, opening, ordinals, record_name};
use super::super::cell::inputs::Base;
use super::super::cell::ledger::Book;
use super::super::cell::measure::inside;
use super::super::cell::ops::{Op, Request, key_bytes};
use super::super::cell::owner::FORM;
use super::super::cell::pattern::Pattern;
use super::super::cell::state;
use super::check::failed_as;
use super::crash::{Reads, Shared, Verdict, WATCH, stood, window};
use super::instants::{Flight, Instant, Record, Turn, line, recorded};
use super::pass::{Removal, Removals};
use crate::failover::records::CoveragePage;
use crate::host::lane::{LANE_HOOK, LANE_PAGES, PageRead, Point};
use crate::net::ownership::Shard;
use crate::storage::CacheVersion;
use crate::storage::page_coverage::{Coverage, decode_entries, page_of};

/// The page count of a gated tenure's shard, as its sizing gives it: one coverage page, which holds every key.
const PAGES: NonZeroU16 = NonZeroU16::MIN;

/// The side of the page job's store call at which the lane holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Side {
    /// The owner took the invalidation, and the lane has not made the store write of its coverage page.
    Ahead,
    /// The page's store write committed, and its completion has not reached the owner.
    Behind,
}

impl Side {
    /// The instant's word.
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Ahead => "invalidation-unwritten",
            Self::Behind => "invalidation-committed-unanswered",
        }
    }
}

/// The member `page` of the owner's record at a hold on a page job, which no other record holds. `committed` states
/// what the page's read-back at the hold shows of the write: true at `behind` alone. `removal` is the invalidation in
/// flight, which stands here also where the wire's own wait has ended its flight.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PageWrite {
    pub(crate) point: Side,
    pub(crate) page: u16,
    pub(crate) committed: bool,
    pub(crate) removal: Removal,
}

impl PageWrite {
    /// Whether a hold at `side` beside `flight` writes the member so: at that point, on the page of the removal's key,
    /// with a committed write at `behind` alone, and with no other act in flight than the removal.
    pub(super) fn stands_at(&self, side: Side, flight: Option<&Flight>) -> bool {
        self.point == side
            && self.page == page_of(&key_bytes(self.removal.key), PAGES)
            && self.committed == (side == Side::Behind)
            && flight.is_none_or(|flight| self.removes(flight))
    }

    /// Whether `flight` is the removal.
    fn removes(&self, flight: &Flight) -> bool {
        let act = (flight.op.as_str(), flight.key, flight.version);
        act == (
            Op::Invalidate.word(),
            self.removal.key,
            self.removal.version,
        )
    }
}

/// Where the armed tenure stands with the one page job that its hold judges.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// No page job reached the armed side.
    #[default]
    First,
    /// The lane's thread waits, behind a page of this number that proves the instant.
    Held(u16),
    /// The first page job proved nothing and went on.
    Over,
}

/// What the lane's thread and the owner's share. `armed` is the first invalidation that left the client, by its key and
/// version, with the tenure's session: the owner's thread notes it on the turn ahead of the one that takes its frame,
/// so it stands before the page job that the take has the duties submit.
#[derive(Default)]
struct Standing {
    armed: Option<(u64, u64, u64)>,
    step: Step,
    ended: bool,
}

struct Gate {
    side: Side,
    standing: Mutex<Standing>,
    moved: Condvar,
}

impl Gate {
    fn standing(&self) -> MutexGuard<'_, Standing> {
        (self.standing.lock()).unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs on the lane's thread. The first page job at the armed side holds it until the tenure's end, where the page
    /// proves the instant, and unwinds then, so a hold ahead of the store call leaves it unmade. The lane reads no page
    /// back from that job on.
    fn reached(&self, point: Point) {
        let (side, (page, read)) = match point {
            Point::PageAhead(read) => (Side::Ahead, read),
            Point::PageBehind(read) => (Side::Behind, read),
            _ => return,
        };
        let mut standing = self.standing();
        if side != self.side || standing.step != Step::First {
            return;
        }
        LANE_PAGES.set(None);
        let proven = (standing.armed.zip(read.as_ref()))
            .is_some_and(|(armed, read)| proves(side, armed, read));
        if !proven {
            standing.step = Step::Over;
            return;
        }
        standing.step = Step::Held(*page);
        while !standing.ended {
            standing = (self.moved.wait(standing)).unwrap_or_else(PoisonError::into_inner);
        }
        drop(standing);
        std::panic::resume_unwind(Box::new(()));
    }
}

/// Whether `page`, as the lane read it back at `side`, shows the instant of the invalidation of `key` at `version` in the
/// tenure of `session`. A page whose entries do not decode shows neither.
fn proves(side: Side, (key, version, session): (u64, u64, u64), page: &CoveragePage) -> bool {
    if decode_entries(&page.entries).is_none() {
        return false;
    }
    let coverage = Coverage::of_pages(PAGES, std::slice::from_ref(page));
    let excluded = coverage.excludes(&key_bytes(key), CacheVersion(version));
    match side {
        Side::Ahead => !excluded,
        Side::Behind => excluded && page.fence == session,
    }
}

/// The hold of a tenure that was armed at an instant of an invalidation, as the tenure's watch holds it on the owner's
/// thread. Its drop ends a hold of the lane's thread, as [`Invalidation::end`] does.
pub(super) struct Invalidation {
    gate: Arc<Gate>,
    removals: Removals,
    /// Whether the publication of the hold's one record was tried.
    pub(super) recorded: bool,
}

impl Drop for Invalidation {
    fn drop(&mut self) {
        self.end();
    }
}

impl Invalidation {
    pub(super) fn new(side: Side) -> Self {
        let gate = Gate {
            side,
            standing: Mutex::default(),
            moved: Condvar::new(),
        };
        Self {
            gate: Arc::new(gate),
            removals: Removals::default(),
            recorded: false,
        }
    }

    /// Arms the lane's hook on the calling thread, the owner's, from which the lane's start takes it. The hook stays
    /// allocated for the process's life, one an armed tenure.
    pub(super) fn plant(&self) {
        let gate = Arc::clone(&self.gate);
        LANE_HOOK.set(Some(Box::leak(Box::new(move |point| gate.reached(point)))));
    }

    /// Ends a hold of the lane's thread for good (LANE-ENDS-HELD).
    pub(super) fn end(&self) {
        self.gate.standing().ended = true;
        self.gate.moved.notify_all();
    }

    /// Notes on each turn the invalidation that left the client and the one that the owner took.
    pub(super) fn note(&mut self, turn: &Turn<'_>) {
        self.removals.note(turn);
        let flight = (turn.acts.flight).filter(|request| request.op == Op::Invalidate);
        if let Some(request) = flight {
            let act = (request.key, request.version, turn.session);
            self.gate.standing().armed.get_or_insert(act);
        }
    }

    /// The armed side while the lane holds there and the owner's take of the invalidation is noted.
    pub(super) fn held(&self) -> Option<Side> {
        self.stated(0).map(|page| page.point)
    }

    /// The record's member at the hold, for a turn whose journal is persisted below `persisted`.
    pub(super) fn stated(&self, persisted: u64) -> Option<PageWrite> {
        let standing = self.gate.standing();
        let Step::Held(page) = standing.step else {
            return None;
        };
        let held = |removal: &Removal| {
            (standing.armed)
                .is_some_and(|armed| (armed.0, armed.1) == (removal.key, removal.version))
        };
        Some(PageWrite {
            point: self.gate.side,
            page,
            committed: self.gate.side == Side::Behind,
            removal: self.removals.stated(persisted).filter(held)?,
        })
    }
}

/// The record `cell-adopted.<ordinal>` of a start behind a hold at an instant of an invalidation: that hold's start with
/// its session, instant, page, key and version, the `intervals` of the key in the coverage that the recovery of start
/// `ordinal` adopted under `session`, and whether that coverage `excludes` the version. A saturated page excludes every
/// version and holds no interval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Adopted {
    form: u64,
    run: String,
    cycle: u64,
    ordinal: u64,
    session: u64,
    earlier: u64,
    earlier_session: u64,
    instant: Instant,
    page: u16,
    key: u64,
    version: u64,
    intervals: Vec<[u64; 2]>,
    excludes: bool,
}

/// The hold at an instant of an invalidation that the owner's record of start `start` shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Hold {
    pub(super) start: u64,
    pub(super) session: u64,
    pub(super) page: PageWrite,
}

impl Adopted {
    pub(super) const KIND: &'static str = "adopted";

    fn of(
        (base, ordinal, session): (&Base, u64, u64),
        hold: &Hold,
        (intervals, excludes): (Vec<[u64; 2]>, bool),
    ) -> Self {
        let removal = hold.page.removal;
        Self {
            form: FORM,
            run: base.run.clone(),
            cycle: base.cycle,
            ordinal,
            session,
            earlier: hold.start,
            earlier_session: hold.session,
            instant: Instant::Invalidation(hold.page.point),
            page: hold.page.page,
            key: removal.key,
            version: removal.version,
            intervals,
            excludes,
        }
    }

    /// Publishes the record of the tenure `by`, its base, ordinal and session, which stands behind `hold` and adopted
    /// `coverage`.
    ///
    /// # Errors
    ///
    /// An error that names the record: for a tenure with no coverage, and with the kind of the publication's failure.
    pub(super) fn published(
        by: (&Base, u64, u64),
        hold: &Hold,
        coverage: Option<&Coverage>,
        publish: &dyn Fn(&str, &[u8]) -> io::Result<()>,
    ) -> Result<(), String> {
        let name = record_name(Self::KIND, by.1);
        let coverage = coverage.ok_or_else(|| format!("{name}: the tenure holds no coverage"))?;
        let removal = hold.page.removal;
        let key = key_bytes(removal.key);
        let intervals = coverage.intervals_of(&key);
        let intervals = intervals.iter().map(|held| [held.low().0, held.high().0]);
        let excludes = coverage.excludes(&key, CacheVersion(removal.version));
        let record = Self::of(by, hold, (intervals.collect(), excludes));
        publish(&name, line(&record).as_bytes())
            .map_err(|error| format!("{name}: {:?}", error.kind()))
    }

    /// The record of the tenure `by` behind `hold` (OWN-CYCLE).
    ///
    /// # Errors
    ///
    /// [`recorded`]'s error, and one that names the record where none stands, where it is another tenure's or another
    /// hold's, and where its intervals and its answer on the version do not agree.
    fn read(dir: &Path, by: (&Base, u64, u64), hold: &Hold) -> Result<Self, String> {
        let name = record_name(Self::KIND, by.1);
        let record: Option<Self> = recorded(dir, Self::KIND, by.1, by.0)?;
        let record = record.ok_or_else(|| format!("{name} does not stand"))?;
        let stated = (record.intervals.clone(), record.excludes);
        if record != Self::of(by, hold, stated) {
            return Err(format!(
                "{name} states another session, start, instant, page, key or version than the hold of start {} \
                 and the open of start {}",
                hold.start, by.1
            ));
        }
        let version = hold.page.removal.version;
        let within = (record.intervals.iter()).any(|[low, high]| (*low..=*high).contains(&version));
        let whole = within == record.excludes || (record.excludes && record.intervals.is_empty());
        if !whole {
            return Err(format!(
                "{name} states intervals that its answer on the version does not follow"
            ));
        }
        Ok(record)
    }
}

/// The standing check's answer to its first read of the hold's key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    /// A hit with the bytes of this version.
    Hit(u64),
    /// A hit with other bytes.
    Other,
    Miss,
}

impl Answer {
    fn of(reads: &Reads, key: u64) -> Option<Self> {
        if reads.other.contains(&key) {
            return Some(Self::Other);
        }
        if reads.missed.contains(&key) {
            return Some(Self::Miss);
        }
        reads.versions.get(&key).copied().map(Self::Hit)
    }

    fn stated(self) -> Value {
        match self {
            Self::Hit(version) => json!({"hit": version}),
            Self::Other => "other".into(),
            Self::Miss => "miss".into(),
        }
    }
}

/// The start of `base`'s cycle, up to `last`, whose hold the rules here judge, with its side: the first start with an
/// accepted open, which alone arms a hold, where its owner's record or its armed record holds a word of an
/// invalidation. Where it holds none, any start with the word `invalidation-unwritten` stands in. It reads the word
/// alone, so a record that its reader refuses for another member still withholds the verdict (UNWRITTEN-IS-UNJUDGED).
fn worded_start(base: &Base, last: u64) -> Option<(u64, Side)> {
    let dir = base.state.as_path();
    let worded = |start: u64| {
        ["instant", "armed"].into_iter().find_map(|kind| {
            let text = state::read(dir, &record_name(kind, start)).ok()??;
            let record: Value = serde_json::from_str(&text).ok()?;
            let side = Instant::parse(record["instant"].as_str()?)?.invalidation()?;
            Some((start, side))
        })
    };
    let opens = accepted_opens(dir, base, last).unwrap_or_default();
    let first = opens.first().and_then(|&(start, _)| worded(start));
    first.or_else(|| {
        let mut starts = ordinals(dir, "armed").unwrap_or_default();
        starts.extend(ordinals(dir, "instant").unwrap_or_default());
        starts.sort_unstable();
        let below = starts.into_iter().filter(|start| *start <= last);
        below
            .filter_map(worded)
            .find(|(_, side)| *side == Side::Ahead)
    })
}

/// What the records of a cycle and the standing check's reads show of its start `start`, which was armed at `side`, to
/// the check of start `judged`. `hold` and `adopted` hold the refusal of a record that does not show its part.
pub(super) struct Shown {
    judged: u64,
    start: u64,
    side: Side,
    hold: Result<Hold, String>,
    adopted: Result<Adopted, String>,
    answer: Option<Answer>,
}

impl Shown {
    /// What the cycle of `base` shows to the check of start `judged`, whose reads `reads` holds, and `None` for a cycle
    /// with no start at an instant of an invalidation.
    pub(super) fn of(base: &Base, judged: u64, reads: &Reads) -> Option<Self> {
        let (start, side) = worded_start(base, judged)?;
        let dir = base.state.as_path();
        let any_launch = Base {
            launch: None,
            ..base.clone()
        };
        let session = |of: u64| {
            let open = opening(dir, of, &any_launch)?;
            let session = open.and_then(|(open, _)| open.session);
            session.ok_or_else(|| format!("{} names no session", record_name("open", of)))
        };
        let hold = Record::read(dir, base, start).and_then(|record| {
            let shown = record.and_then(|record| record.hold(start));
            let own =
                shown.filter(|hold| hold.page.point == side && session(start) == Ok(hold.session));
            own.ok_or_else(|| {
                let name = record_name("instant", start);
                format!("{name} shows no hold of start {start} at {}", side.word())
            })
        });
        let adopted = (hold.clone())
            .and_then(|hold| Adopted::read(dir, (base, judged, session(judged)?), &hold));
        let answer = hold.as_ref().ok().map(|hold| hold.page.removal.key);
        Some(Self {
            judged,
            start,
            side,
            hold,
            adopted,
            answer: answer.and_then(|key| Answer::of(reads, key)),
        })
    }

    /// The rules of a committed removal that fail the cycle, in the order in which `RESULT` names one: the adopted
    /// coverage is the cause of a hit beside it, so it stands first. A hit is served whatever reply the dead owner had.
    fn failed(&self) -> Vec<&'static str> {
        let (Side::Behind, Ok(hold)) = (self.side, &self.hold) else {
            return Vec::new();
        };
        let served = |version: &u64| (1..=hold.page.removal.version).contains(version);
        let unadopted = self.adopted.as_ref().is_ok_and(|adopted| !adopted.excludes);
        let served = matches!(&self.answer, Some(Answer::Hit(version)) if served(version));
        let rules = [
            (unadopted, "check:adopted-coverage"),
            (served, "check:unanswered-commit-served"),
        ];
        let failing = rules.into_iter().filter(|(fails, _)| *fails);
        failing.map(|(_, rule)| rule).collect()
    }

    /// Puts the member `removal` into `report`.
    pub(super) fn stated(&self, report: &mut Value) {
        let refused = [self.hold.as_ref().err(), self.adopted.as_ref().err()];
        let hold = self.hold.as_ref().ok();
        report["removal"] = json!({
            "start": self.start,
            "instant": self.side.word(),
            "hold": hold.map(|hold| hold.page),
            "adopted": self.adopted.as_ref().ok(),
            "answer": self.answer.map(Answer::stated),
            "failed": self.failed(),
            "refused": refused.into_iter().flatten().next(),
        });
    }

    /// Applies the rules of the instant behind the crash's rules, whose judgment `judged` holds; `standing` gives the
    /// standing check's own `RESULT`, `CLOCK` and report. At `invalidation-unwritten` it withholds every verdict. At
    /// `invalidation-committed-unanswered` it keeps a refusal and a failing verdict, and turns one that holds.
    pub(super) fn ruled(
        &self,
        judged: Result<Option<(Value, Verdict)>, String>,
        standing: impl Fn() -> Result<(Value, String, Value), String>,
    ) -> Result<Option<(Value, Verdict)>, String> {
        let unwritten = self.side == Side::Ahead;
        let passed = match judged {
            Ok(None) if unwritten || !self.failed().is_empty() => {
                standing().map(|(result, clock, report)| Some((report, Ok((result, clock)))))
            }
            judged => judged,
        };
        let (mut report, verdict) = match passed {
            Ok(Some(judged)) => judged,
            Ok(None) => return Ok(None),
            Err(why) if unwritten => {
                let failed = standing().ok().and_then(|(result, ..)| stood(&result));
                let why = failed.map_or_else(|| why.clone(), |rule| format!("{rule}; {why}"));
                return Err(self.unjudged(Some(why)));
            }
            Err(why) => return Err(why),
        };
        let direct = report["interrupted"].as_u64() == Some(self.start);
        let verdict = match self.side {
            Side::Ahead => Err(self.unjudged(first_named(verdict))),
            Side::Behind => self.judged(direct, verdict),
        };
        self.stated(&mut report);
        match &verdict {
            Ok((result, _)) => report["result"] = result.clone(),
            Err(why) => {
                (report["result"], report["no_result"]) = (Value::Null, why.as_str().into());
                if let Some(members) = report.as_object_mut() {
                    members.remove("missed_carried");
                }
            }
        }
        Ok(Some((report, verdict)))
    }

    /// Why a cycle held at `invalidation-unwritten` is no result, behind `first`: the failing code that the verdict would
    /// have printed, or the refusal of another rule.
    fn unjudged(&self, first: Option<String>) -> String {
        let (start, word) = (self.start, self.side.word());
        let own = match &self.adopted {
            Ok(adopted) if adopted.excludes => format!(
                "start {start} was armed with {word}, and the coverage that start {} adopted excludes version {} of \
                 key {} already",
                self.judged, adopted.version, adopted.key
            ),
            _ => format!(
                "start {start} was armed with {word}, and no rule of this check judges the key behind a removal \
                 that was taken and not acknowledged"
            ),
        };
        first.map_or_else(|| own.clone(), |first| format!("{first}; {own}"))
    }

    /// `verdict` under the rules of a committed removal. The record of the hold and the adopted record are asked of the
    /// judged start that stands `direct`ly behind the hold; no later start adopts from it. A standing failure of rule 1 or
    /// 2 stands ahead of both, and a hit that the hold's own record condemns stands ahead of a refused adopted record.
    fn judged(&self, direct: bool, verdict: Verdict) -> Verdict {
        let (mut result, clock) = verdict?;
        if stood(&result).is_some() {
            return Ok((result, clock));
        }
        if direct {
            self.hold.as_ref().map_err(Clone::clone)?;
        }
        if result["ok"].as_bool() != Some(true) {
            return Ok((result, clock));
        }
        if let Some(rule) = self.failed().first() {
            failed_as(&mut result, rule);
        } else if direct {
            let adopted = self.adopted.as_ref().map_err(Clone::clone)?;
            if self.answer.is_none() {
                return Err(format!(
                    "the standing check took no answer to its read of key {}",
                    adopted.key
                ));
            }
        }
        Ok((result, clock))
    }
}

/// The code of a failing verdict or the reason of a withheld one.
fn first_named(verdict: Verdict) -> Option<String> {
    match verdict {
        Ok((result, _)) if result["ok"].as_bool() == Some(true) => None,
        Ok((result, _)) => Some(
            result["reason_code"]
                .as_str()
                .unwrap_or("a failing verdict")
                .to_owned(),
        ),
        Err(why) => Some(why),
    }
}

/// `sending` sends the pattern through its first invalidation, with a ledger row behind each acknowledged act, and no act
/// behind it. The wire's own wait can end that invalidation unanswered while the lane holds. Where the hold was
/// `relayed` by then, `sending` reads the key until a call ends with no reply, which the kill leaves, or `limit_s`
/// seconds have passed, so the fill ends behind the kill and leaves its connection to nothing else.
///
/// # Errors
///
/// The failure of an act, or of a read behind the hold.
pub(super) fn sending(
    (call, book): (&mut dyn Call, &mut Book),
    (session, limit_s): (u64, u64),
    pattern: &Pattern,
    relayed: impl Fn() -> bool,
    now: Shared<'_>,
) -> Result<(), String> {
    for act in pattern.steps() {
        let sent = acted(call, book, session, pattern, act);
        if act.op != Op::Invalidate {
            sent?;
            continue;
        }
        let Err(why) = sent else {
            return Ok(());
        };
        let end = window(&mut || now(), limit_s)?;
        let read = Request {
            op: Op::Get,
            key: act.key,
            version: 0,
            class: pattern.class(act.key),
        };
        while inside(now(), end) {
            if !relayed() {
                return Err(why);
            }
            std::thread::sleep(WATCH);
            call.call(read)?;
        }
        return Ok(());
    }
    Ok(())
}
