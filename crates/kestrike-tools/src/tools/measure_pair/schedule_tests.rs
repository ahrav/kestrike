//! The same-schedule property for the driver's form: each point the tape of the workload file
//! and the header's seed fix, changed alone in the fixture, refuses the file; with the
//! property's control.

use super::super::driven;
use super::super::fixtures::{Desk, driver, member, rows, text, with, workload};
use super::super::rows::lines;
use super::{OFF_TIME, UNANSWERED, held};
use crate::measure::workload::Workload;

/// `line` with `change` applied to the whole number behind its first `"key":`.
fn counted(line: &str, key: &str, change: impl Fn(u64) -> u64) -> String {
    let key = format!("\"{key}\":");
    let at = line.find(&key).expect("the line holds the key") + key.len();
    let end = line[at..].find(|c: char| !c.is_ascii_digit());
    let end = at + end.expect("a byte ends the number");
    let number: u64 = line[at..end].parse().expect("a whole number");
    format!("{}{}{}", &line[..at], change(number), &line[end..])
}

/// The place of the first steady hit of `lines` that was first tried behind its intended send,
/// so its intended send moves a microsecond and its four times stay in order.
fn late_hit(lines: &[String]) -> usize {
    let late = |at: &usize| {
        let line = &lines[*at];
        line.contains("\"hit\"") && member(line, 0) != member(line, 8)
    };
    rows(lines, "steady").find(late).expect("a hit tried late")
}

/// `lines` with the member `place` of the row `at` one higher.
fn raised(lines: &[String], at: usize, place: usize) -> Vec<String> {
    let mut lines = lines.to_vec();
    let value: u64 = member(&lines[at], place).parse().expect("a number");
    lines[at] = with(&lines[at], place, value + 1);
    lines
}

/// `lines` with `edit` applied.
fn edited(lines: &[String], edit: impl FnOnce(&mut Vec<String>)) -> Vec<String> {
    let mut lines = lines.to_vec();
    edit(&mut lines);
    lines
}

/// Each refusal of the driver's form has a file that differs from the fixture in that one point
/// alone: the header's kind, digest and seed; the order and the count of the load rows; a steady
/// GET's key, its intended send and the count of the steady GETs; a fill's place behind its
/// miss and its first attempt against that miss's end; the order of the saturation rows; a row's
/// bytes; the requests in flight in a closed
/// loop; the saturation phase's span; a hit's compared bytes; each count of the closing line;
/// and the closing line itself. The command prints no line for it and exits 1 with the point's
/// refusal, a row's with the row's line number.
#[test]
fn each_point_of_the_driver_s_schedule_refuses_the_file_that_differs_in_it() {
    let base = driver();
    let (load, steady, saturation) = (
        rows(&base, "load"),
        rows(&base, "steady"),
        rows(&base, "saturation"),
    );
    let hit = late_hit(&base);
    let miss = steady.clone().find(|at| base[*at].contains("\"miss\""));
    let miss = miss.expect("a miss");
    let turn = saturation
        .clone()
        .find(|at| member(&base[*at], 4) != member(&base[at + 1], 4));
    let turn = turn.expect("two saturation rows of two keys");
    let last = match base[steady.end - 1].contains("\"fill\"") {
        true => steady.end - 2..steady.end,
        false => steady.end - 1..steady.end,
    };
    let headed = |from: &str, to: &str| {
        assert!(base[0].contains(from), "the header holds {from}");
        edited(&base, |lines| lines[0] = lines[0].replace(from, to))
    };
    let row = |at: usize, what: &str| format!("line {}: {what}", at + 1);
    let digest = workload().sha256().to_owned();
    let mut cases = vec![
        (
            headed("\"kind\":\"io2\"", "\"kind\":\"io9\""),
            "the header names another kind than the workload file".to_owned(),
        ),
        (
            headed(&digest, &"0".repeat(64)),
            "the header names another workload file's digest".to_owned(),
        ),
        (
            headed("\"seed\":1", "\"seed\":3"),
            "the seed is none of the workload file's seeds".to_owned(),
        ),
        (
            edited(&base, |lines| lines.swap(load.start, load.start + 1)),
            row(load.start, "is not the tape's load row"),
        ),
        (
            edited(&base, |lines| drop(lines.remove(load.end - 1))),
            "the load phase holds 63 rows, the tape's load section 64".to_owned(),
        ),
        (
            raised(&base, hit, 4),
            row(hit, "is not the tape's open row"),
        ),
        (raised(&base, hit, 0), row(hit, OFF_TIME)),
        (
            edited(&base, |lines| drop(lines.drain(last))),
            "the steady phase ends ahead of the open rows the tape gives it".to_owned(),
        ),
        (
            edited(&base, |lines| lines.swap(miss + 1, miss + 2)),
            row(miss + 2, UNANSWERED),
        ),
        (
            edited(&base, |lines| {
                let ended: u64 = member(&base[miss], 2).parse().expect("the miss's end");
                lines[miss + 1] = with(&base[miss + 1], 8, ended - 1);
            }),
            row(miss + 1, UNANSWERED),
        ),
        (
            edited(&base, |lines| lines.swap(turn, turn + 1)),
            row(turn, "is not the tape's saturation row"),
        ),
        (
            raised(&base, hit, 5),
            row(
                hit,
                "holds other bytes than the body size of its key's class",
            ),
        ),
        (
            edited(&base, |lines| {
                lines[load.start + 5] = with(&base[load.start + 5], 2, 100)
            }),
            "the load phase holds 5 requests in flight, above the workload file's concurrency of 4"
                .to_owned(),
        ),
        (
            edited(&base, |lines| {
                lines[saturation.end] = counted(&base[saturation.end], "end_us", |end| end - 1)
            }),
            "the saturation phase spans less than the workload file's saturation_s".to_owned(),
        ),
        (
            raised(&base, hit, 7),
            row(
                hit,
                "is a hit whose compared is not the metadata and body size of its class",
            ),
        ),
        (
            base[..base.len() - 1].to_vec(),
            "the file holds no closing line".to_owned(),
        ),
    ];
    for count in ["hits", "compared_bytes", "fills", "read_back"] {
        let closing = counted(&base[base.len() - 1], count, |count| count + 1);
        let lines = edited(&base, |lines| *lines.last_mut().expect("a line") = closing);
        cases.push((
            lines,
            "the closing line holds other counts than the rows give".to_owned(),
        ));
    }
    let desk = Desk::new();
    for (lines, reason) in cases {
        let ended = desk.lines(&lines, &[]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{reason}");
        assert!(ended.err[0].ends_with(&reason), "{reason}: {:?}", ended.err);
    }
}

/// Fails unless `judged` gives no line for the fixture with one steady GET intended a
/// microsecond behind its tape row's offset and every other point as the tape gives it.
fn off_time_prints_no_line(judged: fn(&Workload, &[u8]) -> Result<String, String>) {
    let base = driver();
    let moved = raised(&base, late_hit(&base), 0);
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
/// false, so the refusal [`OFF_TIME`] never stands while every other check of [`held`] does.
/// The planted judgment prints the seven lines for the moved row, and the assertion of
/// [`off_time_prints_no_line`] fails on them.
#[test]
#[should_panic(expected = "a row off its intended send printed lines: Ok(")]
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
