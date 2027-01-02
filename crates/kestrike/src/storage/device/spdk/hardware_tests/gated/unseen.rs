//! The hold of the store lane at the page write of an invalidation whose reply the owner has not seen, the record
//! of the coverage that the next start adopted, and the judgments of the crash exercise's `check` behind such a
//! hold.
//!
//! Invariants:
//!
//! - PAGE-PROVES: the lane's thread holds at an instant only where the page that its own client reads there shows
//!   the instant: ahead of the write a page that does not exclude the invalidated version, and behind it a page
//!   that holds this tenure's fence and excludes it. A returned job proves neither.
//! - ONE-JOB: the first page job that meets the armed side decides. Where its page does not prove the instant, where
//!   the read of it fails, or where no invalidation was noted in flight ahead of it, the job goes on and the tenure
//!   holds at no later one.
//! - OWNER-SERVES: a hold stops the store lane's thread alone. Nothing releases it but the tenure's end, ahead of
//!   the lane's join, which unwinds the held job: a write that was held ahead of its request is never made, and one
//!   held behind it gives the owner no completion.
//! - ADOPTED-AHEAD-OF-SERVICE: the owner of a start behind such a hold records what its recovery adopted for the
//!   key on its first serving turn, ahead of the socket's bind, and no later reading of the store takes its place.
//! - FAILURE-FIRST: behind a committed write a hit inside the invalidated interval fails ahead of every reason to
//!   give no result but the absence of the hold itself, and so does an adopted coverage that lacks the exclusion.
//!   No absent or foreign record passes a cycle.

use std::num::NonZeroU16;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::super::cell::channel::{Call, Replied, Reply};
use super::super::cell::exercise::record_name;
use super::super::cell::inputs::Base;
use super::super::cell::measure::inside;
use super::super::cell::ops::{Op, Request, key_bytes};
use super::super::cell::owner::FORM;
use super::crash::{Shared, Word, window};
use super::instants::{self, Armed, Flight, Instant, Record, Turn, line, recorded};
use super::pass::{Removal, Removals};
use crate::failover::records::CoveragePage;
use crate::host::lane::{LANE_HOOK, PAGE_ASK, Point};
use crate::net::ownership::Shard;
use crate::storage::CacheVersion;
use crate::storage::page_coverage::Coverage;
use crate::storage::store::{Key, Read, StoreError};

/// The coverage pages of a gated tenure's shard.
const PAGES: NonZeroU16 = NonZeroU16::MIN;

/// The side of the page's store write at which the lane's thread holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Side {
    /// The lane runs the page's job, and its store write is not made.
    Ahead,
    /// The page's store write committed, and its completion has not reached the owner.
    Behind,
}

impl Side {
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Ahead => "invalidation-unwritten",
            Self::Behind => "invalidation-committed-unanswered",
        }
    }

    /// Whether `page`, as the store holds it at this side, proves the hold of `act` in the tenure of `session`.
    pub(super) fn proved(
        self,
        page: &CoveragePage,
        session: u64,
        (key, version): (u64, u64),
    ) -> bool {
        let coverage = Coverage::of_pages(PAGES, std::slice::from_ref(page));
        let excluded = coverage.excludes(&key_bytes(key), CacheVersion(version));
        match self {
            Self::Ahead => !excluded,
            Self::Behind => excluded && page.fence == session,
        }
    }
}

/// The member `page_write` of the record of a hold at one of the two instants: the side as `point`, the page's
/// number, whether the page read back at the hold shows the write committed under the tenure's fence, and the
/// invalidation in flight with what the owner's turns showed of its removal, as [`Removal`] words it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PageWrite {
    pub(crate) point: Side,
    pub(crate) page: u16,
    pub(crate) committed: bool,
    pub(crate) removal: Removal,
}

impl PageWrite {
    /// Whether the member states what a hold at `side` writes beside `flight`, the record's act in flight: none once
    /// the wire's own wait has ended it, and else the invalidation that the member names.
    pub(super) fn stands_at(&self, side: Side, flight: Option<&Flight>) -> bool {
        let own = |flight: &Flight| *flight == self.flight();
        self.point == side
            && self.committed == (side == Side::Behind)
            && u32::from(self.page) < u32::from(PAGES.get())
            && flight.is_none_or(own)
    }

