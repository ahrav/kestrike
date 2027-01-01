//! The bound of a span's share: against passes whose starts and ends the case knows, at its edges, and over reads that
//! bound nothing.

use super::passes::{Flight, GAP_US, Passes, Requests, TURN_US};
use super::witness::Shown;

const MS: u64 = 1_000;

/// The pass of one capture, on the case's own time line.
struct Ran {
    start_us: u64,
    adopted_us: u64,
    named_us: u64,
}

/// A line of passes, each behind the one before by a gap that `draw` picks up to [`GAP_US`]. The report names each inside
/// a gap's length behind its adoption, and ahead of the next one's.
fn line(draw: &mut impl FnMut(u64) -> u64, passes: usize) -> Vec<Ran> {
    let mut start_us = 10 * MS;
    let ran = (0..passes).map(|_| {
        let adopted_us = start_us + 2 * GAP_US + draw(4_000 * MS);
        let named_us = adopted_us + 1 + draw(GAP_US - 1);
        let ran = Ran {
            start_us,
            adopted_us,
            named_us,
        };
        start_us = adopted_us + draw(GAP_US);
        ran
    });
    ran.collect()
}

/// Reads `line` once a millisecond, opens the span at the first naming that takes one and closes it `length_us` later, and
/// returns the share with the span's begin and end.
fn read(line: &[Ran], length_us: u64) -> (Result<Flight, String>, (u64, u64)) {
    let (mut passes, mut span) = (Passes::default(), None);
    let mut end_us = u64::MAX;
    let last = line.last().unwrap().named_us.div_ceil(MS);
    for at_us in (0..=last).map(|turn| turn * MS) {
        let named = line.iter().rposition(|ran| ran.named_us <= at_us);
        passes.read(at_us, named.map(|nth| nth as u32 + 1), Some((0, 0)));
        if span.is_none() && passes.opens().unwrap() {
            span = Some(passes.open(Requests::Fills).unwrap());
        }
        if end_us == u64::MAX && span.is_some_and(|begin_us| at_us >= begin_us + length_us) {
            end_us = passes.close();
        }
        if passes.whole() {
            break;
        }
    }
    assert!(passes.whole(), "{:?} of {length_us} us", passes.flight());
    (passes.flight(), (span.unwrap(), end_us))
}

/// The time of the span for which the passes of `line` stood in flight.
fn stood(line: &[Ran], (begin_us, end_us): (u64, u64)) -> u64 {
    let inside = |ran: &Ran| {
        let (from, to) = (ran.start_us.max(begin_us), ran.adopted_us.min(end_us));
        to.saturating_sub(from)
    };
    line.iter().map(inside).sum()
}

/// LOWER-BOUND over 400 drawn lines of passes: the bound is at most the time for which the case's own passes stood in
/// flight inside the span, and it counts the captures that were adopted inside it, but for one that the report named
/// behind the close.
///
/// The bound counts no more gaps than a line can hold. In one line made by hand each pass starts the whole of [`GAP_US`]
/// behind the last one's end, the report names each at the next reading, and the last one the whole of a gap behind its
/// end, with the span's close directly ahead of that naming. The span then holds all of its gaps but for the readings'
/// grain at its two edges, so a bound that counts one gap less passes the truth.
#[test]
fn the_bound_is_at_most_the_time_that_the_passes_stood_in_flight() {
    let mut state = 7_u64;
    let mut draw = |below: u64| {
        state = state.wrapping_mul(6_364_136_223_846_793_005);
        state = state.wrapping_add(1);
        // A quarter of the draws take an end of their range.
        match (state >> 33) % 8 {
            0 => 0,
            1 => below,
            _ => (state >> 20) % (below + 1),
        }
    };
    for nth in 0..400 {
        let line = line(&mut draw, 12);
        let length_us = 500 * MS + draw(9_000 * MS);
        let (flight, span) = read(&line, length_us);
        let (flight, truth) = (flight.unwrap(), stood(&line, span));
        let bound = kept(flight).in_flight_us().unwrap();
        assert!(
            bound <= truth,
            "line {nth}: {bound} us over {truth} us, {flight:?}"
        );
        let adopted = line
            .iter()
            .filter(|ran| (span.0..=span.1).contains(&ran.adopted_us));
        let adopted = adopted.count() as u64;
        assert!(
            (flight.adopted..=flight.adopted + 1).contains(&adopted),
            "line {nth}: {adopted} adopted, {flight:?}"
        );
        assert_eq!(flight.length_us, span.1 - span.0);
    }
    let (pass_us, period_us) = (1_000 * MS, 1_000 * MS + GAP_US);
    let mut line: Vec<Ran> = (0..5)
        .map(|nth| Ran {
            start_us: nth * period_us,
            adopted_us: nth * period_us + pass_us,
            named_us: nth * period_us + pass_us + MS,
        })
        .collect();
    line[4].named_us = line[4].adopted_us + GAP_US;
    let length_us = line[4].named_us - line[1].named_us - MS;
    let (flight, span) = read(&line, length_us);
    let (flight, truth) = (flight.unwrap(), stood(&line, span));
    assert_eq!((flight.adopted, truth), (2, 3 * pass_us));
    assert_eq!(
        truth - kept(flight).in_flight_us().unwrap(),
        2 * MS,
        "{flight:?}"
    );
}

