//! The share of a span for which a pass of the duties stood in flight, bounded from below by what the span's watch reads
//! behind each serving turn. A pass stands in flight from its start to the adoption of its Publish.
//!
//! The reads are three, and both trees that the module is built in hold them: the turn at which the owner's report first
//! names a checkpoint of the tenure, its *naming*; the duties' counts of refused and abandoned captures; and the
//! ceiling of the capture policy, which the module sets. A report moves at the record view behind a Publish's
//! adoption, so a naming stands behind the end of its pass, and no read shows a pass's start.
//!
//! Invariants:
//!
//! - LOWER-BOUND: a span's bound is its length less [`GAP_US`] for each gap between two passes that can reach into it,
//!   and less what its turns took past [`TURN_US`]. Let the report name capture `c` when the span opens, `c + 1` to
//!   `c + n` inside it and `c + n + 1` behind its close, with the counts unmoved. Each named capture's pass ran from its
//!   start to its adoption ahead of its naming, and none ran between two of them, since the captures follow one another
//!   and each start that ended otherwise moves a count. So the span holds time with no pass only between the adoption of
//!   one of these `n + 2` captures and the next start, and behind the last one at most up to its naming.
//! - GAP-BOUNDED: no such gap outlasts [`GAP_US`] while the span's requests move no suffix log, each store call of the
//!   lane is answered inside its deadline, and each turn ends inside [`TURN_US`]. The adoption of a Publish finds the
//!   lane idle, and sends it a record view that is due by then or a suffix step. Two routes end the gap:
//!   - The policy's ceiling, at the start commit: it counts from the start of the pass that ended, so ahead of the gap,
//!     and a start that it makes due waits for that step alone.
//!   - A publication that the watch owes, in this tree, where the ceiling starts no pass over a tenure that changed
//!     nothing. The view ahead of the Publish was sent before it, so the next one is due inside a view period of the
//!     adoption, and it names the capture. The watch owes the next pass at that turn. The pass starts at the turn behind
//!     it, or behind one more step where the turn sent one.
//!
//!   A view makes two store calls and a step at most two. The gap holds the view period, or the first step where that is
//!   longer, then the view, the second step and five turns: the adoption of each of the three jobs, the turn that sends
//!   the view and the start's own. The file store enforces no deadline, and no naming shows a store call that outlasts
//!   it: on that store the bound rests on the deadline as the duties' periods state it.
//! - BEHIND-A-PASS: a span opens at a naming that follows another by one capture with the counts unmoved. So the gap that
//!   it can open in is not the one behind the tenure's first Publish, which the log's opening lengthens, and each capture
//!   named inside the span was adopted inside it.
//! - OWED: the watch owes the duties a pass at each naming, and again where a count moves, so a tenure that changes
//!   nothing runs one pass behind the other. A pass owed ahead of the last one's end would be held a view period.
//! - WITNESSED: the bound rests on the lane's deadline, so the storage's own word stands beside it ([`Witness`]). The time
//!   seen in flight, but for the rest that the witness's ONE-STRETCH names, and the bound are lower bounds of one time. So
//!   a hit span stands where the time seen reads the share or more, whatever its bound reads. Where a turn of the span, or
//!   a stretch with no pass seen, is longer than [`GAP_US`], the bound's premise did not hold on it, and the bound can
//!   stand above the truth by an amount that no read shows. Such a span states no bound.
//! - MEASURED: a span of fills has no witness, and the ceiling of [`GAP_US`] is proven for no gap of it. So its bound takes
//!   the time that [`Views`] counted of its gaps in the place of that ceiling, and the span stands where that bound reads
//!   the share or more. The count takes in what a long turn or a stalled call adds, so the premise above says nothing of
//!   such a span.

use super::super::io2::tenure::SHARE_PERCENT;
use super::gaps::{Idle, Views};
use super::sizing::TIME_CEILING_NS;
use super::tenure::{STORE_DEADLINE_US, Turn, VIEW_US};
use super::witness::{Shown, Witness};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{CaptureError, Storage};

/// A serving turn's allowance in [`GAP_US`]. What a turn takes past it counts as time with no pass in flight.
pub(super) const TURN_US: u64 = 5_000;
/// The longest gap between two passes of a tenure whose requests move no suffix log, as GAP-BOUNDED proves it. Fills
/// move the log, whose steps by need and due publications can stand inside a gap: a span with fills asks its own proof.
pub(super) const GAP_US: u64 = {
    let ceiling = TIME_CEILING_NS / 1_000;
    let owed = VIEW_US + 4 * STORE_DEADLINE_US + 5 * TURN_US;
    if ceiling > owed { ceiling } else { owed }
};

