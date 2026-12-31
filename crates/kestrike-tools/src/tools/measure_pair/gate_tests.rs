//! The same-schedule property for the hit gate's form: each point the workload file and the
//! header's seed fix, changed alone in the fixture, refuses the file. And the stamps of a file
//! the cell's loop does not write refuse it: a first attempt behind a pass at which its GET
//! was due, whether an earlier first attempt or admission stands at that pass or two ends of
//! earlier lines that differ stand on either side of it, a first GET admitted behind its
//! first attempt, and a later GET admitted behind its first attempt ahead of every earlier
//! end. A header names either workload of the cell, which a case holds to the cell's table.

use std::collections::BTreeSet;
use std::fs;

use super::super::fixtures::{
    self, Desk, SEED, WORKLOAD, flying, gate, gate_of, held, latencies, member, recorded, text,
    with, workload,
};
use super::{LARGE, Request, read, told};
use crate::heap::{asked, limited};
use crate::hit_gate::{self, HEADER_KEYS, NOMINAL, Refusal};
use crate::measure::workload::Workload;
use crate::text::Text;

/// The refusal of a line first tried behind a pass at which its GET was due, behind the
/// sample's index.
const SKIPPED: &str =
    "is first tried behind an earlier sample's first attempt or admission at which it was due";

/// The refusal of line 0 where its admission is not its first attempt.
const IDLE: &str = "sample 0: is the first GET and is admitted behind its first attempt";

/// The refusal of a line admitted behind its first attempt where no earlier line ends at or
/// ahead of its admission, behind the sample's index.
const WAITED: &str = "is admitted behind its first attempt and ahead of every earlier sample's end";

/// The refusal of a header that names neither workload of the cell.
const NAMED: &str = "the header's workload is neither request-weighted nor large-object";

/// The source of the open-loop hit gate's client cell, which declares the workloads it runs.
const CELL: &str = include_str!("../../../../kestrike/src/net/host_pair_tests/hit_gate.rs");

/// The refusal of a line first tried behind two ends of earlier lines that differ and stand
/// at or behind its intended send, behind the sample's index.
const TURNED: &str =
    "is first tried behind two ends of earlier samples that differ, at which it was due";

/// `base` with the four times of its first lines set to the rows of `times`, in microseconds
/// behind the first intended send, a line a row; the lines behind them stand as they were.
/// Each row's first time is the intended send the fixture gives its line.
fn first_lines_at(base: &[String], times: &[[u64; 4]]) -> Vec<String> {
    let zero = fixtures::number(&base[1], 0);
    let mut lines = base.to_vec();
    for (line, times) in lines[1..].iter_mut().zip(times) {
        let sent = fixtures::number(line, 0) - zero;
        assert_eq!(sent, times[0], "the fixture's intended send");
        for (place, time) in times.iter().enumerate() {
            *line = with(line, place, zero + time);
        }
    }
    lines
}

/// `lines` with the GET on the line `at`, a hit, ended in an error.
fn failed(mut lines: Vec<String>, at: usize) -> Vec<String> {
    lines[at] = lines[at].replace("\"hit\"", "\"error\"");
    assert!(lines[at].contains("\"error\""), "{}", lines[at]);
    lines
}

/// `base` with the four times of its first three lines set, in microseconds behind the first
/// intended send, to `(0, 0, 0, first)`, `(2500, 2500, 2500, second)` and
/// `(5000, 5300, 5300, 7131)`. The third GET is due at 5,000 and first tried at 5,300, no
/// earlier first attempt or admission stands between the two, and the two GETs ahead of it
/// end at `first` and `second`. No more than two GETs stand in flight, and the lines behind
/// the third stand as they were.
fn first_two_ended_at(base: &[String], first: u64, second: u64) -> Vec<String> {
    let times = [
        [0, 0, 0, first],
        [2500, 2500, 2500, second],
        [5000, 5300, 5300, 7131],
    ];
    first_lines_at(base, &times)
}

/// `lines` with its third GET first tried and admitted `tried` microseconds behind the first
/// intended send and ended `ended` microseconds behind it.
fn third_tried_at(mut lines: Vec<String>, tried: u64, ended: u64) -> Vec<String> {
    let zero = fixtures::number(&lines[1], 0);
    for (place, time) in [(1, tried), (2, tried), (3, ended)] {
        lines[3] = with(&lines[3], place, zero + time);
    }
    lines
}

/// `base` with its second GET admitted 2,600 microseconds behind the first intended send,
/// behind its own first attempt, and its first GET ended `end` microseconds behind that send.
/// One GET stands in flight, under the header's two slots, where the second is first tried,
/// and the lines behind the second stand as they were.
fn second_admitted_late(base: &[String], end: u64) -> Vec<String> {
    let zero = fixtures::number(&base[1], 0);
    let (tried, ended) = (fixtures::number(&base[2], 1), fixtures::number(&base[2], 3));
    assert!(
        tried < zero + 2600 && zero + 2600 < ended,
        "the second GET's own stamps"
    );
    let mut lines = base.to_vec();
    lines[1] = with(&lines[1], 3, zero + end);
    lines[2] = with(&lines[2], 2, zero + 2600);
    lines
}

/// The line of the first GET of `base` that is first tried 2 microseconds behind its intended
/// send while the GET before it waits for its slot. That GET is admitted behind this one's
/// first attempt and ahead of this one's own admission and of the first attempt of the GET
/// behind it, and the GET two lines ahead was admitted ahead of the waiting GET's intended
/// send. So a file that moves the first attempt of this GET or of the GET before it parts
/// from `base` in that one point.
fn tried_late_behind_a_waiting_get(base: &[String]) -> usize {
    let number = |at: usize, place: usize| fixtures::number(&base[at], place);
    let waited = |at: &usize| {
        let (intended, tried, admitted) = (number(*at, 0), number(*at, 1), number(*at, 2));
        let before = number(at - 1, 2);
        tried == intended + 2
            && (tried + 1..admitted).contains(&before)
            && before < number(at + 1, 1)
            && number(at - 2, 2) < number(at - 1, 0)
    };
    let at = (3..base.len() - 1).find(waited);
    at.expect("a GET tried late behind a GET that waits for its slot")
}

/// A refusal of the judge's parse is told by its sentence, and one of a reservation its JSON
/// reader was refused, which holds no sentence, by what no memory holds.
#[test]
fn a_refused_reservation_of_the_judge_s_reader_is_told_with_a_reason() {
    let unfit = told(&Refusal::unfit(), "its JSON value");
    assert_eq!(unfit, "no memory holds its JSON value");
    let refused = Refusal::refused(Text::from("a sample is not JSON: a reason"));
    assert_eq!(
        told(&refused, "its JSON value"),
        "a sample is not JSON: a reason"
    );
}

