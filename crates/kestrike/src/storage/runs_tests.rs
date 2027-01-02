use super::geometry::DIRECT_UNITS;
use super::recovery::LSN_SHIFT;
use super::runs::{Ahead, BLOCKS, Flying, Reading, needed, takes};

const ROUND_US: u64 = 40_000;

/// The most units that one extent spans. A kept run is as long as some extent, so none is longer.
const LONGEST: u64 = DIRECT_UNITS as u64;

fn position(block: u64) -> u64 {
    (block << LSN_SHIFT) + 1
}

struct Rounds {
    ahead: Ahead,
    at: Reading,
    block: u64,
}

impl Rounds {
    fn start() -> Self {
        let at = Reading {
            tail: 0,
            under: 0,
            kept: 63,
            taken: 0,
            free: 0,
            loose: 0,
            waiting: 0,
            most: 100,
            large_places: 23,
            now_us: 1_000_000,
            filled: 0,
            slots_most: 0,
        };
        let mut rounds = Self {
            ahead: Ahead::none(),
            at,
            block: 0,
        };
        rounds.ahead.read(&rounds.at);
        rounds
    }

    fn round(&mut self, waiting: u64, free: u64, taken: u64) -> u64 {
        self.block += 1;
        (self.at.waiting, self.at.free) = (waiting, free);
        self.at.tail = position(self.block);
        self.ahead.read(&self.at);
        self.at.taken += taken;
        self.at.now_us += ROUND_US;
        self.at.under = self.block + 1;
        self.ahead.read(&self.at).1
    }
}

#[test]
fn waiting_bodies_of_one_length_need_their_count_over_the_places_of_a_run_and_none_where_one_run_holds_them()
 {
    for kept in 1..=LONGEST {
        for units in 1..=kept / 2 {
            let places = kept / units;
            for bodies in 0..=3 * places + 1 {
                let runs = bodies.div_ceil(places) as u32;
                assert_eq!(
                    needed(kept, std::iter::repeat_n(units, bodies as usize)),
                    if runs > 1 { runs } else { 0 },
                    "{bodies} bodies of {units} units in runs of {kept}"
                );
            }
        }
    }
    let whole = [32, 63, 64].map(|units| needed(63, std::iter::repeat_n(units, 5)));
    assert_eq!(
        whole, [5; 3],
        "each body of more than half of 63 units counts as one run, also the body of 64, which no run of 63 holds"
    );
}

/// The case adds up the units of each set by itself. As many bodies of `units` as `first` leaves room for fill the run,
/// and one more passes it.
#[test]
fn short_bodies_of_two_lengths_need_no_run_up_to_the_units_of_one_and_two_runs_with_one_body_more()
{
    for kept in 2..=LONGEST {
        let pairs = (1..=kept / 2).flat_map(|a| (1..=kept / 2).map(move |b| (a, b)));
        for (a, units) in pairs {
            for first in 0..=kept / a {
                let others = (kept - first * a) / units;
                let set = |others: u64| {
                    let first = std::iter::repeat_n(a, first as usize);
                    first.chain(std::iter::repeat_n(units, others as usize))
                };
                let sums = [others, others + 1].map(|others| set(others).sum::<u64>());
                assert!(sums[0] <= kept && kept < sums[1], "premise: {sums:?}");
                assert_eq!(
                    [others, others + 1].map(|others| needed(kept, set(others))),
                    [0, 2],
                    "{first} bodies of {a} units, then {others} of {units} and one more, in runs of {kept}"
                );
            }
        }
    }
}