    /// The invalidation that the hold keeps in flight, also where the wire's wait ended ahead of the record.
    pub(super) fn flight(&self) -> Flight {
        Flight {
            op: Op::Invalidate.word().to_owned(),
            key: self.removal.key,
            version: self.removal.version,
        }
    }
}

/// An invalidation in flight as the owner's turn showed it: the shard whose page carries it, the tenure's session,
/// and the act by key and version.
#[derive(Clone, Copy)]
struct Noted {
    shard: Shard,
    session: u64,
    act: (u64, u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// No page job met the armed side.
    Waiting,
    /// The lane's thread waits at the write of this page.
    Held(u16),
    /// The job that met the armed side went on, or its page is being read.
    Over,
}

struct Standing {
    step: Step,
    noted: Option<Noted>,
    ended: bool,
}

/// The state of the hold, which the owner's thread and the lane's share.
struct Gate {
    side: Side,
    standing: Mutex<Standing>,
    moved: Condvar,
}

impl Gate {
    fn standing(&self) -> MutexGuard<'_, Standing> {
        (self.standing.lock()).unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs on the lane's thread. At the first point of the armed side it asks for the page, whose read decides.
    fn reached(self: &Arc<Self>, point: Point) {
        let (side, page) = match point {
            Point::PageSubmitted(page) => (Side::Ahead, page),
            Point::PageReturned(page) => (Side::Behind, page),
            _ => return,
        };
        let mut standing = self.standing();
        if side != self.side || standing.step != Step::Waiting {
            return;
        }
        standing.step = Step::Over;
        let Some(noted) = standing.noted else {
            return;
        };
        let gate = Arc::clone(self);
        let judged = move |read| gate.judged(page, noted, read);
        PAGE_ASK.set(Some((Key::Page(noted.shard, page), Box::new(judged))));
    }

    /// Runs on the lane's thread with its client's read of the page. It returns where the page does not prove the
    /// instant, and else holds the thread until the tenure's end and unwinds the job.
    fn judged(&self, page: u16, noted: Noted, read: Result<Read<CoveragePage>, StoreError>) {
        let proved =
            |read: Read<CoveragePage>| (self.side).proved(read.value(), noted.session, noted.act);
        if !read.is_ok_and(proved) {
            return;
        }
        let mut standing = self.standing();
        standing.step = Step::Held(page);
        while !standing.ended {
            standing = (self.moved.wait(standing)).unwrap_or_else(PoisonError::into_inner);
        }
        drop(standing);
        std::panic::resume_unwind(Box::new(()));
    }
}

/// The hold of a tenure that was armed at one of the two instants, as the tenure's watch keeps it on the owner's
/// thread. Its drop ends the hold, as [`Unseen::end`] does.
pub(super) struct Unseen {
    gate: Arc<Gate>,
    removals: Removals,
    recorded: bool,
}

impl Drop for Unseen {
    fn drop(&mut self) {
        self.end();
    }
}

impl Unseen {
    pub(super) fn new(side: Side) -> Self {
        let standing = Standing {
            step: Step::Waiting,
            noted: None,
            ended: false,
        };
        Self {
            gate: Arc::new(Gate {
                side,
                standing: Mutex::new(standing),
                moved: Condvar::new(),
            }),
            removals: Removals::default(),
            recorded: false,
        }
    }

    /// Arms the lane's seam of the calling thread, the owner's, from which the lane's start takes it. The hook stays
    /// allocated for the process's life, one an armed tenure.
    pub(super) fn plant(&self) {
        let gate = Arc::clone(&self.gate);
        LANE_HOOK.set(Some(Box::leak(Box::new(move |point| gate.reached(point)))));
    }

    /// Ends a hold of the lane's thread for good.
    pub(super) fn end(&self) {
        self.gate.standing().ended = true;
        self.gate.moved.notify_all();
    }