/// [`read`] tells a reservation that the judge's JSON reader was refused by what no memory
/// holds, at both of its call sites. Under an allocation limit that the fixture's own file
/// passes, a header whose `previous` is a text of 3,000 bytes is refused as `no memory holds
/// the JSON value of the samples header`, and a line whose stratum is such a text as `sample
/// 2: no memory holds its JSON value`. With the limit lifted each of the two files is refused
/// by its own content, so the limit alone decides the two refusals.
#[test]
fn a_reservation_refused_for_the_header_or_for_a_line_is_told_by_what_no_memory_holds() {
    const LIMIT: usize = 2048;
    let slow = WORKLOAD.replace("\"requests_per_second\": 400", "\"requests_per_second\": 3");
    let slow = Workload::read(slow.as_bytes()).expect("the slower workload reads");
    let lines = gate_of(&slow, SEED);
    assert_eq!(lines.len(), 1 + 24, "3 a second for 8 seconds");
    let long = "f".repeat(3000);
    let mut headed = lines.clone();
    headed[0] = headed[0].replace("\"none\"", &format!("\"{long}\""));
    assert_eq!(headed[0].len(), lines[0].len() + 2996, "{}", headed[0]);
    let mut lined = lines.clone();
    lined[3] = lined[3].replace("\"hit\"", &format!("\"{long}\""));
    assert_eq!(lined[3].len(), lines[3].len() + 2997, "{}", lined[3]);
    assert!(
        lined[3].len() <= 4096,
        "the line stands inside a line's bound"
    );
    let read_under = |limit: usize, lines: &[String]| {
        let bytes = text(lines).into_bytes();
        limited(limit, || read(bytes, &slow).map(|run| run.requests.len()))
    };
    let taken = read_under(LIMIT, &lines);
    assert_eq!(taken, Ok(24), "the fixture is taken under the limit");
    let unformed = "sample 2: is not [intended_us, attempted_us, admitted_us, end_us, record, stratum, source]";
    for (lines, unreserved, unlimited) in [
        (
            &headed,
            "no memory holds the JSON value of the samples header",
            "the header's previous is neither none nor a SHA-256",
        ),
        (&lined, "sample 2: no memory holds its JSON value", unformed),
    ] {
        let refused = read_under(LIMIT, lines);
        assert_eq!(refused, Err(unreserved.to_owned()), "under the limit");
        let refused = read_under(usize::MAX, lines);
        assert_eq!(refused, Err(unlimited.to_owned()), "with the limit lifted");
    }
}

/// [`read`] reserves its rows once, behind the count of lines. For the fixture it asks the
/// allocator for the bytes that the judge's parse asks for the header and the lines, which
/// the case reads line by line, and above them for at least one reservation of its 3,200
/// rows and for less than two: a second reservation of the rows passes that bound. The early
/// release of the file's bytes has no case: the measure counts the bytes asked and no live
/// bytes, and a release changes none.
#[test]
fn the_reader_asks_for_one_reservation_of_its_rows() {
    let lines = gate();
    let what = Text::from("a sample");
    let parsed: usize = lines
        .iter()
        .map(|line| {
            let (value, bytes) = asked(|| hit_gate::parse(line.as_bytes(), &what));
            assert!(value.is_ok(), "{line}");
            bytes
        })
        .sum();
    let rows = (lines.len() - 1) * size_of::<Request>();
    let (bytes, workload) = (text(&lines).into_bytes(), workload());
    let (taken, bytes) = asked(|| read(bytes, &workload).map(|run| run.requests.len()));
    assert_eq!(taken, Ok(3200));
    assert!(
        (parsed + rows..parsed + 2 * rows).contains(&bytes),
        "{bytes} bytes asked, {parsed} of them by the parse, and {rows} reserve the rows once"
    );
}