#[test]
fn short_bodies_count_the_runs_that_they_share_where_one_run_does_not_hold_them_beside_long_ones_too()
 {
    // `|` stands between two runs. The last row leaves 12 units of its first run and 11 of its second, and 15 fit in
    // neither.
    let rows: [(u64, &[u64], u32); 9] = [
        (63, &[31, 21], 0),                 // 31+21, in the run that the volume keeps
        (50, &[50, 24], 1),                 // 50, and 24 in the run that the volume keeps
        (63, &[40, 31], 1),                 // 40, and 31 in the run that the volume keeps
        (63, &[31, 40, 31], 1),             // 40, and 31+31 in the run that the volume keeps
        (63, &[40, 31, 40, 31, 31], 4),     // 40 | 40 | 31+31 | 31
        (63, &[31, 31, 21], 2),             // 31+31 | 21
        (63, &[31; 6], 3),                  // 31+31 | 31+31 | 31+31
        (63, &[22; 9], 5), // 22+22 | 22+22 | 22+22 | 22+22 | 22, though 9 * 22 < 4 * 63
        (63, &[15, 15, 21, 31, 21, 15], 3), // 15+15+21 | 31+21 | 15
    ];
    for (kept, waiting, runs) in rows {
        assert_eq!(
            needed(kept, waiting.iter().copied()),
            runs,
            "{waiting:?} in runs of {kept}"
        );
    }
}

#[test]
fn a_body_takes_a_run_where_one_run_does_not_hold_two_of_it_at_every_length() {
    for kept in 0..=2 * LONGEST {
        for units in 0..=2 * LONGEST {
            assert_eq!(
                takes(kept, units),
                kept != 0 && 2 * units > kept,
                "{units} units in a run of {kept}"
            );
        }
    }
    let half = u64::MAX / 2;
    let rows = [
        (63, half + 1, true),
        (1, u64::MAX, true),
        (u64::MAX, half, false), // twice 2^63 - 1 is one less than the run
        (u64::MAX, half + 1, true),
        (0, u64::MAX, false),
    ];
    for (kept, units, taken) in rows {
        assert_eq!(
            takes(kept, units),
            taken,
            "{units} units in a run of {kept}"
        );
    }
}

#[test]
fn a_body_of_no_units_and_a_run_of_no_units_count_none_and_the_longest_lengths_count_as_any_other()
{
    let half = u64::MAX / 2;
    let rows: [(u64, &[u64], u32); 7] = [
        (0, &[0, 1, 31, u64::MAX], 0),
        (1, &[0, 1, 0], 1),
        (63, &[0; 5], 0),
        (63, &[0, 31, 0, 31, 0], 0),
        (63, &[31, 0, 31, 0, 31], 2),   // 31+31 | 31
        (63, &[half + 1, u64::MAX], 2), // each longer than half of the run
        (u64::MAX, &[half; 5], 3),      // two of 2^63 - 1 leave one unit of the run
    ];
    for (kept, waiting, runs) in rows {
        assert_eq!(
            needed(kept, waiting.iter().copied()),
            runs,
            "{waiting:?} in runs of {kept}"
        );
    }
}

#[test]
fn a_round_with_an_upload_waiting_and_no_free_run_doubles_the_wanted_runs_up_to_the_cap() {
    let mut rounds = Rounds::start();
    let wanted: Vec<u64> = (0..9).map(|_| rounds.round(1, 0, 1)).collect();
    assert_eq!(wanted, [1, 2, 4, 8, 16, 32, 64, 100, 100]);
}

#[test]
fn uploads_that_wait_want_as_many_runs_behind_their_first_round_and_twice_as_many_behind_each_later_one()
 {
    let mut rounds = Rounds::start();
    let wanted: Vec<u64> = (0..4).map(|_| rounds.round(22, 0, 22)).collect();
    assert_eq!(wanted, [22, 44, 88, 100]);
}

#[test]
fn the_wanted_runs_start_from_one_for_each_large_place_at_the_most_and_from_one_under_a_cap_of_one()
{
    let behind_a_round_of_90 = |most: u64| {
        let mut rounds = Rounds::start();
        rounds.at.most = most;
        rounds.round(90, 0, 90);
        rounds.at.waiting = 0;
        rounds.ahead.read(&rounds.at).1
    };
    assert_eq!([100, 10, 1].map(behind_a_round_of_90), [23, 10, 1]);
}

