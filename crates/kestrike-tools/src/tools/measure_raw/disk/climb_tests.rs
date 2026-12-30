use super::*;

type Walk = (Bound, Vec<(u64, u64)>);

fn walked(queues_max: u64, rate: impl Fn(u64, u64) -> u64) -> Walk {
    walked_on(queues_max, |_, _| true, rate)
}

fn walked_on(
    queues_max: u64,
    whole: impl Fn(u64, u64) -> bool,
    rate: impl Fn(u64, u64) -> u64,
) -> Walk {
    let mut rungs = Vec::new();
    let bound = climbed(
        queues_max,
        whole,
        |_, _| true,
        |depth, queues| {
            rungs.push((depth, queues));
            Ok::<_, ()>(rate(depth, queues))
        },
    );
    (bound.expect("a made table refuses no rung"), rungs)
}

#[test]
fn queues_of_one_half_end_the_climb_only_behind_two_doublings_that_raise_nothing() {
    let halves = |depth: u64, queues: u64| 9_500 * depth.min(2) * if queues < 4 { 1 } else { 2 };
    let (bound, rungs) = walked_on(8, |_, to| to > 2, halves);
    assert_eq!(bound, Bound::Drive);
    let ahead = [(1, 1), (2, 1), (4, 1), (2, 2)];
    assert_eq!(
        rungs,
        [&ahead[..], &[(2, 4), (4, 4), (2, 8), (2, 4)]].concat()
    );
    let one = |depth: u64, _| 9_500 * depth.min(2);
    let (bound, rungs) = walked_on(4, |_, _| false, one);
    assert_eq!(
        (bound, &rungs[..]),
        (Bound::Drive, &[&ahead[..], &[(2, 4), (2, 1)]].concat()[..])
    );
    let (bound, rungs) = walked_on(2, |_, _| false, one);
    assert_eq!(
        (bound, &rungs[..]),
        (Bound::Unsettled("processors"), &ahead[..])
    );
    let (bound, rungs) = walked_on(2, |_, _| true, one);
    assert_eq!(
        (bound, &rungs[..]),
        (Bound::Drive, &[&ahead[..], &[(2, 1)]].concat()[..])
    );
}

fn drawn(rates: &[u64]) -> (Bound, Vec<(u64, u64)>, usize) {
    drawn_on(2, rates)
}

fn drawn_on(queues_max: u64, rates: &[u64]) -> (Bound, Vec<(u64, u64)>, usize) {
    let (mut left, mut rungs) = (rates.iter(), Vec::new());
    let bound = climbed(
        queues_max,
        |_, _| true,
        |_, _| true,
        |depth, queues| {
            rungs.push((depth, queues));
            left.next().copied().ok_or("the climb asks for a rung more")
        },
    );
    (bound.expect("the made rates suffice"), rungs, left.len())
}

#[test]
fn the_rung_that_ends_a_climb_is_the_base_rung_once_more_behind_its_burst() {
    let (bound, rungs, left) = drawn(&[4_226, 3_878, 3_878, 3_878]);
    assert_eq!((bound, left), (Bound::Drive, 0));
    assert_eq!(rungs, [(1, 1), (2, 1), (1, 2), (1, 1)]);
    let round = [(2, 1), (1, 2), (1, 1)];
    let (bound, rungs, left) = drawn(&[4_342, 4_280, 4_260, 4_080, 4_080, 4_080, 4_080]);
    assert_eq!((bound, left), (Bound::Drive, 0));
    assert_eq!(rungs, [&[(1, 1)], &round[..], &round[..]].concat());
    let sinks = [
        4_342, 4_280, 4_260, 4_080, 4_080, 4_160, 4_070, 4_060, 4_060, 3_900,
    ];
    let (bound, rungs, left) = drawn(&sinks);
    assert_eq!((bound, left), (Bound::Unsettled("repeats"), 0));
    assert_eq!(
        rungs,
        [&[(1, 1)], &round[..], &round[..], &round[..]].concat()
    );
    let rises = [4_342, 4_280, 4_260, 4_080, 4_280, 4_280, 4_280, 4_280];
    let (bound, rungs, left) = drawn(&rises);
    assert_eq!((bound, left), (Bound::Drive, 0));
    let onward = [(2, 1), (4, 1), (2, 2), (2, 1)];
    assert_eq!(rungs, [&[(1, 1)], &round[..], &onward[..]].concat());
    let gains = [&rises[..7], &[4_080, 4_160, 4_160, 4_070]].concat();
    assert_eq!(
        drawn(&gains).0,
        Bound::Unsettled("repeats"),
        "a gain gives a climb no third time"
    );
    let deeper = [4_342, 4_260, 4_080, 4_080, 4_080, 4_080, 4_080];
    let (bound, _, left) = drawn(&deeper);
    let alone = "a doubled depth alone above the repeat";
    assert_eq!((bound, left), (Bound::Drive, 0), "{alone}");
    let wider = [
        4_342, 4_280, 4_260, 4_080, 4_080, 4_280, 4_280, 4_280, 4_100, 4_170, 4_170, 4_080,
    ];
    let mut left = wider.iter();
    let bound = climbed(
        4,
        |_, _| true,
        |_, _| true,
        |_, _| left.next().copied().ok_or(()),
    );
    assert_eq!(
        bound,
        Ok(Bound::Unsettled("repeats")),
        "nor does more queues"
    );
    assert_eq!(left.len(), 0);
}