/// Each refusal of the hit gate's form has a file that differs from the fixture in that one
/// point alone: a member of the header, the count of lines, one line's intended send, record,
/// source, length, text or order of times, the first line's admission behind its first
/// attempt, a later line's admission behind its first attempt and ahead of every earlier
/// line's end, one line's first attempt alone behind that of the line after it and
/// one line's admission alone, one line's first attempt at the intended send of the line
/// after it, which is first tried later, one line first tried behind two ends of earlier
/// lines that differ and stand at or behind its intended send, the last line's line feed, and one line's admission
/// where both of the header's slots hold a GET; and each point of a line's form has one: a
/// line of eight members and of six, a stratum of no name, a record past the workload's
/// classes, and a time that is no whole number or below 0. The command prints
/// no line for it and exits 1 with the point's refusal. A line past the header's plan is
/// counted and not read: the file that holds one, whatever its text, is refused by its count.
/// The fixture's GETs wait for a slot: no more than the header's two stand between admission
/// and end at one instant, and more than two between first attempt and end. One of them is
/// admitted at the end of an earlier GET, in the pass whose reading is that of the turn's
/// end before it.
/// Each refusal returns ahead of the record's creation: the same words with `--record` exit 1
/// with no line and leave no entry at the record's path, the file whose GETs crowd its
/// header's own slots among them.
#[test]
fn each_point_of_the_hit_gate_s_schedule_refuses_the_file_that_differs_in_it() {
    let base = gate();
    let weights = workload().weights().to_vec();
    let padded = |spaces: usize| {
        let mut lines = base.clone();
        lines[3] = lines[3].replace(",0]", &format!(",{}0]", " ".repeat(spaces)));
        lines
    };
    let room = 4096 - base[3].len();
    let headed = |from: &str, to: &str| {
        let mut lines = base.clone();
        assert!(lines[0].contains(from), "the header holds {from}");
        lines[0] = lines[0].replace(from, to);
        lines
    };
    let number = |at: usize, place: usize| fixtures::number(&base[at], place);
    let lined = |at: usize, place: usize, value: u64| {
        let mut lines = base.clone();
        lines[at] = with(&lines[at], place, value);
        lines
    };
    let texted = |at: usize, line: &str| {
        let mut lines = base.clone();
        line.clone_into(&mut lines[at]);
        lines
    };
    let mut over = base.clone();
    let drawn = hit_gate::draw(SEED, 3200, &weights).expect("the weights sum above 0");
    over.push(format!(
        "[13000000,13000000,13000000,13000300,{drawn},\"hit\",0]"
    ));
    let mut unread = base.clone();
    unread.push("[".to_owned());
    let upper = format!("\"previous\":\"{}\"", "0F".repeat(32));
    let drawn = |seed: u64, i: u64| hit_gate::draw(seed, i, &weights);
    let moved = (0..3200).find(|i| drawn(SEED, *i) != drawn(2, *i));
    let moved = moved.expect("the two seeds draw apart");
    assert_ne!(number(2, 0), number(2, 1), "sample 1 is first tried late");
    assert_eq!(flying(&base[1..], 2, 3), 2, "both slots fill and no third");
    assert!(flying(&base[1..], 1, 3) > 2, "a GET waits for a slot");
    let ends: BTreeSet<u64> = (1..base.len()).map(|at| number(at, 3)).collect();
    let freed = |at: &usize| number(*at, 2) > number(*at, 1) && ends.contains(&number(*at, 2));
    let freed = (1..base.len()).filter(freed).count();
    assert!(freed > 0, "a GET that waited is admitted at an earlier end");
    let waited = (1..base.len()).find(|at| number(*at, 2) > number(*at, 1) + 2);
    let waited = waited.expect("a GET is admitted behind its first attempt");
    let crowded = lined(waited, 2, number(waited, 1));
    assert_eq!(flying(&crowded[1..], 2, 3), 3, "the GET no longer waits");
    let members = format!("the header's members are not {HEADER_KEYS:?}");
    let other_seed = format!("sample {moved}: names another record than the seeded draw");
    let ahead = |sample: usize| {
        format!("sample {sample}: is first tried or admitted ahead of the sample before it")
    };
    // The two comparisons, each alone. A GET that waited for its slot past the first attempt
    // of the GET behind it, first tried only as it was admitted: the first attempt of the
    // sample behind it alone lies below its own, and every admission stands as it was. And of
    // two GETs in flight together, the earlier admitted a microsecond behind the later: the
    // later sample's admission alone lies below the earlier one's, the first attempts stand as
    // they were, and the shorter flight crowds no slot.
    let ordered = |lines: &[String], place: usize| {
        let stamps: Vec<u64> = lines[1..]
            .iter()
            .map(|line| fixtures::number(line, place))
            .collect();
        stamps.is_sorted()
    };
    let tried = (2..base.len()).find(|at| number(at - 1, 2) > number(*at, 1));
    let tried = tried.expect("a GET waits past the first attempt of the one behind it");
    let tried_late = lined(tried - 1, 1, number(tried - 1, 2));
    assert!(!ordered(&tried_late, 1) && ordered(&tried_late, 2));
    let met = (2..base.len()).find(|at| number(at - 1, 3) > number(*at, 2));
    let met = met.expect("two GETs in flight together");
    let admitted_late = lined(met - 1, 2, number(met, 2) + 1);
    assert!(ordered(&admitted_late, 1) && !ordered(&admitted_late, 2));
    assert!(flying(&admitted_late[1..], 2, 3) <= 2, "no slot is crowded");
    let (tried_behind, admitted_behind) = (ahead(tried - 1), ahead(met - 1));
    // The GET before `due` first tried at the intended send of `due`, a pass at which `due`
    // was due and which did not try it.
    let due = tried_late_behind_a_waiting_get(&base);
    let skipped = format!("sample {}: {SKIPPED}", due - 1);
    let turned = format!("sample 2: {TURNED}");
    let waited = format!("sample 1: {WAITED}");
    let unordered = "sample 3: is not [intended_us, attempted_us, admitted_us, end_us, record, stratum, source]";
    // Three files that agree with their own headers and differ from the workload file in one
    // member each: a file made at 401 requests a second, the fixture's first 3,199 lines
    // under a header of as many requests, and a file drawn under a seed the workload file
    // does not list.
    let paced = WORKLOAD.replace(
        "\"requests_per_second\": 400",
        "\"requests_per_second\": 401",
    );
    let paced = Workload::read(paced.as_bytes()).expect("the faster workload reads");
    let mut short = base[..base.len() - 1].to_vec();
    short[0] = short[0].replace("\"requests\":3200", "\"requests\":3199");
    let unlisted = gate_of(&workload(), 3);
    assert!(unlisted[0].contains("\"seed\":3"), "{}", unlisted[0]);
    let cases = [
        (
            headed("\"slots\":2", "\"slots\":2,\"spare\":0"),
            members.as_str(),
        ),
        (headed("\"previous\":\"none\",", ""), members.as_str()),
        (
            headed("\"slots\":2", "\"slots\":2.5"),
            "the header's slots is no whole number",
        ),
        (
            headed("\"source\":0", "\"source\":\"x\""),
            "the header's source is no whole number",
        ),
        (
            headed("\"previous\":\"none\"", "\"previous\":7"),
            "the header's previous is neither none nor a SHA-256",
        ),
        (
            headed("\"previous\":\"none\"", &upper),
            "the header's previous is neither none nor a SHA-256",
        ),
        (
            headed(
                "\"workload\":\"request-weighted\"",
                "\"workload\":\"byte-weighted\"",
            ),
            NAMED,
        ),
        (
            headed("[8192,48]", "[8192,47]"),
            "the header's records are not the workload file's body and metadata sizes",
        ),
        (
            headed("[15743,48]", "[15744,48]"),
            "the header's records are not the workload file's body and metadata sizes",
        ),
        (
            headed("\"weights\":[1,1,1,1]", "\"weights\":[1,1,2,1]"),
            "the header's weights are not the workload file's",
        ),
        (
            gate_of(&paced, SEED),
            "the header's rate is not the workload file's requests_per_second",
        ),
        (
            short,
            "the header's requests are not its rate times the workload file's steady_s",
        ),
        (
            unlisted,
            "the header's seed is none of the workload file's seeds",
        ),
        (headed("\"seed\":1", "\"seed\":2"), other_seed.as_str()),
        (tried_late, tried_behind.as_str()),
        (admitted_late, admitted_behind.as_str()),
        (lined(1, 2, number(1, 2) + 1), IDLE),
        (second_admitted_late(&base, 2601), waited.as_str()),
        (lined(due - 1, 1, number(due, 0)), skipped.as_str()),
        (first_two_ended_at(&base, 5100, 5200), turned.as_str()),
        (
            base[..base.len() - 1].to_vec(),
            "the file holds 3199 samples where its header plans 3200",
        ),
        (
            over,
            "the file holds 3201 samples where its header plans 3200",
        ),
        (
            unread,
            "the file holds 3201 samples where its header plans 3200",
        ),
        (
            lined(2, 0, number(2, 0) + 1),
            "sample 1: is intended off the fixed-interval schedule",
        ),
        (
            lined(9, 4, (number(9, 4) + 1) % 4),
            "sample 8: names another record than the seeded draw",
        ),
        (
            lined(5, 6, 1),
            "sample 4: names another source than the header's",
        ),
        (padded(room + 1), "sample 2: is longer than 4096 bytes"),
        (lined(4, 3, number(4, 2) - 1), unordered),
        (
            crowded,
            "the file holds 3 requests in flight, above the 2 slots its header states",
        ),
        (
            headed("\"slots\":2", "\"slots\":1"),
            "the file holds 2 requests in flight, above the 1 slots its header states",
        ),
        (
            headed(
                "\"started_unix_ms\":1700000000000",
                "\"started_unix_ms\":\"x\"",
            ),
            "the header's started_unix_ms is no whole number",
        ),
        (
            headed("\"rate\":400", "\"rate\":400.0"),
            "the header's rate is no whole number",
        ),
        (
            headed("\"requests\":3200", "\"requests\":\"3200\""),
            "the header's requests is no whole number",
        ),
        (
            headed("\"seed\":1", "\"seed\":-1"),
            "the header's seed is no whole number",
        ),
        (texted(4, &base[4].replace(",0]", ",0,0]")), unordered),
        (texted(4, &base[4].replace(",0]", "]")), unordered),
        (
            texted(4, &base[4].replace("\"hit\"", "\"lost\"")),
            unordered,
        ),
        (lined(4, 4, 4), unordered),
        (texted(4, &with(&base[4], 0, "5007500.5")), unordered),
        (texted(4, &with(&base[4], 3, "-1")), unordered),
    ];
    let desk = Desk::new();
    for (lines, reason) in cases {
        let ended = desk.lines(&lines, &[]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{reason}");
        assert!(ended.err[0].ends_with(reason), "{reason}: {:?}", ended.err);
        desk.unrecorded(&text(&lines), &ended);
    }
    let raw = text(&texted(6, "["));
    let ended = desk.file(&raw, &[]);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "no JSON");
    assert!(ended.err[0].contains(": sample 5: "), "{:?}", ended.err);
    desk.unrecorded(&raw, &ended);
    let cut = text(&base);
    let ended = desk.file(&cut[..cut.len() - 1], &[]);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "no line feed");
    let reason = "sample 3199: ends with no line feed";
    assert!(ended.err[0].ends_with(reason), "{:?}", ended.err);
    desk.unrecorded(&cut[..cut.len() - 1], &ended);

    let digest = format!("\"previous\":\"{}\"", "0f".repeat(32));
    for (lines, what) in [
        (base.clone(), "the fixture itself"),
        (padded(room), "a line of 4,096 bytes"),
        (
            headed("\"previous\":\"none\"", &digest),
            "a header that names the run before",
        ),
        (
            headed("\"slots\":2", "\"slots\":3"),
            "a header of more slots than the GETs fill",
        ),
        (
            gate_of(&workload(), 2),
            "a file drawn under the second seed",
        ),
    ] {
        let ended = desk.lines(&lines, &[]);
        assert_eq!(ended.code, 0, "{what} is taken: {:?}", ended.err);
    }
}

