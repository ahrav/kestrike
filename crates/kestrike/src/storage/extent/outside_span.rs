//! `reserve_span` selects a run for several extents and can try the unit after the object's last placed extent. The module's fit rule selects a run for one extent. A pass that places a run charges its counted visits to the budget.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use super::super::budget::{WorkBudget, WorkKind};
use super::super::device::IO_UNIT;
use super::allocator::{ExtentAllocator, ExtentRefusal, Run};
use super::bitmap::Change;
use super::index::{Found, SATURATED, key_run};
use super::locator::{ExtentLocator, LOCATOR_LEN_LIMIT};
use super::plan;

thread_local! {
    /// `SPAN_FIT` selects the `reserve_span` policy: 0 disables span selection; 1 chooses the smallest indexed run that fits the pass; 2 adds a longest-free-run fallback; 3 uses the object's remaining extents as the fit target with the same fallback; 4 first tries the end of the object's last placed extent and uses policy 3 if the goal cannot fit one extent.
    pub(crate) static SPAN_FIT: Cell<u8> = const { Cell::new(0) };
    pub(crate) static SPAN_FUND: Cell<bool> = const { Cell::new(false) };
    static GOALS: RefCell<HashMap<u64, u64>> = RefCell::new(HashMap::new());
    pub(crate) static SPAN_LOG: RefCell<SpanLog> = RefCell::new(SpanLog::default());
}

#[derive(Debug, Default)]
pub(crate) struct SpanLog {
    pub(crate) placed: Vec<(u64, u64, u64)>,
    pub(crate) passes: u64,
    pub(crate) visits: u64,
    pub(crate) limits: u64,
    pub(crate) most: (usize, usize),
    pub(crate) goal: u64,
    pub(crate) keyed: u64,
    pub(crate) longest: u64,
    pub(crate) missed: u64,
}

/// `span_log` records a placement for `owner`. If `last` is true, it clears the object's goal; otherwise it sets the goal to the first unit after `run`.
pub(crate) fn span_log(owner: u64, run: &Run, visits: usize, limit: usize, last: bool) {
    let units = u64::from(run.first.len_units()) * u64::from(run.taken)
        + run.tail.map_or(0, |tail| u64::from(tail.len_units()));
    let start = run.first.start_unit();
    GOALS.with(|goals| match last {
        true => goals.borrow_mut().remove(&owner),
        false => goals.borrow_mut().insert(owner, start + units),
    });
    SPAN_LOG.with(|log| {
        let mut log = log.borrow_mut();
        log.placed.push((owner, start, units));
        log.passes += 1;
        log.visits += visits as u64;
        log.limits += limit as u64;
        if visits > log.most.0 {
            log.most = (visits, limit);
        }
    });
}

struct Spot {
    start: u64,
    len: u64,
    found: Option<Found>,
}