/// What a span's reads show of the duties' passes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Flight {
    /// The span's microseconds on the watch's clock.
    pub(super) length_us: u64,
    /// The captures named inside the span, each by a Publish that was adopted inside it. One more can have been adopted
    /// ahead of the close and named behind it.
    pub(super) adopted: u64,
    /// The time that the span's turns took past [`TURN_US`] each.
    pub(super) late_us: u64,
    /// The longest time between two readings of the watch inside the span.
    pub(super) longest_us: u64,
    /// The duties' counts at the last reading, of the whole tenure. Neither moved while the span stood open.
    pub(super) refused: u64,
    pub(super) abandoned: u64,
    /// What the storage's answers showed of the span, and none where the span asked no question ([`Requests`]).
    pub(super) shown: Option<Shown>,
    /// The time that a span of fills counts with no pass in flight, and none in a span of hits, whose gaps [`GAP_US`]
    /// bounds.
    pub(super) idle: Option<Idle>,
}

impl Flight {
    /// The gaps between two passes that can reach into the span.
    pub(super) fn gaps(&self) -> u64 {
        self.idle.map_or(self.adopted + 2, |idle| idle.gaps)
    }

    /// The least time of the span for which a pass stood in flight. A span that measured no gap of its own has none but where
    /// it shows the bound's premise kept.
    pub(super) fn in_flight_us(&self) -> Option<u64> {
        if let Some(idle) = self.idle {
            return Some(self.length_us.saturating_sub(idle.total_us));
        }
        let idle = (self.gaps().saturating_mul(GAP_US)).saturating_add(self.late_us);
        (self.gaps_kept() == Some(true)).then(|| self.length_us.saturating_sub(idle))
    }

    /// Whether `part` of the span comes to [`SHARE_PERCENT`] of it or more. A span of no length holds no share.
    fn shares(&self, part_us: u64) -> bool {
        let share = u128::from(part_us) * 100;
        self.length_us > 0 && share >= u128::from(self.length_us) * u128::from(SHARE_PERCENT)
    }

    /// `part_us` in percent of the span, rounded down to two decimals.
    fn percent(&self, part_us: u64) -> String {
        let share = u128::from(part_us) * 10_000 / u128::from(self.length_us.max(1));
        format!("{}.{:02}", share / 100, share % 100)
    }

    /// Whether the bound reads the share or more. No row of a hit span is kept back by it.
    pub(super) fn held(&self) -> bool {
        (self.in_flight_us()).is_some_and(|part_us| self.shares(part_us))
    }

    /// Whether the storage's answers show the share or more. A span that asked no question shows none.
    pub(super) fn witnessed(&self) -> bool {
        (self.shown).is_some_and(|shown| self.shares(shown.flown_us))
    }

    /// Whether the bound's premise held on the span: false where a turn, or a stretch without a pass seen in flight, is
    /// longer than the bound takes for a gap. None where no turn is and the span asked no question, and none in a span whose
    /// gaps are measured, whose bound takes no such premise.
    pub(super) fn gaps_kept(&self) -> Option<bool> {
        if self.idle.is_some() {
            return None;
        }
        match self.longest_us <= GAP_US {
            true => self.shown.map(|shown| shown.unseen_us <= GAP_US),
            false => Some(false),
        }
    }

    /// The bound and the time seen in flight, each in percent of the span.
    pub(super) fn percents(&self) -> (Option<String>, Option<String>) {
        let seen_us = self.shown.map(|shown| shown.flown_us);
        let percent = |part_us| self.percent(part_us);
        (self.in_flight_us().map(percent), seen_us.map(percent))
    }
}

/// What a span's requests are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Requests {
    /// Gets of loaded keys, which move no suffix log.
    Hits,
    /// Fills among them. The witness asks nothing in such a span: a suffix step that lost its try to the question can leave
    /// an end of the log where a fill meets it and is refused. The watch's reading of the owner's report tries the same
    /// mutex in each serving turn of such a span as well, and [`Passes::awaited`] does between a naming and the next start.
    Fills,
}

