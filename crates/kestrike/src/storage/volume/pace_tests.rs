use super::super::device::AttachShape;
use super::pace::{HOLD_EASY, HOLD_NEAR_FULL, HOLD_WRITES, Pace};
use crate::bind::DeviceKind;

const WINDOW: u64 = Pace::WINDOW_US;

const LIMIT: u64 = 400_000_000;

const AT_THE_LIMIT: u32 = 100_000_000;

fn sends(pace: &mut Pace, bytes: u32, end_us: u64) -> u32 {
    pace.sent(bytes);
    pace.begin_turn(end_us);
    pace.hold()
}

#[test]
fn a_window_at_the_limit_sets_the_hold_to_one_write_and_a_window_one_byte_below_it_to_two() {
    let mut pace = Pace::at(Some(LIMIT));
    pace.begin_turn(0);
    assert_eq!(pace.hold(), HOLD_WRITES);
    assert_eq!(
        sends(&mut pace, AT_THE_LIMIT, WINDOW - 1),
        HOLD_WRITES,
        "the window is open"
    );
    assert_eq!(sends(&mut pace, 0, WINDOW), HOLD_NEAR_FULL, "at the limit");
    assert_eq!(
        sends(&mut pace, AT_THE_LIMIT - 1, 2 * WINDOW - 1),
        HOLD_NEAR_FULL,
        "the next window is open"
    );
    assert_eq!(
        sends(&mut pace, 0, 2 * WINDOW),
        HOLD_WRITES,
        "one byte below"
    );
    assert_eq!(
        sends(&mut pace, 2 * AT_THE_LIMIT - 1, 4 * WINDOW),
        HOLD_WRITES,
        "one byte below over a window of twice the length"
    );
    assert_eq!(
        sends(&mut pace, 2 * AT_THE_LIMIT, 6 * WINDOW),
        HOLD_NEAR_FULL,
        "at the limit over a window of twice the length"
    );
}

#[test]
fn the_edge_is_three_quarters_of_the_rate_of_an_st1_volume_of_the_length_and_no_other_kind_has_one()
{
    const GIB: u64 = 1 << 30;
    let behind = |kind, length: u64, bytes: u32| {
        let near = |length| AttachShape::near_full_rate(kind, length);
        let mut pace = Pace::of(near, length);
        pace.begin_turn(7);
        sends(&mut pace, bytes, 7 + WINDOW)
    };
    for (gib, quarter) in [(5_120, 39_321_600), (12_800, 98_304_000)] {
        let hdd = |bytes| behind(DeviceKind::Hdd, gib * GIB, bytes);
        assert_eq!(hdd(quarter), HOLD_NEAR_FULL, "{gib} GiB");
        assert_eq!(hdd(quarter - 1), HOLD_WRITES, "{gib} GiB");
        for kind in [DeviceKind::Ebs, DeviceKind::Nvme] {
            assert_eq!(behind(kind, gib * GIB, u32::MAX), HOLD_WRITES, "{kind:?}");
        }
    }
}

/// The work that one window counts: write commands beside the uploads by their bytes, segments of uploads by their lengths, and reads.
#[derive(Default)]
struct Work<'a> {
    beside: u32,
    segments: &'a [u32],
    reads: u64,
}

fn works(pace: &mut Pace, work: &Work<'_>, reads: &mut u64, end_us: u64) -> u32 {
    work.segments.iter().for_each(|&len| pace.took_segment(len));
    *reads += work.reads;
    pace.reads(*reads);
    sends(pace, work.beside, end_us)
}