/// `flight` as a span whose witness saw no stretch without a pass, so its premise reads as kept and its bound is stated.
fn kept(flight: Flight) -> Flight {
    Flight {
        shown: Some(Shown::default()),
        ..flight
    }
}

fn flown(length_us: u64, adopted: u64, late_us: u64) -> Flight {
    kept(Flight {
        length_us,
        adopted,
        late_us,
        longest_us: 0,
        refused: Some(0),
        abandoned: Some(0),
        shown: None,
    })
}

/// The share's figures, worked by hand from a gap of 100 ms. Two adoptions leave four gaps, 400 ms, which are 5 percent
/// of 8 s: that span is held, and one a microsecond shorter is not. A millisecond of late turns takes the 8 s below the
/// share. A span shorter than its gaps shows no time in flight, and one of no length is not held.
#[test]
fn a_span_is_held_from_ninety_five_percent_on() {
    assert_eq!(GAP_US, 100_000);
    for (flight, in_flight_us, percent, held) in [
        (flown(8_000_000, 2, 0), 7_600_000, "95.00", true),
        (flown(7_999_999, 2, 0), 7_599_999, "94.99", false),
        (flown(8_000_000, 2, 1_000), 7_599_000, "94.98", false),
        (flown(300_000_000, 40, 0), 295_800_000, "98.60", true),
        (flown(4_000_000, 0, 0), 3_800_000, "95.00", true),
        (flown(150_000, 0, 0), 0, "0.00", false),
        (flown(0, 0, 0), 0, "0.00", false),
    ] {
        let read = (flight.in_flight_us(), flight.percents().0, flight.held());
        let expected = (Some(in_flight_us), Some(percent.to_owned()), held);
        assert_eq!(read, expected, "{flight:?}");
    }
}

/// One reading of a watch: its instant in milliseconds, the capture that the report names, and the duties' counts.
type Reading = (u64, Option<u32>, Option<(u64, u64)>);

/// Reads `readings` in turn, opens the span at the first that takes one and closes it at the first from `close_ms` on.
fn over(readings: &[Reading], close_ms: u64) -> (Passes, Vec<bool>) {
    let (mut passes, mut open, mut closed) = (Passes::default(), false, false);
    let owed = readings.iter().map(|&(at_ms, named, counts)| {
        let owes = passes.read(at_ms * MS, named, counts);
        if !open && passes.opens() == Ok(true) {
            open = true;
            passes.open(Requests::Hits).unwrap();
        } else if open && !closed && at_ms >= close_ms {
            closed = true;
            passes.close();
        }
        owes
    });
    let owed = owed.collect();
    (passes, owed)
}