#[test]
fn a_repeat_that_reads_a_new_burst_is_no_ceiling() {
    let (bound, rungs, left) = drawn(&[3_878, 3_878, 3_878, 4_226, 3_878, 3_878, 3_878]);
    assert_eq!((bound, left), (Bound::Drive, 0));
    assert_eq!(rungs.len(), 7);
    let (bound, ..) = drawn(&[
        1_000, 1_000, 1_000, 1_020, 1_020, 1_020, 1_041, 1_041, 1_041, 1_062,
    ]);
    assert_eq!(bound, Bound::Unsettled("repeats"));
}

#[test]
fn a_list_of_both_halves_ends_no_climb_on_one_of_them() {
    let four_even = |_, to: u64| to > 4;
    let halves = |depth: u64, queues: u64| 9_500 * depth.min(2) * if queues > 4 { 2 } else { 1 };
    let (bound, rungs) = walked_on(16, four_even, halves);
    assert_eq!(bound, Bound::Drive);
    assert_eq!(
        rungs[3..],
        [(2, 2), (2, 4), (2, 8), (4, 8), (2, 16), (2, 8)]
    );
    let (bound, _) = walked_on(6, four_even, halves);
    assert_eq!(bound, Bound::Unsettled("processors"));
}

#[test]
fn a_list_of_both_halves_ends_no_climb_with_a_further_queue_out_of_reach() {
    let mut rungs = Vec::new();
    let pair = |depth: u64, queues: u64| 9_500 * depth.min(2) * queues.min(2);
    let ninth = |from: u64, to: u64| (from < 2 && to >= 2) || to > 8;
    let bound = climbed(9, ninth, ninth, |depth, queues| {
        rungs.push((depth, queues));
        Ok::<_, ()>(pair(depth, queues))
    });
    assert_eq!(bound, Ok(Bound::Unsettled("processors")));
    assert_eq!(rungs[3..], [(2, 2), (4, 2), (2, 4), (2, 8)]);
}

#[test]
fn a_doubling_that_rises_over_the_one_ahead_of_it_ends_no_climb_on_both_halves() {
    let mut rungs = Vec::new();
    let dips = |queues: u64| [1_000, 800, 1_000][u64::ilog2(queues) as usize];
    let adds = |from: u64, to: u64| from < 3 && to > 2;
    let bound = climbed(4, adds, adds, |depth, queues| {
        rungs.push((depth, queues));
        Ok::<_, ()>(dips(queues))
    });
    assert_eq!(bound, Ok(Bound::Unsettled("processors")));
    assert_eq!(rungs, [(1, 1), (2, 1), (1, 2), (1, 4)]);
}

const DIPS: [u64; 5] = [1_000, 800, 1_000, 1_000, 1_000];