#[test]
fn one_upload_that_waits_for_its_run_wants_one_run_and_so_does_the_next_behind_a_quiet_round() {
    let mut rounds = Rounds::start();
    assert_eq!(rounds.round(1, 0, 0), 1);
    rounds.at.waiting = 0;
    rounds.at.now_us += 3 * ROUND_US;
    rounds.ahead.read(&rounds.at);
    assert_eq!(rounds.round(1, 0, 1), 1);
}

#[test]
fn a_round_with_a_free_run_throughout_lowers_the_wanted_runs_to_half_or_to_the_runs_it_took() {
    let mut rounds = Rounds::start();
    (0..6).for_each(|_| {
        rounds.round(1, 0, 1);
    });
    assert_eq!(rounds.round(0, 5, 30), 30);
    assert_eq!(rounds.round(0, 5, 1), 15);
}

#[test]
fn a_round_that_took_three_runs_with_none_waiting_and_a_free_run_throughout_lets_two_wanted_runs_fall_to_one()
 {
    let mut rounds = Rounds::start();
    (0..2).for_each(|_| {
        rounds.round(1, 0, 1);
    });
    assert_eq!(rounds.round(0, 5, 3), 1);
    assert_eq!(rounds.round(0, 5, 3), 1);
}

#[test]
fn one_upload_whose_wait_spans_two_rounds_leaves_one_run_wanted() {
    let mut rounds = Rounds::start();
    assert_eq!(rounds.round(1, 0, 0), 1);
    rounds.at.tail = position(2);
    rounds.ahead.read(&rounds.at);
    (rounds.at.waiting, rounds.at.taken) = (0, rounds.at.taken + 1);
    (rounds.at.now_us, rounds.at.under) = (rounds.at.now_us + 500, 3);
    assert_eq!(rounds.ahead.read(&rounds.at).1, 1);
}

#[test]
fn a_dry_round_with_no_upload_waiting_leaves_the_wanted_runs() {
    let mut rounds = Rounds::start();
    (0..5).for_each(|_| {
        rounds.round(1, 0, 1);
    });
    assert_eq!(rounds.round(0, 0, 1), 16);
}

#[test]
fn a_quiet_of_ten_rounds_behind_a_burst_leaves_one_run_wanted() {
    let mut rounds = Rounds::start();
    (0..7).for_each(|_| {
        rounds.round(1, 0, 1);
    });
    (rounds.at.waiting, rounds.at.free) = (0, 1);
    rounds.ahead.read(&rounds.at);
    rounds.at.now_us += 10 * ROUND_US;
    assert_eq!(rounds.ahead.read(&rounds.at), (0, 1));
}

#[test]
fn a_named_run_counts_until_the_block_of_its_removal_is_certified() {
    let mut rounds = Rounds::start();
    rounds.at.waiting = 4;
    for block in [7, 7, 9] {
        rounds.at.tail = position(block);
        rounds.ahead.read(&rounds.at);
        rounds.ahead.named(position(block));
    }
    assert_eq!(rounds.ahead.lacks(), 1, "four wanted, three named");
    let out: Vec<u64> = [7, 8, 9, 10]
        .into_iter()
        .map(|under| {
            rounds.at.under = under;
            rounds.ahead.read(&rounds.at).0
        })
        .collect();
    assert_eq!(out, [3, 1, 1, 0]);
}