/// Reads that bound no share, each with what its text names:
///
/// - Passes that stop leave a span with no naming behind its close, however long the watch reads on, since no read tells
///   an idle stretch from a long pass.
/// - A refused and an abandoned capture inside the span, and one behind its close that the next naming follows.
/// - A capture that the report skips, whose own gap no naming shows, and all three in one span, each with its count.
/// - A tenure with no capture policy, and one whose report names a single capture.
///
/// What such a span's reads show stands beside the text: its length, the captures named in it and the duties' counts.
///
/// The watch owes a pass at each naming and at each move of a count, and at no other reading.
#[test]
fn reads_that_show_no_line_of_named_passes_bound_no_share() {
    let none = Some((3, 1));
    let begun = [(0, None, none), (4, Some(1), none), (8, Some(2), none)];
    let after = |rest: &[Reading]| {
        let readings: Vec<Reading> = begun.iter().chain(rest).copied().collect();
        let (passes, owed) = over(&readings, 16);
        let counted = |flight: Flight| {
            let counts = flight.refused.zip(flight.abandoned).unwrap();
            (flight.adopted, counts.0, counts.1)
        };
        let part = passes.part().unwrap();
        assert_eq!(part.length_us, 8 * MS);
        (passes.flight().map(counted), counted(part), owed)
    };
    let owes = |rest: &[bool]| [&[false, true, true], rest].concat();
    let (flight, part, owed) = after(&[
        (12, Some(3), none),
        (16, Some(3), none),
        (20, Some(4), none),
    ]);
    assert_eq!((flight, part), (Ok((1, 3, 1)), (1, 3, 1)));
    assert_eq!(owed, owes(&[true, false, true]));
    for (rest, (named, counted), owed) in [
        (
            [
                (12, Some(3), none),
                (16, Some(3), none),
                (90_000, Some(3), none),
            ],
            ("behind the span's close", (1, 3, 1)),
            [true, false, false],
        ),
        (
            [
                (12, Some(2), Some((4, 1))),
                (16, Some(3), Some((4, 1))),
                (20, Some(4), Some((4, 1))),
            ],
            ("1 refused, 0 abandoned, 0 skipped by the report", (1, 4, 1)),
            [true, true, true],
        ),
        (
            [
                (12, Some(3), none),
                (16, Some(3), none),
                (20, Some(4), Some((3, 2))),
            ],
            ("0 refused, 1 abandoned, 0 skipped by the report", (1, 3, 2)),
            [true, false, true],
        ),
        (
            [
                (12, Some(4), none),
                (16, Some(4), none),
                (20, Some(5), none),
            ],
            ("0 refused, 0 abandoned, 1 skipped by the report", (1, 3, 1)),
            [true, false, true],
        ),
        (
            [
                (12, Some(2), Some((4, 1))),
                (16, Some(5), Some((5, 3))),
                (20, Some(6), Some((5, 3))),
            ],
            ("2 refused, 2 abandoned, 2 skipped by the report", (1, 5, 3)),
            [true, true, true],
        ),
    ] {
        let (flight, part, read) = after(&rest);
        assert_eq!(part, counted, "{named}");
        let why = flight.expect_err(named);
        assert!(why.contains(named), "{why}");
        assert_eq!(read, owes(&owed), "{named}");
    }
    let (passes, owed) = over(&[(0, None, None), (4, None, None)], 0);
    assert_eq!(owed, [false, false]);
    let policy = Err("the duties hold no capture policy".to_owned());
    assert_eq!(
        (passes.opens(), passes.flight().map(drop)),
        (policy.clone(), policy.map(drop))
    );
    let (passes, _) = over(
        &[(0, None, none), (4, Some(1), none), (400, Some(1), none)],
        0,
    );
    let unopened = Err("no span opened behind a named pass".to_owned());
    assert_eq!(
        (passes.opens(), passes.flight().map(drop)),
        (Ok(false), unopened)
    );
}