    /// Notes the turn's invalidation in flight for the lane's thread. The wire's act stands on the turn that starts
    /// it, whose end this is, and the owner reads its frames on a later poll, so the note stands ahead of the submit
    /// of the page job that carries it.
    pub(super) fn note(&mut self, turn: &Turn<'_>) {
        self.removals.note(turn);
        let Some((act, (shard, _))) = self.removals.sent().zip(turn.storage.attached_pair()) else {
            return;
        };
        self.gate.standing().noted = Some(Noted {
            shard,
            session: turn.session,
            act,
        });
    }

    /// The side on each turn on which the lane holds, the owner was seen to take the invalidation and no record of
    /// the hold was tried.
    pub(super) fn unrecorded(&self) -> Option<Side> {
        let stands = !self.recorded && self.stated(0).is_some();
        stands.then_some(self.gate.side)
    }

    /// Whether the hold's one record was tried. The watch then answers no ask, whose record would replace it.
    pub(super) fn recorded(&self) -> bool {
        self.recorded
    }

    pub(super) fn record(&mut self) {
        self.recorded = true;
    }

    /// The record's member for a turn whose journal is persisted below `persisted`, `None` while the lane does not
    /// hold or no turn has shown the owner take the invalidation.
    pub(super) fn stated(&self, persisted: u64) -> Option<PageWrite> {
        let Step::Held(page) = self.gate.standing().step else {
            return None;
        };
        Some(PageWrite {
            point: self.gate.side,
            page,
            committed: self.gate.side == Side::Behind,
            removal: self.removals.stated(persisted)?,
        })
    }
}

/// The record `cell-adopted.<ordinal>` of a start behind an interrupted one whose record shows a hold at a page write:
/// the invalidation that record names, and what the coverage that this start's recovery adopted holds of it. The
/// owner reads it on its first serving turn. `intervals` holds the key's intervals, each from its lowest version to
/// its highest, and none where the coverage holds none. `excludes` is whether the coverage excludes the version,
/// which a saturated page does with no interval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Adopted {
    form: u64,
    run: String,
    cycle: u64,
    ordinal: u64,
    pub(crate) session: u64,
    pub(crate) earlier: u64,
    pub(crate) key: u64,
    pub(crate) version: u64,
    pub(crate) intervals: Vec<[u64; 2]>,
    pub(crate) excludes: bool,
}

impl Adopted {
    pub(super) const KIND: &'static str = "adopted";

    /// The entry of judged start `ordinal`, whose open names `session`, behind the hold `of` of its earlier start.
    ///
    /// # Errors
    ///
    /// The refusal of the record, and a text for an absent one, for one of another session, earlier start or
    /// invalidation, and for one whose intervals hold the version that it reads as not excluded.
    fn standing(
        (dir, base, ordinal): (&Path, &Base, u64),
        session: Option<u64>,
        (earlier, removal): (u64, Removal),
    ) -> Result<Self, String> {
        let name = record_name(Self::KIND, ordinal);
        let Some(entry) = recorded::<Self>(dir, Self::KIND, ordinal, base)? else {
            return Err(format!(
                "no {name} stands: what the recovery adopted is unread"
            ));
        };
        if Some(entry.session) != session {
            return Err(format!(
                "{name} names another session than the open of its start"
            ));
        }
        let named = (entry.earlier, entry.key, entry.version);
        if named != (earlier, removal.key, removal.version) {
            return Err(format!(
                "{name} names another invalidation than the one that start {earlier} held"
            ));
        }
        let holds = |[low, high]: &[u64; 2]| (*low..=*high).contains(&entry.version);
        if !entry.excludes && entry.intervals.iter().any(holds) {
            return Err(format!(
                "{name} reads a version of its own intervals as not excluded"
            ));
        }
        Ok(entry)
    }
}