/// `map[i]` is the device queue of processor `i`, and `DIPS[n]` the rate at `2^n` queues.
fn dipped(map: &[u64], listed: u64) -> (Result<Bound, ()>, Vec<(u64, u64)>) {
    let used = |count: u64| {
        let used = map[..count as usize].iter().copied();
        used.collect::<std::collections::BTreeSet<u64>>()
    };
    let adds = |from: u64, to: u64| used(to).len() > used(from).len();
    let whole = |from: u64, to: u64| used(to).contains(&1) && adds(from, to);
    let mut rungs = Vec::new();
    let bound = climbed(listed, whole, adds, |depth, queues| {
        rungs.push((depth, queues));
        Ok(DIPS[u64::ilog2(queues) as usize])
    });
    (bound, rungs)
}

#[test]
fn a_doubling_that_adds_no_queue_over_the_one_ahead_of_it_ends_no_climb_on_both_halves() {
    let map = [[0, 0, 1, 1, 1, 1, 1, 1], [2; 8]].concat();
    let tried = [(1, 1), (2, 1), (1, 2), (1, 4), (1, 8)];
    let short = (Ok(Bound::Unsettled("processors")), tried.to_vec());
    let behind = "queue 2 stands behind the last doubling";
    assert_eq!(dipped(&map, 9), short, "{behind}");
    let whole_list = [&tried[..], &[(1, 16), (1, 1)]].concat();
    assert_eq!(dipped(&map, 16), (Ok(Bound::Drive), whole_list));
}

#[test]
fn two_flat_doublings_behind_a_dip_end_a_climb_that_tried_every_queue_of_its_list() {
    let map = [[0; 2].as_slice(), &[1; 14]].concat();
    let tried = [(1, 1), (2, 1), (1, 2), (1, 4), (1, 8)];
    let short = (Ok(Bound::Unsettled("processors")), tried.to_vec());
    let one = "one flat doubling behind the dip";
    assert_eq!(dipped(&map, 8), short, "{one}");
    let both = [&tried[..], &[(1, 16), (1, 1)]].concat();
    assert_eq!(dipped(&map, 16), (Ok(Bound::Drive), both));
}

#[test]
fn a_list_of_one_half_tries_its_further_queue_ahead_of_its_end() {
    let mut rungs = Vec::new();
    let queue = |depth: u64, queues: u64| 9_500 * depth.min(2) * if queues > 4 { 2 } else { 1 };
    let further = |from: u64, to: u64| from <= 4 && to > 4;
    let bound = climbed(
        32,
        |_, _| false,
        further,
        |depth, queues| {
            rungs.push((depth, queues));
            Ok::<_, ()>(queue(depth, queues))
        },
    );
    assert_eq!(bound, Ok(Bound::Drive));
    let ends = [(2, 2), (2, 4), (2, 8), (4, 8), (2, 16), (2, 32), (2, 8)];
    assert_eq!(rungs[3..], ends);
}

#[test]
fn a_doubling_that_rises_over_the_one_ahead_of_it_is_not_flat() {
    let dips = |_, queues| [1_000, 900, 1_010, 1_010, 1_010][u64::ilog2(queues) as usize];
    let (bound, rungs) = walked_on(4, |_, _| false, dips);
    assert_eq!(bound, Bound::Unsettled("processors"));
    assert_eq!(rungs, [(1, 1), (2, 1), (1, 2), (1, 4)]);
    let (bound, rungs) = walked_on(16, |_, _| false, dips);
    assert_eq!(bound, Bound::Drive);
    assert_eq!(rungs[2..], [(1, 2), (1, 4), (1, 8), (1, 16), (1, 1)]);
}

#[test]
fn a_gain_in_queues_at_the_greatest_depth_goes_on_from_half_of_it_where_that_holds() {
    let queue = |depth: u64, queues: u64| match queues {
        1 => 2 * depth,
        _ => (8 * depth).min(1_024),
    };
    let (bound, rungs) = walked(4, queue);
    assert_eq!(bound, Bound::Drive);
    let ends = [(256, 1), (256, 2), (128, 2), (256, 2), (128, 4), (128, 2)];
    assert_eq!(rungs[rungs.len() - 6..], ends);
}

#[test]
fn two_repeats_leave_a_climb_its_step_to_half_the_greatest_depth() {
    let next = |rates: &std::cell::RefCell<Vec<u64>>| rates.borrow_mut().pop().unwrap_or(3_878);
    let one = std::cell::RefCell::new(vec![3_900, 4_000, 4_200]);
    let two = std::cell::RefCell::new(vec![4_070, 4_150]);
    let (bound, rungs) = walked(2, |depth, queues| match (depth, queues) {
        (256, 1) => next(&one),
        (256, 2) => next(&two),
        _ => (30 * depth * queues).min(3_878),
    });
    assert_eq!(bound, Bound::Drive);
    assert_eq!(rungs.last(), Some(&(128, 1)));
}

