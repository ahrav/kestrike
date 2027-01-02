use super::recovery::LSN_SHIFT;
use super::runs::{Ahead, BLOCKS, Flying, Reading};

const ROUND_US: u64 = 40_000;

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

/// Behind one reading with no run kept and no upload waiting, a second one at a tail up to the one that
/// [`Ahead::still`] names changes nothing, and one past it opens a round or ends one. The frontier of the second stands
/// or falls, as it does between two steps of one stage.
#[test]
fn a_second_reading_up_to_the_tail_that_the_first_names_leaves_the_goal_and_one_past_it_does_not() {
    let mut drawn = super::seeded::SplitMix64::new(0x5EED_0A11);
    let (mut named, mut opened) = ([0u32; 3], 0);
    let mut rounds = Rounds::start();
    (rounds.at.kept, rounds.ahead) = (0, Ahead::none());
    for _ in 0..4_000 {
        rounds.at.now_us += drawn.below(3) * drawn.below(2_000);
        rounds.at.filled += drawn.below(4);
        rounds.at.taken += drawn.below(2);
        if drawn.below(2) == 0 {
            rounds.block += drawn.below(2);
            rounds.at.tail = rounds.at.tail.max(position(rounds.block));
        }
        if drawn.below(3) == 0 {
            rounds.at.under = rounds.at.under.max(rounds.block + drawn.below(2));
        }
        rounds.ahead.read(&rounds.at);
        let still = rounds.ahead.still(&rounds.at);
        named[match still {
            0 => 0,
            u64::MAX => 2,
            _ => 1,
        }] += 1;
        let before = format!("{:?}", rounds.ahead);
        let (tail, under) = (rounds.at.tail, rounds.at.under);
        if tail <= still {
            rounds.at.tail = tail + drawn.below(3).min(still - tail);
            rounds.at.under = under.saturating_sub(drawn.below(2));
            rounds.ahead.read(&rounds.at);
            assert_eq!(format!("{:?}", rounds.ahead), before, "{:?}", rounds.at);
            rounds.at.under = under;
        }
        if still != u64::MAX && drawn.below(2) == 0 {
            rounds.at.tail = rounds.at.tail.max(still) + 1;
            rounds.ahead.read(&rounds.at);
            opened += u32::from(format!("{:?}", rounds.ahead) != before);
        }
    }
    assert!(
        named.iter().all(|&times| times > 100) && opened > 100,
        "premise: each of the three answers came: {named:?}, {opened} changed"
    );
}