/// A span opens at a naming that follows another by one capture with the counts unmoved, and at no other reading: at the
/// first naming of a tenure, behind a move of a count and behind a skipped capture, the next naming is the first that
/// takes a span.
#[test]
fn a_span_opens_at_the_second_of_two_namings_that_follow_one_another() {
    let mut readings = Vec::new();
    let counts = |refused| Some((refused, 0));
    for (at_ms, (named, refused), opens) in [
        (0, (None, 0), false),
        (1, (Some(1), 0), false),
        (2, (Some(1), 0), false),
        (3, (Some(2), 0), true),
        (4, (Some(2), 0), false),
        (5, (Some(2), 1), false),
        (6, (Some(3), 1), false),
        (7, (Some(4), 1), true),
        (8, (Some(6), 1), false),
        (9, (Some(7), 1), true),
    ] {
        readings.push((at_ms * MS, named, counts(refused)));
        let mut passes = Passes::default();
        for &(at_us, named, counts) in &readings {
            passes.read(at_us, named, counts);
        }
        assert_eq!(passes.opens(), Ok(opens), "at {at_ms} ms");
        let opened = passes.open(Requests::Hits).ok();
        assert_eq!(opened, opens.then_some(at_ms * MS));
        passes.close();
        let why = passes.flight().unwrap_err();
        let ends = if opens {
            "behind the span's close"
        } else {
            "no span opened"
        };
        assert!(why.contains(ends), "at {at_ms} ms: {why}");
    }
}

/// What a turn inside the span takes past [`TURN_US`] counts as time with no pass, up to the naming behind the close. A
/// turn ahead of the opening counts for nothing. The span's requests decide whether a witness stands over it: a span of
/// hits states what the storage showed, and one of fills states nothing.
#[test]
fn a_late_turn_s_excess_is_taken_off_the_share() {
    let none = Some((0, 0));
    let turn = TURN_US / MS;
    let readings = [
        (0, Some(1), none),
        (900, Some(2), none),
        (900 + turn, Some(2), none),
        (900 + 3 * turn, Some(2), none),
        (900 + 4 * turn, Some(3), none),
        (901 + 5 * turn, Some(4), none),
        (999_999, Some(4), none),
    ];
    let (mut passes, _) = over(&readings, 900 + 4 * turn);
    let flight = passes.flight().unwrap();
    assert_eq!(flight.late_us, TURN_US);
    assert!(flight.shown.is_some());
    let refused = "no span of Fills opens at this reading: a naming false, 4 in a row";
    assert_eq!(passes.open(Requests::Fills), Err(refused.to_owned()));
    assert_eq!(
        passes.flight(),
        Ok(flight),
        "the span before a refused opening"
    );
    passes.read(1_000_005 * MS, Some(5), none);
    passes.open(Requests::Fills).unwrap();
    passes.close();
    passes.read(1_000_010 * MS, Some(6), none);
    let shown = passes.flight().map(|flight| flight.shown);
    assert_eq!(shown, Ok(None));
}

/// A reading of an open span that holds no counts of the duties, or lower ones than the reading before it, shows no line
/// of captures: a start that ended otherwise can hide in it. Such a span bounds no share, whatever the namings behind it
/// show, and its reads state no count where the last reading held none:
///
/// - counts that are lost for one reading and come back one refusal higher, under namings that follow one another;
/// - counts that read lower than before;
/// - counts that the naming behind the close does not hold.
///
/// A watch that takes a missing or a lower reading for no movement bounds a share over each of the three.
#[test]
fn a_lost_or_a_lowered_reading_of_the_duties_counts_bounds_no_share() {
    let none = Some((3, 1));
    let begun = [(0, None, none), (4, Some(1), none), (8, Some(2), none)];
    let back = Some((4, 1));
    let lower = Some((2, 1));
    for (rest, named, counts) in [
        (
            [
                (12, Some(2), None),
                (16, Some(3), back),
                (20, Some(4), back),
            ],
            "lost and back one higher",
            "(Some(4), Some(1))",
        ),
        (
            [
                (12, Some(2), lower),
                (16, Some(3), lower),
                (20, Some(4), lower),
            ],
            "lowered",
            "(Some(2), Some(1))",
        ),
        (
            [
                (12, Some(3), none),
                (16, Some(3), none),
                (20, Some(4), None),
            ],
            "lost at the naming behind the close",
            "(None, None)",
        ),
    ] {
        let readings: Vec<Reading> = begun.iter().chain(&rest).copied().collect();
        let (passes, _) = over(&readings, 16);
        let why = passes.flight().expect_err(named);
        assert!(why.contains("the duties' counts"), "{named}: {why}");
        let part = passes.part().unwrap();
        let stated = format!("{:?}", (part.refused, part.abandoned));
        assert_eq!(stated, counts, "{named}");
    }
}