/// `adopted` publishes the record of what `coverage` holds of the invalidation that the earlier start of the calling
/// thread's tenure held at a page write, and nothing for a tenure behind no such hold. `coverage` is the one that the
/// recovery of start `ordinal` adopted, `None` where the owner holds none.
///
/// # Errors
///
/// A text for an owner with no coverage and for a record that `publish` refused.
pub(super) fn adopted(
    (run, cycle, ordinal): (&str, u64, u64),
    session: u64,
    coverage: Option<&Coverage>,
    publish: impl FnOnce(&str, &[u8]) -> std::io::Result<()>,
) -> Result<(), String> {
    let Some((earlier, removal)) = instants::behind_unseen() else {
        return Ok(());
    };
    let coverage = coverage.ok_or("adopted record: the owner holds no coverage")?;
    let (key, version) = (key_bytes(removal.key), CacheVersion(removal.version));
    let intervals = coverage.intervals_of(&key).into_iter();
    let record = Adopted {
        form: FORM,
        run: run.to_owned(),
        cycle,
        ordinal,
        session,
        earlier,
        key: removal.key,
        version: removal.version,
        intervals: intervals
            .map(|interval| [interval.low().0, interval.high().0])
            .collect(),
        excludes: coverage.excludes(&key, version),
    };
    publish(
        &record_name(Adopted::KIND, ordinal),
        line(&record).as_bytes(),
    )
    .map_err(|error| format!("adopted record {:?}", error.kind()))
}

/// What the standing check read of a key: the version whose bytes its hit held, or a miss.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Answer {
    Hit(u64),
    Miss,
}

/// The interrupted start that a judged one stands behind, where it was armed at one of the two instants, with the hold
/// that its owner's record shows or why it shows none.
pub(super) struct Behind {
    start: u64,
    side: Side,
    hold: Result<PageWrite, String>,
}

impl Behind {
    /// Reads the start that start `last` stands behind by its armed record. `None` for a start behind none, behind one
    /// that was armed with another word or with none, and behind one of whose history no reading is had: [`super::crash`]
    /// refuses such a history.
    pub(super) fn of(dir: &Path, base: &Base, last: u64) -> Option<Self> {
        let (start, opening) = instants::earlier(dir, base, last).ok()??;
        let armed = Armed::read(dir, base, start).ok()??;
        let side = armed.instant.unseen()?;
        let name = record_name("instant", start);
        let hold = Record::read(dir, base, start).and_then(|record| {
            let record =
                record.ok_or_else(|| format!("no {name} stands: start {start} shows no hold"))?;
            if Some(record.session) != opening.session {
                return Err(format!(
                    "{name} names another session than the open of its start"
                ));
            }
            (record.page_write.filter(|write| write.point == side))
                .ok_or_else(|| format!("{name} shows no hold at {}", side.word()))
        });
        Some(Self { start, side, hold })
    }
}

/// The sentence of a cycle that was held ahead of the page's write.
pub(super) const UNJUDGED: &str = "no rule of this check judges the key of an invalidation that was held at \
                                   invalidation-unwritten";

/// The sentence of a recovery that adopted what its record says was never written.
const EXCLUDED: &str = "the recovery adopted an exclusion of the version whose page write was held ahead of its \
                        request";

