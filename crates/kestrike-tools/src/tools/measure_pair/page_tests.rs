//! The command on the groups of page lines around a driver's saturation span: the record's
//! `volume_page` states the pair of readings of the volume's statistics page, or each side's
//! state and reason with the note that the span has no attribution, by the first cause that
//! holds; no cause refuses the file or moves a line or a note; and a group stands at its two
//! places of a file that states counters alone. The groups are written here in the raw volume
//! case's forms, and each expected member by hand from them.

use super::super::super::driven::read;
use super::super::super::fixtures::{Desk, driver, earlier, held, recorded, rows, text};
use super::Ended;

/// The stamps on the owner's clock and the sequence number of the fixture's open reading and
/// of its close reading: `asked_us`, `returned_us` and `sequence`.
const OPEN: [u64; 3] = [7_000_100, 7_000_180, 3];
const CLOSE: [u64; 3] = [8_100_000, 8_100_090, 4];

/// The reason of each reading of the fixture that gave no page.
const REASON: &str = "the page command completed with the status word 0x0002";

/// The three lines of a reading that returned a page, `at` its bound, with its two stamps and
/// its sequence number.
fn page(at: &str, [asked_us, returned_us, sequence]: [u64; 3]) -> Vec<String> {
    vec![
        format!(
            r#"{{"page":"{at}","asked_us":{asked_us},"returned_us":{returned_us},"sequence":{sequence},"read":{{"ops":100,"bytes":409600,"time_us":5000}},"write":{{"ops":10,"bytes":40960,"time_us":700}},"exceeded":{{"volume_iops_us":1,"volume_throughput_us":2,"instance_iops_us":3,"instance_throughput_us":4}}}}"#
        ),
        r#"{"page_read_latency":[[0,100,7],[100,200,93]]}"#.to_owned(),
        r#"{"page_write_latency":[[0,100,10]]}"#.to_owned(),
    ]
}

/// The record's side of [`page`]: the members of its three lines in the lines' order.
fn paged(at: &str, [asked_us, returned_us, sequence]: [u64; 3]) -> String {
    format!(
        r#"{{"page": "{at}", "asked_us": {asked_us}, "returned_us": {returned_us}, "sequence": {sequence}, "read": {{"ops": 100, "bytes": 409600, "time_us": 5000}}, "write": {{"ops": 10, "bytes": 40960, "time_us": 700}}, "exceeded": {{"volume_iops_us": 1, "volume_throughput_us": 2, "instance_iops_us": 3, "instance_throughput_us": 4}}, "page_read_latency": [[0, 100, 7], [100, 200, 93]], "page_write_latency": [[0, 100, 10]]}}"#
    )
}

/// The one line of a reading that gave no page, `at` its bound, with its `state`.
fn pageless(at: &str, state: &str) -> Vec<String> {
    vec![format!(
        r#"{{"page":"{at}","state":"{state}","failed":"{REASON}"}}"#
    )]
}