struct Open {
    begin_us: u64,
    end_us: Option<u64>,
    adopted: u64,
    late_us: u64,
    longest_us: u64,
    witness: Option<Witness>,
    /// What the witness showed, from the close on.
    shown: Option<Shown>,
    /// Whether a naming stands behind the close.
    named: bool,
    /// The captures that the duties refused and abandoned, and the ones that the report skipped, from the opening to the
    /// naming behind the close. No bound holds over any of them.
    missed: [u64; 3],
    /// Why the storage answers no more.
    broken: Option<String>,
    /// Whether the span measures its gaps, as one of fills does.
    measured: bool,
}

impl Open {
    /// Why no bound holds over the span.
    fn unbound(&self) -> Option<String> {
        let [refused, abandoned, skipped] = self.missed;
        let missed = (self.missed != [0; 3]).then(|| {
            format!(
                "captures of the span: {refused} refused, {abandoned} abandoned, {skipped} skipped by the report"
            )
        });
        self.broken.clone().or(missed)
    }
}

/// The reads of one watch, a turn at a time, over one span at a time.
#[derive(Default)]
pub(super) struct Passes {
    at_us: u64,
    /// The counts of refused and abandoned captures at the last reading, and none under no capture policy.
    counts: Option<(u64, u64)>,
    /// The capture that the report named last.
    named: Option<u32>,
    /// The namings that ended at the last one, each by the capture behind the one before it with the counts unmoved.
    chained: u32,
    /// Whether the last reading was a naming.
    naming: bool,
    span: Option<Open>,
    views: Views,
}

impl Passes {
    /// Reads `turn` at `at_us`, a reading of one clock that never goes back, and owes the duties a pass where OWED asks
    /// it. A call ahead of the duties' turn reads nothing, so a watch can hand it both calls of a serving turn.
    pub(super) fn turn(&mut self, at_us: u64, turn: &Turn<'_, '_>) {
        if !turn.behind {
            return;
        }
        let own = (turn.checkpoint()).filter(|named| named.session == turn.session);
        let counts = turn.captures.refused.zip(turn.captures.abandoned);
        let named = own.map(|named| named.capture);
        if let Some(span) = self.span.as_mut().filter(|span| span.end_us.is_none())
            && let Some(witness) = &mut span.witness
            && let Err(refused) = witness.turn(at_us, turn.storage, named.unwrap_or(0))
        {
            let why = || format!("the storage's captures ended, {refused:?}");
            span.broken.get_or_insert_with(why);
        }
        if self.read(at_us, named, counts) {
            turn.owed.set(true);
        }
        self.views.turn(at_us, turn.view_age_us, self.naming);
    }

    /// Hands the count of the gaps the storage's word on the pass behind the capture that the report named last, where that
    /// count waits for its start. A span of fills alone asks it, behind [`turn`](Self::turn) of the same reading: one try of
    /// the capture mutex in each serving turn from a naming to the next start. A capture that started answers as in flight
    /// or, behind its end, as idle. A try that finds the mutex held shows no start.
    pub(super) fn awaited(&mut self, storage: &Storage<TestPlatform>) {
        if self.views.waits() {
            let next = self.named().saturating_add(1);
            let answer = storage.capture_side_len(next).map(drop);
            let started = matches!(answer, Ok(()) | Err(CaptureError::Idle));
            self.views.started(started);
        }
    }

    /// One reading: the capture that the report names, of the tenure's own session, and the duties' counts. Returns
    /// whether the watch owes the duties a pass.
    pub(super) fn read(
        &mut self,
        at_us: u64,
        named: Option<u32>,
        counts: Option<(u64, u64)>,
    ) -> bool {
        let turn_us = at_us.saturating_sub(self.at_us);
        let moved = self.counts.is_some() && counts != self.counts;
        let (last, before) = (self.named, self.counts);
        self.naming = named.is_some() && named != last;
        let follows = last.and_then(|last| last.checked_add(1)) == named;
        (self.at_us, self.counts) = (at_us, counts);
        if moved {
            self.chained = 0;
        }
        if self.naming {
            self.named = named;
            self.chained = match follows {
                true => self.chained + 1,
                false => 1,
            };
        }
        if let Some(span) = self.span.as_mut().filter(|span| !span.named) {
            // The turn that ends at the closing reading is counted ahead of the close, and no turn behind it reaches in.
            if span.end_us.is_none() {
                span.late_us += turn_us.saturating_sub(TURN_US);
                span.longest_us = span.longest_us.max(turn_us);
            }
            if let Some((before, now)) = before.zip(counts) {
                span.missed[0] += now.0.saturating_sub(before.0);
                span.missed[1] += now.1.saturating_sub(before.1);
            }
            if self.naming && !follows {
                let skipped = (named.zip(last)).map(|(named, last)| named.saturating_sub(last));
                span.missed[2] += u64::from(skipped.unwrap_or(0).saturating_sub(1)).max(1);
            }
            if self.naming {
                match span.end_us {
                    None => span.adopted += 1,
                    Some(_) => span.named = true,
                }
            }
        }
        self.naming || moved
    }