/// `ruled` applies the rules of a hold at a page write to the verdict of `check` over start `last`, whose open names
/// `session`, and states the hold, the adopted entry and the key's answer under the report's member `page_write`.
/// `standing` is the result that the standing check printed, for a failure behind a verdict that gave none, and
/// `answered` what that check read of a key.
///
/// Ahead of the write no cycle has a result: the reason is the standing failure of rule 1 or rule 2 where one stands,
/// then the reason that `verdict` gives, then the hold or the entry that does not stand, an entry that excludes the
/// version, and at last [`UNJUDGED`]. Behind it those two failures stay as they are, and a record that shows no hold
/// gives no result. A hit of the key at a version that the invalidation covers then fails with
/// `check:unanswered-commit-served`, and behind it an entry that does not exclude the version fails with
/// `check:adopted-coverage`, whatever the key's answer. Each of the two stands ahead of a reason of `verdict` to give no
/// result. An entry that does not stand, or a key with no answer, gives no result in the place of a verdict that
/// passes, and every other cycle keeps `verdict`.
pub(super) fn ruled(
    (dir, base, last): (&Path, &Base, u64),
    (behind, session): (&Behind, Option<u64>),
    (standing, answered): (Option<Value>, impl FnOnce(u64) -> Option<Answer>),
    (mut report, verdict): (Value, Result<Value, String>),
) -> (Value, Result<Value, String>) {
    let held = behind.hold.as_ref();
    let adopted = held.map_err(String::clone).and_then(|write| {
        Adopted::standing((dir, base, last), session, (behind.start, write.removal))
    });
    let answer = held.ok().and_then(|write| answered(write.removal.key));
    let (said, version) = match answer {
        Some(Answer::Hit(version)) => (Some("hit"), Some(version)),
        Some(Answer::Miss) => (Some("miss"), None),
        None => (None, None),
    };
    report["page_write"] = json!({
        "instant": behind.side.word(),
        "hold": held.ok(),
        "adopted": adopted.as_ref().ok(),
        "answer": said,
        "version": version,
    });
    let stood = (verdict.as_ref().ok()).and_then(super::crash::stood);
    let verdict = match behind.side {
        Side::Ahead => {
            let excluded = || match &adopted {
                Err(why) => Some(why.clone()),
                Ok(entry) => entry.excludes.then(|| EXCLUDED.to_owned()),
            };
            Err(stood
                .map(|code| format!("{code} fails behind a hold at {}", behind.side.word()))
                .or_else(|| verdict.err())
                .or_else(excluded)
                .unwrap_or_else(|| UNJUDGED.to_owned()))
        }
        Side::Behind if stood.is_some() => verdict,
        Side::Behind => held.map_err(String::clone).and_then(|write| {
            let served = matches!(answer, Some(Answer::Hit(at)) if at <= write.removal.version);
            let unadopted = adopted.as_ref().is_ok_and(|entry| !entry.excludes);
            let rule = match (served, unadopted) {
                (true, _) => Some("check:unanswered-commit-served"),
                (false, true) => Some("check:adopted-coverage"),
                (false, false) => None,
            };
            match rule {
                Some(rule) => {
                    let mut result = verdict.or_else(|why| standing.ok_or(why))?;
                    super::check::failed_as(&mut result, rule);
                    Ok(result)
                }
                None => verdict.and_then(|result| {
                    if result["ok"].as_bool() == Some(true) {
                        adopted?;
                        answer.ok_or("the standing check read no answer of the invalidated key")?;
                    }
                    Ok(result)
                }),
            }
        }),
    };
    match &verdict {
        Ok(result) => (report["result"], report["no_result"]) = (result.clone(), Value::Null),
        Err(why) => (report["result"], report["no_result"]) = (Value::Null, why.as_str().into()),
    }
    (report, verdict)
}

/// How often a fill behind a relayed hold asks whether its owner still answers.
const ASK_AGAIN: Duration = Duration::from_millis(100);

/// `replied` is what a fill at one of the two instants takes `reply` to its `request` for. `word` is the fill's word,
/// which its watcher takes as it relays the hold's record.
///
/// Behind a relayed hold the wire's own wait ends the invalidation in flight with an error reply while the lane still
/// holds it. That reply is no act: `replied` reads the invalidated key, which the owner has removed, until a read ends
/// with no reply or the limit of `now` passes, and returns that end as the call's own. An acknowledgment there shows
/// that the hold did not hold, and its error leaves the act with no row. An acknowledgment ahead of the relay closes the
/// word, so no later record is relayed as a hold. Every other reply is returned as it came.
///
/// # Errors
///
/// The error of `reply`, and the three ends above.
pub(super) fn replied<C: Call>(
    call: &mut C,
    request: Request,
    reply: Result<Reply, String>,
    word: &OnceLock<Word>,
    (now, limit_s): (Shared<'_>, u64),
) -> Result<Reply, String> {
    let replied = match &reply {
        Ok(reply) if request.op == Op::Invalidate => &reply.replied,
        _ => return reply,
    };
    let relayed = match replied {
        Replied::Acked => word.set(Word::Closed).is_err(),
        _ => true,
    };
    let relayed = relayed && matches!(word.get(), Some(Word::Taken));
    match replied {
        Replied::Acked if relayed => {
            Err("the owner acknowledged the invalidation that its record states held".to_owned())
        }
        Replied::Error if relayed => {
            let end = window(&mut || now(), limit_s)?;
            let read = Request {
                op: Op::Get,
                version: 0,
                ..request
            };
            while inside(now(), end) {
                std::thread::sleep(ASK_AGAIN);
                call.call(read)?;
            }
            Err("the owner did not answer inside the limit".to_owned())
        }
        _ => reply,
    }
}