impl ExtentAllocator<'_> {
    /// `reserve_span` takes up to `count` adjoining `units`-unit extents for `owner` from the low end of the run selected by `SPAN_FIT`. Each extent accounts for `payload` bytes. The call appends `tail` if it takes all `count` extents and the remaining run fits `tail`. `left` is the total number of units the object still needs to place.
    ///
    /// `reserve_span` returns `None` under policy 0, when `reserve_run` refuses the requested lengths or budget, when a single-extent key has no goal, or when the index lookup misses. A lookup miss increments `missed` and leaves the budget unchanged. Otherwise `reserve_span` returns a placement or refusal as `reserve_run` does. A placed pass charges its counted visits to the budget.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn reserve_span(
        &mut self,
        owner: u64,
        (units, count): (u32, u32),
        payload: usize,
        tail: Option<(u32, usize)>,
        left: u64,
        limit: usize,
        budget: &mut WorkBudget,
    ) -> Option<Result<Run, ExtentRefusal>> {
        let setting = SPAN_FIT.with(Cell::get);
        let n = u64::from(units);
        let (tail_units, tail_payload) = tail.unwrap_or((0, 0));
        let asked = n * u64::from(count) + u64::from(tail_units);
        let refused = units == 0
            || count == 0
            || asked >= u64::from(LOCATOR_LEN_LIMIT)
            || payload > units as usize * IO_UNIT
            || tail.is_some_and(|_| tail_units == 0)
            || tail_payload > tail_units as usize * IO_UNIT;
        if setting == 0 || refused || budget.preflight(limit).is_err() {
            return None;
        }
        let goal = match setting {
            4 => GOALS.with(|goals| goals.borrow().get(&owner).copied()),
            _ => None,
        };
        let key = match setting {
            1 | 2 => asked,
            _ => left.max(asked),
        };
        if key == n && goal.is_none() {
            return None;
        }
        self.work = 0;
        let spot = self.span_spot(setting, n, key, goal)?;
        let reserved = self.span_taken(spot, (units, count), payload, tail);
        assert!(
            reserved.is_err() || plan::within(self.work, limit),
            "a span pass counted {} visits under a limit of {limit}",
            self.work
        );
        budget
            .debit_n(WorkKind::Visit, plan::charged(self.work, limit))
            .expect("the preflight covered the work limit");
        Some(reserved)
    }

    fn span_spot(&mut self, setting: u8, n: u64, key: u64, goal: Option<u64>) -> Option<Spot> {
        if let Some(start) = goal.filter(|&goal| goal < self.root.payload_units) {
            let len = self.free_after(start);
            if len >= n {
                SPAN_LOG.with(|log| log.borrow_mut().goal += 1);
                return Some(Spot {
                    start,
                    len,
                    found: None,
                });
            }
        }
        let longest = self.longest_run();
        let want = match (longest >= key, setting) {
            (true, _) => key,
            (false, 2..) if longest >= n => longest,
            _ => return None,
        };
        let Some(found) = self.index_best_fit(want) else {
            SPAN_LOG.with(|log| log.borrow_mut().missed += 1);
            return None;
        };
        let (start, mut len) = key_run(found.key);
        if len == SATURATED {
            len = self.free_after(start);
        }
        SPAN_LOG.with(|log| match want == key {
            true => log.borrow_mut().keyed += 1,
            false => log.borrow_mut().longest += 1,
        });
        Some(Spot {
            start,
            len,
            found: Some(found),
        })
    }

    fn span_taken(
        &mut self,
        spot: Spot,
        (units, count): (u32, u32),
        payload: usize,
        tail: Option<(u32, usize)>,
    ) -> Result<Run, ExtentRefusal> {
        let Spot { start, len, found } = spot;
        let n = u64::from(units);
        let taken = (len / n).min(u64::from(count)) as u32;
        let full = n * u64::from(taken);
        let tail = tail.filter(|&(m, _)| taken == count && len - full >= u64::from(m));
        let (tail_units, tail_payload) = tail.unwrap_or((0, 0));
        let placed = full + u64::from(tail_units);
        let bytes = payload * taken as usize + tail_payload;
        let ledger = (self.root.ledger).reserve(placed as usize * IO_UNIT, bytes)?;
        let refused = ExtentRefusal::Length { units, payload };
        let first = ExtentLocator::new(start, units).map_err(|_| refused)?;
        let last = match tail {
            Some((m, _)) => Some(ExtentLocator::new(start + full, m).map_err(|_| refused)?),
            None => None,
        };
        match found {
            Some(found) => self.index_remove(found),
            None => self.unindex(start, len),
        }
        self.mark(start, placed, false);
        let split = Change::Split {
            low: start,
            start,
            end: start + placed,
            high: start + len,
        };
        self.update(start, start + placed, split);
        let (rest, rest_len) = plan::remainder(start, placed, start + len);
        self.offer(rest, rest_len);
        let charge = self.root.charge;
        self.root.placeable =
            self.root.placeable - plan::placeable(len, charge) + plan::placeable(rest_len, charge);
        self.root.ledger = ledger;
        Ok(Run {
            first,
            taken,
            tail: last,
        })
    }
}

impl ExtentAllocator<'_> {
    pub(crate) fn charge(&self) -> u64 {
        self.root.charge
    }

    pub(crate) fn is_free(&self, unit: u64) -> bool {
        unit < self.root.payload_units && self.space[(unit / 64) as usize] >> (unit % 64) & 1 == 1
    }

    /// `(below, above)` counts consecutive free units on either side of `start..start + len`, up to `most` per side.
    pub(crate) fn free_beside(&self, start: u64, len: u64, most: u64) -> (u64, u64) {
        let mut below = 0;
        while below < most && below < start && self.is_free(start - below - 1) {
            below += 1;
        }
        let mut above = 0;
        while above < most && self.is_free(start + len + above) {
            above += 1;
        }
        (below, above)
    }
}
