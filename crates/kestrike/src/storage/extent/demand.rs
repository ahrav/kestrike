//! The census of the volume's maximal free runs by length, and the demand window: the largest extent recent reservations asked for, which prices the stock of free units the headroom holds.
//!
//! The headroom stage keeps a stock of free units in whole charges, so that a claim of the largest admitted extent finds a run.
//! The full-extent charge `c` prices that stock for the largest extent the configuration admits, whatever the traffic asks for: under traffic of extents far below `c` a free run counts nothing until `c` units adjoin, and the stage evicts until they do.
//! With a demand window the stock is priced at the largest extent the traffic asked for lately: a free run counts once it holds one such extent.
//!
//! Invariants owned by this module:
//!
//! - Census: after every call of the allocator, entry `t` of the census counts the maximal free runs of exactly `t` units for `0 < t < TREES`, entry 0 the runs of at least [`TREES`] units, and `long_units` the units of the runs entry 0 counts, whichever runs the index dropped.
//! - Demand: with a window of `W > 0` reservations, the demanded charge is the largest unit count a reservation named, among the reservations of the current window and of the window before it, capped at `c`; a reservation counts once its lengths and its budget passed their checks, whether it was then placed or refused. With no window, before a window's first reservation, and on a volume whose `c` is [`TREES`] units or more, the demanded charge is `c`.
//! - Stock: under a window whose demanded charge `d` is below [`TREES`] units, after every call the census's stock is the sum of [`priced`] over the maximal free runs at `d`: a run below [`TREES`] units counts its largest multiple of `d`, and a longer run, whose length the census does not hold, counts `d - 1` units less than its length. The stock is therefore at most the sum of each run's largest multiple of `d`, and below it by at most `d - 1` units for each run of at least [`TREES`] units. [`ExtentAllocator::stock`], which the headroom reads, is the placeable count at `d == c` and below it the larger of the placeable count and the census's stock, so a volume never reads shorter under a window than with none. With no window, and at a demanded charge of [`TREES`] units or more, which is `c`, the census prices no run and its stock is zero.
//!
//! A reservation larger than the demanded charge can find no run while the stock reads full: it is refused `NoFit`, as a reservation on a fragmented volume is, and it raises the demanded charge for its window and the next.
//! The census and the window stand in the root record: a reservation or a return moves at most three counts and, under a window, prices as many runs, and a reservation that changes the demanded charge sums the census again, at most [`TREES`] steps over the root record, which count no visit.

use super::allocator::ExtentAllocator;
use super::index::TREES;
use super::plan;

/// What a maximal free run of `len` units adds to the stock at the charge `d`: its largest multiple of `d` below [`TREES`] units, `len - (d - 1)` from there on, and nothing at no charge, zero, and at a charge of [`TREES`] units or more, where no reader takes the census's stock.
#[inline(always)]
fn priced(len: u64, d: u64) -> u64 {
    if d == 0 || d >= TREES as u64 {
        0
    } else if len < TREES as u64 {
        plan::placeable(len, d)
    } else {
        len - (d - 1)
    }
}

/// The maximal free runs by length, and their stock at one charge.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Census {
    /// Entry `t` counts the maximal free runs of exactly `t` units for `0 < t < TREES`, and entry 0 the runs of at least [`TREES`] units.
    lengths: [u64; TREES],
    /// The units of the runs entry 0 counts.
    long_units: u64,
    /// The charge the stock is priced at, or zero for a census that prices no run.
    charge: u64,
    /// The sum of [`priced`] over the runs at `charge`.
    stock: u64,
}

impl Default for Census {
    fn default() -> Self {
        Self {
            lengths: [0; TREES],
            long_units: 0,
            charge: 0,
            stock: 0,
        }
    }
}

impl Census {
    /// The census of runs whose per-length counts are `lengths`, as an index fill counts them, and whose runs of at least [`TREES`] units hold `long_units` units, priced at `charge`.
    pub(super) fn of(lengths: &[u64; TREES], long_units: u64, charge: u64) -> Self {
        let mut census = Self {
            lengths: *lengths,
            long_units,
            charge,
            stock: 0,
        };
        census.stock = census.whole();
        census
    }

    /// The entry that counts a run of `len` units.
    fn entry(len: u64) -> usize {
        if len < TREES as u64 { len as usize } else { 0 }
    }

    /// Counts one maximal free run of `len` units; a zero length changes nothing.
    #[inline(always)]
    pub(super) fn add(&mut self, len: u64) {
        if len == 0 {
            return;
        }
        self.lengths[Self::entry(len)] += 1;
        if len >= TREES as u64 {
            self.long_units += len;
        }
        self.stock += priced(len, self.charge);
    }

    /// Stops counting one maximal free run of `len` units, which the census counts; a zero length changes nothing.
    #[inline(always)]
    pub(super) fn remove(&mut self, len: u64) {
        if len == 0 {
            return;
        }
        self.lengths[Self::entry(len)] -= 1;
        if len >= TREES as u64 {
            self.long_units -= len;
        }
        self.stock -= priced(len, self.charge);
    }

