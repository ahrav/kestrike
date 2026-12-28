use super::super::drive::Host;
use super::*;

type Walk = (Bound, Vec<(u64, u64)>);

fn walked(queues_max: u64, rate: impl Fn(u64, u64) -> u64) -> Walk {
    walked_on(queues_max, |_| true, rate)
}

fn walked_on(
    queues_max: u64,
    both_halves: impl Fn(u64) -> bool,
    rate: impl Fn(u64, u64) -> u64,
) -> Walk {
    let mut rungs = Vec::new();
    let bound = climbed(queues_max, both_halves, |depth, queues| {
        rungs.push((depth, queues));
        Ok::<_, ()>(rate(depth, queues))
    });
    (bound.expect("a made table refuses no rung"), rungs)
}

#[test]
fn queues_of_one_half_end_the_climb_only_behind_two_doublings_that_raise_nothing() {
    let halves = |depth: u64, queues: u64| 9_500 * depth.min(2) * if queues < 4 { 1 } else { 2 };
    let (bound, rungs) = walked_on(8, |queues| queues > 2, halves);
    assert_eq!(bound, Bound::Drive);
    let ahead = [(1, 1), (2, 1), (4, 1), (2, 2)];
    assert_eq!(
        rungs,
        [&ahead[..], &[(2, 4), (4, 4), (2, 8), (2, 4)]].concat()
    );
    let one = |depth: u64, _| 9_500 * depth.min(2);
    let (bound, rungs) = walked_on(4, |_| false, one);
    assert_eq!(
        (bound, &rungs[..]),
        (Bound::Drive, &[&ahead[..], &[(2, 4), (2, 1)]].concat()[..])
    );
    let (bound, rungs) = walked_on(2, |_| false, one);
    assert_eq!(
        (bound, &rungs[..]),
        (Bound::Unsettled("processors"), &ahead[..])
    );
    let (bound, rungs) = walked_on(2, |_| true, one);
    assert_eq!(
        (bound, &rungs[..]),
        (Bound::Drive, &[&ahead[..], &[(2, 1)]].concat()[..])
    );
}

