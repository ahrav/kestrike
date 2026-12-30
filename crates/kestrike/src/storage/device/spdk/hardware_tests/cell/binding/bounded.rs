//! Each turn, a rig checks the measured owner's serving window and tallies observed Report renewals.
//!
//! On shared reach, the measured owner's attach-gate Report opens a boot-clock window under the bounds of [`draw_bounded`]. A Report each period renews the window. The fixture's pair holds the registration.
//!
//! - ONE-LOOK: [`window_ended`] returns a stop reason only for `Basis::Report`. A `Withdrawn` machine yields [`SERVING_WITHDRAWN`]. A `Serving` machine yields [`WINDOW_CLOSED`] when its read gate answers `WindowExpired` at the turn's latest deadline sample, and a `Recovering` machine when a fresh reading has reached the window's end. A missed Report deadline alone leaves the run active, and a `Closed` machine yields `None`.
//! - TALLY: the thread's tally holds what the looks observed since the last [`serving_member`].

use std::cell::RefCell;

use serde_json::{Value, json};

use crate::failover::serving::{Denial, Operation, State, Token};
pub(crate) use crate::soak::{bounded_limits, draw_bounded};
use crate::storage::{Basis, Disk, Platform, ReportCounts, Volume};

pub(crate) const WINDOW_CLOSED: &str = "window-closed";
pub(crate) const SERVING_WITHDRAWN: &str = "serving-withdrawn";

thread_local! {
    static TALLY: RefCell<Tally> = RefCell::default();
}

#[derive(Default)]
struct Tally {
    /// The Report period of the last volume a look judged, `None` before one.
    period_us: Option<u64>,
    /// The token of the last look's tenure, with that tenure's Report counts at that look and the last window start a look read in it.
    tenure: Option<(Token, ReportCounts, Option<u64>)>,
    /// The summed Report counts of the tenures that ended before `tenure`.
    earlier: ReportCounts,
    /// The microseconds from each window start to the look that first read it: one entry for each certified Report a look observed.
    answers_us: Vec<u64>,
    /// `gap_us` tracks the largest gap between consecutive observed window starts within a tenure.
    gap_us: u64,
}

fn summed(one: ReportCounts, other: ReportCounts) -> ReportCounts {
    ReportCounts {
        submitted: one.submitted.saturating_add(other.submitted),
        ended: one.ended.saturating_add(other.ended),
        given_up: one.given_up.saturating_add(other.given_up),
    }
}

impl Tally {
    /// A window start moves only to the submit of a certified Report, so `now() - start` at the first look that reads a new start is that Report's time from submit to answer, to within a turn. A look under another token begins a tenure and adds the last tenure's counts to `earlier`.
    fn seen(
        &mut self,
        token: Token,
        counts: ReportCounts,
        start: Option<u64>,
        now: impl FnOnce() -> u64,
    ) {
        let held = match self.tenure.take() {
            Some((held, _, at)) if held == token => at,
            Some((_, ended, _)) => {
                self.earlier = summed(self.earlier, ended);
                None
            }
            None => None,
        };
        if let Some(start) = start.filter(|start| held != Some(*start)) {
            self.answers_us.push(now().saturating_sub(start));
            let gap = held.map_or(0, |at| start.saturating_sub(at));
            self.gap_us = self.gap_us.max(gap);
        }
        self.tenure = Some((token, counts, start.or(held)));
    }
}

/// On `Basis::Report`, `window_ended` judges a `Serving` machine by the read gate at the turn's latest deadline sample, and reads the serving clock only where a window start moved or the machine is `Recovering`. `Some` carries the run's stop reason.
pub(crate) fn window_ended<P: Platform, D: Disk>(
    volume: &mut Volume<'_, '_, P, D>,
) -> Option<&'static str> {
    if volume.window_basis() != Some(Basis::Report) {
        return None;
    }
    let token = volume.serving_token();
    let (start, end, _) = volume.serving_window();
    TALLY.with_borrow_mut(|tally| {
        tally.period_us = Some(volume.report_period());
        if let Some(token) = token {
            let counts = volume.authority_report_counts();
            tally.seen(token, counts, start, || volume.serving_now());
        }
    });
    match volume.authority_state() {
        State::Withdrawn => Some(SERVING_WITHDRAWN),
        State::Serving => {
            let read = volume.admit_authority_at_sample(Operation::Read, token);
            (read == Err(Denial::WindowExpired)).then_some(WINDOW_CLOSED)
        }
        State::Recovering => {
            let now = volume.serving_now();
            end.is_some_and(|end| now >= end).then_some(WINDOW_CLOSED)
        }
        State::PreBoundary | State::Closed => None,
    }
}

/// `p99` returns the nearest-rank 99th percentile of an ascending slice, or `None` for an empty one.
fn p99(sorted: &[u64]) -> Option<u64> {
    let rank = sorted.len().saturating_mul(99).div_ceil(100);
    sorted.get(rank.checked_sub(1)?).copied()
}

/// `serving_member` empties the thread's tally and returns the record's member `serving`, or `None` if no look ran on `Basis::Report` since the last call.
pub(crate) fn serving_member() -> Option<Value> {
    let Tally {
        period_us,
        tenure,
        earlier,
        mut answers_us,
        gap_us,
    } = TALLY.take();
    let reports = tenure.map_or(earlier, |(_, last, _)| summed(earlier, last));
    answers_us.sort_unstable();
    Some(json!({
        "clock": "boottime",
        "period_us": period_us?,
        "deadline_us": bounded_limits().report_timeout(),
        "reports": {
            "sent": reports.submitted,
            "ended": reports.ended,
            "given_up": reports.given_up,
        },
        "answer_us": {"p99": p99(&answers_us), "max": answers_us.last()},
        "start_gap_us_max": gap_us,
    }))
}

#[cfg(test)]
#[path = "bounded_tests.rs"]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod tests;
