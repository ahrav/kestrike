//! The same-schedule property for the driver's form: each point the tape of the workload file
//! and the header's seed fix, changed alone in the fixture, refuses the file; with the
//! property's control.

use super::super::driven;
use super::super::fixtures::{
    Desk, SEED, WORKLOAD, counted, driver, member, rows, text, with, workload,
};
use super::super::rows::lines;
use super::super::run::in_flight;
use super::held;
use crate::heap;
use crate::measure::tape;
use crate::measure::workload::Workload;

/// The refusals of the steady phase's rows as the command prints them, a row's behind its line
/// number: a GET intended off its tape row's offset, a fill that answers no miss, a miss with no
/// fill, a phase short of its GET rows and the first GET past them.
const OFF_TIME: &str = "is intended off its tape row's offset";
const UNANSWERED: &str = "is a fill that answers no miss directly ahead of it";
const UNFILLED: &str = "is a miss with no fill directly behind it";
const SHORT: &str = "the steady phase ends ahead of the open rows the tape gives it";
const OVER: &str = "is a GET behind the last open row the tape gives the steady phase";
const SPAN: &str = "the saturation phase spans less than the workload file's saturation_s";
const COUNTS: &str = "the closing line holds other counts than the rows give";

/// The place of the first steady hit of `lines` that was first tried behind its intended send,
/// so its intended send moves a microsecond and its four times stay in order.
fn late_hit(lines: &[String]) -> usize {
    let late = |at: &usize| {
        let line = &lines[*at];
        line.contains("\"hit\"") && member(line, 0) != member(line, 8)
    };
    rows(lines, "steady").find(late).expect("a hit tried late")
}

/// `lines` with `add` added to the member `place` of the row `at`.
fn raised(lines: &[String], at: usize, place: usize, add: u64) -> Vec<String> {
    let mut lines = lines.to_vec();
    let value: u64 = member(&lines[at], place).parse().expect("a number");
    lines[at] = with(&lines[at], place, value + add);
    lines
}

/// `lines` with `edit` applied.
fn edited(lines: &[String], edit: impl FnOnce(&mut Vec<String>)) -> Vec<String> {
    let mut lines = lines.to_vec();
    edit(&mut lines);
    lines
}

/// `lines` with the row `at` intended, first tried, started and ended at `stamp`.
fn instant(lines: &[String], at: usize, stamp: u64) -> Vec<String> {
    let stamped = [0, 1, 2, 8].into_iter();
    let row = stamped.fold(lines[at].clone(), |row, place| with(&row, place, stamp));
    edited(lines, |lines| lines[at] = row)
}

/// `lines` with each count of `changes` in the closing line changed by its amount.
fn closed(mut lines: Vec<String>, changes: &[(&str, i64)]) -> Vec<String> {
    let last = lines.len() - 1;
    for (count, by) in changes {
        let changed = |held: u64| held.checked_add_signed(*by).expect("a count");
        lines[last] = counted(&lines[last], count, changed);
    }
    lines
}