/// Worked by hand from 40 MiB a second for each TiB and 500 MiB at the most: 5,120 GiB carry 209,715,200 bytes a second and 12,800 GiB 524,288,000. Twenty-two twentieths of a quarter of a second of them are 57,671,680 and 144,179,200 bytes. That is the work of 880 and 2,200 segments of 65,536 bytes, of half as many of 65,537 and of a quarter as many of 241,664. Beside one segment of 65,536 bytes it is the work of 19,202,048 and 48,037,888 bytes of other writes, and 55 and 138 reads pass it.
#[test]
fn a_window_of_filled_segments_below_twenty_two_twentieths_of_an_st1_volume_s_rate_by_its_work_sets_the_hold_to_four_and_no_other_kind_s_does()
 {
    const GIB: u64 = 1 << 30;
    let behind = |kind, length: u64, work: Work<'_>| {
        let near = |length| AttachShape::near_full_rate(kind, length);
        let mut pace = Pace::of(near, length);
        pace.reads(5_000);
        pace.begin_turn(7);
        works(&mut pace, &work, &mut 5_000, 7 + WINDOW)
    };
    for (gib, parts, beside, reads) in [
        (5_120, 880, 19_202_048, 55),
        (12_800, 2_200, 48_037_888, 138),
    ] {
        let hdd = |work: Work<'_>| behind(DeviceKind::Hdd, gib * GIB, work);
        for (len, count) in [(65_536, parts), (65_537, parts / 2), (241_664, parts / 4)] {
            let all = vec![len; count];
            let of = |segments| Work {
                segments,
                ..Work::default()
            };
            assert_eq!(hdd(of(&all)), HOLD_WRITES, "{gib} GiB: {count} of {len}");
            assert_eq!(
                hdd(of(&all[1..])),
                HOLD_EASY,
                "{gib} GiB: one less of {len}"
            );
        }
        for (less, hold) in [(0, HOLD_WRITES), (1, HOLD_EASY)] {
            let journal = Work {
                beside: beside - less,
                segments: &[65_536],
                ..Work::default()
            };
            assert_eq!(hdd(journal), hold, "{gib} GiB: writes beside the uploads");
            let gets = Work {
                reads: reads - u64::from(less),
                segments: &[65_536],
                ..Work::default()
            };
            assert_eq!(hdd(gets), hold, "{gib} GiB: reads");
        }
        // The written bytes of 600 and 1,500 whole parts reach three quarters of the rate, and their work stays below the easy edge.
        for (less, hold) in [(0, 1), (1, HOLD_EASY)] {
            let near = |length| AttachShape::near_full_rate(DeviceKind::Hdd, length);
            let mut pace = Pace::of(near, gib * GIB);
            pace.begin_turn(7);
            for _ in less..parts * 15 / 22 {
                pace.took_segment(65_536);
                pace.sent_upload(65_536);
            }
            pace.begin_turn(7 + WINDOW);
            assert_eq!(pace.hold(), hold, "{gib} GiB: {less} less than both edges");
        }
        for kind in [DeviceKind::Ebs, DeviceKind::Nvme] {
            let filled = Work {
                segments: &[65_536],
                ..Work::default()
            };
            let other = behind(kind, gib * GIB, filled);
            assert_eq!(other, HOLD_WRITES, "{kind:?}: a filled segment");
        }
    }
}

/// On 12,800 GiB the counts of a window are 500 and 2,175 bodies of one page, which are 2,000 and 8,700 a second, and 1,004 bodies of 3, 4, 59 and 3 pages by turns, half of the volume's rate. The four sizes together are 282,624 bytes in seven parts of 65,536, 458,752.
#[test]
fn uploads_that_fill_half_of_their_parts_or_less_keep_the_hold_of_two_at_every_rate() {
    const SIZES: [u32; 4] = [12_288, 16_384, 241_664, 12_288];
    let hold = |work: Work<'_>| {
        let mut pace = Pace::at(Some(393_216_000));
        pace.begin_turn(0);
        works(&mut pace, &work, &mut 0, WINDOW)
    };
    let of = |segments: &[u32]| {
        hold(Work {
            segments,
            ..Work::default()
        })
    };
    assert_eq!(of(&[]), HOLD_WRITES, "a window with no upload");
    for count in [1, 500, 2_175] {
        assert_eq!(of(&vec![4_096; count]), HOLD_WRITES, "{count} pages");
    }
    for (len, held) in [(32_768, HOLD_WRITES), (32_769, HOLD_EASY)] {
        assert_eq!(of(&[len]), held, "a segment of {len}");
    }
    let four: Vec<_> = SIZES.into_iter().cycle().take(1_004).collect();
    assert_eq!(of(&four), HOLD_EASY, "four sizes at half of the rate");
    let beside = Work {
        beside: 11_534_336,
        segments: &[4_096; 100],
        reads: 0,
    };
    assert_eq!(hold(beside), HOLD_WRITES, "pages beside a pass");
    let beside = Work {
        beside: 4_096_000,
        segments: &four,
        reads: 12,
    };
    assert_eq!(hold(beside), HOLD_EASY, "four sizes beside a pass and gets");
}