#[test]
fn the_step_to_half_the_greatest_depth_runs_once_for_each_count_of_queues() {
    let deeper = (0..=8).map(|double| 100_u64 << double);
    let behind = [
        25_600, 25_600, 25_600, 26_200, 25_600, 25_600, 25_600, 25_600, 25_600, 25_600,
    ];
    let rates: Vec<u64> = deeper.chain(behind).collect();
    let (bound, rungs, left) = drawn_on(4, &rates);
    assert_eq!((bound, left), (Bound::Drive, 0));
    let ends = [
        (256, 1),
        (256, 2),
        (256, 1),
        (128, 1),
        (256, 1),
        (256, 2),
        (256, 1),
        (128, 2),
        (256, 2),
        (128, 4),
        (128, 2),
    ];
    assert_eq!(rungs[8..], ends);
}

#[test]
fn a_burst_at_the_greatest_depth_gives_way_to_half_of_it() {
    let burst = std::cell::Cell::new(4_226);
    let (bound, rungs) = walked(2, |depth, queues| match (depth, queues) {
        (256, 1) => burst.replace(3_878),
        _ => (31 * depth * queues).min(3_878),
    });
    assert_eq!(bound, Bound::Drive);
    let ends = [
        (256, 1),
        (256, 2),
        (256, 1),
        (128, 1),
        (256, 1),
        (128, 2),
        (128, 1),
    ];
    assert_eq!(rungs[rungs.len() - 7..], ends);
}

#[test]
fn a_climb_ends_as_the_drive_s_where_both_doubles_raise_nothing() {
    let (bound, rungs) = walked(8, |depth, queues| 1000 * (depth * queues).min(4));
    assert_eq!(bound, Bound::Drive);
    assert_eq!(rungs, [(1, 1), (2, 1), (4, 1), (8, 1), (4, 2), (4, 1)]);
}

#[test]
fn a_rate_flat_in_depth_and_rising_in_queues_goes_on() {
    let (bound, rungs) = walked(8, |depth, queues| 9_600 * depth.min(2) * queues.min(4));
    assert_eq!(bound, Bound::Drive);
    let expected = [
        (1, 1),
        (2, 1),
        (4, 1),
        (2, 2),
        (4, 2),
        (2, 4),
        (4, 4),
        (2, 8),
        (2, 4),
    ];
    assert_eq!(rungs, expected);
}

#[test]
fn a_rate_that_still_rises_where_processors_or_depth_run_out_is_unsettled() {
    let at_the_last_processor = |depth: u64, queues| 100 * depth.min(4) * queues;
    let (bound, rungs) = walked(4, at_the_last_processor);
    assert_eq!(bound, Bound::Unsettled("processors"));
    assert_eq!(rungs.last(), Some(&(8, 4)));
    let (bound, rungs) = walked(8, |depth, _| 100 * depth);
    assert_eq!(bound, Bound::Unsettled("depth"));
    let ends = [(256, 2), (256, 1), (128, 1), (128, 2)];
    assert_eq!(rungs[rungs.len() - 4..], ends);
    let (bound, _) = walked(1, |depth, _| 100 * depth);
    assert_eq!(bound, Bound::Unsettled("processors and depth"));
    let (bound, _) = walked(1, |depth, _| 100 * depth.min(4));
    assert_eq!(bound, Bound::Unsettled("processors"));
}

#[test]
fn a_plateau_of_more_than_one_queue_s_depth_is_found_at_half_the_depth() {
    let (bound, rungs) = walked(16, |depth, queues| (depth * queues).min(1024));
    assert_eq!(bound, Bound::Drive);
    assert_eq!(
        rungs[rungs.len() - 7..],
        [
            (256, 8),
            (256, 4),
            (128, 4),
            (128, 8),
            (256, 8),
            (128, 16),
            (128, 8)
        ]
    );
    let (bound, _) = walked(8, |depth, queues| (depth * queues).min(1024));
    assert_eq!(bound, Bound::Unsettled("processors"));
}