/// The record's side of [`pageless`].
fn stated(state: &str) -> String {
    format!(r#"{{"state": "{state}", "failed": "{REASON}"}}"#)
}

/// The record's side of a place that holds no group.
const MISSING: &str = r#"{"state": "missing", "failed": null}"#;

/// The record's `volume_page` of the two sides, with the note of `cause` or `null`.
fn member(open: &str, close: &str, cause: Option<&str>) -> String {
    let note = cause.map_or("null".to_owned(), |cause| {
        format!("\"the saturation span has no attribution: {cause}\"")
    });
    format!(r#"{{"open": {open}, "close": {close}, "note": {note}}}"#)
}

/// `lines` with `group` ahead of the line at the index `at`.
fn inserted(lines: &[String], at: usize, group: &[String]) -> Vec<String> {
    let mut lines = lines.to_vec();
    lines.splice(at..at, group.iter().cloned());
    lines
}

/// `lines`, a driver's file, with the group `open` directly ahead of the saturation's opening
/// line and the group `close` directly behind its closing line.
fn around(lines: &[String], open: &[String], close: &[String]) -> Vec<String> {
    let saturation = rows(lines, "saturation");
    let behind = inserted(lines, saturation.end + 1, close);
    inserted(&behind, saturation.start - 1, open)
}

/// The command's ending on the driver's fixture with the two groups around its saturation,
/// which is exit 0, and the `volume_page` of the record it wrote.
fn recorded_around(open: &[String], close: &[String]) -> (Ended, String) {
    let desk = Desk::new();
    let (ended, record) = recorded(&desk, &around(&driver(), open, close), "record.json");
    (ended, held(&record, &["volume_page"]))
}

const MISSING_SIDE: &str = "a side is missing";
const NO_PAGE: &str = "a side holds no page";
const SWAPPED: &str = "a group stands in the other's place, which is out of order";
const STALE: &str = "the close's sequence is not above the open's, which is stale";
const UNORDERED: &str = "on the owner's clock the stamps do not run open asked, open returned, \
                         close asked, close returned, which is out of order";

/// The five states of a reading that gave no page.
const STATES: [&str; 5] = ["unanswered", "out-of-sequence", "unasked", "lost", "failed"];

/// One file for each state of the two places, under the cause its note names or `pair`: the
/// group at the open place, the group at the close place and the member the record states.
fn table() -> Vec<(&'static str, Vec<String>, Vec<String>, String)> {
    let (open, close) = (page("open", OPEN), page("close", CLOSE));
    let (opened, closed) = (paged("open", OPEN), paged("close", CLOSE));
    let noted = |open: &str, close: &str, cause| member(open, close, Some(cause));
    let mut table = vec![
        (
            "pair",
            open.clone(),
            close.clone(),
            member(&opened, &closed, None),
        ),
        (
            MISSING_SIDE,
            vec![],
            close.clone(),
            noted(MISSING, &closed, MISSING_SIDE),
        ),
        (
            MISSING_SIDE,
            open.clone(),
            vec![],
            noted(&opened, MISSING, MISSING_SIDE),
        ),
        (
            MISSING_SIDE,
            vec![],
            vec![],
            noted(MISSING, MISSING, MISSING_SIDE),
        ),
        // A missing side is the cause ahead of a side that holds no page.
        (
            MISSING_SIDE,
            vec![],
            pageless("close", "failed"),
            noted(MISSING, &stated("failed"), MISSING_SIDE),
        ),
        // A side that holds no page is the cause ahead of a group in the other's place.
        (
            NO_PAGE,
            pageless("close", "failed"),
            close.clone(),
            noted(&stated("failed"), &closed, NO_PAGE),
        ),
    ];
    // Each state at the close place and, in turn, at the open place.
    for (at, state) in STATES.into_iter().enumerate() {
        let side = stated(state);
        table.push(match at % 2 {
            0 => (
                NO_PAGE,
                open.clone(),
                pageless("close", state),
                noted(&opened, &side, NO_PAGE),
            ),
            _ => (
                NO_PAGE,
                pageless("open", state),
                close.clone(),
                noted(&side, &closed, NO_PAGE),
            ),
        });
    }
    // The two groups in each other's place: the close's lower sequence and its earlier stamps
    // stand behind the open's there as well, and the place is the cause.
    let swapped = noted(&paged("close", CLOSE), &paged("open", OPEN), SWAPPED);
    table.push((SWAPPED, close.clone(), open.clone(), swapped));
    let both_open = noted(&opened, &paged("open", CLOSE), SWAPPED);
    table.push((SWAPPED, open.clone(), page("open", CLOSE), both_open));
    // A close of the open's sequence, one of a lower one, and one whose stamps are out of
    // order as well: the sequence is the cause ahead of the stamps.
    for close in [
        [8_100_000, 8_100_090, 3],
        [8_100_000, 8_100_090, 2],
        [7_000_150, 7_000_160, 3],
    ] {
        let stale = noted(&opened, &paged("close", close), STALE);
        table.push((STALE, open.clone(), page("close", close), stale));
    }
    // The close asked ahead of the open's return, the open returned ahead of its request, and
    // the close returned ahead of its request.
    let unordered = [
        (OPEN, [7_000_179, 8_100_090, 4]),
        ([7_000_180, 7_000_100, 3], CLOSE),
        (OPEN, [8_100_090, 8_100_000, 4]),
    ];
    for (open, close) in unordered {
        let member = noted(&paged("open", open), &paged("close", close), UNORDERED);
        table.push((UNORDERED, page("open", open), page("close", close), member));
    }
    table
}

/// Holds the record's whole member of each file of the table under `cause`.
fn each(cause: &str, files: usize) {
    let table = table().into_iter().filter(|(named, ..)| *named == cause);
    let table: Vec<_> = table.collect();
    assert_eq!(table.len(), files, "the files of {cause}");
    for (_, open, close, expected) in table {
        assert_eq!(recorded_around(&open, &close).1, expected);
    }
}

#[test]
fn a_pair_of_pages_around_the_saturation_span_stands_in_the_record_with_no_note() {
    each("pair", 1);
}

/// A missing open, a missing close and both missing, and a missing side beside one that holds
/// no page.
#[test]
fn a_side_the_file_does_not_hold_is_missing_and_the_span_has_no_attribution() {
    each(MISSING_SIDE, 4);
}

/// Each of the five states, at either place, and one beside a group in the other's place.
#[test]
fn a_side_of_each_state_that_gave_no_page_leaves_the_span_without_attribution() {
    each(NO_PAGE, 6);
}

#[test]
fn two_groups_of_which_one_stands_in_the_other_s_place_are_out_of_order() {
    each(SWAPPED, 2);
}

#[test]
fn a_close_whose_sequence_is_not_above_the_open_s_is_a_stale_pair() {
    each(STALE, 3);
}

#[test]
fn stamps_that_do_not_run_in_the_owner_s_order_are_out_of_order() {
    each(UNORDERED, 3);
}

/// No cause refuses the file or moves a line or a note: the command's ending on each file of
/// the table is its ending on the fixture, which holds no group.
#[test]
fn no_state_of_the_two_groups_moves_a_measure_line_or_a_note() {
    let base = Desk::new().lines(&driver(), &[]);
    assert_eq!(base.code, 0, "{:?}", base.err);
    assert!(base.out.lines().count() > 0, "the fixture gives lines");
    assert!(base.out.lines().all(|line| line.starts_with("MEASURE ")));
    for (cause, open, close, _) in table() {
        assert_eq!(recorded_around(&open, &close).0, base, "{cause}");
    }
}

/// A group stands directly ahead of the saturation's opening line and directly behind its
/// closing line, once at each, in a file that states counters. A group at another place, a
/// second one at its place, one in a file of the earlier form, a line with another word of
/// `page` or of `state` and a line of another order are each refused at that line as a line
/// outside the form is; a page's first line with no line of its bins behind it is refused at
/// the line that stands there.
#[test]
fn a_group_stands_at_its_two_places_of_a_file_that_states_counters_alone() {
    let driver = driver();
    let (open, close) = (page("open", OPEN), page("close", CLOSE));
    let saturation = rows(&driver, "saturation");
    let (opening, closing) = (saturation.start - 1, saturation.end);
    let early = earlier(&driver);
    let early_opening = rows(&early, "saturation").start - 1;
    let twice = |group: &[String]| [group, group].concat();
    let reordered = open[0].replacen(
        r#""page":"open","asked_us":7000100,"#,
        r#""asked_us":7000100,"page":"open","#,
        1,
    );
    assert_ne!(reordered, open[0]);
    let unadmitted = "is no phase line the file's order admits";
    let bins =
        |name: &str| format!("is no line {name} of at most 64 bins behind a reading's counters");
    for (lines, line, refusal) in [
        (
            around(&early, &open, &[]),
            early_opening + 1,
            unadmitted.to_owned(),
        ),
        (
            around(&driver, &twice(&open), &close),
            opening + 4,
            unadmitted.to_owned(),
        ),
        (
            around(&driver, &open, &twice(&close)),
            closing + 8,
            unadmitted.to_owned(),
        ),
        // Ahead of the read-back's opening line, and behind the saturation's.
        (
            inserted(&driver, opening - 2, &open),
            opening - 1,
            unadmitted.to_owned(),
        ),
        (
            inserted(&driver, opening + 1, &open),
            opening + 2,
            unadmitted.to_owned(),
        ),
        (
            around(&driver, &[], &pageless("close", "stalled")),
            closing + 2,
            unadmitted.to_owned(),
        ),
        (
            around(&driver, &pageless("middle", "failed"), &[]),
            opening + 1,
            unadmitted.to_owned(),
        ),
        (
            around(&driver, &[reordered], &[]),
            opening + 1,
            unadmitted.to_owned(),
        ),
        (
            around(&driver, &open[..1], &[]),
            opening + 2,
            bins("page_read_latency"),
        ),
        (
            around(&driver, &open[..2], &[]),
            opening + 3,
            bins("page_write_latency"),
        ),
    ] {
        let refused = read(text(&lines).as_bytes()).expect_err("the file is refused");
        assert_eq!(refused, format!("line {line}: {refusal}"));
    }
}