    /// Prices the stock at `charge`, or prices no run at zero: a changed charge sums the census again, one step for each length from the charge to [`TREES`].
    #[inline(always)]
    pub(super) fn price(&mut self, charge: u64) {
        if charge != self.charge {
            self.charge = charge;
            self.stock = self.whole();
        }
    }

    /// The sum of [`priced`] over the counted runs at the census's charge.
    fn whole(&self) -> u64 {
        let d = self.charge;
        if d == 0 || d >= TREES as u64 {
            return 0;
        }
        let short: u64 = (d..TREES as u64)
            .map(|len| self.lengths[len as usize] * plan::placeable(len, d))
            .sum();
        short + self.long_units - self.lengths[0] * (d - 1)
    }

    /// The stock at the census's charge.
    pub(super) fn stock(&self) -> u64 {
        self.stock
    }
}

/// The demand window: the largest reservation of the current window and of the one before it.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Demand {
    /// Reservations one window holds; zero for no window.
    window: u32,
    /// Reservations the current window has counted, at most `window`.
    seen: u32,
    /// The largest unit count a reservation of the current window named.
    now: u32,
    /// The largest unit count a reservation of the window before it named.
    before: u32,
}

impl Demand {
    /// An empty window of `reservations` reservations.
    pub(super) fn of(reservations: u32) -> Self {
        Self {
            window: reservations,
            ..Self::default()
        }
    }

    /// Counts one reservation of `units` units; a full window becomes the window before, and the one it replaces is forgotten.
    #[inline(always)]
    pub(super) fn note(&mut self, units: u32) {
        if self.window == 0 {
            return;
        }
        if self.seen == self.window {
            (self.before, self.now, self.seen) = (self.now, 0, 0);
        }
        self.seen += 1;
        self.now = self.now.max(units);
    }

    /// The demanded charge under the full-extent charge `c`.
    #[inline(always)]
    pub(super) fn charge(&self, c: u64) -> u64 {
        match self.now.max(self.before) {
            _ if c >= TREES as u64 => c,
            0 => c,
            asked => u64::from(asked).min(c),
        }
    }

    /// Whether a window is set.
    #[inline(always)]
    pub(super) fn windowed(&self) -> bool {
        self.window != 0
    }
}

impl ExtentAllocator<'_> {
    /// Sets a demand window of `reservations` reservations and empties it; zero ends the window, and the demanded charge is the full-extent charge again.
    pub(crate) fn set_demand_window(&mut self, reservations: u32) {
        self.root.demand = Demand::of(reservations);
        self.reprice();
    }

    /// Counts one reservation of `units` units in the demand window and prices the stock at the charge it leaves.
    #[inline(always)]
    pub(super) fn note_demand(&mut self, units: u32) {
        self.root.demand.note(units);
        self.reprice();
    }

    /// Prices the census's stock at the charge its readers take it at.
    #[inline(always)]
    pub(super) fn reprice(&mut self) {
        self.root.census.price(self.census_charge());
    }

    /// The charge the census is priced at: the demanded charge under a window, and none, zero, with no window, where the stock is the placeable count and a reservation or a return prices no run.
    #[inline(always)]
    pub(super) fn census_charge(&self) -> u64 {
        if self.root.demand.windowed() {
            self.demanded()
        } else {
            0
        }
    }

    /// The demanded charge: the largest extent a reservation of the current window or of the one before it named, at most the full-extent charge, or that charge with no window.
    pub fn demanded(&self) -> u64 {
        self.root.demand.charge(self.root.charge)
    }

    /// The stock the headroom reads: the placeable count where the demanded charge is the full-extent charge, and below that charge the larger of the placeable count and the census's stock, the free units in whole extents of the demanded charge as the module's stock invariant bounds them.
    pub fn stock(&self) -> u64 {
        if self.demanded() == self.root.charge {
            self.root.placeable
        } else {
            self.root.placeable.max(self.root.census.stock())
        }
    }
}

#[cfg(test)]
impl ExtentAllocator<'_> {
    /// Asserts the census and stock invariants against `free`, the bitmap's maximal free runs.
    pub(super) fn census_check(&self, free: &[(u64, u64)]) {
        let d = self.demanded();
        let mut census = Census::of(&[0; TREES], 0, self.census_charge());
        for &(_, len) in free {
            census.add(len);
        }
        assert_eq!(
            self.root.census, census,
            "the census counts every maximal free run by its length, priced at the charge its readers take it at"
        );
        let whole: u64 = free.iter().map(|&(_, len)| len - len % d).sum();
        let long = free.iter().filter(|run| run.1 >= TREES as u64).count() as u64;
        let (stock, placeable) = (self.stock(), self.root.placeable);
        if d == self.root.charge {
            assert_eq!(
                stock, placeable,
                "at the full charge the stock is the placeable count"
            );
        } else {
            let priced = self.root.census.stock();
            assert!(
                priced <= whole && whole - priced <= long * (d - 1),
                "the census's stock {priced} is below the runs' whole extents of {d} units, {whole}, by at most {} units",
                long * (d - 1)
            );
            assert!(
                placeable <= stock && stock <= placeable.max(whole),
                "the stock {stock} lies from the placeable count {placeable} to the larger of it and the whole extents {whole}"
            );
        }
    }
}
