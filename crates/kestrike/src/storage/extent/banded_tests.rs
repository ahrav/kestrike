//! These tests check placement at several places against an independent unit-by-unit model.
//!
//! `Bands` holds one free flag per unit and one cursor per band of `ceil(units / places)` units. It reads the free
//! units at a cursor by a scan up to the band's end and picks the first place with the most. An extent shorter than
//! a band that those units hold goes to that cursor; any other extent goes to the lowest run of the volume that
//! holds it. The cursor of a band that an extent took units of moves to the extent's end, or to the band's start
//! when the extent reaches the band's end or leaves fewer free units before it than the largest object's charge;
//! after a return each cursor moves down while the unit below it is free and lies in its band.

use super::super::seeded::SplitMix64;
use super::ordered_tests::{METADATA_UNITS, Tables, release, reserve};

struct Bands {
    free: Vec<bool>,
    band: u64,
    charge: u64,
    cursors: Vec<u64>,
}

impl Bands {
    fn new(units: u64, places: u64) -> Self {
        let band = units.div_ceil(places);
        Self {
            free: vec![true; units as usize],
            band,
            charge: 59,
            cursors: (0..places).map(|place| (place * band).min(units)).collect(),
        }
    }

    fn limits(&self, place: usize) -> (u64, u64) {
        let units = self.free.len() as u64;
        let low = (place as u64 * self.band).min(units);
        (low, (low + self.band).min(units))
    }

    fn ahead(&self, place: usize) -> u64 {
        let (_, limit) = self.limits(place);
        (self.cursors[place]..limit)
            .take_while(|&unit| self.free[unit as usize])
            .count() as u64
    }

    fn lowest(&self, n: u64) -> Option<u64> {
        let mut run = 0;
        for unit in 0..self.free.len() as u64 {
            run = if self.free[unit as usize] { run + 1 } else { 0 };
            if run == n {
                return Some(unit + 1 - n);
            }
        }
        None
    }

    fn fit(&self, n: u64) -> Option<u64> {
        let mut place = 0;
        for other in 1..self.cursors.len() {
            if self.ahead(other) > self.ahead(place) {
                place = other;
            }
        }
        if n < self.band && self.ahead(place) >= n {
            Some(self.cursors[place])
        } else {
            self.lowest(n)
        }
    }

    fn take(&mut self, start: u64, n: u64) {
        let end = start + n;
        for unit in start..end {
            assert!(self.free[unit as usize], "the model placed on a taken unit");
            self.free[unit as usize] = false;
        }
        let first = (start / self.band) as usize;
        for place in first..=((end - 1) / self.band) as usize {
            let (low, limit) = self.limits(place);
            // The units from the extent's end to the band's end, when all are free, are the band's tail.
            let tail = (end..limit).all(|unit| self.free[unit as usize])
                && limit.saturating_sub(end) < self.charge;
            if place == first {
                self.cursors[place] = if end < limit && !tail { end } else { low };
            } else if self.cursors[place] < end {
                self.cursors[place] = if end < limit { end } else { low };
            }
        }
    }

    fn give(&mut self, start: u64, n: u64) {
        for unit in start..start + n {
            self.free[unit as usize] = true;
        }
        for place in 0..self.cursors.len() {
            let (low, _) = self.limits(place);
            while self.cursors[place] > low && self.free[self.cursors[place] as usize - 1] {
                self.cursors[place] -= 1;
            }
        }
    }
}

/// A seeded history of reservations and returns at `places` places. Each call's placement or refusal and every
/// cursor behind it equal the model's, each placement runs on a budget of the derived bound, and the allocator's
/// check holds each place's count of free units at its cursor to the bitmap.
fn history(units: u64, slots: usize, places: u64, sizes: &[u32], steps: usize, seed: u64) {
    let mut tables = Tables::new(units, slots);
    let mut allocator = tables.best_fit();
    allocator.place_in_order(places);
    let mut model = Bands::new(units, places);
    let mut rng = SplitMix64::new(seed);
    let mut held: Vec<(u64, u32)> = Vec::new();
    let mut taken = 0u64;
    let mut filling = true;
    for step in 0..steps {
        if taken * 10 >= units * 9 {
            filling = false;
        } else if taken * 10 <= units * 7 {
            filling = true;
        }
        let place = held.is_empty() || (filling && rng.below(4) != 0) || rng.below(4) == 0;
        if place {
            let n = sizes[rng.below(sizes.len() as u64) as usize];
            let expected = model.fit(u64::from(n));
            let placed = reserve(&mut allocator, n);
            assert_eq!(placed, expected, "step {step}: {n} units, seed {seed}");
            if let Some(start) = placed {
                model.take(start, u64::from(n));
                held.push((start, n));
                taken += u64::from(n);
            }
        } else {
            let (start, mut n) = held.swap_remove(rng.below(held.len() as u64) as usize);
            // One return in two takes the held extent that adjoins this one's end with it, as one run.
            let next = (held.iter()).position(|&(other, _)| other == start + u64::from(n));
            if let Some(next) = next.filter(|_| rng.below(2) == 0) {
                n += held.swap_remove(next).1;
            }
            release(&mut allocator, start, n);
            model.give(start, u64::from(n));
            taken -= u64::from(n);
        }
        assert_eq!(
            allocator.cursors(),
            model.cursors,
            "step {step}, seed {seed}"
        );
        if step % 16 == 0 {
            allocator.check(METADATA_UNITS);
        }
    }
    allocator.check(METADATA_UNITS);
}