#[test]
fn the_log_is_asked_once_for_the_block_of_the_run_that_the_last_waiting_upload_waits_for() {
    let mut rounds = Rounds::start();
    rounds.at.waiting = 5;
    rounds.at.tail = position(9);
    rounds.ahead.read(&rounds.at);
    assert_eq!(rounds.ahead.awaited(1), None, "no eviction made a run");
    for block in [7, 7, 9] {
        rounds.ahead.made(position(block));
        rounds.ahead.named(position(block));
    }
    rounds.ahead.made(position(12));
    let blocks = [0, 1, 2, 3, 4, 5].map(|waiting| rounds.ahead.awaited(waiting));
    assert_eq!(
        blocks,
        [None, Some(7), Some(7), Some(9), Some(12), Some(12)],
        "two runs' removals end in block 7 and one's in block 9, and the last eviction's record in block 12"
    );
    rounds.at.free = 2;
    rounds.ahead.read(&rounds.at);
    let blocks = [2, 3, 5].map(|waiting| rounds.ahead.awaited(waiting));
    assert_eq!(
        blocks,
        [None, Some(7), Some(9)],
        "two uploads take the two free runs"
    );
    rounds.ahead.hastened(7);
    assert_eq!(
        [3, 5].map(|waiting| rounds.ahead.awaited(waiting)),
        [None, Some(9)]
    );
}

#[test]
fn a_run_named_past_the_ring_counts_until_the_ring_s_last_block_and_leaves_no_count_behind() {
    let mut flying = Flying {
        blocks: [0; BLOCKS],
        head: 0,
        runs: 0,
    };
    flying.push(5);
    flying.push(5 + 3 * BLOCKS as u64);
    flying.land(6);
    assert_eq!(flying.runs, 1);
    flying.land(5 + BLOCKS as u64);
    assert_eq!(flying.runs, 0);
    assert!(flying.blocks.iter().all(|count| *count == 0));
}

#[test]
fn a_quiet_of_3_500_microseconds_behind_rounds_of_100_halves_the_wanted_runs_once_for_each_whole_millisecond()
 {
    let mut rounds = Rounds::start();
    let mut wanted = 0;
    for _ in 0..7 {
        rounds.block += 1;
        (rounds.at.waiting, rounds.at.free) = (1, 0);
        rounds.at.tail = position(rounds.block);
        rounds.ahead.read(&rounds.at);
        rounds.at.taken += 1;
        rounds.at.now_us += 100;
        rounds.at.under = rounds.block + 1;
        wanted = rounds.ahead.read(&rounds.at).1;
    }
    assert_eq!(wanted, 64, "premise");
    (rounds.at.waiting, rounds.at.free) = (0, 1);
    rounds.ahead.read(&rounds.at);
    rounds.at.now_us += 3_500;
    assert_eq!(rounds.ahead.read(&rounds.at), (0, 8));
}

fn slots_behind(readings: &[(u64, u64)], most: u64) -> Vec<u64> {
    let mut rounds = Rounds::start();
    rounds.at.slots_most = most;
    let mut read = |&(now_us, filled): &(u64, u64)| {
        (rounds.at.now_us, rounds.at.filled) = (1_000_000 + now_us, filled);
        rounds.ahead.read(&rounds.at);
        rounds.ahead.slots(&rounds.at)
    };
    readings.iter().map(&mut read).collect()
}

#[test]
fn the_fills_of_20_ms_ask_the_slots_that_their_rate_takes_in_132_ms_and_a_quiet_second_asks_none() {
    let readings = [
        (10_000, 2_500),
        (20_000, 5_000),
        (39_999, 5_000),
        (40_000, 7_000),
        (1_040_000, 7_000),
    ];
    assert_eq!(
        slots_behind(&readings, 60_000),
        [0, 33_000, 33_000, 13_200, 0]
    );
}

#[test]
fn a_rate_asks_no_more_slots_than_the_most_and_none_where_the_most_is_zero() {
    let readings = [(20_000, 5_000)];
    assert_eq!(slots_behind(&readings, 30_000), [30_000]);
    assert_eq!(slots_behind(&readings, 0), [0]);
}

#[test]
fn the_steps_that_stand_at_the_first_reading_are_no_fills() {
    let mut ahead = Ahead::none();
    let mut at = Rounds::start().at;
    (at.now_us, at.filled, at.slots_most) = (30_000, 1_000_000, 60_000);
    ahead.read(&at);
    assert_eq!(ahead.slots(&at), 0);
    (at.now_us, at.filled) = (50_000, 1_000_200);
    ahead.read(&at);
    assert_eq!(ahead.slots(&at), 1_320);
}
