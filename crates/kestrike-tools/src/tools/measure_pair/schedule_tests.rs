//! The same-schedule property for the driver's form: each point the tape of the workload file
//! and the header's seed fix, changed alone in the fixture, refuses the file; with the
//! property's control.

use super::super::driven;
use super::super::fixtures::{
    self, Desk, SEED, WORKLOAD, admitted, counted, driver, driver_of, errored, member, number,
    rows, text, with, workload,
};
use super::super::rows::{ROWS, lines};
use super::super::run::{in_flight, in_flight_most};
use super::held;
use crate::heap;
use crate::measure::tape;
use crate::measure::workload::Workload;

/// The refusals of the steady phase's rows as the command prints them, a row's behind its line
/// number: a GET intended off its tape row's offset, a fill that answers no miss, a miss with no
/// fill, a GET first tried ahead of the steady GET before it, a phase short of its GET rows and
/// the first GET past them.
const OFF_TIME: &str = "is intended off its tape row's offset";
const UNANSWERED: &str = "is a fill that answers no miss directly ahead of it";
const UNFILLED: &str = "is a miss with no fill directly behind it";
const REVERSED: &str = "is a GET first tried ahead of the steady GET before it";
const PASSED_OVER: &str =
    "is a GET first tried behind the end of an earlier miss and ahead of its fill's first attempt";
const LEFT_OUT: &str = "is a GET due at the first attempt of an earlier row that started behind \
                        that attempt, and first tried behind that row's end or another steady \
                        row's end behind that row's start";
const TURNED: &str =
    "is a GET first tried behind two ends of earlier steady rows that differ, at which it was due";
const SHORT: &str = "the steady phase ends ahead of the open rows the tape gives it";
const OVER: &str = "is a GET behind the last open row the tape gives the steady phase";
const SPAN: &str = "the saturation phase spans less than the workload file's saturation_s";
const COUNTS: &str = "the closing line holds other counts than the rows give";
const SPARE: &str = "the workload file's restart_span_s is above its steady_s, so its tape would \
                     hold open rows that no steady phase reads";
const LATE: &str = "is started at or behind the phase's begin_us plus the workload file's \
                    saturation_s in microseconds";
const BACKWARD: &str = "is started ahead of the row before it";

/// `lines` with the rows `at` and `at + 1` holding each other's key, bytes and compared, their
/// stamps and the rest as they were: two requests of a closed loop in the other order.
fn exchanged(lines: &[String], at: usize) -> Vec<String> {
    let places = [4, 5, 7].into_iter();
    places.fold(lines.to_vec(), |mut turned, place| {
        turned[at] = with(&turned[at], place, member(&lines[at + 1], place));
        turned[at + 1] = with(&turned[at + 1], place, member(&lines[at], place));
        turned
    })
}

/// `lines` with the closed-loop row `at` intended, first tried and started `add` microseconds
/// later, its end as it was.
fn started_later(lines: &[String], at: usize, add: u64) -> Vec<String> {
    let later = [0, 1, 8].into_iter();
    later.fold(lines.to_vec(), |lines, place| {
        raised(&lines, at, place, add)
    })
}