#[test]
fn a_switch_of_sizes_inside_a_window_moves_the_hold_at_its_close_by_what_the_window_took() {
    let mut pace = Pace::at(Some(393_216_000));
    let window = |pace: &mut Pace, last: u64, (wide, pages): (usize, usize)| {
        vec![65_536; wide]
            .iter()
            .for_each(|&len| pace.took_segment(len));
        let wide = (0..250).map(|turn| sends(pace, 0, last + turn)).last();
        vec![4_096; pages]
            .iter()
            .for_each(|&len| pace.took_segment(len));
        let inside = sends(pace, 0, last + WINDOW - 1);
        assert_eq!(wide, Some(inside), "the open window keeps its hold");
        (inside, sends(pace, 0, last + WINDOW))
    };
    pace.begin_turn(0);
    // A page lacks 57,344 bytes of half a part, twice counted, and a whole part has 65,536 above it: 8 pages for 7 parts are even.
    for (at, took, holds) in [
        (0, (100, 0), (HOLD_WRITES, HOLD_EASY)),
        (1, (7, 8), (HOLD_EASY, HOLD_WRITES)),
        (2, (7, 7), (HOLD_WRITES, HOLD_EASY)),
        (3, (0, 2_175), (HOLD_EASY, HOLD_WRITES)),
        (4, (0, 2_175), (HOLD_WRITES, HOLD_WRITES)),
        (5, (100, 0), (HOLD_WRITES, HOLD_EASY)),
        (6, (0, 0), (HOLD_EASY, HOLD_WRITES)),
    ] {
        assert_eq!(window(&mut pace, at * WINDOW, took), holds, "window {at}");
    }
}

/// The easy edge of [`LIMIT`] is 146,666,667 bytes of work in a window, 2,238.0 segments of 65,536 bytes.
#[test]
fn a_load_that_swings_about_the_easy_edge_moves_the_hold_at_a_window_s_close_alone() {
    const TURNS: u64 = 250;
    let mut pace = Pace::at(Some(LIMIT));
    pace.begin_turn(0);
    let mut holds = vec![pace.hold()];
    for window in 0..40 {
        // 2,250 segments and 2,000, by turns.
        let each = [9, 8][window as usize % 2];
        for turn in 1..=TURNS {
            (0..each).for_each(|_| pace.took_segment(65_536));
            holds.push(sends(&mut pace, 0, window * WINDOW + turn * 1_000));
        }
    }
    let changes: Vec<_> = (1..holds.len())
        .filter(|&turn| holds[turn] != holds[turn - 1])
        .collect();
    let closes: Vec<_> = (2..=40).map(|window| window * TURNS as usize).collect();
    assert_eq!(
        changes, closes,
        "each close but the first, and no other turn"
    );
    assert!(
        holds.iter().all(|&hold| hold != HOLD_NEAR_FULL),
        "the edge near the full rate stays out of it"
    );
}

#[test]
fn the_first_turn_opens_the_first_window_whatever_its_time_and_the_bytes_ahead_of_it_count_in_none()
{
    for first in [0, WINDOW, 1 << 50] {
        let mut pace = Pace::at(Some(LIMIT));
        assert_eq!(sends(&mut pace, u32::MAX, first), HOLD_WRITES, "{first}");
        assert_eq!(
            sends(&mut pace, AT_THE_LIMIT - 1, first + WINDOW),
            HOLD_WRITES,
            "{first}: the window holds its own bytes alone"
        );
        assert_eq!(
            sends(&mut pace, AT_THE_LIMIT, first + 2 * WINDOW),
            HOLD_NEAR_FULL,
            "{first}"
        );
    }
    let mut undriven = Pace::at(Some(1));
    undriven.sent(u32::MAX);
    assert_eq!(undriven.hold(), HOLD_WRITES, "no turn began");
}

#[test]
fn a_volume_without_an_edge_adds_nothing_up_over_any_count_of_reads_and_an_edge_s_first_turn_takes_the_count_as_its_base()
 {
    let filled = Work {
        segments: &[65_536],
        ..Work::default()
    };
    let counts = [(1 << 44) - 1, 1 << 44, 1 << 50, u64::MAX];
    let mut pace = Pace::at(None);
    for (turn, reads) in counts.into_iter().enumerate() {
        pace.reads(reads);
        let hold = works(&mut pace, &filled, &mut { reads }, turn as u64 * WINDOW);
        assert_eq!(hold, HOLD_WRITES, "{reads} reads");
    }
    for reads in counts {
        let mut pace = Pace::at(Some(LIMIT));
        pace.reads(reads);
        pace.begin_turn(0);
        let hold = works(&mut pace, &filled, &mut { reads }, WINDOW);
        assert_eq!(hold, HOLD_EASY, "{reads} reads ahead of the first window");
    }
}

#[test]
fn a_turn_whose_time_lies_before_the_window_s_start_leaves_the_window_open() {
    let mut pace = Pace::at(Some(LIMIT));
    pace.begin_turn(4 * WINDOW);
    assert_eq!(
        sends(&mut pace, AT_THE_LIMIT, WINDOW),
        HOLD_WRITES,
        "a step back"
    );
    assert_eq!(sends(&mut pace, 0, 5 * WINDOW), HOLD_NEAR_FULL);
}
