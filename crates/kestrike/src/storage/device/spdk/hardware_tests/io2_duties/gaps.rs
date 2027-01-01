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
//!   view before it, by the order of the duties' turn alone. The lane runs one job at a time. The duties send a Publish over
//!   an idle lane alone, and no view while a Publish or a step runs. So a Publish that was adopted ahead of the earlier view
//!   would have been named by that view.
//! - STARTED-AS-SHOWN: the gap goes on to the first view that stands at the next pass's start or behind it, and the storage
//!   says whether that pass has started ([`Passes::awaited`](super::passes::Passes::awaited)). No view says it. A step that
//!   the store refused drops the duties' read of the record, and no pass starts without one. The next view brings the read
//!   back, and a step by need goes out in that view's own turn, ahead of the start. So any number of views can fall ahead
//!   of a start.
//! - NEVER-SHORT: a view that the watch does not see leaves the two stretches beside it one longer stretch, a store call
//!   that stalls inside a gap holds the next view back, and a question that finds the capture mutex held leaves the gap open
//!   up to a later view. Each adds to the time counted and takes nothing off it.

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
    /// Whether the last reading saw a view adopted.
    viewed: bool,
    /// Whether a gap is open: no view stands yet at the start of the pass behind the one named last, or behind it.
    waits: bool,
    /// Whether the storage showed that start since the last view.
    started: bool,
    span: Option<Span>,
}

impl Views {
    /// Reads one serving turn at `at_us`, behind the duties' turn: the time since the last view that read the tenure's
    /// record was sent, which falls in the turn that adopts such a view alone, and whether the report names another
    /// capture than at the turn before.
    pub(super) fn turn(&mut self, at_us: u64, age_us: Option<u64>, naming: bool) {
        let fell = (age_us.zip(self.age_us)).is_some_and(|(age_us, last_us)| age_us < last_us);
        self.age_us = age_us;
        self.viewed = fell || naming;
        if !self.viewed {
            return;
        }
        if let Some(span) = &mut self.span {
            if naming || self.waits {
                span.count(self.at_us, at_us);
            }
            let inside = self.at_us >= span.begin_us && span.end_us.is_none();
            span.idle.adopted += u64::from(naming && inside);
            span.whole |= span.end_us.is_some();
        }
        self.waits = naming || (self.waits && !self.started);
        self.started = false;
        self.at_us = at_us;
    }

    /// Whether a gap is open and the storage has shown no start that ends it at the next view.
    pub(super) fn waits(&self) -> bool {
        self.waits && !self.started
    }

    /// Takes the storage's word, as of the last reading, on the pass behind the capture named last: whether it has started.
    /// A view of that same reading stands at the start or behind it, and ends the gap.
    pub(super) fn started(&mut self, started: bool) {
        if started && self.waits {
            (self.waits, self.started) = (!self.viewed, !self.viewed);
        }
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