/// The cell first tries a GET at the first pass of its loop at or behind the GET's intended
/// send, and each first attempt and each admission of its file is the time of a pass. So a
/// line first tried behind an earlier line's first attempt or admission that stands at or
/// behind its own intended send is refused at its index, with no line; with `--record` the
/// ending is the same and no entry stands at the record's path.
///
/// The fixture holds a GET first tried 2 microseconds behind its intended send while the GET
/// before it waits for its slot, admitted behind that first attempt, which the reader takes.
/// Three files that differ from the fixture in one first attempt are refused at that GET:
/// the GET before it first tried at its intended send, and a microsecond ahead of its first
/// attempt, the two ends of the instants at which it was due and not tried; and the GET
/// itself first tried a microsecond behind the admission of the GET before it, where that
/// admission alone is the pass that came. Two files that differ from the fixture in one
/// admission are refused as well. In the first the GET two lines ahead of that GET is
/// admitted a microsecond behind its intended send: the GET before it is admitted behind its
/// first attempt, so the pass that came is the admission of no line directly ahead, and a
/// reader of the line before alone takes the file. In the second a GET admitted in the pass
/// that first tried it, ahead of a GET that is first tried late, is admitted at that GET's
/// intended send instead: the pass stands at the first of the instants at which the GET was
/// due, and a reader that passes over an admission at the intended send takes the file.
///
/// The controls are taken: the GET before it first
/// tried at its own first attempt, two GETs of one pass; that GET first tried a microsecond
/// ahead of its intended send, a pass at which it was not due; the GET itself first tried
/// at the admission of the GET before it, one pass that admits the one and first tries the
/// other; the GET two lines ahead admitted at its first attempt; and, in the second file,
/// the admission a microsecond ahead of the intended send.
#[test]
fn a_first_attempt_behind_a_pass_at_which_its_get_was_due_refuses_the_file() {
    let base = gate();
    let number = |at: usize, place: usize| fixtures::number(&base[at], place);
    let lined = |at: usize, place: usize, value: u64| {
        let mut lines = base.clone();
        lines[at] = with(&lines[at], place, value);
        lines
    };
    // The GET before `at` waits for its slot past the first attempt of the GET `at`, which
    // is tried late: each file below parts from the fixture in the one point it names.
    let at = tried_late_behind_a_waiting_get(&base);
    let (intended, tried, before) = (number(at, 0), number(at, 1), number(at - 1, 2));
    let skipped = format!("sample {}: {SKIPPED}", at - 1);
    // The GET two lines ahead holds its slot past the first attempt of the GET `at`, so it
    // can be admitted anywhere up to that attempt with its four times in order.
    assert!(
        at > 3 && number(at - 2, 3) >= tried,
        "the GET two lines ahead"
    );
    // A GET first tried late, behind a GET that was admitted in the pass that first tried
    // it and ends at or behind the late GET's intended send.
    let late = |at: &usize| {
        number(*at, 1) > number(*at, 0)
            && number(at - 1, 2) == number(at - 1, 1)
            && number(at - 1, 3) >= number(*at, 0)
    };
    let late = (3..base.len()).find(late).expect("a GET first tried late");
    let passed = format!("sample {}: {SKIPPED}", late - 1);
    let desk = Desk::new();
    for (lines, what, refusal) in [
        (
            lined(at - 1, 1, intended),
            "the GET before it first tried at its intended send",
            &skipped,
        ),
        (
            lined(at - 1, 1, tried - 1),
            "the GET before it first tried a microsecond ahead of its first attempt",
            &skipped,
        ),
        (
            lined(at, 1, before + 1),
            "the GET first tried behind the admission of the GET before it",
            &skipped,
        ),
        (
            lined(at - 2, 2, intended + 1),
            "the GET two lines ahead admitted behind its intended send",
            &skipped,
        ),
        (
            lined(late - 1, 2, number(late, 0)),
            "the GET before a late GET admitted at that GET's intended send",
            &passed,
        ),
    ] {
        let ended = desk.lines(&lines, &[]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{what}");
        assert!(ended.err[0].ends_with(refusal), "{what}: {:?}", ended.err);
        desk.unrecorded(&text(&lines), &ended);
    }
    for (lines, what) in [
        (lined(at - 1, 1, tried), "two GETs first tried at one pass"),
        (
            lined(at - 1, 1, intended - 1),
            "the GET before it first tried ahead of its intended send",
        ),
        (
            lined(at, 1, before),
            "the GET first tried at the admission of the GET before it",
        ),
        (
            lined(at - 2, 2, tried),
            "the GET two lines ahead admitted at its first attempt",
        ),
        (
            lined(late - 1, 2, number(late, 0) - 1),
            "the GET before a late GET admitted ahead of that GET's intended send",
        ),
    ] {
        let ended = desk.lines(&lines, &[]);
        assert_eq!(ended.code, 0, "{what} is taken: {:?}", ended.err);
    }
}

/// The cell's client starts a run with no request in flight, so the pass that first tries the
/// run's first GET admits it: line 0 holds one stamp as its first attempt and its admission,
/// as the fixture's does. The fixture with its first GET admitted a microsecond behind its
/// first attempt, ahead of its end, is refused at sample 0, with no line; with `--record` the
/// ending is the same and no entry stands at the record's path. The control is taken: the
/// first GET first tried a pass behind its intended send and admitted in that pass. Its record
/// holds a `lag_us` of 3, that GET's first attempt less its own intended send, since the
/// fixture first tries every other GET at most 2 microseconds behind its own: a reader that
/// counts a lag from the run's first attempt reads 0 for that GET.
#[test]
fn a_first_get_admitted_behind_its_first_attempt_refuses_the_file() {
    let base = gate();
    let number = |place: usize| fixtures::number(&base[1], place);
    let (tried, ended) = (number(1), number(3));
    assert_eq!(number(2), tried, "the first GET is admitted in its pass");
    assert!(tried + 3 < ended, "a later pass stands ahead of its end");
    let first = |line: String| {
        let mut lines = base.clone();
        lines[1] = line;
        lines
    };
    let desk = Desk::new();
    let waited = first(with(&base[1], 2, tried + 1));
    let refused = desk.lines(&waited, &[]);
    assert_eq!((refused.code, refused.out.as_str()), (1, ""));
    assert!(refused.err[0].ends_with(IDLE), "{:?}", refused.err);
    desk.unrecorded(&text(&waited), &refused);

    assert_eq!(
        number(0),
        tried,
        "the first GET is first tried as it is sent"
    );
    let lag = |line: &String| fixtures::number(line, 1) - fixtures::number(line, 0);
    assert!(
        base[2..].iter().all(|line| lag(line) <= 2),
        "the other lags"
    );
    let late = first(with(&with(&base[1], 1, tried + 3), 2, tried + 3));
    let (_, record) = recorded(&desk, &late, "late.json");
    assert_eq!(held(&record, &["lag_us"]), "3");
}

/// The cell's client refuses a GET for pressure alone, and pressure clears where a GET retires,
/// behind its end. So a line admitted behind its first attempt where no earlier line ends at
/// or ahead of its admission is refused at its index, with no line; with `--record` the
/// ending is the same and no entry stands at the record's path. The rule does not ask that
/// the slots were full at the first attempt: each file below holds one GET in flight, under
/// its header's two slots, where its second GET is first tried.
///
/// Each file is [`second_admitted_late`] of the fixture: its second GET is admitted 2,600
/// microseconds behind the first intended send, behind its own first attempt, and its first
/// GET ends at a stamp of the file's own. With that end at 2,601, a microsecond behind the
/// admission, the file is refused
/// at sample 1. The controls are taken: the end at 2,600, the admission's stamp, the reading
/// of a pass directly behind the turn that ended there, and at 2,599, a microsecond ahead.
#[test]
fn a_get_admitted_behind_its_first_attempt_ahead_of_every_earlier_end_refuses_the_file() {
    let base = gate();
    let desk = Desk::new();
    let lines = second_admitted_late(&base, 2601);
    let refused = desk.lines(&lines, &[]);
    assert_eq!((refused.code, refused.out.as_str()), (1, ""));
    let reason = format!("sample 1: {WAITED}");
    assert!(refused.err[0].ends_with(&reason), "{:?}", refused.err);
    desk.unrecorded(&text(&lines), &refused);

    for (end, what) in [
        (2600, "an earlier end at the admission's stamp"),
        (2599, "an earlier end a microsecond ahead of the admission"),
    ] {
        let taken = desk.lines(&second_admitted_late(&base, end), &[]);
        assert_eq!(taken.code, 0, "{what} is taken: {:?}", taken.err);
    }
}

/// A pass of the cell's loop runs one turn, which gives one end to every GET it decides. So
/// two ends that differ are the ends of two passes' turns, and the later pass, at or behind
/// the earlier end, first tries every GET whose intended send has come: a line first tried
/// behind two ends of earlier lines that differ and stand at or behind its own intended send
/// is refused at its index, with no line; with `--record` the ending is the same and no entry
/// stands at the record's path.
///
/// Each file is [`first_two_ended_at`] of the fixture: its third GET is due 5,000
/// microseconds behind the first intended send and first tried at 5,300, behind no earlier
/// first attempt or admission at which it was due. Five files are refused at sample 2: the
/// two GETs ahead of it ended at 5,100 and at 5,200; at 5,000 and at 5,299, the two ends of
/// the instants at which the third was due and not tried; at 5,100 and at 5,200 with the
/// third GET ended in an error, which stands on no earlier line; at 5,200 and at 5,400 with
/// the third GET first tried at 5,500; and at 5,100 and at 5,200 with the third GET first
/// tried at 7,000, long behind both.
///
/// The controls are taken: one end among those instants and one behind them; both GETs ended
/// at 5,100, as one turn decides them, and both at 5,200 ahead of a first attempt at 5,500;
/// an end at 5,300, the first attempt, the instant of
/// the pass that tries the third GET; an end at 4,999, ahead of the intended send; and the
/// ends of 5,100 and 5,200 with the first GET ended in an error, whose retirement can run a
/// further turn inside its pass, so the two ends prove no pass between them.
#[test]
fn a_first_attempt_behind_two_ends_that_differ_refuses_the_file() {
    let base = gate();
    let turned = format!("sample 2: {TURNED}");
    let desk = Desk::new();
    for (lines, what) in [
        (
            first_two_ended_at(&base, 5100, 5200),
            "two ends between the intended send and the first attempt",
        ),
        (
            first_two_ended_at(&base, 5000, 5299),
            "an end at the intended send and one just ahead of the first attempt",
        ),
        (
            failed(first_two_ended_at(&base, 5100, 5200), 3),
            "two ends ahead of a GET that itself ended in an error",
        ),
        (
            third_tried_at(first_two_ended_at(&base, 5200, 5400), 5500, 7131),
            "two ends ahead of a first attempt 500 microseconds late",
        ),
        (
            third_tried_at(first_two_ended_at(&base, 5100, 5200), 7000, 7200),
            "two ends ahead of a first attempt 2,000 microseconds late",
        ),
    ] {
        let ended = desk.lines(&lines, &[]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{what}");
        assert!(ended.err[0].ends_with(&turned), "{what}: {:?}", ended.err);
        desk.unrecorded(&text(&lines), &ended);
    }
    for (lines, what) in [
        (
            first_two_ended_at(&base, 5100, 5301),
            "one end among the instants and one behind them",
        ),
        (
            first_two_ended_at(&base, 5100, 5100),
            "two GETs that one turn ended",
        ),
        (
            third_tried_at(first_two_ended_at(&base, 5200, 5200), 5500, 7131),
            "two GETs that one turn ended ahead of a first attempt 500 microseconds late",
        ),
        (
            first_two_ended_at(&base, 5100, 5300),
            "an end at the first attempt",
        ),
        (
            first_two_ended_at(&base, 4999, 5200),
            "an end ahead of the intended send",
        ),
        (
            failed(first_two_ended_at(&base, 5100, 5200), 1),
            "two ends behind a GET that ended in an error",
        ),
    ] {
        let ended = desk.lines(&lines, &[]);
        assert_eq!(ended.code, 0, "{what} is taken: {:?}", ended.err);
    }
}

/// A GET that ended in an error can hold a CANCEL due, and the cell runs further turns inside
/// one pass until that GET retires, in the pass whose turn decided it or in the next, each
/// of them at or behind that GET's end. Up to the second pass behind its end two ends that
/// differ prove no pass between them, and from that pass on they are the ends of two passes'
/// turns again; and the first turn that ended at the later of two ends is a further turn only
/// of an error that ended below that end. So a line first tried behind two ends of earlier
/// lines that differ is
/// refused at its index where no earlier line's error ended ahead of the later of the two,
/// and, where one did, where the earlier of the two ends stands at or behind the second of two
/// passes that stand behind the greatest such end; with no line, and with `--record` the
/// ending is the same and no entry stands at the record's path.
///
/// Five files are refused at sample 3. In each the second and the third GET are first tried
/// and admitted at 2,500 and at 5,000 microseconds behind the first intended send and end at
/// 7,600 and at 7,700, and the fourth, due at 7,500, is first tried at 7,800. The first GET
/// ends in an error at 100, two passes ahead of those ends; at 7,900, behind the fourth
/// GET's first attempt, under a header of three slots; at 7,800, the instant of that
/// first attempt, under three slots; at 7,750, behind both ends and ahead of that first
/// attempt, under three slots, a file that a reader takes which holds the two ends against
/// each error that ended ahead of the first attempt; and at 7,650, between the two ends,
/// under three slots, where the ends of 7,600 and 7,650 hold no error below the later of
/// them, a file that a reader takes which holds the two latest ends alone.
///
/// The controls are taken. Two hold the same four lines: with the error on the second GET,
/// whose end of 7,600 is the earlier of the two ends, so no pass stands behind it; and with
/// the first GET's error ended at 2,600, ahead of the fourth GET's first attempt, with one
/// pass alone, at 5,000, behind it. One is a reader's control under a header of three slots,
/// with an error at the instant of a first attempt: the first GET ends in an error at 7,600, a
/// further turn of its retirement ends the second GET at 7,700 and another the third, in an
/// error, at 7,800, the reading of the pass that first tries the fourth. The
/// other two are reader's controls under a header of three slots, in which the first two GETs
/// end in errors, the fourth
/// is first tried at 7,500 and admitted at 9,900, the third and the fourth end at 10,100 and
/// at 10,200, and the fifth, due at 10,000, is first tried at 10,300: one pass alone, the
/// admission at 9,900, stands behind the errors' ends, at 7,700 and 7,600 in the one file
/// and at 7,500 both in the other, the instant of the fourth GET's first attempt, a pass at
/// that end and not behind it. A loop of three slots gives such stamps where a further turn
/// of the pass
/// that retires the second GET decides the first, the turn of the pass at 9,900 ends at
/// 10,100, and the first GET's retirement in that pass runs the turn that ends at 10,200.
#[test]
fn two_ends_that_differ_behind_the_second_pass_behind_an_error_refuse_the_file() {
    let base = gate();
    let zero = fixtures::number(&base[1], 0);
    let ended = |at: usize| fixtures::number(&base[at], 3) - zero;
    assert!(ended(4) > 7800 && ended(5) > 10_300, "the fixture's ends");
    // The four lines with the first three GETs ended at `ends`.
    let four = |ends: [u64; 3]| {
        let times = [
            [0, 0, 0, ends[0]],
            [2500, 2500, 2500, ends[1]],
            [5000, 5000, 5000, ends[2]],
            [7500, 7800, 7800, ended(4)],
        ];
        first_lines_at(&base, &times)
    };
    let slotted = |mut lines: Vec<String>| {
        lines[0] = lines[0].replace("\"slots\":2", "\"slots\":3");
        assert!(lines[0].contains("\"slots\":3"), "{}", lines[0]);
        lines
    };
    let five = |first: u64, second: u64| {
        let times = [
            [0, 0, 0, first],
            [2500, 2500, 2500, second],
            [5000, 5000, 5000, 10_100],
            [7500, 7500, 9900, 10_200],
            [10_000, 10_300, 10_300, ended(5)],
        ];
        slotted(failed(failed(first_lines_at(&base, &times), 1), 2))
    };
    let desk = Desk::new();
    let turned = format!("sample 3: {TURNED}");
    for (lines, what) in [
        (
            failed(four([100, 7600, 7700]), 1),
            "an error two passes ahead of the two ends",
        ),
        (
            slotted(failed(four([7900, 7600, 7700]), 1)),
            "an error ended behind the first attempt",
        ),
        (
            slotted(failed(four([7800, 7600, 7700]), 1)),
            "an error ended at the first attempt",
        ),
        (
            slotted(failed(four([7750, 7600, 7700]), 1)),
            "an error ended behind both ends and ahead of the first attempt",
        ),
        (
            slotted(failed(four([7650, 7600, 7700]), 1)),
            "an error ended between the two other ends",
        ),
    ] {
        let refused = desk.lines(&lines, &[]);
        assert_eq!((refused.code, refused.out.as_str()), (1, ""), "{what}");
        assert!(
            refused.err[0].ends_with(&turned),
            "{what}: {:?}",
            refused.err
        );
        desk.unrecorded(&text(&lines), &refused);
    }

    for (lines, what) in [
        (
            failed(four([100, 7600, 7700]), 2),
            "an error whose end is the earlier of the two ends",
        ),
        (
            failed(four([2600, 7600, 7700]), 1),
            "an error ahead of the first attempt with one pass behind it",
        ),
        (
            slotted(failed(failed(four([7600, 7700, 7800]), 1), 3)),
            "an error at the first attempt behind an error whose retirement ran two turns",
        ),
        (five(7700, 7600), "one pass behind the ends of two errors"),
        (
            five(7500, 7500),
            "two errors ended at the instant of a pass, and one pass behind it",
        ),
    ] {
        let ended = desk.lines(&lines, &[]);
        assert_eq!(ended.code, 0, "{what} is taken: {:?}", ended.err);
    }
}

/// Line `i` is intended `floor(i * 1,000,000 / rate)` microseconds behind line 0 where the rate
/// does not divide a second: at 3 a second the fixture's lines stand 0, 333,333, 666,666 and
/// 1,000,000 microseconds behind the first and the file is taken, and the same file with
/// sample 3 one microsecond early, where three steps of 333,333 would place it, is refused.
/// The header's requests are the rate times `steady_s`, 8 seconds here, and not times
/// `restart_span_s`, 4 seconds: the file of 24 lines is taken, and its first 12 under a header
/// of 12 requests are refused.
#[test]
fn a_rate_that_does_not_divide_a_second_is_held_to_the_floor_of_each_offset() {
    let slow = WORKLOAD
        .replace("\"requests_per_second\": 400", "\"requests_per_second\": 3")
        .replace("\"restart_span_s\": 8", "\"restart_span_s\": 4");
    let desk = Desk::new();
    desk.put("workload.json", &slow);
    let slow = Workload::read(slow.as_bytes()).expect("the slower workload reads");
    let lines = gate_of(&slow, SEED);
    let sent = |at: usize| fixtures::number(&lines[at], 0);
    let offsets = [1, 2, 3, 4].map(|at| sent(at) - sent(1));
    assert_eq!(offsets, [0, 333_333, 666_666, 1_000_000]);
    let ended = desk.lines(&lines, &[]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    assert_eq!(
        lines.len(),
        1 + 24,
        "3 a second for the 8 seconds of steady_s"
    );
    let mut spanned = lines[..1 + 12].to_vec();
    spanned[0] = spanned[0].replace("\"requests\":24", "\"requests\":12");
    let ended = desk.lines(&spanned, &[]);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""));
    let reason = "the header's requests are not its rate times the workload file's steady_s";
    assert!(ended.err[0].ends_with(reason), "{:?}", ended.err);

    let mut early = lines.clone();
    early[4] = with(&early[4], 0, sent(4) - 1);
    let ended = desk.lines(&early, &[]);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""));
    let reason = "sample 3: is intended off the fixed-interval schedule";
    assert!(ended.err[0].ends_with(reason), "{:?}", ended.err);
}