/// The last load row of `lines`, at `last`, again, started and ended at that row's end, where
/// the phase closes and every other load row has ended, so the phase holds no more requests in
/// flight with it.
fn spare_fill(lines: &[String], last: usize) -> String {
    let closes = number(&lines[last], 2);
    let stamps = [0, 1, 2, 8].into_iter();
    stamps.fold(lines[last].clone(), |row, place| with(&row, place, closes))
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

/// The place of the first steady GET of `lines` with the outcome `mark` that ends more than a
/// microsecond behind the start of the GET `gap` rows behind it, so it can be first tried and
/// started behind that GET's first attempt or start and ahead of its own end. Behind a hit
/// the next GET stands one row on, and behind a miss two, past the miss's fill.
fn outlasting(lines: &[String], mark: &str, gap: usize) -> usize {
    let steady = rows(lines, "steady");
    let outlasts = |at: &usize| {
        let next = at + gap;
        lines[*at].contains(mark)
            && next < steady.end
            && lines[next].contains("\"get\"")
            && number(&lines[*at], 2) > number(&lines[next], 1) + 1
    };
    let found = steady.clone().find(outlasts);
    found.expect("a steady GET that ends behind the start of the next")
}

/// `lines` with the steady GET row `at` first tried and started at `stamp`, its intended send
/// and its end as they were.
fn tried_at(lines: &[String], at: usize, stamp: u64) -> Vec<String> {
    let row = with(&with(&lines[at], 8, stamp), 1, stamp);
    edited(lines, |lines| lines[at] = row)
}

/// `lines` with the steady row `at` first tried and started at `stamp`, its intended send as it
/// was and its end at `stamp` where it stood ahead of it.
fn offered_at(lines: &[String], at: usize, stamp: u64) -> Vec<String> {
    let lines = tried_at(lines, at, stamp);
    let end = number(&lines[at], 2).max(stamp);
    edited(&lines, |lines| lines[at] = with(&lines[at], 2, end))
}

/// The place, at or behind `from`, of the first steady miss of `lines` whose fill stands
/// directly ahead of a hit, with no row ahead of the miss that ends near the instants from
/// that hit's intended send to 300 microseconds behind it, as [`clear_ahead`] reads it.
fn miss_ahead_of_a_hit(lines: &[String], from: usize) -> usize {
    let steady = rows(lines, "steady");
    let stands = |at: &usize| {
        let hit = at + 2;
        lines[*at].contains("\"miss\"")
            && hit < steady.end
            && lines[hit].contains("\"hit\"")
            && clear_ahead(lines, *at, number(&lines[hit], 0))
    };
    let found = (from..steady.end).find(stands);
    found.expect("a steady miss whose fill stands ahead of a hit")
}

/// `lines` with the steady miss on the row `at` ended `read` microseconds behind its intended
/// send, its fill first tried and started `filled` microseconds behind that send, and the GET
/// on the row behind the fill first tried and started `tried` microseconds behind it. That
/// GET is due 2,500 microseconds behind the miss's intended send.
fn filled_late(lines: &[String], at: usize, [read, filled, tried]: [u64; 3]) -> Vec<String> {
    let sent = number(&lines[at], 0);
    assert_eq!(
        number(&lines[at + 2], 0),
        sent + 2_500,
        "the next GET's send"
    );
    let lines = edited(lines, |lines| lines[at] = with(&lines[at], 2, sent + read));
    let lines = offered_at(&lines, at + 1, sent + filled);
    offered_at(&lines, at + 2, sent + tried)
}

/// The place, at or behind `from`, of the first of two steady hits of `lines` on neighbouring
/// rows, with no row ahead of the two that ends near the instants from the second one's
/// intended send to 300 microseconds behind it, as [`clear_ahead`] reads it.
fn two_hits(lines: &[String], from: usize) -> usize {
    let steady = rows(lines, "steady");
    let neighbours = |at: &usize| {
        let hits = lines[*at..at + 2]
            .iter()
            .all(|line| line.contains("\"hit\""));
        hits && clear_ahead(lines, *at, number(&lines[at + 1], 0))
    };
    let found = (from..steady.end - 1).find(neighbours);
    found.expect("two steady hits on neighbouring rows")
}

/// `lines` with the steady row `at` first tried at `tried`, started at `started` and ended at
/// `ended`, and the GET on the row `at + 1` first tried and started at `next`.
fn retried(
    lines: &[String],
    at: usize,
    [tried, started, ended]: [u64; 3],
    next: u64,
) -> Vec<String> {
    let stamps = [(8, tried), (1, started), (2, ended)].into_iter();
    let row = stamps.fold(lines[at].clone(), |row, (place, stamp)| {
        with(&row, place, stamp)
    });
    offered_at(&edited(lines, |lines| lines[at] = row), at + 1, next)
}

/// Whether no steady row of `lines` ahead of the row `at` ends from a microsecond ahead of
/// `due` to 301 microseconds behind it: the rows from `at` on then hold the only ends near
/// the instants from `due` to 300 microseconds behind it.
fn clear_ahead(lines: &[String], at: usize, due: u64) -> bool {
    let ahead = lines[rows(lines, "steady").start..at].iter();
    let near = due - 1..=due + 301;
    ahead
        .map(|line| number(line, 2))
        .all(|end| !near.contains(&end))
}

/// The place, at or behind `from`, of the first of three steady hits of `lines` on
/// neighbouring rows, the third of which ends more than 300 microseconds behind its intended
/// send, so it can be first tried and started 300 microseconds behind that send, with no row
/// ahead of the three that ends near those instants, as [`clear_ahead`] reads it.
fn three_hits(lines: &[String], from: usize) -> usize {
    let steady = rows(lines, "steady");
    let neighbours = |at: &usize| {
        let hits = lines[*at..at + 3]
            .iter()
            .all(|line| line.contains("\"hit\""));
        let due = number(&lines[at + 2], 0);
        hits && number(&lines[at + 2], 2) > due + 300 && clear_ahead(lines, *at, due)
    };
    let found = (from..steady.end - 2).find(neighbours);
    found.expect("three steady hits on neighbouring rows")
}

/// `lines` with the steady rows `at` and `at + 1` ended at `first` and at `second`, and the
/// GET on the row `at + 2` first tried and started 300 microseconds behind its intended send:
/// the two rows ahead of that GET stand as the requests whose ends it is held to.
fn ended_ahead(lines: &[String], at: usize, first: u64, second: u64) -> Vec<String> {
    let lines = tried_at(lines, at + 2, number(&lines[at + 2], 0) + 300);
    edited(&lines, |lines| {
        lines[at] = with(&lines[at], 2, first);
        lines[at + 1] = with(&lines[at + 1], 2, second);
    })
}

/// `lines` with `add` added to the member `place` of the row `at`.
fn raised(lines: &[String], at: usize, place: usize, add: u64) -> Vec<String> {
    let mut lines = lines.to_vec();
    let value = number(&lines[at], place);
    lines[at] = with(&lines[at], place, value + add);
    lines
}

/// `lines` with `edit` applied.
fn edited(lines: &[String], edit: impl FnOnce(&mut Vec<String>)) -> Vec<String> {
    let mut lines = lines.to_vec();
    edit(&mut lines);
    lines
}

/// `headed` returns a copy of `lines` with `from` replaced by `to` in the header.
fn headed(lines: &[String], from: &str, to: &str) -> Vec<String> {
    assert!(lines[0].contains(from), "the header holds {from}");
    edited(lines, |lines| lines[0] = lines[0].replace(from, to))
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
/// one over; a steady miss's intended send and its key, each changed in its fill as well, so
/// the fill still answers its miss and the pair alone leaves the tape; a fill's key, its intended send and its first attempt
/// against that miss's end, a fill behind a GET that did not miss and a second fill behind one
/// miss; a miss
/// with no fill row behind it, ahead of another GET and as the phase's last row; a steady GET
/// first tried behind the first attempt of the GET on the row behind it; a steady GET first
/// tried behind the end of a miss on an earlier row and ahead of the first attempt of that
/// miss's fill; a steady GET that was due at the first attempt of the row ahead of it, which
/// started behind that attempt, first tried behind that row's end; a steady GET first
/// tried behind two ends of the rows ahead of it that differ and stand at or behind its
/// intended send; the order of
/// the saturation rows in the section's second pass; a row's bytes in each phase, in a steady
/// miss and in a steady fill; a row of each closed loop started ahead of the row before it, in a
/// file that holds no more requests in flight for it; the requests in flight in each closed
/// loop, also where the request that crowds it counts for no measure; the saturation phase's span
/// and a saturation row started at the phase's begin plus `saturation_s`, and one intended and
/// started behind that instant in a phase that closes later; a hit's
/// compared bytes in `steady` and in `saturation`; each count of the closing line, and a hit's
/// compared bytes whose sum with the others passes a `u64`, under the closing count that a
/// wrapped sum would give; and the
/// closing line itself. A closed loop is also refused for a request that starts and ends at one
/// stamp while `concurrency` others span that stamp, or while one fewer span it and one more
/// starts at it on the row ahead. The command prints no line for it and exits
/// 1 with the point's refusal, a row's with its line number.
/// Each steady-phase fill immediately follows a GET with outcome `miss` in the same phase, so
/// the command refuses a fill on the phase's first row at that row.
/// Each steady-phase miss requires its fill on the next row.
/// The command reports the refusal at the miss's row when the fill arrives one GET late.
#[test]
fn each_point_of_the_driver_s_schedule_refuses_the_file_that_differs_in_it() {
    let base = driver();
    let [load, steady, saturation] = ["load", "steady", "saturation"].map(|name| rows(&base, name));
    let hit = late_hit(&base);
    let miss = steady.clone().find(|at| base[*at].contains("\"miss\""));
    let (miss, fill) = (miss.expect("a miss"), miss.expect("a miss") + 1);
    let ended = number(&base[miss], 2);
    let second = saturation.start + load.len()..saturation.end - 1;
    let turn = second
        .clone()
        .find(|at| member(&base[*at], 4) != member(&base[at + 1], 4));
    let turn = turn.expect("two rows of two keys in the section's second pass");
    let unfilled = [("fills", -1), ("read_back", -1)];
    let compared = |at: usize| -> i64 { member(&base[at], 7).parse().expect("a hit's compared") };
    // The fixture's last steady row is a hit. The counts it holds in the closing line; and the
    // fixture with that row read as a miss, which then stands with no fill behind it as the
    // phase's last row, with the closing counts of the rows that stay.
    let last_get = steady.end - 1;
    assert!(base[last_get].contains("\"hit\""), "{}", base[last_get]);
    let ended_by = [("hits", -1), ("compared_bytes", -compared(last_get))];
    let missed = with(&with(&base[last_get], 6, "\"miss\""), 7, "null");
    let ends_missed = closed(edited(&base, |lines| lines[last_get] = missed), &ended_by);
    let extra = spare_fill(&base, load.end - 1);
    // A miss first tried behind its intended send, with its fill: the member `place` of both
    // rows raised by one, so the fill still answers its miss.
    let tried_late = |at: &usize| {
        base[*at].contains("\"miss\"") && member(&base[*at], 0) != member(&base[*at], 8)
    };
    let late_miss = steady.clone().find(tried_late);
    let late_miss = late_miss.expect("a miss tried late");
    let paired = |place: usize| {
        let lines = raised(&base, late_miss, place, 1);
        raised(&lines, late_miss + 1, place, 1)
    };
    let headed = |from: &str, to: &str| headed(&base, from, to);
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
    // A steady hit first tried and started a microsecond behind the first attempt of the GET
    // on the row behind it, ahead of its own end.
    let slow = outlasting(&base, "\"hit\"", 1);
    let reversed = tried_at(&base, slow, number(&base[slow + 1], 8) + 1);
    // Two hits ended 100 and 200 microseconds behind the intended send of the hit on the row
    // behind them, which is first tried and started 300 microseconds behind that send.
    let trio = three_hits(&base, steady.start);
    let due = number(&base[trio + 2], 0);
    let turned = ended_ahead(&base, trio, due + 100, due + 200);
    // A miss ended 1,000 microseconds behind its intended send, its fill first tried and
    // started 3,000 microseconds behind that send, and the hit on the row behind the fill,
    // due 2,500 microseconds behind it, first tried and started 2,700 behind it.
    let lone = miss_ahead_of_a_hit(&base, steady.start);
    let passed_over = filled_late(&base, lone, [1_000, 3_000, 2_700]);
    // A hit first tried a microsecond behind the intended send of the hit on the row behind
    // it, started a microsecond later and ended a microsecond behind its start, and that
    // second hit first tried and started a microsecond behind the first one's end.
    let pair = two_hits(&base, steady.start);
    let sent = number(&base[pair + 1], 0);
    let left_out = retried(&base, pair, [sent + 1, sent + 2, sent + 3], sent + 4);
    let spanned = number(&base[saturation.start + 5], 1);
    // The last saturation row intended and started a microsecond behind the phase's begin plus
    // `saturation_s`, in a phase that closes 10,000 microseconds later: the phase's end does
    // not stand at the instant the refusal reads.
    let closes = spanned - 12_500 + 1_000_000;
    let stamps = [
        (0, closes + 1),
        (1, closes + 1),
        (8, closes + 1),
        (2, closes + 5_000),
    ];
    let late_row = stamps
        .into_iter()
        .fold(base[saturation.end - 1].clone(), |row, (place, stamp)| {
            with(&row, place, stamp)
        });
    let late_start = edited(&base, |lines| {
        lines[saturation.end - 1] = late_row;
        lines[saturation.end] = counted(&base[saturation.end], "end_us", |end| end + 10_000);
    });
    // The fifth request in flight of each closed loop again, as a request that counts for no
    // measure: the load's as a refused fill, under the closing count of the fills that stay,
    // and the saturation's, in the table, as a GET that ended in an error.
    let crowding = load.start + 5;
    let refused_crowding = closed(
        edited(&raised(&base, crowding, 2, 10), |lines| {
            lines[crowding] = lines[crowding].replace("\"acked\"", "\"refused\"");
        }),
        &[("fills", -1)],
    );
    let mut cases = vec![
        (
            headed("\"kind\":\"io2-served\"", "\"kind\":\"io9\""),
            whole("the header names another kind than the workload file"),
        ),
        (
            headed(&digest, &"0".repeat(64)),
            whole(&format!(
                "the header names another workload file's digest: it names {}, and the workload \
                 file's is {}",
                "0".repeat(64),
                workload().sha256()
            )),
        ),
        (
            headed("\"seed\":1", "\"seed\":3"),
            whole("the seed is none of the workload file's seeds"),
        ),
        (headed("\"seed\":1", "\"seed\":2"), row(load.start, bytes)),
        (
            exchanged(&base, load.start),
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
        (paired(0), row(late_miss, OFF_TIME)),
        (paired(4), row(late_miss, "is not the tape's open row")),
        (
            closed(
                edited(&base, |lines| drop(lines.remove(last_get))),
                &ended_by,
            ),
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
            closed(edited(&base, |lines| drop(lines.remove(fill))), &unfilled),
            row(miss, UNFILLED),
        ),
        (ends_missed, row(last_get, UNFILLED)),
        (
            edited(&base, |lines| lines.swap(fill, fill + 1)),
            row(miss, UNFILLED),
        ),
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
            closed(
                edited(&base, |lines| {
                    lines.insert(steady.start, base[fill].clone())
                }),
                &[("fills", 1), ("read_back", 1)],
            ),
            row(steady.start, UNANSWERED),
        ),
        (reversed, row(slow + 1, REVERSED)),
        (passed_over, row(lone + 2, PASSED_OVER)),
        (left_out, row(pair + 1, LEFT_OUT)),
        (turned, row(trio + 2, TURNED)),
        (
            exchanged(&base, turn),
            row(turn, "is not the tape's saturation row"),
        ),
        (raised(&base, load.start, 5, 1), row(load.start, bytes)),
        (raised(&base, hit, 5, 1), row(hit, bytes)),
        (raised(&base, miss, 5, 1), row(miss, bytes)),
        (raised(&base, fill, 5, 1), row(fill, bytes)),
        (
            raised(&base, saturation.start + 70, 5, 1),
            row(saturation.start + 70, bytes),
        ),
        (raised(&base, load.start + 5, 2, 10), flown("load")),
        (refused_crowding, flown("load")),
        (
            errored(
                &raised(&base, saturation.start + 5, 2, 2_500),
                saturation.start + 5,
            ),
            flown("saturation"),
        ),
        (
            started_later(&base, load.start + 4, 11),
            row(load.start + 5, BACKWARD),
        ),
        (
            started_later(&base, saturation.start + 4, 2_501),
            row(saturation.start + 5, BACKWARD),
        ),
        (
            raised(&base, saturation.start + 5, 2, 2_500),
            flown("saturation"),
        ),
        (instant(&base, load.start + 6, 55), flown("load")),
        (
            instant(&base, saturation.start + 6, spanned + 100),
            flown("saturation"),
        ),
        (instant(&base, load.start + 7, 60), flown("load")),
        (
            instant(&base, saturation.start + 7, spanned + 2_500),
            flown("saturation"),
        ),
        (
            edited(&base, |lines| {
                lines[saturation.end] = counted(&base[saturation.end], "end_us", |end| end - 1)
            }),
            whole(SPAN),
        ),
        (
            instant(&base, saturation.end - 1, spanned - 12_500 + 1_000_000),
            row(saturation.end - 1, LATE),
        ),
        (late_start, row(saturation.end - 1, LATE)),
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
            closed(
                edited(&base, |lines| lines[hit] = with(&base[hit], 7, u64::MAX)),
                &[("compared_bytes", -compared(hit) - 1)],
            ),
            whole(COUNTS),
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
    // A row started behind the start of the row after it crowds no slot, so the refusal of a
    // loop that holds more requests in flight than the concurrency does not stand ahead of
    // the refusal of the starts. The check holds which of the two refusals comes first for
    // each of the two files, and not that the files otherwise pass.
    for at in [load.start + 4, saturation.start + 4] {
        let add = if at < load.end { 11 } else { 2_501 };
        let later = started_later(&base, at, add);
        let phase = if at < load.end { &load } else { &saturation };
        let flights = later[phase.clone()].iter();
        let flights = flights.map(|line| (number(line, 1), number(line, 2)));
        assert!(in_flight(flights) <= 4, "the later start crowds no slot");
    }
    for (lines, reason) in cases {
        let ended = desk.lines(&lines, &[]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{reason}");
        assert!(ended.err[0].ends_with(&reason), "{reason}: {:?}", ended.err);
        desk.unrecorded(&text(&lines), &ended);
    }
}

/// A request that starts and ends at one stamp holds a slot at that stamp beside the requests
/// that span it. One that starts where another ends takes that one's place, and requests of no
/// length at one stamp count as one, since their stamps leave open that they ran one behind
/// another. Beside a request that starts at its stamp, the order of admission decides: a
/// request of no length admitted behind it holds a second slot, and one admitted ahead of it
/// none.
/// A later-admitted row counts from its own start even when it starts first. A request of no
/// length admitted behind two starts at its stamp holds a slot beside both.
#[test]
fn a_request_of_no_length_holds_one_slot_at_its_stamp() {
    let most = |spans: &[(u64, u64)]| in_flight(spans.iter().copied());
    assert_eq!(most(&[]), 0);
    assert_eq!(most(&[(0, 50), (50, 100)]), 1);
    assert_eq!(most(&[(0, 100), (50, 50)]), 2);
    assert_eq!(most(&[(0, 50), (50, 50), (50, 100)]), 1);
    assert_eq!(most(&[(0, 100), (50, 50), (50, 50)]), 2);
    assert_eq!(most(&[(10, 10), (10, 10)]), 1);
    assert_eq!(most(&[(50, 100), (50, 50)]), 2);
    assert_eq!(most(&[(50, 50), (50, 100)]), 1);
    assert_eq!(most(&[(0, 50), (50, 100), (50, 50)]), 2);
    assert_eq!(most(&[(0, 100), (50, 100), (50, 50)]), 3);
    assert_eq!(most(&[(50, 100), (50, 120)]), 2);
    assert_eq!(most(&[(50, 100), (0, 50), (0, 100)]), 2);
    assert_eq!(most(&[(50, 50), (50, 100), (50, 50)]), 2);
    assert_eq!(most(&[(50, 100), (50, 120), (50, 50)]), 3);
}

/// The most requests that the stamps admit in flight count each request from its start
/// through its end, starts ahead of ends at one stamp. A request that starts at another's
/// end, two that start at one stamp and a request of no length at another's start or end
/// stand together, and two requests whose stamps do not meet do not. For the same rows the
/// count is at or above the least count that the stamps force.
#[test]
fn the_most_requests_in_flight_count_each_request_through_its_end() {
    let most = |spans: &[(u64, u64)]| in_flight_most(spans.iter().copied());
    let rows: [(&[(u64, u64)], u64); 8] = [
        (&[], 0),
        (&[(0, 50), (51, 100)], 1),
        (&[(0, 50), (50, 100)], 2),
        (&[(50, 100), (50, 120)], 2),
        (&[(50, 100), (50, 50)], 2),
        (&[(0, 50), (50, 50)], 2),
        (&[(10, 10), (10, 10)], 2),
        (&[(0, 50), (50, 50), (50, 100)], 3),
    ];
    for (spans, admitted) in rows {
        assert_eq!(most(spans), admitted, "{spans:?}");
        let least = in_flight(spans.iter().copied());
        assert!(least <= admitted, "{spans:?}");
    }
}

/// A point that reads no tape row is refused ahead of the tape's build, the judgment asking
/// the allocator for less than the bound of its row.
///
/// Three workload files whose tape would hold more than 800,000 rows, a text of more than
/// 16 MiB, refuse the fixture under their own digest: 1,048,576 keys by the count of the load
/// rows, 800,000 steady GETs by the count of the steady GETs, and a `restart_span_s` of 2,000
/// seconds by its place above `steady_s`, each for less than 1 KiB. A `restart_span_s` one
/// second above `steady_s` is refused the same way.
///
/// Against the fixture's own workload file, whose tape's text holds more than 64 KiB, the
/// fixture under a header of another kind, of another workload file's digest or of an
/// unlisted seed, with one steady GET over, a saturation phase a microsecond short, a
/// saturation row started at the phase's begin plus `saturation_s`, one more hit in
/// its closing line, a fill on the steady phase's first row, a steady fill left out, the last
/// steady row read as a miss with no fill
/// behind it, a fill of another key, a steady GET first tried ahead of the GET before it, a
/// steady GET first tried behind the end of an earlier miss and ahead of its fill's first
/// attempt, or a load row or a saturation row started ahead of the row before it is refused
/// for less than 1 KiB. Each of those points stands ahead of the load phase's sweep, which
/// asks more than that bound for the fixture's 64 load rows, two edges a row, as the case
/// measures: a judgment that ran a sweep ahead of one of them passes its bound. A fifth
/// request in
/// flight in the load phase is refused for less than 4 KiB, and with a fifth request in
/// flight in the saturation phase for less than 32 KiB, the two edges a row of the two
/// sweeps. A steady GET due at the first attempt of a row started behind that attempt and
/// first tried behind that row's end, or a steady GET first tried behind two ends of the rows
/// ahead of it that differ, is refused for less than 64 KiB: the ends that those two
/// judgments keep stand behind both sweeps, and the first keeps one end a steady row where a
/// row of the phase started behind its first attempt, as rows of the fixture do.
/// The command exits 1 with no line for each file.
///
/// The control is the fixture itself: every such point matches, the judgment builds the tape
/// and passes, and the same measurement reads at least the bytes of the tape's text. The
/// fixture is taken as well under a `restart_span_s` below `steady_s`.
#[test]
fn a_point_that_reads_no_tape_row_is_refused_ahead_of_the_tape() {
    let base = driver();
    let [load, steady, saturation] = ["load", "steady", "saturation"].map(|name| rows(&base, name));
    let wide = |from: &str, to: &str| {
        assert!(WORKLOAD.contains(from), "the workload holds {from}");
        WORKLOAD.replace(from, to)
    };
    let restart = |seconds: u64| {
        let span = format!("\"restart_span_s\": {seconds}");
        wide("\"restart_span_s\": 8", &span)
    };
    let keys = wide(
        "\"population_objects\": 64",
        "\"population_objects\": 1048576",
    );
    let rate = wide(
        "\"requests_per_second\": 400",
        "\"requests_per_second\": 100000",
    );
    let (far, near, under) = (restart(2000), restart(9), restart(4));
    let hit = late_hit(&base);
    let miss = steady.clone().find(|at| base[*at].contains("\"miss\""));
    let (miss, fill) = (miss.expect("a miss"), miss.expect("a miss") + 1);
    let compared: i64 = member(&base[hit], 7).parse().expect("a hit's compared");
    let over = closed(
        edited(&base, |lines| lines.insert(steady.end, base[hit].clone())),
        &[("hits", 1), ("compared_bytes", compared)],
    );
    let ended = saturation.end;
    let closes = number(&base[saturation.start], 1) + 1_000_000;
    let brief = edited(&base, |lines| {
        lines[ended] = counted(&base[ended], "end_us", |end| end - 1)
    });
    let unfilled = closed(
        edited(&base, |lines| drop(lines.remove(fill))),
        &[("fills", -1), ("read_back", -1)],
    );
    let leading = closed(
        edited(&base, |lines| {
            lines.insert(steady.start, base[fill].clone())
        }),
        &[("fills", 1), ("read_back", 1)],
    );
    let last = steady.end - 1;
    let lost: i64 = member(&base[last], 7).parse().expect("a hit's compared");
    let ending = with(&with(&base[last], 6, "\"miss\""), 7, "null");
    let ending = closed(
        edited(&base, |lines| lines[last] = ending),
        &[("hits", -1), ("compared_bytes", -lost)],
    );
    let row = |at: usize, what: &str| format!("line {}: {what}", at + 1);
    let slow = outlasting(&base, "\"hit\"", 1);
    let trio = three_hits(&base, steady.start);
    let due = number(&base[trio + 2], 0);
    let lone = miss_ahead_of_a_hit(&base, steady.start);
    let pair = two_hits(&base, steady.start);
    let sent = number(&base[pair + 1], 0);
    let flown = |phase: &str| {
        format!(
            "the {phase} phase holds 5 requests in flight, above the workload file's concurrency of 4"
        )
    };
    let loaded = "the load phase holds 64 rows, the tape's load section 1048576";
    let ahead: usize = 1 << 10;
    let flights = base[load.clone()].iter();
    let flights = flights.map(|line| (number(line, 1), number(line, 2)));
    let (_, swept) = heap::asked(|| in_flight(flights));
    assert!(
        swept > ahead,
        "premise: the load's sweep asks {swept} bytes, above the bound of each point ahead of it"
    );
    let cases = [
        (
            WORKLOAD,
            headed(&base, "\"kind\":\"io2-served\"", "\"kind\":\"io9\""),
            "the header names another kind than the workload file".to_owned(),
            ahead,
        ),
        (
            WORKLOAD,
            headed(&base, workload().sha256(), &"0".repeat(64)),
            format!(
                "the header names another workload file's digest: it names {}, and the workload \
                 file's is {}",
                "0".repeat(64),
                workload().sha256()
            ),
            ahead,
        ),
        (
            WORKLOAD,
            headed(&base, "\"seed\":1", "\"seed\":3"),
            "the seed is none of the workload file's seeds".to_owned(),
            ahead,
        ),
        (keys.as_str(), base.clone(), loaded.to_owned(), ahead),
        (rate.as_str(), base.clone(), SHORT.to_owned(), ahead),
        (far.as_str(), base.clone(), SPARE.to_owned(), ahead),
        (near.as_str(), base.clone(), SPARE.to_owned(), ahead),
        (WORKLOAD, over, row(steady.end, OVER), ahead),
        (WORKLOAD, brief, SPAN.to_owned(), ahead),
        (
            WORKLOAD,
            instant(&base, ended - 1, closes),
            row(ended - 1, LATE),
            ahead,
        ),
        (
            WORKLOAD,
            closed(base.clone(), &[("hits", 1)]),
            COUNTS.to_owned(),
            ahead,
        ),
        (WORKLOAD, leading, row(steady.start, UNANSWERED), ahead),
        (WORKLOAD, unfilled, row(miss, UNFILLED), ahead),
        (WORKLOAD, ending, row(last, UNFILLED), ahead),
        (
            WORKLOAD,
            raised(&base, fill, 4, 1),
            row(fill, UNANSWERED),
            ahead,
        ),
        (
            WORKLOAD,
            tried_at(&base, slow, number(&base[slow + 1], 8) + 1),
            row(slow + 1, REVERSED),
            ahead,
        ),
        (
            WORKLOAD,
            filled_late(&base, lone, [1_000, 3_000, 2_700]),
            row(lone + 2, PASSED_OVER),
            ahead,
        ),
        (
            WORKLOAD,
            started_later(&base, load.start + 4, 11),
            row(load.start + 5, BACKWARD),
            ahead,
        ),
        (
            WORKLOAD,
            started_later(&base, saturation.start + 4, 2_501),
            row(saturation.start + 5, BACKWARD),
            ahead,
        ),
        (
            WORKLOAD,
            raised(&base, load.start + 5, 2, 10),
            flown("load"),
            1 << 12,
        ),
        (
            WORKLOAD,
            raised(&base, saturation.start + 5, 2, 2_500),
            flown("saturation"),
            1 << 15,
        ),
        (
            WORKLOAD,
            retried(&base, pair, [sent + 1, sent + 2, sent + 3], sent + 4),
            row(pair + 1, LEFT_OUT),
            1 << 16,
        ),
        (
            WORKLOAD,
            ended_ahead(&base, trio, due + 100, due + 200),
            row(trio + 2, TURNED),
            1 << 16,
        ),
    ];
    let desk = Desk::new();
    let fixture = workload();
    let against = |file: &str, mut lines: Vec<String>| {
        desk.put("workload.json", file);
        let file = Workload::read(file.as_bytes()).expect("a workload");
        lines[0] = lines[0].replace(fixture.sha256(), file.sha256());
        let driven = driven::read(text(&lines).as_bytes()).expect("the file is in form 2");
        (file, driven, lines)
    };
    for (file, lines, refusal, limit) in cases {
        let (file, driven, lines) = against(file, lines);
        let (refused, bytes) = heap::asked(|| held(&file, &driven));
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

    let (own, driven, lines) = against(WORKLOAD, base.clone());
    let mut built = Vec::new();
    tape::write(&own, SEED, &mut built).expect("the tape is written");
    assert!(
        built.len() > 1 << 16,
        "the tape holds {} bytes",
        built.len()
    );
    let (passed, bytes) = heap::asked(|| held(&own, &driven));
    assert_eq!(passed, Ok(()));
    let tape = built.len();
    assert!(bytes >= tape, "{bytes} bytes asked for a tape of {tape}");
    let ended = desk.lines(&lines, &[]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    assert!(ended.out.starts_with("MEASURE "), "{}", ended.out);

    let (under, driven, lines) = against(&under, base);
    assert_eq!(held(&under, &driven), Ok(()));
    assert_eq!(desk.lines(&lines, &[]).code, 0);
}

/// The files the schedule takes beside the fixture, each with exit 0 and the lines of its rows:
/// the seven, or six beside the one note of the row its point leaves out, the fills' latency
/// row for a steady GET with no acknowledged fill and `hit-throughput` for a saturation miss,
/// one request of its record size's. Each file's printed targets and its notes are compared
/// as whole lists, so a line or a note over fails the case. The files: the file
/// made for the workload's second seed, held through every phase; a steady GET that was
/// refused where the fixture's missed, with no fill behind it; a miss whose fill ended in an
/// error; a saturation GET that missed, which gets no fill; a saturation GET started a
/// microsecond ahead of
/// the phase's begin plus `saturation_s` and ended behind it, in a phase that closes later;
/// and, in each closed loop, a request of no length on
/// the row ahead of a request that starts at its stamp while three others span it, which holds
/// four in flight and would hold five if the later row's start were counted beside it.
///
/// The count in flight reads each row from its start. The reader takes no row of a closed
/// phase intended ahead of its start, so the schedule is given the fixture's rows as read with
/// two intended sends moved behind the reader: a load row intended 30 microseconds ahead of
/// its start and a saturation row 5,000 ahead of its own, each of which would hold a fifth
/// request in flight from its intended send and holds four from its start.
#[test]
fn the_schedule_takes_each_file_the_form_allows() {
    let base = driver();
    let [load, steady, saturation] = ["load", "steady", "saturation"].map(|name| rows(&base, name));
    let miss = steady.clone().find(|at| base[*at].contains("\"miss\""));
    let (miss, fill) = (miss.expect("a miss"), miss.expect("a miss") + 1);
    let unfilled = [("fills", -1), ("read_back", -1)];
    let refused = edited(&base, |lines| {
        lines[miss] = with(&base[miss], 6, "\"refused\"");
        lines.remove(fill);
    });
    let failed = edited(&base, |lines| {
        lines[fill] = with(&base[fill], 6, "\"error\"")
    });
    let lost = saturation.start + 70;
    let compared: i64 = member(&base[lost], 7).parse().expect("a hit's compared");
    let missed = with(&with(&base[lost], 6, "\"miss\""), 7, "null");
    let missed = edited(&base, |lines| lines[lost] = missed);
    let (last, closing) = (saturation.end - 1, saturation.end);
    let closes = number(&base[saturation.start], 1) + 1_000_000;
    let stamps = [
        (0, closes - 1),
        (1, closes - 1),
        (8, closes - 1),
        (2, closes + 5_000),
    ];
    let lasting = stamps
        .into_iter()
        .fold(base[last].clone(), |row, (place, stamp)| {
            with(&row, place, stamp)
        });
    let lasting = admitted(&edited(&base, |lines| {
        lines[last] = lasting;
        lines[closing] = counted(&base[closing], "end_us", |end| end + 10_000);
    }));
    // In the phase that starts at `first`, the fifth row ends later, so three requests span
    // the start of the ninth, and the eighth starts and ends at that stamp.
    let ahead = |first: usize, longer: u64| {
        let stamp = |at: usize, place: usize| number(&base[at], place);
        let held = with(&base[first + 4], 2, stamp(first + 4, 2) + longer);
        let lines = edited(&base, |lines| lines[first + 4] = held);
        admitted(&instant(&lines, first + 7, stamp(first + 8, 1)))
    };
    let desk = Desk::new();
    let (fills, hit_rate) = (ROWS[4], ROWS[5]);
    let absent = steady.clone().filter(|at| base[*at].contains("\"miss\""));
    let unfilled_note = format!(
        "1 of the {} requests the row expects ended with another outcome, above one in a \
         thousand",
        absent.count()
    );
    let mut sizes = workload().object_bytes().to_vec();
    sizes.sort_unstable();
    let by_size = sizes.iter().map(|size| {
        let sized = |at: &usize| number(&base[*at], 5) == *size;
        let (started, others) = (saturation.clone().filter(sized).count(), sized(&lost));
        format!("{size}: {} of {started}", u8::from(others))
    });
    let missed_note = format!(
        "of the requests the phase saturation started, by record size, {} ended with another \
         outcome, above one in a thousand of a record size or with none started of a record \
         size of positive weight",
        by_size.collect::<Vec<_>>().join(", ")
    );
    for (lines, left, what) in [
        (driver_of(2), None, "the second seed's file"),
        (
            admitted(&closed(refused, &unfilled)),
            Some((fills, &unfilled_note)),
            "a refused GET with no fill",
        ),
        (
            admitted(&closed(failed, &unfilled)),
            Some((fills, &unfilled_note)),
            "a fill that ended in an error",
        ),
        (
            closed(missed, &[("hits", -1), ("compared_bytes", -compared)]),
            Some((hit_rate, &missed_note)),
            "a saturation miss with no fill",
        ),
        (
            lasting,
            None,
            "a saturation GET started ahead of the deadline and ended behind it",
        ),
        (
            ahead(load.start, 10),
            None,
            "a load row of no length on the row ahead of a start at its stamp",
        ),
        (
            ahead(saturation.start, 2_500),
            None,
            "a saturation row of no length on the row ahead of a start at its stamp",
        ),
    ] {
        let ended = desk.lines(&lines, &[]);
        assert_eq!(ended.code, 0, "{what}: {:?}", ended.err);
        let target = |line| {
            let row = str::strip_prefix(line, "MEASURE {\"target\": \"io2-served.");
            let row = row.and_then(|row| row.split_once('"'));
            row.map_or(line, |(row, _)| row)
        };
        let printed: Vec<&str> = ended.out.lines().map(target).collect();
        let expected: Vec<&str> = ROWS
            .iter()
            .copied()
            .filter(|row| left.is_none_or(|(left, _)| left != *row))
            .collect();
        assert_eq!(printed, expected, "{what}: {:?}", ended.err);
        let counts = |line: &&String| line.contains("\"hit\"") || line.contains("\"acked\"");
        let samples = lines.iter().filter(|line| line.starts_with('['));
        let uncounted = samples.filter(|line| !counts(line)).count();
        let summed = format!(
            "measure-pair: {uncounted} samples are neither a hit nor an acknowledged fill and \
             count for no measure: "
        );
        let by_name = fixtures::uncounted(&lines);
        assert!(by_name.starts_with(&summed), "{what}: {by_name}");
        let mut notes = vec![by_name];
        notes.extend(left.map(|(row, note)| format!("measure-pair: {row}: {note}")));
        assert_eq!(fixtures::noted(&ended), notes, "{what}");
    }
    let mut moved = driven::read(text(&base).as_bytes()).expect("the fixture reads");
    let [loaded, _, saturated] = &mut moved.spans[..] else {
        panic!("the fixture opens three phases");
    };
    assert_eq!(loaded.entries[7].start_us, 70, "the row starts at 70");
    loaded.entries[7].intended_us = 40;
    saturated.entries[7].intended_us -= 5_000;
    assert_eq!(held(&workload(), &moved), Ok(()));
}

/// The refusals stand in the order the judgment states: a file that differs in a point and in
/// every point behind it is refused by that point. The points, each with every later one
/// planted as well: a seed the workload file does not list; a load row over; a steady GET
/// over; a saturation phase a microsecond short; one more hit in the closing line; a fill of
/// another key; a steady GET first tried ahead of the GET before it; a steady GET first tried
/// behind the end of an earlier miss and ahead of its fill's first attempt; a load row
/// started ahead of the row before it; a fifth request
/// in flight in the load phase; a steady GET due
/// at the first attempt of a row started behind that attempt and first tried behind that
/// row's end; a steady GET first tried behind two ends of the rows ahead of it that
/// differ; and a steady GET of another key
/// than its tape row. A workload file whose `restart_span_s` is above its `steady_s` is
/// refused ahead of the count of the load rows and behind the header's own points: under
/// such a workload file a header of another kind, of another workload file's digest or of an
/// unlisted seed is refused by that point of the header.
#[test]
fn a_file_that_differs_in_several_points_is_refused_by_the_first() {
    let base = driver();
    let [load, steady, saturation] = ["load", "steady", "saturation"].map(|name| rows(&base, name));
    let hit = late_hit(&base);
    let miss = steady.clone().find(|at| base[*at].contains("\"miss\""));
    let fill = miss.expect("a miss") + 1;
    let number = |at: usize, place: usize| fixtures::number(&base[at], place);
    let slow = outlasting(&base, "\"hit\"", 1);
    // Three hits behind the rows the other points change.
    let trio = three_hits(&base, hit.max(slow + 1) + 1);
    let due = number(trio + 2, 0);
    let lone = miss_ahead_of_a_hit(&base, trio + 3);
    let pair = two_hits(&base, lone + 3);
    let sent = number(pair + 1, 0);
    let surplus: i64 = member(&base[hit], 7).parse().expect("a hit's compared");
    let planted = |from: usize| {
        let mut lines = base.clone();
        let last = lines.len() - 1;
        if from <= 4 {
            lines[last] = counted(&base[last], "hits", |hits| hits + 1);
        }
        if from <= 3 {
            lines[saturation.end] = counted(&base[saturation.end], "end_us", |end| end - 1);
        }
        if from <= 2 {
            lines.insert(steady.end, base[hit].clone());
            lines = closed(lines, &[("hits", 1), ("compared_bytes", surplus)]);
        }
        lines[hit] = with(&base[hit], 4, number(hit, 4) + 1);
        if from <= 5 {
            lines[fill] = with(&base[fill], 4, number(fill, 4) + 1);
        }
        if from <= 6 {
            lines = tried_at(&lines, slow, number(slow + 1, 8) + 1);
        }
        if from <= 7 {
            lines = filled_late(&lines, lone, [1_000, 3_000, 2_700]);
        }
        if from <= 10 {
            lines = retried(&lines, pair, [sent + 1, sent + 2, sent + 3], sent + 4);
        }
        if from <= 11 {
            lines = ended_ahead(&lines, trio, due + 100, due + 200);
        }
        if from <= 1 {
            lines.insert(load.end, spare_fill(&base, load.end - 1));
            lines = closed(lines, &[("fills", 1)]);
        }
        if from <= 8 {
            lines = started_later(&lines, load.start + 4, 11);
        }
        if from <= 9 {
            let crowding = load.start + 5;
            lines[crowding] = with(&base[crowding], 2, number(crowding, 2) + 10);
        }
        if from == 0 {
            lines[0] = lines[0].replace("\"seed\":1", "\"seed\":3");
        }
        lines
    };
    for from in 0..=4 {
        let lines = planted(from);
        let hits = lines.iter().filter(|line| line.contains("\"hit\""));
        let hits = hits.count() as u64;
        let closing = &lines[lines.len() - 1];
        assert_eq!(
            *closing,
            counted(closing, "hits", |_| hits + 1),
            "premise: the closing line of file {from} holds one hit more than its rows"
        );
    }
    let row = |at: usize, what: &str| format!("line {}: {what}", at + 1);
    let order = [
        "the seed is none of the workload file's seeds".to_owned(),
        "the load phase holds 65 rows, the tape's load section 64".to_owned(),
        row(steady.end, OVER),
        SPAN.to_owned(),
        COUNTS.to_owned(),
        row(fill, UNANSWERED),
        row(slow + 1, REVERSED),
        row(lone + 2, PASSED_OVER),
        row(load.start + 5, BACKWARD),
        "the load phase holds 5 requests in flight, above the workload file's concurrency of 4"
            .to_owned(),
        row(pair + 1, LEFT_OUT),
        row(trio + 2, TURNED),
        row(hit, "is not the tape's open row"),
    ];
    let desk = Desk::new();
    for (from, refusal) in order.iter().enumerate() {
        let ended = desk.lines(&planted(from), &[]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{refusal}");
        assert!(
            ended.err[0].ends_with(refusal),
            "{refusal}: {:?}",
            ended.err
        );
    }

    let spare = WORKLOAD.replace("\"restart_span_s\": 8", "\"restart_span_s\": 9");
    desk.put("workload.json", &spare);
    let spare = Workload::read(spare.as_bytes()).expect("a workload");
    let mut lines = planted(1);
    lines[0] = lines[0].replace(workload().sha256(), spare.sha256());
    let ended = desk.lines(&lines, &[]);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""));
    assert!(ended.err[0].ends_with(SPARE), "{:?}", ended.err);
    let digests = format!(
        "the header names another workload file's digest: it names {}, and the workload file's \
         is {}",
        workload().sha256(),
        spare.sha256()
    );
    for (lines, refusal) in [
        (
            headed(&lines, "\"kind\":\"io2-served\"", "\"kind\":\"io9\""),
            "the header names another kind than the workload file",
        ),
        (planted(1), digests.as_str()),
        (
            headed(&lines, "\"seed\":1", "\"seed\":3"),
            "the seed is none of the workload file's seeds",
        ),
    ] {
        let ended = desk.lines(&lines, &[]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{refusal}");
        assert!(
            ended.err[0].ends_with(refusal),
            "{refusal}: {:?}",
            ended.err
        );
    }
}

/// The driver's open loop offers the steady GETs whose time has come in the tape's order and
/// keeps each call's first offer, so the first attempts of the steady GET rows never run
/// backwards. Four files are refused at the line of the later GET, with no line; with
/// `--record` each ending is the same and no entry stands at the record's path. In the first a
/// hit is first tried and started a microsecond behind the first attempt of the GET on the
/// row behind it, ahead of its own end. In the second a miss is, and the GET stands two rows
/// behind it, past the miss's fill: the rule keeps the first attempt of the GET before a fill
/// and reads none of the fill's. The third is the first with that GET ended in an error: the
/// loop offers a GET in the tape's order whatever its outcome, and a rule that keeps the order
/// over the hits and the misses alone passes over that GET and takes the file. The fourth is
/// the first with the later GET started behind the earlier one's start: the starts of the two
/// rows rise where their first attempts fall, and a rule that reads the starts takes the file.
///
/// The controls are taken with the fixture's own seven lines, since no latency reads a first
/// attempt or a start: the hit first tried and started at the first attempt of the GET behind
/// it, two offers of one stamp; the fixture itself, in which a fill is first tried behind the
/// first attempt of the GET on the row behind it; and the hit started a microsecond behind
/// the start of the GET behind it with its first attempt as it was, a later GET that the
/// client admitted first.
#[test]
fn a_steady_get_first_tried_ahead_of_the_get_before_it_refuses_the_file() {
    let base = driver();
    let stamp = |at: usize, place: usize| number(&base[at], place);
    let (hit, miss) = (
        outlasting(&base, "\"hit\"", 1),
        outlasting(&base, "\"miss\"", 2),
    );
    assert!(base[miss + 1].contains("\"fill\""), "{}", base[miss + 1]);
    let row = |at: usize| format!("line {}: {REVERSED}", at + 1);
    let desk = Desk::new();
    let late = tried_at(&base, hit, stamp(hit + 1, 8) + 1);
    let later_start = with(&base[hit + 1], 1, stamp(hit + 1, 8) + 2);
    let rising = edited(&late, |lines| lines[hit + 1] = later_start);
    for (lines, refusal) in [
        (late.clone(), row(hit + 1)),
        (tried_at(&base, miss, stamp(miss + 2, 8) + 1), row(miss + 2)),
        (errored(&late, hit), row(hit + 1)),
        (rising, row(hit + 1)),
    ] {
        let ended = desk.lines(&lines, &[]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{refusal}");
        assert!(
            ended.err[0].ends_with(&refusal),
            "{refusal}: {:?}",
            ended.err
        );
        desk.unrecorded(&text(&lines), &ended);
    }

    let steady = rows(&base, "steady");
    let behind = |at: &usize| base[*at].contains("\"fill\"") && stamp(*at, 8) > stamp(at + 1, 8);
    let fill = steady.clone().find(behind);
    let fill = fill.expect("a fill first tried behind the first attempt of the next GET");
    assert!(base[fill + 1].contains("\"get\""), "{}", base[fill + 1]);
    let admitted_first = with(&base[hit], 1, stamp(hit + 1, 1) + 1);
    let plain = desk.lines(&base, &[]);
    assert_eq!(plain.code, 0, "{:?}", plain.err);
    for (lines, what) in [
        (
            admitted(&tried_at(&base, hit, stamp(hit + 1, 8))),
            "two GETs first tried at one stamp",
        ),
        (
            admitted(&edited(&base, |lines| lines[hit] = admitted_first)),
            "a GET started behind the start of the GET behind it",
        ),
    ] {
        assert_eq!(desk.lines(&lines, &[]), plain, "{what}");
    }
}

/// The turn of the driver's open loop that reads a miss queues its fill ahead of every later
/// GET in the tape's order, and each turn behind it offers the waiting calls in that order.
/// So a GET on a row behind a fill is first tried at or ahead of the end of the fill's miss
/// or at or behind the fill's first attempt, and a file with such a GET first tried between
/// the two is refused at that GET's line, with no line of `MEASURE`; with `--record` the
/// ending is the same and no entry stands at the record's path.
///
/// Two files are refused. In the first a miss ends 1,000 microseconds behind its intended
/// send, its fill is first tried and started 3,000 microseconds behind that send, and the hit
/// on the row behind the fill, due 2,500 microseconds behind it, is first tried and started
/// 2,700 behind it. In the second the fill of a miss that ends behind the first attempt of
/// the GET behind it is first tried and started a microsecond behind the first attempt of
/// the first later GET that is tried behind the miss's end: the search passes the GETs
/// between the two, which are first tried ahead of the miss's end.
///
/// The controls are taken: the hit first tried and started at the miss's end, 2,700
/// microseconds behind the miss's intended send; the fill first tried and started where the
/// hit is, two offers of one reading; the hit first tried ahead of the miss's end and started
/// behind the fill's first attempt and ahead of the fill's start, a `busy` answer to each;
/// and, in the second file, the fill first tried and started at the later GET's first
/// attempt.
#[test]
fn a_steady_get_first_tried_between_a_miss_s_end_and_its_fill_refuses_the_file() {
    let base = driver();
    let steady = rows(&base, "steady");
    let stamp = |at: usize, place: usize| number(&base[at], place);
    let lone = miss_ahead_of_a_hit(&base, steady.start);
    // A miss that ends at or behind the first attempt of the GET behind its fill, and the
    // first GET behind that fill that is first tried behind the miss's end.
    let outlasts = |at: &usize| {
        let next = at + 2;
        base[*at].contains("\"miss\"")
            && next < steady.end
            && base[next].contains("\"get\"")
            && stamp(*at, 2) >= stamp(next, 8)
    };
    let long = steady.clone().find(outlasts).expect("a long miss");
    let behind = |at: &usize| base[*at].contains("\"get\"") && stamp(*at, 8) > stamp(long, 2);
    let later = (long + 3..steady.end).find(behind);
    let later = later.expect("a GET first tried behind the long miss's end");
    let row = |at: usize| format!("line {}: {PASSED_OVER}", at + 1);
    let desk = Desk::new();
    for (lines, refusal) in [
        (
            filled_late(&base, lone, [1_000, 3_000, 2_700]),
            row(lone + 2),
        ),
        (offered_at(&base, long + 1, stamp(later, 8) + 1), row(later)),
    ] {
        let ended = desk.lines(&lines, &[]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{refusal}");
        assert!(
            ended.err[0].ends_with(&refusal),
            "{refusal}: {:?}",
            ended.err
        );
        desk.unrecorded(&text(&lines), &ended);
    }

    // The miss ends 2,600 microseconds behind its intended send, its fill is first tried 50
    // microseconds later and started 3,000 behind that send, and the hit keeps its first
    // attempt, ahead of the miss's end, and starts 2,700 behind that send.
    let sent = stamp(lone, 0);
    let busy = edited(&base, |lines| {
        lines[lone] = with(&base[lone], 2, sent + 2_600);
        let fill = with(&with(&base[lone + 1], 8, sent + 2_650), 1, sent + 3_000);
        lines[lone + 1] = with(&fill, 2, stamp(lone + 1, 2).max(sent + 3_000));
        let hit = with(&base[lone + 2], 1, sent + 2_700);
        lines[lone + 2] = with(&hit, 2, stamp(lone + 2, 2).max(sent + 2_700));
    });
    assert!(stamp(lone + 2, 8) < sent + 2_600, "the hit is first tried");
    for (lines, what) in [
        (
            filled_late(&base, lone, [2_700, 3_000, 2_700]),
            "a GET first tried at the miss's end",
        ),
        (
            filled_late(&base, lone, [1_000, 2_700, 2_700]),
            "a GET first tried at the fill's first attempt",
        ),
        (busy, "a GET started ahead of the fill's start"),
        (
            offered_at(&base, long + 1, stamp(later, 8)),
            "a fill first tried at the later GET's first attempt",
        ),
    ] {
        let ended = desk.lines(&admitted(&lines), &[]);
        assert_eq!(ended.code, 0, "{what} is taken: {:?}", ended.err);
    }
}

/// A steady row started behind its first attempt was answered `busy` and admitted in a later
/// turn of the driver's open loop, and that turn offers every GET whose time has come ahead
/// of its client turn, behind which the row ends. So a GET that was due at such a row's
/// first attempt is first tried at or ahead of the row's end, and a file with that GET first
/// tried behind the end is refused at the GET's line, with no line of `MEASURE`; with
/// `--record` the ending is the same and no entry stands at the record's path.
///
/// Two files are refused. In the first, of two hits on neighbouring rows, the earlier is
/// first tried a microsecond behind the later one's intended send, started a microsecond
/// behind that and ended a microsecond behind its start, and the later is first tried and
/// started a microsecond behind that end. In the second the earlier row is the fill of a
/// miss that ended ahead of the later hit's intended send, with the same four stamps.
///
/// The controls are taken: the later hit first tried and started at the earlier one's end;
/// the earlier hit started at its first attempt, an admission that proves no later turn; the
/// earlier hit first tried a microsecond ahead of the later one's intended send, where the
/// later was not due; the fill started at its first attempt; and the fixture itself, in
/// which rows start a microsecond behind their first attempt.
#[test]
fn a_steady_get_tried_behind_the_end_of_a_retried_row_it_was_due_at_refuses_the_file() {
    let base = driver();
    let steady = rows(&base, "steady");
    let stamp = |at: usize, place: usize| number(&base[at], place);
    let pair = two_hits(&base, steady.start);
    let sent = stamp(pair + 1, 0);
    // A miss that ends ahead of the intended send of the hit behind its fill, with no row
    // ahead of it that ends near that send: the fill's end is then the one end near it.
    let quick = |at: &usize| {
        let hit = at + 2;
        base[*at].contains("\"miss\"")
            && hit < steady.end
            && base[hit].contains("\"hit\"")
            && stamp(*at, 2) < stamp(hit, 0)
            && clear_ahead(&base, *at, stamp(hit, 0))
    };
    let fill = steady.clone().find(quick).expect("a quick miss") + 1;
    let due = stamp(fill + 1, 0);
    let row = |at: usize| format!("line {}: {LEFT_OUT}", at + 1);
    let desk = Desk::new();
    for (lines, refusal) in [
        (
            retried(&base, pair, [sent + 1, sent + 2, sent + 3], sent + 4),
            row(pair + 1),
        ),
        (
            retried(&base, fill, [due + 1, due + 2, due + 3], due + 4),
            row(fill + 1),
        ),
    ] {
        let ended = desk.lines(&lines, &[]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{refusal}");
        assert!(
            ended.err[0].ends_with(&refusal),
            "{refusal}: {:?}",
            ended.err
        );
        desk.unrecorded(&text(&lines), &ended);
    }

    let waits = |at: usize| stamp(at, 1) == stamp(at, 8) + 1;
    assert!(
        steady.clone().any(waits),
        "a row started behind its attempt"
    );
    for (lines, what) in [
        (
            retried(&base, pair, [sent + 1, sent + 2, sent + 3], sent + 3),
            "a GET first tried at the retried row's end",
        ),
        (
            retried(&base, pair, [sent + 1, sent + 1, sent + 3], sent + 4),
            "a row started at its first attempt",
        ),
        (
            retried(&base, pair, [sent - 1, sent + 2, sent + 3], sent + 4),
            "a GET that was not due at the row's first attempt",
        ),
        (
            retried(&base, fill, [due + 1, due + 1, due + 3], due + 4),
            "a fill started at its first attempt",
        ),
        (base.clone(), "the fixture"),
    ] {
        let ended = desk.lines(&admitted(&lines), &[]);
        assert_eq!(ended.code, 0, "{what} is taken: {:?}", ended.err);
    }
}

/// The start of a steady row is the reading of its admission, and every end of the phase is
/// read behind a client turn. So an end that stands behind the start of a row started behind
/// its first attempt is the end of the turn that admitted the row or of a later one, and that
/// turn offered every GET whose time had come: a GET that was due at such a row's first
/// attempt and is first tried behind another steady row's end that stands behind the row's
/// start is refused at the GET's line, also where it is first tried ahead of the row's own
/// end, with no line of `MEASURE`; with `--record` the ending is the same and no entry
/// stands at the record's path.
///
/// The refused file holds three hits on neighbouring rows. The second is first tried a
/// microsecond behind the third one's intended send, started a microsecond behind that and
/// ended 300 microseconds behind that send. The first ends 100 microseconds behind that send,
/// behind the second one's start, and the third is first tried and started 200 microseconds
/// behind it, behind the first one's end and ahead of the second one's.
///
/// The controls are taken: the first hit ended at the third one's first attempt; the first
/// hit ended at the second one's start, an end that stands at the admission and not behind
/// it; the second hit started at its first attempt, an admission that proves no later turn;
/// the second hit first tried a microsecond ahead of the third one's intended send, where
/// the third was not due; and the fixture itself.
#[test]
fn a_steady_get_tried_behind_an_end_behind_the_start_of_a_retried_row_refuses_the_file() {
    let base = driver();
    let steady = rows(&base, "steady");
    let trio = three_hits(&base, steady.start);
    let due = number(&base[trio + 2], 0);
    // The first hit ended at `first`, the second first tried at `tried`, started at `started`
    // and ended 300 microseconds behind the third one's intended send, and the third first
    // tried and started 200 microseconds behind that send.
    let file = |first: u64, [tried, started]: [u64; 2]| {
        let lines = retried(&base, trio + 1, [tried, started, due + 300], due + 200);
        edited(&lines, |lines| lines[trio] = with(&lines[trio], 2, first))
    };
    let desk = Desk::new();
    let lines = file(due + 100, [due + 1, due + 2]);
    let refusal = format!("line {}: {LEFT_OUT}", trio + 3);
    let ended = desk.lines(&lines, &[]);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{refusal}");
    assert!(ended.err[0].ends_with(&refusal), "{:?}", ended.err);
    desk.unrecorded(&text(&lines), &ended);

    for (lines, what) in [
        (
            file(due + 200, [due + 1, due + 2]),
            "an end at the GET's first attempt",
        ),
        (
            file(due + 2, [due + 1, due + 2]),
            "an end at the retried row's start",
        ),
        (
            file(due + 100, [due + 1, due + 1]),
            "a row started at its first attempt",
        ),
        (
            file(due + 100, [due - 1, due + 2]),
            "a GET that was not due at the row's first attempt",
        ),
        (base.clone(), "the fixture"),
    ] {
        let ended = desk.lines(&admitted(&lines), &[]);
        assert_eq!(ended.code, 0, "{what} is taken: {:?}", ended.err);
    }
}

/// Each turn of the driver's open loop offers every call whose time has come, runs one client
/// turn and gives every request that turn decided one end. So two ends that differ are the
/// ends of two turns, and the later turn stands behind the first offer of every GET that was
/// due at the earlier end: a steady GET first tried behind two ends of the rows ahead of it
/// that differ and stand at or behind its intended send is refused at its line, with no line
/// of `MEASURE`; with `--record` the ending is the same and no entry stands at the record's
/// path.
///
/// Four files are refused. In three the third of three hits on neighbouring rows is first
/// tried and started 300 microseconds behind its intended send: the two hits ahead of it
/// ended 100 and 200 microseconds behind that send; at that send and 299 microseconds behind
/// it, the two ends of the instants at which the GET was due and not tried; and 100 and 200
/// microseconds behind it with the first of them ended in an error, which holds no further
/// turn in a driver's loop. In the fourth the two ends are those of a miss and of its fill,
/// ahead of the GET on the row behind the fill.
///
/// The controls are taken: one end among those instants and one behind them; both hits ended
/// at one instant, as one turn decides them; an end at the GET's first attempt; and an end a
/// microsecond ahead of its intended send.
#[test]
fn a_steady_get_first_tried_behind_two_ends_that_differ_refuses_the_file() {
    let base = driver();
    let steady = rows(&base, "steady");
    let trio = three_hits(&base, steady.start);
    let due = number(&base[trio + 2], 0);
    let row = |at: usize| format!("line {}: {TURNED}", at + 1);
    // A miss whose fill stands ahead of a GET that ends more than 300 microseconds behind
    // its intended send: the miss ends 100 microseconds behind that send, where its fill is
    // first tried and started, and the fill 200 microseconds behind it.
    let missed = |at: &usize| {
        let next = at + 2;
        base[*at].contains("\"miss\"")
            && next < steady.end
            && base[next].contains("\"get\"")
            && number(&base[next], 2) > number(&base[next], 0) + 300
            && clear_ahead(&base, *at, number(&base[next], 0))
    };
    let miss = steady.clone().find(missed).expect("a miss ahead of a GET");
    let sent = number(&base[miss + 2], 0);
    let filled = ended_ahead(&base, miss, sent + 100, sent + 200);
    let filled = tried_at(&filled, miss + 1, sent + 100);
    let desk = Desk::new();
    for (lines, refusal) in [
        (
            ended_ahead(&base, trio, due + 100, due + 200),
            row(trio + 2),
        ),
        (ended_ahead(&base, trio, due, due + 299), row(trio + 2)),
        (
            errored(&ended_ahead(&base, trio, due + 100, due + 200), trio),
            row(trio + 2),
        ),
        (filled, row(miss + 2)),
    ] {
        let ended = desk.lines(&lines, &[]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{refusal}");
        assert!(
            ended.err[0].ends_with(&refusal),
            "{refusal}: {:?}",
            ended.err
        );
        desk.unrecorded(&text(&lines), &ended);
    }

    for (first, second, what) in [
        (due + 100, due + 301, "one end behind the first attempt"),
        (due + 100, due + 100, "two hits that one turn ended"),
        (due + 100, due + 300, "an end at the first attempt"),
        (due - 1, due + 200, "an end ahead of the intended send"),
    ] {
        let lines = admitted(&ended_ahead(&base, trio, first, second));
        let ended = desk.lines(&lines, &[]);
        assert_eq!(ended.code, 0, "{what} is taken: {:?}", ended.err);
    }
}

/// The closing `compared_bytes` must equal the sum of `compared` across hits, and that sum
/// must fit in a `u64`.
///
/// The rows retain their keys and classes when each body size increases by 2^53 bytes
/// relative to [`WORKLOAD`]. Each row's `bytes` and each hit's `compared` increase by the
/// same 2^53 bytes, and the sum passes 2^64 once.
///
/// The control adds 2^50 bytes to each body size, which keeps the sum of the hits' `compared`
/// within a `u64`. [`held`] accepts the control when its closing `compared_bytes` states that
/// sum. The control isolates overflow as the cause of [`COUNTS`].
#[test]
fn hits_whose_compared_bytes_sum_past_64_bits_are_refused_by_the_closing_counts() {
    let base = driver();
    let (bodies, large) = (
        "[8192, 15743, 241011, 8076]",
        "\"large_object_bytes\": 241011",
    );
    assert!(WORKLOAD.contains(bodies) && WORKLOAD.contains(large));
    let enlarged = |add: u64| {
        let sizes = [8192, 15743, 241011, 8076].map(|size: u64| (size + add).to_string());
        let file = WORKLOAD.replace(bodies, &format!("[{}]", sizes.join(", ")));
        let file = file.replace(large, &format!("\"large_object_bytes\": {}", 241011 + add));
        let read = Workload::read(file.as_bytes()).expect("a workload");
        let mut sum = 0u128;
        let lines = edited(&base, |lines| {
            lines[0] = lines[0].replace(workload().sha256(), read.sha256());
            for line in lines.iter_mut().filter(|line| line.starts_with('[')) {
                *line = with(line, 5, number(line, 5) + add);
                if line.contains("\"hit\"") {
                    *line = with(line, 7, number(line, 7) + add);
                    sum += u128::from(number(line, 7));
                }
            }
        });
        (read, lines, sum)
    };
    let judged = |read: &Workload, lines: &[String], stated: u64| {
        let last = lines.len() - 1;
        let line = counted(&lines[last], "compared_bytes", |_| stated);
        let lines = edited(lines, |lines| lines[last] = line);
        let driven = driven::read(text(&lines).as_bytes()).expect("the file is in form 2");
        held(read, &driven)
    };

    let (read, lines, sum) = enlarged(1 << 53);
    let wrapped = sum.checked_sub(1 << 64).map(u64::try_from);
    let Some(Ok(wrapped)) = wrapped else {
        panic!("the hits' compared bytes sum to {sum}, which does not pass 64 bits once");
    };
    // A saturating sum stops at `u64::MAX`, and a wrapping sum gives `wrapped`.
    for stated in [u64::MAX, wrapped] {
        let refused = Err(COUNTS.to_owned());
        assert_eq!(judged(&read, &lines, stated), refused, "{stated}");
    }

    let (read, lines, sum) = enlarged(1 << 50);
    let stated = u64::try_from(sum).expect("the control's sum stands in 64 bits");
    assert_eq!(judged(&read, &lines, stated), Ok(()));
}

/// Fails unless `judged` refuses the fixture with one steady GET intended a microsecond behind
/// its tape row's offset, and every other point as the tape gives it, by that row's refusal.
/// The failure names the count of `MEASURE` lines the judgment printed.
fn off_time_prints_no_line(judged: fn(&Workload, &[u8]) -> Result<String, String>) {
    let base = driver();
    let moved = late_hit(&base);
    let printed = judged(&workload(), text(&raised(&base, moved, 0, 1)).as_bytes());
    let lines = printed.as_ref().map_or(0, |text| {
        let lines = text.lines().filter(|line| line.starts_with("MEASURE {"));
        lines.count()
    });
    assert_eq!(
        printed,
        Err(format!("line {}: {OFF_TIME}", moved + 1)),
        "a row off its intended send printed lines: {lines} of MEASURE"
    );
}

/// The judgment of a driver's file refuses a row off its intended send, by that row's refusal.
#[test]
fn a_row_off_its_intended_send_prints_no_line() {
    off_time_prints_no_line(|workload, bytes| {
        let driven = driven::read(bytes)?;
        held(workload, &driven)?;
        lines(workload, &driven.run(workload.population_objects()), None)
            .map(|verdict| verdict.text())
    });
}

/// The planted mutation: the check of a steady row's intended send replaced by a constant
/// false, so the refusal [`OFF_TIME`] never stands. The planted judgment first requires that
/// refusal of the moved row, by its whole text, and then passes over it; it is the only one
/// the moved row draws and ends the judgment at its row, and the rows behind it are the
/// fixture's own. It prints the seven lines, and the assertion of [`off_time_prints_no_line`]
/// fails on them with their count.
#[test]
#[should_panic(expected = "a row off its intended send printed lines: 7 of MEASURE")]
fn negative_control_an_intended_send_left_unchecked_prints_lines() {
    off_time_prints_no_line(|workload, bytes| {
        let driven = driven::read(bytes)?;
        assert_eq!(
            held(workload, &driven),
            Err(format!("line {}: {OFF_TIME}", late_hit(&driver()) + 1)),
            "premise: the judgment refuses the moved row and no other"
        );
        lines(workload, &driven.run(workload.population_objects()), None)
            .map(|verdict| verdict.text())
    });
}

/// `lines` with `add` added to the `order` of each row at the places `rows`.
fn counted_on(lines: &[String], rows: std::ops::Range<usize>, add: i64) -> Vec<String> {
    edited(lines, |lines| {
        for at in rows {
            let order = number(&lines[at], 10).checked_add_signed(add);
            lines[at] = with(&lines[at], 10, order.expect("an order"));
        }
    })
}

/// Fails unless the command refuses `lines` at the row of the place `at`, which holds the
/// `order` `held` where the run's count of its admissions gives `count`, with no line and no
/// record.
fn off_the_count(lines: &[String], at: usize, held: u64, count: u64) {
    let refusal = format!(
        "line {}: holds the order {held}, and the run's count of its admissions gives {count}",
        at + 1
    );
    let desk = Desk::new();
    let ended = desk.lines(lines, &[]);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{refusal}");
    assert!(
        ended.err[0].ends_with(&refusal),
        "{refusal}: {:?}",
        ended.err
    );
    desk.unrecorded(&text(lines), &ended);
}

/// The count of the read-backs of the fixture `lines`, one for each acknowledged steady fill,
/// and the `order` of its first saturation row, which the fixture numbers behind them.
fn read_backs(lines: &[String]) -> (i64, u64) {
    let steady = lines[rows(lines, "steady")].iter();
    let acked = |line: &&String| line.contains("\"fill\"") && line.contains("\"acked\"");
    let read_back = steady.filter(acked).count();
    assert!(read_back > 0, "the fixture reads a fill back");
    let first = number(&lines[rows(lines, "saturation").start], 10);
    (read_back as i64, first)
}

/// A driver gives a read-back the count of the run's admissions ahead of it and writes no row
/// for it, so the saturation's first `order` stands behind the steady phase's greatest by one
/// for each read-back the closing line counts. The fixture with each saturation `order` less
/// its read-backs, so the saturation's first follows the steady phase's greatest directly,
/// holds no `order` twice and starts no row out of its turn; it leaves no admission for the
/// read-backs it claims and is refused at the saturation's first row.
#[test]
fn a_closed_file_whose_orders_leave_no_admission_for_its_read_backs_is_refused() {
    let base = driver();
    let saturation = rows(&base, "saturation");
    let (read_back, first) = read_backs(&base);
    let close = counted_on(&base, saturation.clone(), -read_back);
    off_the_count(
        &close,
        saturation.start,
        first - read_back.unsigned_abs(),
        first,
    );
}

/// The fixture with each saturation `order` one greater states one admission more between its
/// steady phase and its saturation than the read-backs its closing line counts, and is
/// refused at the saturation's first row.
#[test]
fn a_gap_of_orders_one_wider_than_the_read_backs_is_refused() {
    let base = driver();
    let saturation = rows(&base, "saturation");
    let (_, first) = read_backs(&base);
    let wide = counted_on(&base, saturation.clone(), 1);
    off_the_count(&wide, saturation.start, first + 1, first);
}

/// A run's first admission holds the `order` 0. The fixture with each row's `order` one
/// greater is refused at the load's first row.
#[test]
fn a_file_whose_first_order_is_not_zero_is_refused() {
    let base = driver();
    let first = rows(&base, "load").start;
    assert_eq!(number(&base[first], 10), 0, "the fixture counts from 0");
    let phases = ["load", "steady", "saturation"].into_iter();
    let moved = phases.fold(base.clone(), |lines, name| {
        counted_on(&lines, rows(&lines, name), 1)
    });
    off_the_count(&moved, first, 1, 0);
}