#[test]
fn a_double_raises_the_rate_from_two_percent_on() {
    let step = |deeper| walked(2, move |depth, _| if depth == 1 { 1000 } else { deeper }).1;
    assert_eq!(step(1019), [(1, 1), (2, 1), (1, 2), (1, 1)]);
    assert_eq!(step(1020), [(1, 1), (2, 1), (4, 1), (2, 2), (2, 1)]);
}

#[test]
fn a_rate_holds_a_ceiling_from_two_percent_below_it_on() {
    assert!(reaches(1000, 980) && reaches(1000, 1090));
    assert!(!reaches(1000, 979));
}

#[test]
fn a_climb_within_other_limits_ends_by_their_name() {
    let limits = |queues| ClimbLimits {
        depth: 32,
        queues,
        ran_out: ["queues", "queues and depth"],
    };
    let rising = |depth: u64, queues: u64| Ok::<_, ()>(100 * depth * queues);
    assert_eq!(
        climbed(limits(2), |_, _| true, |_, _| true, rising),
        Ok(Bound::Unsettled("queues and depth"))
    );
    let shallow = |depth: u64, queues: u64| Ok::<_, ()>(100 * depth.min(4) * queues);
    assert_eq!(
        climbed(limits(2), |_, _| true, |_, _| true, shallow),
        Ok(Bound::Unsettled("queues"))
    );
    let flat = |depth: u64, queues: u64| Ok::<_, ()>((100 * depth * queues).min(6_400));
    assert_eq!(
        climbed(limits(8), |_, _| true, |_, _| true, flat),
        Ok(Bound::Drive)
    );
}

#[test]
fn the_ceiling_is_the_higher_plateau_and_within_two_percent_the_lower_p99() {
    let (drive, unsettled) = (Bound::Drive, Bound::Unsettled("queues"));
    let cases = [
        ([(drive, 1000, 9), (drive, 1021, 90)], Some(1)),
        ([(drive, 1021, 90), (drive, 1000, 9)], Some(0)),
        ([(drive, 1000, 9), (drive, 1020, 90)], Some(0)),
        ([(drive, 1020, 90), (drive, 1000, 9)], Some(1)),
        ([(drive, 1000, 90), (drive, 1020, 9)], Some(1)),
        ([(drive, 1020, 9), (drive, 1000, 90)], Some(0)),
        ([(drive, 1000, 9), (drive, 1020, 9)], Some(1)),
        ([(drive, 1020, 9), (drive, 1000, 9)], Some(0)),
        ([(unsettled, 1000, 9), (drive, 1020, 90)], Some(1)),
        ([(unsettled, 1020, 9), (drive, 1000, 90)], Some(1)),
        ([(unsettled, 1021, 9), (drive, 1000, 90)], None),
        ([(unsettled, 500, 9), (drive, 1000, 90)], Some(1)),
        ([(unsettled, 1000, 9), (unsettled, 1000, 9)], None),
        ([(drive, 1000, 9), (Bound::Cut, 10, 90)], None),
        (
            [(drive, 1000, 9), (Bound::Unsettled("memory"), 10, 90)],
            None,
        ),
        (
            [(drive, 1000, 9), (Bound::Unsettled("memory"), 1000, 90)],
            None,
        ),
    ];
    for (made, road) in cases {
        let reached = made.map(|(bound, bytes_per_s, p99_ns)| Reached {
            bound,
            bytes_per_s,
            p99_ns: Some(p99_ns),
        });
        assert_eq!(better(&reached), road, "{made:?}");
    }
    assert_eq!(better(&[]), None);
}

#[test]
fn a_road_without_a_p99_loses_a_tie_to_a_road_that_has_one() {
    let road = |bytes_per_s, p99_ns| Reached {
        bound: Bound::Drive,
        bytes_per_s,
        p99_ns,
    };
    for (roads, expected) in [
        ([road(1000, None), road(1000, Some(90))], Some(1)),
        ([road(1020, None), road(1000, Some(90))], Some(1)),
        ([road(1000, Some(90)), road(1020, None)], Some(0)),
        ([road(1021, None), road(1000, Some(90))], Some(0)),
        ([road(1000, None), road(1000, None)], Some(0)),
    ] {
        assert_eq!(better(&roads), expected, "{roads:?}");
    }
}