/// The reader draws with the workload file's weights, the large row follows its
/// `large_object_bytes`, and the record's table its sizes: under weights of 0, 1, 0 and 0 with
/// the 15,743-byte object as the large one, every line's record is 1 and the file is taken;
/// the large row's line holds the figures of `hit-latency-p99`; the record's 3,197 hits of that
/// size stand at the nearest ranks, p99.9 at rank 3,194 and below the largest; and a line that
/// names a record of weight 0 is refused by the draw.
#[test]
fn the_draw_the_large_row_and_the_table_follow_the_workload_file() {
    let narrow = WORKLOAD
        .replace("\"weights\": [1, 1, 1, 1]", "\"weights\": [0, 1, 0, 0]")
        .replace(
            "\"large_object_bytes\": 241011",
            "\"large_object_bytes\": 15743",
        );
    let desk = Desk::new();
    desk.put("workload.json", &narrow);
    let narrow = Workload::read(narrow.as_bytes()).expect("the narrower workload reads");
    let lines = gate_of(&narrow, SEED);
    assert!(lines[0].contains("\"weights\":[0,1,0,0]"), "{}", lines[0]);
    let drawn = lines[1..].iter().all(|line| member(line, 4) == "1");
    assert!(drawn, "every request draws the one record of weight");
    let path = desk.path("narrow.json");
    let ended = desk.lines(&lines, &["--record", path.to_str().expect("UTF-8")]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    let figures = |row: &str| {
        let head = format!("MEASURE {{\"target\": \"io2-served.{row}\", ");
        let line = ended.out.lines().find_map(|line| line.strip_prefix(&head));
        line.expect("the row's line").to_owned()
    };
    assert_eq!(figures("hit-latency-large-p99"), figures("hit-latency-p99"));

    let sorted = latencies(&lines[1..], 3, "\"hit\"");
    let n = sorted.len();
    let ranked = |a: usize, b: usize| sorted[(n * a).div_ceil(b) - 1];
    let (p99, p999) = (ranked(99, 100), ranked(999, 1000));
    assert_eq!((n, (n * 999).div_ceil(1000)), (3_197, 3_194));
    assert!(p999 < sorted[n - 1], "p99.9 stands below the largest");
    let record = fs::read_to_string(&path).expect("the record stands");
    let table = format!(
        "\"15743\": {{\"hits\": {{\"count\": {n}, \"p50_us\": {}, \"p90_us\": {}, \
         \"p99_us\": {p99}, \"p999_us\": {p999}}}, ",
        ranked(1, 2),
        ranked(9, 10),
    );
    assert!(record.contains(&table), "{table}\n{record}");

    let mut other = lines.clone();
    other[3] = with(&other[3], 4, 0);
    let ended = desk.lines(&other, &[]);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""));
    let reason = "sample 2: names another record than the seeded draw";
    assert!(ended.err[0].ends_with(reason), "{:?}", ended.err);
}

