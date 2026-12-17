//! A probe's fit for a placement of several extents: `reserve_span` selects its run by the span of every extent asked for, where the module's fit rule selects it by one extent.

use super::super::device::IO_UNIT;
use super::allocator::{ExtentAllocator, Run};
use super::bitmap::Change;
use super::index::{SATURATED, key_run};
use super::locator::ExtentLocator;
use super::plan;

thread_local! {
    /// The run `reserve_span` selects: under 0 none; under 1 the smallest indexed run that holds every extent asked for; under 2 that run, or else the longest free run where the index holds it.
    pub(crate) static SPAN_FIT: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

impl ExtentAllocator<'_> {
    /// Reserves up to `count` adjoining extents of `units` units each from the low end of the run `SPAN_FIT` selects, with `payload` bytes of each counted as payload, and the `tail` extent right behind them where the call takes all `count` and the run's remainder holds it.
    /// It returns `None` and leaves the tables and the ledger unchanged under setting 0, for one extent with no tail, where the index holds no selected run, and where the ledger refuses the span.
    /// The call leaves its visits out of `work` and debits no budget.
    pub(crate) fn reserve_span(
        &mut self,
        units: u32,
        count: u32,
        payload: usize,
        tail: Option<(u32, usize)>,
    ) -> Option<Run> {
        let setting = SPAN_FIT.with(std::cell::Cell::get);
        if setting == 0 || units == 0 || (count < 2 && tail.is_none()) {
            return None;
        }
        let n = u64::from(units);
        let span = n * u64::from(count) + tail.map_or(0, |(m, _)| u64::from(m));
        let longest = self.longest_free_run();
        let want = match (longest >= span, setting) {
            (true, _) => span,
            (false, 2) if longest >= n => longest,
            _ => return None,
        };
        let work = self.work;
        let reserved = self.span_taken(want, (units, count), payload, tail);
        self.work = work;
        reserved
    }

    fn span_taken(
        &mut self,
        want: u64,
        (units, count): (u32, u32),
        payload: usize,
        tail: Option<(u32, usize)>,
    ) -> Option<Run> {
        let n = u64::from(units);
        let found = self.index_best_fit(want)?;
        let (start, mut len) = key_run(found.key);
        if len == SATURATED {
            len = self.free_after(start);
        }
        let taken = (len / n).min(u64::from(count)) as u32;
        let full = n * u64::from(taken);
        let tail = tail.filter(|&(m, _)| taken == count && len - full >= u64::from(m));
        let (tail_units, tail_payload) = tail.unwrap_or((0, 0));
        let placed = full + u64::from(tail_units);
        let bytes = payload * taken as usize + tail_payload;
        let ledger = (self.root.ledger)
            .reserve(placed as usize * IO_UNIT, bytes)
            .ok()?;
        let first = ExtentLocator::new(start, units).ok()?;
        let last = match tail {
            Some((m, _)) => Some(ExtentLocator::new(start + full, m).ok()?),
            None => None,
        };
        self.index_remove(found);
        self.mark(start, placed, false);
        let split = Change::Split {
            low: start,
            start,
            end: start + placed,
            high: start + len,
        };
        self.update(start, start + placed, split);
        let (rest, rest_len) = plan::remainder(start, placed, start + len);
        if rest_len > 0 {
            self.index_insert(rest, rest_len);
        }
        let charge = self.root.charge;
        self.root.placeable =
            self.root.placeable - plan::placeable(len, charge) + plan::placeable(rest_len, charge);
        self.root.ledger = ledger;
        Some(Run {
            first,
            taken,
            tail: last,
        })
    }
}