    /// The capture that the report named last, and 0 ahead of the first naming.
    pub(super) fn named(&self) -> u32 {
        self.named.unwrap_or(0)
    }

    /// Whether a span can open at the last reading, as BEHIND-A-PASS asks.
    ///
    /// # Errors
    ///
    /// The text says that the duties hold no capture policy, under which no reading names a capture.
    pub(super) fn opens(&self) -> Result<bool, String> {
        match self.counts {
            None => Err("the duties hold no capture policy".to_owned()),
            Some(_) => Ok(self.naming && self.chained > 1),
        }
    }

    /// Whether the captures named last follow one another, so that a span of fills can open at any reading until the next
    /// one.
    pub(super) fn follows(&self) -> bool {
        self.chained > 1
    }

    /// Opens a span of `requests` at the last reading, in the place of the one before, and returns that instant. A span of
    /// hits opens where [`opens`](Self::opens) reads so, and one of fills where [`follows`](Self::follows) does.
    ///
    /// # Errors
    ///
    /// The text says why no span opens at this reading. The span before stays.
    pub(super) fn open(&mut self, requests: Requests) -> Result<u64, String> {
        let opens = self.opens()?;
        let takes = match requests {
            Requests::Hits => opens,
            Requests::Fills => self.follows(),
        };
        if !takes {
            let (naming, chained) = (self.naming, self.chained);
            return Err(format!(
                "no span of {requests:?} opens at this reading: a naming {naming}, {chained} in a row"
            ));
        }
        self.span = Some(Open {
            begin_us: self.at_us,
            end_us: None,
            adopted: 0,
            late_us: 0,
            longest_us: 0,
            witness: (requests == Requests::Hits).then(|| Witness::begun(self.at_us)),
            shown: None,
            named: false,
            missed: [0; 3],
            broken: None,
            measured: requests == Requests::Fills,
        });
        self.views.open(self.at_us);
        Ok(self.at_us)
    }

    /// Closes the span at the last reading, and returns that instant. The bound stands once a later reading names the
    /// next capture ([`whole`](Self::whole)).
    pub(super) fn close(&mut self) -> u64 {
        if let Some(span) = self.span.as_mut().filter(|span| span.end_us.is_none()) {
            span.end_us = Some(self.at_us);
            span.shown = (span.witness.as_ref()).map(|witness| witness.shown(self.at_us));
            self.views.close(self.at_us);
        }
        self.at_us
    }

    /// Whether the span needs no further reading: a naming stands behind its close, or no bound holds over it.
    pub(super) fn whole(&self) -> bool {
        (self.span.as_ref()).is_some_and(|span| span.named || span.unbound().is_some())
    }

    /// The span's share.
    ///
    /// # Errors
    ///
    /// The text says why the reads bound no share: the duties hold no capture policy or the watch took no reading, no span
    /// opened or closed, a capture of it was refused, abandoned or skipped by the report, with the count of each, none was
    /// named behind the close, or the storage's captures ended.
    pub(super) fn flight(&self) -> Result<Flight, String> {
        self.opens()?;
        let span = (self.span.as_ref()).ok_or("no span opened behind a named pass")?;
        if let Some(why) = span.unbound() {
            return Err(why);
        }
        let end_us = span.end_us.ok_or("the span did not close")?;
        let (refused, abandoned) = self.counts.unwrap_or_default();
        let idle = self.views.idle().filter(|_| span.measured);
        match span.named {
            false => Err("no capture was named behind the span's close".to_owned()),
            true => Ok(Flight {
                length_us: end_us.saturating_sub(span.begin_us),
                adopted: idle.map_or(span.adopted, |idle| idle.adopted),
                late_us: span.late_us,
                longest_us: span.longest_us,
                refused,
                abandoned,
                shown: span.shown,
                idle,
            }),
        }
    }
}