/// A header that plans more requests than one run of the cell plans is refused by that count
/// ahead of its lines, also where the workload file's rate and `steady_s` give the same count.
/// At 10,565 a second for 397 seconds the header's 4,194,305 requests agree with the workload
/// file and stand one above the cell's limit of 4,194,304, the smallest count above it; at
/// 10,000 a second for 800 seconds its 8,000,000 do. A plan of exactly the limit, 8,192 a
/// second for 512 seconds, passes the header, so a file that holds that header and no line is
/// refused by its count of lines. Each rate stands under the ceiling the command holds a
/// workload file to. With `--record` each refusal is the same and leaves no entry
/// at the record's path.
#[test]
fn a_plan_above_the_cell_s_request_limit_is_refused_by_its_header() {
    let desk = Desk::new();
    let header = |rate: u64, steady_s: u64| {
        let planned = format!("\"requests\":{}", rate * steady_s);
        let header = gate()[0].replace("\"rate\":400", &format!("\"rate\":{rate}"));
        vec![header.replace("\"requests\":3200", &planned)]
    };
    let above = "the header's requests are above 4194304, the most one run of the cell plans";
    for (rate, steady_s, reason) in [
        (10_565, 397, above),
        (10_000, 800, above),
        (
            8_192,
            512,
            "the file holds 0 samples where its header plans 4194304",
        ),
    ] {
        let paced = format!("\"requests_per_second\": {rate}");
        let lasting = format!("\"steady_s\": {steady_s}");
        desk.put(
            "workload.json",
            &WORKLOAD
                .replace("\"requests_per_second\": 400", &paced)
                .replace("\"steady_s\": 8", &lasting),
        );
        let ended = desk.lines(&header(rate, steady_s), &[]);
        assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{reason}");
        assert!(ended.err[0].ends_with(reason), "{:?}", ended.err);
        desk.unrecorded(&text(&header(rate, steady_s)), &ended);
    }
}