fn drawn(rates: &[u64]) -> (Bound, Vec<(u64, u64)>, usize) {
    let (mut left, mut rungs) = (rates.iter(), Vec::new());
    let bound = climbed(
        2,
        |_| true,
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
    assert_eq!(
        drawn(&deeper).0,
        Bound::Drive,
        "a doubled depth alone above the repeat"
    );
}

#[test]
fn a_repeat_that_reads_a_new_burst_is_no_ceiling() {
    let (bound, rungs, left) = drawn(&[3_878, 3_878, 3_878, 4_226, 3_878, 3_878, 3_878]);
    assert_eq!((bound, left), (Bound::Drive, 0));
    assert_eq!(rungs.len(), 7);
}

#[test]
fn a_list_of_both_halves_ends_no_climb_on_one_of_them() {
    let four_even = |queues: u64| queues > 4;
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
fn a_second_doubling_that_rises_over_the_first_goes_on() {
    let dips = |_, queues| [0, 1_000, 900, 0, 1_010][queues as usize];
    let (bound, rungs) = walked_on(4, |_| false, dips);
    assert_eq!(bound, Bound::Unsettled("processors"));
    assert_eq!(rungs, [(1, 1), (2, 1), (1, 2), (1, 4), (2, 4)]);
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
    assert_eq!(rungs[rungs.len() - 3..], [(256, 2), (256, 1), (128, 2)]);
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
        rungs[rungs.len() - 6..],
        [(256, 8), (256, 4), (128, 8), (256, 8), (128, 16), (128, 8)]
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
    assert!(holds(1000, 980) && holds(1000, 1090));
    assert!(!holds(1000, 979));
}

#[test]
fn five_rates_settle_within_a_range_of_twenty_and_a_line_of_ten_percent() {
    assert!(
        settled(&[1000, 1100, 900, 1000, 1000]),
        "a range of 20 percent"
    );
    assert!(
        !settled(&[1000, 1105, 895, 1000, 1000]),
        "a range of 21 percent"
    );
    assert!(
        settled(&[1900, 1950, 2000, 2050, 2100]),
        "a line that moves by 10 percent"
    );
    assert!(
        !settled(&[1890, 1945, 2000, 2055, 2110]),
        "a line that rises by 11 percent"
    );
    assert!(
        !settled(&[2110, 2055, 2000, 1945, 1890]),
        "a line that falls by 11 percent"
    );
}

fn overwrites(runs_least: usize, run_s: u64, rates: impl Fn(u64) -> Vec<u64>) -> Settling {
    let mut run = 0;
    let made = overwritten((runs_least, Duration::from_secs(5_400)), || {
        run += 1;
        Ok::<_, ()>(Overwrite {
            start: Duration::from_secs((run - 1) * run_s),
            end: Duration::from_secs(run * run_s),
            rates: rates(run),
        })
    });
    made.expect("a made run refuses nothing")
}

#[test]
fn settled_overwrites_end_at_their_least_count_of_runs_and_no_sooner() {
    let own = Host::own().overwrites;
    assert_eq!(own.0 as u64 * OVERWRITE_S, 1_800);
    assert_eq!(own.1.as_secs(), 5_400);
    let settling = overwrites(own.0, 80, |_| vec![1000]);
    assert!(settling.settled);
    assert_eq!((settling.runs, settling.took.as_secs()), (24, 24 * 80));
    assert_eq!(settling.window.as_secs(), 320);
    assert_eq!(settling.rates, [[1000; 5]]);
    assert_eq!(overwrites(0, 75, |_| vec![1000]).runs, 5);
    let late = overwrites(0, 75, |run| vec![if run < 4 { 2000 } else { 1000 }]);
    assert_eq!((late.settled, late.runs), (true, 8));
}

#[test]
fn overwrites_that_settle_behind_ninety_minutes_have_not_settled() {
    let from = |first: u64| move |run: u64| vec![1000 + first.saturating_sub(run) % 2 * 1000];
    let in_time = overwrites(24, 76, from(67));
    assert_eq!((in_time.settled, in_time.runs), (true, 71));
    let late = overwrites(24, 76, from(68));
    assert_eq!((late.settled, late.runs), (false, 72));
}

#[test]
fn overwrites_that_never_settle_on_every_drive_end_at_ninety_minutes() {
    let settling = overwrites(24, 75, |run| vec![1000, 1000 + run % 2 * 500]);
    assert!(!settling.settled);
    assert_eq!((settling.runs, settling.took.as_secs()), (72, 5_400));
}

#[test]
fn a_climb_within_other_limits_ends_by_their_name() {
    let limits = |queues| Limits {
        depth: 32,
        queues,
        ran_out: ["queues", "queues and depth"],
    };
    let rising = |depth: u64, queues: u64| Ok::<_, ()>(100 * depth * queues);
    assert_eq!(
        climbed(limits(2), |_| true, rising),
        Ok(Bound::Unsettled("queues and depth"))
    );
    let shallow = |depth: u64, queues: u64| Ok::<_, ()>(100 * depth.min(4) * queues);
    assert_eq!(
        climbed(limits(2), |_| true, shallow),
        Ok(Bound::Unsettled("queues"))
    );
    let flat = |depth: u64, queues: u64| Ok::<_, ()>((100 * depth * queues).min(6_400));
    assert_eq!(climbed(limits(8), |_| true, flat), Ok(Bound::Drive));
}

#[test]
fn the_ceiling_is_the_higher_plateau_and_within_two_percent_the_lower_p99() {
    let (drive, unsettled) = (Bound::Drive, Bound::Unsettled("queues"));
    let cases = [
        ([(drive, 1000, 9), (drive, 1021, 90)], Some(1)),
        ([(drive, 1021, 90), (drive, 1000, 9)], Some(0)),
        ([(drive, 1000, 9), (drive, 1020, 90)], Some(0)),
        ([(drive, 1020, 90), (drive, 1000, 9)], Some(1)),
        ([(unsettled, 1000, 9), (drive, 1020, 90)], Some(1)),
        ([(unsettled, 1020, 9), (drive, 1000, 90)], Some(1)),
        ([(unsettled, 1021, 9), (drive, 1000, 90)], None),
        ([(unsettled, 500, 9), (drive, 1000, 90)], Some(1)),
        ([(unsettled, 1000, 9), (unsettled, 1000, 9)], None),
        ([(drive, 1000, 9), (Bound::Cut, 10, 90)], None),
    ];
    for (made, road) in cases {
        let reached = made.map(|(bound, bytes_per_s, p99_ns)| Reached {
            bound,
            bytes_per_s,
            p99_ns,
        });
        assert_eq!(better(&reached), road, "{made:?}");
    }
    assert_eq!(better(&[]), None);
}