/// Each refusal of the driver's form has a file that differs from the fixture in that one point
/// alone, with the closing counts of its rows where the point adds or leaves out a counted row:
/// the header's kind and digest, a seed the workload file does not list, and the other seed it
/// lists, whose tape gives the first load key another class; the order and the count of the load
/// rows; a steady GET's key, its intended send and the count of the steady GETs, one short and
/// one over; a fill's place behind its miss, its key, its intended send and its first attempt
/// against that miss's end, a fill behind a GET that did not miss and a second fill behind one
/// miss; a miss
/// with no fill row behind it, ahead of another GET and as the phase's last row; the order of
/// the saturation rows in the section's second pass; a row's bytes in each phase and in a steady
/// fill; the requests in flight in each closed loop; the saturation phase's span; a hit's
/// compared bytes in `steady` and in `saturation`; each count of the closing line; and the
/// closing line itself. A closed loop is also refused for a request that starts and ends at one
/// stamp while `concurrency` others span that stamp. The command prints no line for it and exits
/// 1 with the point's refusal, a row's with its line number.
#[test]
fn each_point_of_the_driver_s_schedule_refuses_the_file_that_differs_in_it() {
    let base = driver();
    let [load, steady, saturation] = ["load", "steady", "saturation"].map(|name| rows(&base, name));
    let hit = late_hit(&base);
    let miss = steady.clone().find(|at| base[*at].contains("\"miss\""));
    let (miss, fill) = (miss.expect("a miss"), miss.expect("a miss") + 1);
    let ended: u64 = member(&base[miss], 2).parse().expect("the miss's end");
    let second = saturation.start + load.len()..saturation.end - 1;
    let turn = second
        .clone()
        .find(|at| member(&base[*at], 4) != member(&base[at + 1], 4));
    let turn = turn.expect("two rows of two keys in the section's second pass");
    let last = match base[steady.end - 1].contains("\"fill\"") {
        true => steady.end - 2..steady.end,
        false => steady.end - 1..steady.end,
    };
    let unfilled = [("fills", -1), ("read_back", -1)];
    let compared = |at: usize| -> i64 { member(&base[at], 7).parse().expect("a hit's compared") };
    // The counts the fixture's last steady GET holds in the closing line, with its fill's where
    // it missed; and the fixture with a miss as its last steady row: its last fill left out, or
    // its last hit read as a miss, with the closing counts of the rows that stay.
    let (ended_by, ends_missed) = match last.len() {
        2 => (
            unfilled.to_vec(),
            closed(
                edited(&base, |lines| drop(lines.remove(steady.end - 1))),
                &unfilled,
            ),
        ),
        _ => {
            let hit = steady.end - 1;
            let counts = vec![("hits", -1), ("compared_bytes", -compared(hit))];
            let missed = with(&with(&base[hit], 6, "\"miss\""), 7, "null");
            let missed = edited(&base, |lines| lines[hit] = missed);
            (counts.clone(), closed(missed, &counts))
        }
    };
    let last_get = last.start;
    // The last load row again, started behind the end of every other load row, so the phase
    // holds no more requests in flight with it.
    let extra = [(0, 700), (1, 700), (2, 740), (8, 700)].into_iter();
    let extra = extra.fold(base[load.end - 1].clone(), |row, (place, stamp)| {
        with(&row, place, stamp)
    });
    let headed = |from: &str, to: &str| {
        assert!(base[0].contains(from), "the header holds {from}");
        edited(&base, |lines| lines[0] = lines[0].replace(from, to))
    };
    let row = |at: usize, what: &str| format!("line {}: {what}", at + 1);
    let whole = |what: &str| what.to_owned();
    let bytes = "holds other bytes than the body size of its key's class";
    let uncompared = "is a hit whose compared is not the metadata and body size of its class";
    let flown = |phase: &str| {
        format!(
            "the {phase} phase holds 5 requests in flight, above the workload file's concurrency of 4"
        )
    };
    let digest = workload().sha256().to_owned();
    let spanned: u64 = member(&base[saturation.start + 5], 1)
        .parse()
        .expect("a start");
    let mut cases = vec![
        (
            headed("\"kind\":\"io2\"", "\"kind\":\"io9\""),
            whole("the header names another kind than the workload file"),
        ),
        (
            headed(&digest, &"0".repeat(64)),
            whole("the header names another workload file's digest"),
        ),
        (
            headed("\"seed\":1", "\"seed\":3"),
            whole("the seed is none of the workload file's seeds"),
        ),
        (headed("\"seed\":1", "\"seed\":2"), row(load.start, bytes)),
        (
            edited(&base, |lines| lines.swap(load.start, load.start + 1)),
            row(load.start, "is not the tape's load row"),
        ),
        (
            closed(
                edited(&base, |lines| drop(lines.remove(load.end - 1))),
                &[("fills", -1)],
            ),
            whole("the load phase holds 63 rows, the tape's load section 64"),
        ),
        (
            closed(
                edited(&base, |lines| lines.insert(load.end, extra)),
                &[("fills", 1)],
            ),
            whole("the load phase holds 65 rows, the tape's load section 64"),
        ),
        (
            raised(&base, hit, 4, 1),
            row(hit, "is not the tape's open row"),
        ),
        (raised(&base, hit, 0, 1), row(hit, OFF_TIME)),
        (
            closed(edited(&base, |lines| drop(lines.drain(last))), &ended_by),
            whole(SHORT),
        ),
        (
            closed(
                edited(&base, |lines| lines.insert(steady.end, base[hit].clone())),
                &[("hits", 1), ("compared_bytes", compared(hit))],
            ),
            row(steady.end, OVER),
        ),
        (
            edited(&base, |lines| lines.swap(fill, fill + 1)),
            row(miss, UNFILLED),
        ),
        (
            closed(edited(&base, |lines| drop(lines.remove(fill))), &unfilled),
            row(miss, UNFILLED),
        ),
        (ends_missed, row(last_get, UNFILLED)),
        (raised(&base, fill, 4, 1), row(fill, UNANSWERED)),
        (raised(&base, fill, 0, 1), row(fill, UNANSWERED)),
        (
            edited(&base, |lines| lines[fill] = with(&base[fill], 8, ended - 1)),
            row(fill, UNANSWERED),
        ),
        (
            edited(&base, |lines| {
                lines[miss] = with(&base[miss], 6, "\"error\"")
            }),
            row(fill, UNANSWERED),
        ),
        (
            closed(
                edited(&base, |lines| lines.insert(fill + 1, base[fill].clone())),
                &[("fills", 1), ("read_back", 1)],
            ),
            row(fill + 1, UNANSWERED),
        ),
        (
            edited(&base, |lines| lines.swap(turn, turn + 1)),
            row(turn, "is not the tape's saturation row"),
        ),
        (raised(&base, load.start, 5, 1), row(load.start, bytes)),
        (raised(&base, hit, 5, 1), row(hit, bytes)),
        (raised(&base, fill, 5, 1), row(fill, bytes)),
        (
            raised(&base, saturation.start + 70, 5, 1),
            row(saturation.start + 70, bytes),
        ),
        (raised(&base, load.start + 5, 2, 10), flown("load")),
        (
            raised(&base, saturation.start + 5, 2, 2_500),
            flown("saturation"),
        ),
        (instant(&base, load.start + 6, 55), flown("load")),
        (
            instant(&base, saturation.start + 6, spanned + 100),
            flown("saturation"),
        ),
        (
            edited(&base, |lines| {
                lines[saturation.end] = counted(&base[saturation.end], "end_us", |end| end - 1)
            }),
            whole(SPAN),
        ),
        (
            closed(raised(&base, hit, 7, 1), &[("compared_bytes", 1)]),
            row(hit, uncompared),
        ),
        (
            closed(
                raised(&base, saturation.start + 70, 7, 1),
                &[("compared_bytes", 1)],
            ),
            row(saturation.start + 70, uncompared),
        ),
        (
            base[..base.len() - 1].to_vec(),
            whole("the file holds no closing line"),
        ),
    ];
    for count in ["hits", "compared_bytes", "fills", "read_back"] {
        let closing = counted(&base[base.len() - 1], count, |count| count + 1);
        let lines = edited(&base, |lines| *lines.last_mut().expect("a line") = closing);
        cases.push((lines, whole(COUNTS)));
    }
    let desk = Desk::new();
    for (lines, reason) in cases {
        let ended = desk.lines(&lines, &[]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{reason}");
        assert!(ended.err[0].ends_with(&reason), "{reason}: {:?}", ended.err);
    }
}

/// A request that starts and ends at one stamp holds a slot at that stamp beside the requests
/// that span it. One that starts where another ends takes that one's place, and requests of no
/// length at one stamp count as one, since their stamps leave open that they ran one behind
/// another.
#[test]
fn a_request_of_no_length_holds_one_slot_at_its_stamp() {
    let most = |spans: &[(u64, u64)]| in_flight(spans.iter().copied());
    assert_eq!(most(&[]), 0);
    assert_eq!(most(&[(0, 50), (50, 100)]), 1);
    assert_eq!(most(&[(0, 100), (50, 50)]), 2);
    assert_eq!(most(&[(0, 50), (50, 50), (50, 100)]), 1);
    assert_eq!(most(&[(0, 100), (50, 50), (50, 50)]), 2);
    assert_eq!(most(&[(10, 10), (10, 10)]), 1);
}

/// A point that reads no tape row is refused ahead of the tape's build. Against a workload of
/// 1,048,576 keys, one of 800,000 steady GETs and one whose `restart_span_s` gives the open
/// section 800,000 rows, the tape's text holds more than 16 MiB. A file with no load row and one
/// with its load rows and no steady row are refused by their counts. The third workload's counts
/// are the fixture's, and against it the fixture with one steady GET over, with a fifth request
/// in flight in the load phase, with a saturation phase a microsecond short, and with one more
/// hit in its closing line is refused by that point. The command exits 1 with no line for each,
/// and the judgment asks the allocator for less than 4 KiB up to the count of the steady GETs,
/// and for less than 64 KiB behind the sweeps of the requests in flight, which hold two edges a
/// row of the fixture's closed loops.
///
/// The control is the fixture unchanged against the third workload: every such point matches,
/// the judgment builds the tape and passes, and the same measurement reads at least the bytes
/// of the tape's text.
#[test]
fn a_point_that_reads_no_tape_row_is_refused_ahead_of_the_tape() {
    let base = driver();
    let [load, steady, saturation] = ["load", "steady", "saturation"].map(|name| rows(&base, name));
    let wide = |from: &str, to: &str| {
        assert!(WORKLOAD.contains(from), "the workload holds {from}");
        WORKLOAD.replace(from, to)
    };
    let keys = wide(
        "\"population_objects\": 64",
        "\"population_objects\": 1048576",
    );
    let rate = wide(
        "\"requests_per_second\": 400",
        "\"requests_per_second\": 100000",
    );
    let span = wide("\"restart_span_s\": 8", "\"restart_span_s\": 2000");
    let hit = late_hit(&base);
    let compared: i64 = member(&base[hit], 7).parse().expect("a hit's compared");
    let over = closed(
        edited(&base, |lines| lines.insert(steady.end, base[hit].clone())),
        &[("hits", 1), ("compared_bytes", compared)],
    );
    let ended = saturation.end;
    let brief = edited(&base, |lines| {
        lines[ended] = counted(&base[ended], "end_us", |end| end - 1)
    });
    let cases = [
        (
            &keys,
            edited(&base, |lines| drop(lines.drain(load.clone()))),
            "the load phase holds 0 rows, the tape's load section 1048576".to_owned(),
            1 << 12,
        ),
        (
            &rate,
            edited(&base, |lines| drop(lines.drain(steady.clone()))),
            SHORT.to_owned(),
            1 << 12,
        ),
        (
            &span,
            over,
            format!("line {}: {OVER}", steady.end + 1),
            1 << 12,
        ),
        (
            &span,
            raised(&base, load.start + 5, 2, 10),
            "the load phase holds 5 requests in flight, above the workload file's concurrency of 4"
                .to_owned(),
            1 << 16,
        ),
        (&span, brief, SPAN.to_owned(), 1 << 16),
        (
            &span,
            closed(base.clone(), &[("hits", 1)]),
            COUNTS.to_owned(),
            1 << 16,
        ),
    ];
    let desk = Desk::new();
    let fixture = workload();
    let against = |wide: &str, lines: &mut [String]| {
        let wide = Workload::read(wide.as_bytes()).expect("a workload");
        lines[0] = lines[0].replace(fixture.sha256(), wide.sha256());
        let driven = driven::read(text(lines).as_bytes()).expect("the file is in form 2");
        (wide, driven)
    };
    for (wide, mut lines, refusal, limit) in cases {
        desk.put("workload.json", wide);
        let (wide, driven) = against(wide, &mut lines);
        let (refused, bytes) = heap::asked(|| held(&wide, &driven));
        assert_eq!(refused, Err(refusal.clone()));
        assert!(bytes < limit, "{refusal}: {bytes} bytes asked");
        let ended = desk.lines(&lines, &[]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{refusal}");
        assert!(
            ended.err[0].ends_with(&refusal),
            "{refusal}: {:?}",
            ended.err
        );
    }

    let mut lines = base;
    desk.put("workload.json", &span);
    let (wide, driven) = against(&span, &mut lines);
    let mut built = Vec::new();
    tape::write(&wide, SEED, &mut built).expect("the tape is written");
    assert!(
        built.len() > 16 << 20,
        "the tape holds {} bytes",
        built.len()
    );
    let (passed, bytes) = heap::asked(|| held(&wide, &driven));
    assert_eq!(passed, Ok(()));
    assert!(
        bytes >= built.len(),
        "{bytes} bytes asked for a tape of {}",
        built.len()
    );
    let ended = desk.lines(&lines, &[]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    assert!(ended.out.starts_with("MEASURE "), "{}", ended.out);
}

/// Fails unless `judged` gives no line for the fixture with one steady GET intended a
/// microsecond behind its tape row's offset and every other point as the tape gives it.
fn off_time_prints_no_line(judged: fn(&Workload, &[u8]) -> Result<String, String>) {
    let base = driver();
    let moved = raised(&base, late_hit(&base), 0, 1);
    let printed = judged(&workload(), text(&moved).as_bytes());
    assert!(
        printed.is_err(),
        "a row off its intended send printed lines: {printed:?}"
    );
}

/// The judgment of a driver's file refuses a row off its intended send.
#[test]
fn a_row_off_its_intended_send_prints_no_line() {
    off_time_prints_no_line(|workload, bytes| {
        let driven = driven::read(bytes)?;
        held(workload, &driven)?;
        lines(workload, &driven.run()).map(|verdict| verdict.text())
    });
}

/// The planted mutation: the check of a steady row's intended send replaced by a constant
/// false, so the refusal [`OFF_TIME`] never stands. The planted judgment passes over that
/// refusal, which is the only one the moved row draws, prints the seven lines, and the
/// assertion of [`off_time_prints_no_line`] fails on them.
#[test]
#[should_panic(expected = "a row off its intended send printed lines: Ok(\"MEASURE ")]
fn negative_control_an_intended_send_left_unchecked_prints_lines() {
    off_time_prints_no_line(|workload, bytes| {
        let driven = driven::read(bytes)?;
        match held(workload, &driven) {
            Err(refusal) if refusal.ends_with(OFF_TIME) => {}
            held => held?,
        }
        lines(workload, &driven.run()).map(|verdict| verdict.text())
    });
}
