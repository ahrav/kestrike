//! The time of a span of fills for which no pass of the duties is shown in flight, counted between the record views that
//! the span's watch sees adopted.
//!
//! Fills move the suffix log. So a gap between two passes can hold steps of the log that a span of hits has none of, and
//! the file store ends no step at its deadline. This count takes no length for a gap. It measures each one, from a view
//! that stands ahead of it to one that stands behind it.
//!
//! Invariants:
//!
//! - BETWEEN-VIEWS: let the report name a capture first at one view. The gap behind that capture's pass begins behind the
//!   view before it and ends ahead of the view after it, by the order of the duties' turn alone:
//!   - The lane runs one job at a time. The duties send a Publish over an idle lane alone, and no view while a Publish or a
//!     step runs. So a Publish that was adopted ahead of the earlier view would have been named by that view.
//!   - The watch owes the duties a pass at the naming. The start then waits for the set alone, which one step can hold. The
//!     turn that adopts this step starts the pass ahead of any further step, and the next view is sent behind the step. A
//!     step by need goes ahead of the start in every other turn, but never beside a view. So a view that was sent at the
//!     naming and is adopted in the very next turn can still have the start behind it, and the gap goes on to the view
//!     behind that one.
//! - CEILING-COUNTED: at the start commit the policy's ceiling makes a start due and nothing that the watch owes. It counts
//!   from the start of the pass that ended. So a gap goes on to the first view that stands a ceiling or more behind an
//!   instant by which that pass had started.
//! - NEVER-SHORT: a view that the watch does not see leaves the two stretches beside it one longer stretch, and a store call
//!   that stalls inside a gap holds the next view back. Either adds to the time counted and takes nothing off it.

use super::sizing::TIME_CEILING_NS;

/// The time that a span counts with no pass in flight.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Idle {
    pub(super) total_us: u64,
    /// The gaps that reach into the span.
    pub(super) gaps: u64,
    pub(super) longest_us: u64,
    /// The captures named inside the span whose Publish was adopted inside it, since a view stands between the opening and
    /// the naming.
    pub(super) adopted: u64,
}

struct Span {
    begin_us: u64,
    end_us: Option<u64>,
    idle: Idle,
    /// The gap that the last stretch belongs to: its end and its length inside the span.
    gap: (u64, u64),
    /// Whether a view stands behind the close, which decides the stretch that the close cuts.
    whole: bool,
}

impl Span {
    /// Counts the stretch from `from_us` to `to_us`, as far as it lies inside the span.
    fn count(&mut self, from_us: u64, to_us: u64) {
        let from_us = from_us.max(self.begin_us);
        let to_us = self.end_us.map_or(to_us, |end_us| to_us.min(end_us));
        if to_us <= from_us {
            return;
        }
        let (ended_us, length_us) = self.gap;
        let length_us = match ended_us == from_us && length_us > 0 {
            true => length_us + to_us - from_us,
            false => {
                self.idle.gaps += 1;
                to_us - from_us
            }
        };
        self.gap = (to_us, length_us);
        self.idle.total_us += to_us - from_us;
        self.idle.longest_us = self.idle.longest_us.max(length_us);
    }
}

/// The views of one watch, a turn at a time, over one span at a time.
#[derive(Default)]
pub(super) struct Views {
    /// The turn of the last view.
    at_us: u64,
    /// The last view's age at the last reading.
    age_us: Option<u64>,
    /// Whether the pass behind the one named last can be yet to start.
    waits: bool,
    /// An instant by which the pass that started last had started, and none ahead of the first naming.
    started_us: Option<u64>,
    /// The turns since the last naming.
    turns: u64,
    span: Option<Span>,
}

impl Views {
    /// Reads one serving turn at `at_us`, behind the duties' turn: the time since the last view that read the tenure's
    /// record was sent, which falls in the turn that adopts such a view alone, and whether the report names another
    /// capture than at the turn before.
    pub(super) fn turn(&mut self, at_us: u64, age_us: Option<u64>, naming: bool) {
        let fell = (age_us.zip(self.age_us)).is_some_and(|(age_us, last_us)| age_us < last_us);
        self.age_us = age_us;
        self.turns = if naming { 0 } else { self.turns + 1 };
        if !fell && !naming {
            return;
        }
        let waited = self.waits;
        if let Some(span) = &mut self.span {
            if naming || waited {
                span.count(self.at_us, at_us);
            }
            let inside = self.at_us >= span.begin_us && span.end_us.is_none();
            span.idle.adopted += u64::from(naming && inside);
            span.whole |= span.end_us.is_some();
        }
        let ceiling_us = TIME_CEILING_NS / 1_000;
        let started = self.turns > 1
            && (self.started_us).is_some_and(|started_us| at_us >= started_us + ceiling_us);
        self.waits = naming || (waited && !started);
        // An awaited pass has started by this turn where it is awaited no more, or where it was named itself. So has the
        // first pass that was named.
        if waited && !self.waits || naming && (waited || self.started_us.is_none()) {
            self.started_us = Some(at_us);
        }
        self.at_us = at_us;
    }

    /// Opens a span at `begin_us`, the last reading, in the place of the one before.
    pub(super) fn open(&mut self, begin_us: u64) {
        self.span = Some(Span {
            begin_us,
            end_us: None,
            idle: Idle::default(),
            gap: (0, 0),
            whole: false,
        });
    }

    /// Closes the span at `end_us`, the last reading.
    pub(super) fn close(&mut self, end_us: u64) {
        if let Some(span) = self.span.as_mut().filter(|span| span.end_us.is_none()) {
            span.end_us = Some(end_us);
        }
    }

    /// The span's time with no pass shown in flight, once a view stands behind its close.
    pub(super) fn idle(&self) -> Option<Idle> {
        (self.span.as_ref())
            .filter(|span| span.whole)
            .map(|span| span.idle)
    }
}