/// The reader takes a header that names the cell's large-object workload and ties no name to
/// weights: it holds the header's weights to the workload file's under either name. The file
/// of a run of that workload, with the weights 0, 0, 1 and 0, is refused by its weights beside
/// the fixture's workload file, of equal weights, with no line; with `--record` the ending is
/// the same and no entry stands at the record's path. Beside a workload file of its own
/// weights it is taken and prints the four hit-latency lines, the lines that the same samples
/// print under a header that names `request-weighted`.
///
/// The control is taken as well: the fixture's own file, of equal weights, under a header that
/// names `large-object`, beside the fixture's workload file. It prints the fixture's four
/// lines, where a reader that held the name `large-object` to the weights 0, 0, 1 and 0
/// refuses it.
#[test]
fn a_header_of_the_large_object_workload_is_taken_beside_a_workload_file_of_its_weights() {
    let weighed = WORKLOAD.replace("\"weights\": [1, 1, 1, 1]", "\"weights\": [0, 0, 1, 0]");
    let large = Workload::read(weighed.as_bytes()).expect("the large-object workload reads");
    let nominal = gate_of(&large, SEED);
    assert!(
        nominal[0].contains("\"weights\":[0,0,1,0]"),
        "{}",
        nominal[0]
    );
    // `lines` under a header that names the large-object workload, its weights as they were.
    let renamed = |lines: &[String]| {
        let mut lines = lines.to_vec();
        lines[0] = lines[0].replace(
            "\"workload\":\"request-weighted\"",
            "\"workload\":\"large-object\"",
        );
        assert!(
            lines[0].contains("\"workload\":\"large-object\""),
            "{}",
            lines[0]
        );
        lines
    };
    let lines = renamed(&nominal);
    let rows = ["p50", "p90", "p99", "large-p99"];
    let rows = rows.map(|row| format!("io2-served.hit-latency-{row}"));
    let targets = |out: &str| -> Vec<String> {
        let named = out.lines();
        let named = named.map(|line| line.split('"').nth(3).expect("a line names its target"));
        named.map(str::to_owned).collect()
    };

    let desk = Desk::new();
    let refused = desk.lines(&lines, &[]);
    assert_eq!((refused.code, refused.out.as_str()), (1, ""));
    let reason = "the header's weights are not the workload file's";
    assert!(refused.err[0].ends_with(reason), "{:?}", refused.err);
    desk.unrecorded(&text(&lines), &refused);

    let fixture = gate();
    assert!(
        fixture[0].contains("\"weights\":[1,1,1,1]"),
        "{}",
        fixture[0]
    );
    let control = desk.lines(&renamed(&fixture), &[]);
    assert_eq!(control.code, 0, "{:?}", control.err);
    assert_eq!(targets(&control.out), rows, "{}", control.out);
    let named = desk.lines(&fixture, &[]);
    assert_eq!(control.out, named.out, "the workload's name moves no line");

    desk.put("workload.json", &weighed);
    let taken = desk.lines(&lines, &[]);
    assert_eq!(taken.code, 0, "{:?}", taken.err);
    assert_eq!(targets(&taken.out), rows, "{}", taken.out);
    let named = desk.lines(&nominal, &[]);
    assert_eq!(taken.out, named.out, "the workload's name moves no line");
}