/// The volumes have two, three and four summary levels and bands of 250 to 4,219 units; the last band of the
/// volume of 4,100 units is shorter than the others, and the extent of 600 units is longer than a band of 250.
#[test]
fn banded_histories_place_where_the_unit_scan_places() {
    for seed in 1..=3 {
        history(2000, 64, 2, &[2, 3, 4, 59], 4000, seed);
        history(2000, 8, 8, &[2, 3, 4, 59, 600], 4000, seed);
        history(4100, 4096, 64, &[1, 2, 3, 4, 59], 6000, seed);
        history(40_000, 64, 64, &[2, 3, 4, 59], 6000, seed);
        history(270_000, 64, 64, &[1, 7, 59, 600], 4000, seed);
    }
}

/// On a fresh volume of four bands of 256 units every place holds 256 free units, so the first extent goes to the
/// first place and each next one to the first place that still holds the most. The second extent starts at unit
/// 256 inside the free run 59..1024 and leaves both of its parts free.
#[test]
fn extents_go_to_the_place_with_the_most_free_units_at_its_cursor() {
    let mut tables = Tables::new(1024, 64);
    let mut allocator = tables.best_fit();
    allocator.place_in_order(4);
    assert_eq!(allocator.cursors(), [0, 256, 512, 768]);
    assert_eq!(reserve(&mut allocator, 59), Some(0));
    assert_eq!(reserve(&mut allocator, 59), Some(256));
    assert_eq!(allocator.free_set(), vec![(59, 197), (315, 709)]);
    for start in [512, 768, 59, 315, 571, 827] {
        assert_eq!(reserve(&mut allocator, 59), Some(start));
    }
    // Each place holds 138 free units. Four units go to the first place, and the next extent to the second.
    assert_eq!(reserve(&mut allocator, 4), Some(118));
    assert_eq!(reserve(&mut allocator, 59), Some(374));
    assert_eq!(allocator.cursors(), [122, 433, 630, 886]);
    allocator.check(METADATA_UNITS);
}

/// A cursor that reaches its band's end goes back to the band's start, and a return that ends at a cursor moves it
/// down to the band's start at the lowest.
#[test]
fn a_cursor_wraps_inside_its_band_and_a_return_moves_it_within_the_band() {
    let mut tables = Tables::new(200, 64);
    let mut allocator = tables.best_fit();
    allocator.place_in_order(2);
    for (start, units) in [(0, 60), (100, 60), (60, 40), (160, 40)] {
        assert_eq!(reserve(&mut allocator, units), Some(start));
    }
    // Both bands are full and both cursors stand at their bands' starts.
    assert_eq!(allocator.cursors(), [0, 100]);
    release(&mut allocator, 100, 60);
    release(&mut allocator, 60, 40);
    // Units 60..160 are one free run. The second band holds 60 of them at its cursor and the first holds none.
    assert_eq!(reserve(&mut allocator, 10), Some(100));
    assert_eq!(allocator.cursors(), [0, 110]);
    release(&mut allocator, 100, 10);
    assert_eq!(
        allocator.cursors(),
        [0, 100],
        "the cursor stays in its band"
    );
    // No cursor holds 70 units, so the extent takes the lowest run that does and both cursors follow it.
    assert_eq!(reserve(&mut allocator, 70), Some(60));
    assert_eq!(allocator.cursors(), [0, 130]);
    allocator.check(METADATA_UNITS);
}

/// A restore keeps the count of places and puts each cursor at the lowest longest free run inside its band: units
/// 10..40 of the first band, 120..150 of the second, which also holds 160..190, 290..300 of the third, and the
/// start of the fourth, which holds no free unit. The first two extents of 20 units go to the first two places;
/// no cursor then holds 20 units, so the third takes the lowest run that does, at unit 160, and the second
/// place's cursor follows it.
#[test]
fn a_restore_seats_each_cursor_at_the_longest_free_run_of_its_band() {
    let held = [(0u64, 10u64), (40, 120), (150, 160), (190, 290), (300, 400)];
    let mut tables = Tables::new(400, 64);
    tables.best_fit().place_in_order(4);
    assert!(tables.restore((held.iter().copied(), (300, 0))));
    let mut allocator = tables.view();
    assert_eq!(
        allocator.free_set(),
        vec![(10, 30), (120, 30), (160, 30), (290, 10)]
    );
    assert_eq!(allocator.cursors(), [10, 120, 290, 300]);
    assert_eq!(reserve(&mut allocator, 20), Some(10));
    assert_eq!(reserve(&mut allocator, 20), Some(120));
    assert_eq!(reserve(&mut allocator, 20), Some(160));
    assert_eq!(allocator.cursors(), [30, 180, 290, 300]);
    allocator.check(METADATA_UNITS);
}
