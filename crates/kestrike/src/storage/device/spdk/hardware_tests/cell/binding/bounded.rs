//! Each turn, a rig checks the measured owner's serving window and tallies observed Report renewals.
//!
//! On shared reach, the measured owner's attach-gate Report opens a boot-clock window with bounds from [`limits`]. A Report each period renews the window. The fixture's pair holds the registration.
//!
//! - ONE-LOOK: [`looked`] returns a stop reason only for `Basis::Report`. A `Withdrawn` machine yields [`SERVING_WITHDRAWN`]. A `Recovering` or `Serving` machine yields [`WINDOW_CLOSED`] when `now >= end` and `end` exists. A missed Report deadline alone leaves the run active, and a closed volume yields `None`.
//! - TALLY: the thread's tally holds what the looks observed since the last [`member`].

use std::cell::RefCell;

use serde_json::{Value, json};

use crate::failover::serving::{State, Token};
pub(crate) use crate::soak::{bounded_limits as limits, draw_bounded as draw};
use crate::storage::{Basis, Disk, Platform, Volume};

pub(crate) const WINDOW_CLOSED: &str = "window-closed";
pub(crate) const SERVING_WITHDRAWN: &str = "serving-withdrawn";

thread_local! {
    static TALLY: RefCell<Tally> = const { RefCell::new(Tally::new()) };
}

struct Tally {
    /// The Report period of the last volume a look judged, `None` before one.
    period_us: Option<u64>,
    /// The token and window start of the last look. A start under another token belongs to another tenure.
    last: Option<(Token, u64)>,
    /// The microseconds from each window start to the look that first read it.
    answers_us: Vec<u64>,
    /// `gap_us` tracks the largest gap between consecutive observed window starts within a tenure.
    gap_us: u64,
}

impl Tally {
    const fn new() -> Self {
        Self {
            period_us: None,
            last: None,
            answers_us: Vec::new(),
            gap_us: 0,
        }
    }

    /// A window start moves only to the submit of a certified Report, so `now - start` at the first look that reads a new start is that Report's time from submit to answer, to within a turn.
    fn seen(&mut self, token: Token, start: u64, now: u64) {
        let moved = match self.last.replace((token, start)) {
            Some((held, at)) if held == token => {
                self.gap_us = self.gap_us.max(start.saturating_sub(at));
                at != start
            }
            _ => true,
        };
        if moved {
            self.answers_us.push(now.saturating_sub(start));
        }
    }
}

/// On `Basis::Report`, `looked` uses one serving-clock sample for both the tally and the expiry check. `Some` carries the run's stop reason.
pub(crate) fn looked<P: Platform, D: Disk>(
    volume: &mut Volume<'_, '_, P, D>,
) -> Option<&'static str> {
    if volume.window_basis() != Some(Basis::Report) {
        return None;
    }
    let now = volume.serving_now();
    let (start, end, _) = volume.serving_window();
    TALLY.with_borrow_mut(|tally| {
        tally.period_us = Some(volume.report_period());
        if let (Some(token), Some(start)) = (volume.serving_token(), start) {
            tally.seen(token, start, now);
        }
    });
    match volume.authority_state() {
        State::Withdrawn => Some(SERVING_WITHDRAWN),
        State::Recovering | State::Serving => {
            end.is_some_and(|end| now >= end).then_some(WINDOW_CLOSED)
        }
        State::PreBoundary | State::Closed => None,
    }
}

/// `p99` returns the nearest-rank 99th percentile of an ascending slice, or `None` for an empty one.
fn p99(sorted: &[u64]) -> Option<u64> {
    let rank = (sorted.len() * 99).div_ceil(100);
    sorted.get(rank.checked_sub(1)?).copied()
}

/// `member` empties the thread's tally and returns the record's member `serving`, or `None` if no look ran on `Basis::Report` since the last call.
pub(crate) fn member() -> Option<Value> {
    let Tally {
        period_us,
        mut answers_us,
        gap_us,
        ..
    } = TALLY.replace(Tally::new());
    answers_us.sort_unstable();
    Some(json!({
        "clock": "boottime",
        "period_us": period_us?,
        "deadline_us": limits().report_timeout(),
        "answer_us": {"p99": p99(&answers_us), "max": answers_us.last()},
        "start_gap_us_max": gap_us,
    }))
}

#[cfg(test)]
#[path = "bounded_tests.rs"]
mod tests;