/// The two workloads a header may name are the two the cell runs. The cell's file declares its
/// table of workloads once, and the names of the table's rows, in their order, are the hit
/// gate library's [`NOMINAL`] and the reader's own [`LARGE`]. So a workload that the cell
/// alone renames, adds or drops, or a name that the reader alone changes, fails here and not
/// as a file refused behind a run on the pair.
#[test]
fn the_workloads_a_header_may_name_are_the_rows_of_the_cell_s_table() {
    let opening = "pub(super) const WORKLOADS: [Workload; 2] = [\n";
    assert_eq!(CELL.matches(opening).count(), 1, "one table of workloads");
    let table = CELL
        .split_once(opening)
        .and_then(|(_, rest)| rest.split_once("\n];\n"));
    let (table, _) = table.expect("the table closes");
    let names = table.lines();
    let names: Vec<&str> = names
        .filter_map(|line| line.trim().strip_prefix("name: \"")?.strip_suffix("\","))
        .collect();
    assert_eq!(table.matches("Workload {").count(), names.len(), "{table}");
    assert_eq!(names, [NOMINAL, LARGE]);
}

/// The samples file that the cell's simulated run writes, kept beside the cell's module: the
/// cell's case `a_simulated_run_writes_the_kept_samples_file_byte_for_byte` holds a run of 24
/// GETs at 24 a second to this text byte for byte.
const KEPT: &str =
    include_str!("../../../../kestrike/src/net/host_pair_tests/fixtures/hit-gate-samples.jsonl");

/// The command takes a samples file as the cell's own writer makes it. The kept file of the
/// cell's simulated run is read beside a workload file of the run's values, the fixture's
/// sizes and weights at 24 requests a second for one second with the run's seed 3 among its
/// seeds: exit 0 and a record of 24 hits, one for each GET of the run. Of the four hit-latency
/// rows the run's 24 samples give the median its line and each of the three others a note in
/// its line's place: a 95 percent interval of a 90th or a 99th percentile has no upper order
/// rank among 24 values, nor among the hits of the large record, which the case counts from
/// the file's own lines. The cases above make their files with the judge's draw and this
/// module's own text of
/// a line; here the cell's loop and its `write_samples` made the file, so a change of the
/// cell's header, of its line or of its stamps that the reader does not take fails here once
/// the kept file follows the cell.
///
/// The kept run is a clean one: 24 hits over the client's two request slots. It strains no
/// rule of a pass that retires an error.
#[test]
fn a_samples_file_the_cell_s_simulated_run_wrote_is_read_at_exit_0() {
    let planned = [
        (
            "\"requests_per_second\": 400,",
            "\"requests_per_second\": 24,",
        ),
        ("\"steady_s\": 8,", "\"steady_s\": 1,"),
        ("\"restart_span_s\": 8,", "\"restart_span_s\": 1,"),
        ("\"seeds\": [1, 2]", "\"seeds\": [3, 4]"),
    ];
    let workload = planned
        .iter()
        .fold(WORKLOAD.to_owned(), |text, (from, to)| {
            assert_eq!(text.matches(from).count(), 1, "{from}");
            text.replace(from, to)
        });
    let desk = Desk::new();
    desk.put("workload.json", &workload);
    let lines: Vec<String> = KEPT.lines().map(str::to_owned).collect();
    assert_eq!(text(&lines), KEPT, "the kept file's bytes");
    assert_eq!(lines.len(), 25, "the header and a line for each GET");
    let (ended, record) = recorded(&desk, &lines, "record.json");
    let named = ended.out.lines();
    let named = named.map(|line| line.split('"').nth(3).expect("a line names its target"));
    let printed = ["io2-served.hit-latency-p50"];
    assert_eq!(named.collect::<Vec<_>>(), printed, "{}", ended.out);
    // The GETs of the large record, the third of the cell's four, as the file's lines name it.
    let large = lines[1..].iter().filter(|line| member(line, 4) == "2");
    let large = large.count();
    let short = |row: &str, samples: usize| {
        format!("measure-pair: {row}: {samples} samples give no upper order rank at 95 percent")
    };
    let notes = [
        short("hit-latency-p90", 24),
        short("hit-latency-p99", 24),
        short("hit-latency-large-p99", large),
    ];
    assert_eq!(ended.err[1..], notes, "{:?}", ended.err);
    let outcomes = r#"{"hit": 24, "miss": 0, "acked": 0, "refused": 0, "error": 0}"#;
    assert_eq!(held(&record, &["outcomes"]), outcomes);
}
