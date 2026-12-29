//! The command on the groups of page lines around a driver's saturation span: the record's
//! `volume_page` states the pair of readings of the volume's statistics page, or each side's
//! state and reason with the note that the span has no attribution, by the first cause that
//! holds; no cause refuses the file or moves a line or a note; a group stands at its two
//! places of a file that states counters alone; and the reader takes the groups of a file
//! that the measuring driver itself wrote, two pages and a page beside a reading that gave
//! none. The groups are written here in the raw volume
//! case's forms, and each expected member by hand from them.

use std::collections::BTreeMap;

use super::super::super::driven::read;
use super::super::super::fixtures::{Desk, driver, earlier, held, recorded, rows, text};
use super::super::super::run::Group;
use super::Ended;
use super::driver_file::taped;
use crate::tools::measure_drive::{
    Admission, Bound, Client, Counters, Decided, Phase, StandIn, drive,
};
use crate::tools::measure_raw_pair::raw;

/// One reading of the fixture that returned a page: `stamps`, its `asked_us` and `returned_us`
/// on the owner's clock and its `sequence`; `counts`, the members of its first line behind
/// the sequence number; `bins`, its two lines of bins; and `side`, the members of the record's
/// side behind the sequence number.
#[derive(Clone, Copy)]
struct Reading {
    stamps: [u64; 3],
    counts: &'static str,
    bins: [&'static str; 2],
    side: &'static str,
}

/// The fixture's open reading and its close reading. The two differ in every count: in each
/// number of the read and of the write triple, in each of the four exceeded times and in each
/// list of bins.
const OPEN: Reading = Reading {
    stamps: [7_000_100, 7_000_180, 3],
    counts: r#""read":{"ops":100,"bytes":409600,"time_us":5000},"write":{"ops":10,"bytes":40960,"time_us":700},"exceeded":{"volume_iops_us":1,"volume_throughput_us":2,"instance_iops_us":3,"instance_throughput_us":4}"#,
    bins: [
        r#"{"page_read_latency":[[0,100,7],[100,200,93]]}"#,
        r#"{"page_write_latency":[[0,100,10]]}"#,
    ],
    side: r#""read": {"ops": 100, "bytes": 409600, "time_us": 5000}, "write": {"ops": 10, "bytes": 40960, "time_us": 700}, "exceeded": {"volume_iops_us": 1, "volume_throughput_us": 2, "instance_iops_us": 3, "instance_throughput_us": 4}, "page_read_latency": [[0, 100, 7], [100, 200, 93]], "page_write_latency": [[0, 100, 10]]"#,
};
const CLOSE: Reading = Reading {
    stamps: [8_100_000, 8_100_090, 4],
    counts: r#""read":{"ops":2600,"bytes":10649600,"time_us":131000},"write":{"ops":35,"bytes":143360,"time_us":2450},"exceeded":{"volume_iops_us":11,"volume_throughput_us":22,"instance_iops_us":33,"instance_throughput_us":44}"#,
    bins: [
        r#"{"page_read_latency":[[0,100,57],[100,200,2443],[200,400,100]]}"#,
        r#"{"page_write_latency":[[0,100,31],[100,200,4]]}"#,
    ],
    side: r#""read": {"ops": 2600, "bytes": 10649600, "time_us": 131000}, "write": {"ops": 35, "bytes": 143360, "time_us": 2450}, "exceeded": {"volume_iops_us": 11, "volume_throughput_us": 22, "instance_iops_us": 33, "instance_throughput_us": 44}, "page_read_latency": [[0, 100, 57], [100, 200, 2443], [200, 400, 100]], "page_write_latency": [[0, 100, 31], [100, 200, 4]]"#,
};

/// The reason of each reading of the fixture that gave no page, but for the two that the
/// table states beside each other.
const REASON: &str = "the page command completed with the status word 0x0002";

/// The three lines of `reading`, `at` its bound.
fn page(at: &str, reading: Reading) -> Vec<String> {
    let ([asked_us, returned_us, sequence], counts) = (reading.stamps, reading.counts);
    vec![
        format!(
            r#"{{"page":"{at}","asked_us":{asked_us},"returned_us":{returned_us},"sequence":{sequence},{counts}}}"#
        ),
        reading.bins[0].to_owned(),
        reading.bins[1].to_owned(),
    ]
}

/// The record's side of [`page`]: the members of its three lines in the lines' order.
fn paged(at: &str, reading: Reading) -> String {
    let ([asked_us, returned_us, sequence], side) = (reading.stamps, reading.side);
    format!(
        r#"{{"page": "{at}", "asked_us": {asked_us}, "returned_us": {returned_us}, "sequence": {sequence}, {side}}}"#
    )
}

/// The one line of a reading that gave no page, `at` its bound, with its `state` and its
/// `reason`.
fn pageless(at: &str, state: &str, reason: &str) -> Vec<String> {
    vec![format!(
        r#"{{"page":"{at}","state":"{state}","failed":"{reason}"}}"#
    )]
}

/// The record's side of [`pageless`].
fn stated(state: &str, reason: &str) -> String {
    format!(r#"{{"state": "{state}", "failed": "{reason}"}}"#)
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
const UNPUBLISHED: &str = "a side's sequence is 0, which is no publication";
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
    let mut table = Vec::new();
    let mut row = |cause: &'static str, groups: [&[String]; 2], sides: [&str; 2]| {
        let member = member(sides[0], sides[1], (cause != "pair").then_some(cause));
        table.push((cause, groups[0].to_vec(), groups[1].to_vec(), member));
    };
    row("pair", [&open, &close], [&opened, &closed]);
    row(MISSING_SIDE, [&[], &close], [MISSING, &closed]);
    row(MISSING_SIDE, [&open, &[]], [&opened, MISSING]);
    row(MISSING_SIDE, [&[], &[]], [MISSING, MISSING]);
    // A missing side is the cause ahead of a side that holds no page, with the missing side
    // at either place, and a side that holds no page ahead of a group in the other's place.
    let failed = stated("failed", REASON);
    let misplaced = pageless("close", "failed", REASON);
    row(MISSING_SIDE, [&[], &misplaced], [MISSING, &failed]);
    let unread = pageless("open", "failed", REASON);
    row(MISSING_SIDE, [&unread, &[]], [&failed, MISSING]);
    row(NO_PAGE, [&misplaced, &close], [&failed, &closed]);
    // Each of the five states of a reading that gave no page, in two files: at the open place
    // under the word `open`, beside the close's page, and at the close place under the word
    // `close`, beside the open's page.
    for state in STATES {
        let side = stated(state, REASON);
        let group = pageless("open", state, REASON);
        row(NO_PAGE, [&group, &close], [&side, &closed]);
        let group = pageless("close", state, REASON);
        row(NO_PAGE, [&open, &group], [&opened, &side]);
    }
    // Two sides that each gave no page, of two states and of two reasons.
    let reasons = [
        "the page did not return inside the reading's bound",
        "the device left the controller",
    ];
    let groups = [
        pageless("open", "unanswered", reasons[0]),
        pageless("close", "lost", reasons[1]),
    ];
    let sides = [stated("unanswered", reasons[0]), stated("lost", reasons[1])];
    row(NO_PAGE, [&groups[0], &groups[1]], [&sides[0], &sides[1]]);
    // The two groups in each other's place, where the close's lower sequence and its earlier
    // stamps stand behind the open's as well; two groups of the word `open`; and two of the
    // word `close`, whose sequences and stamps are those of the pair.
    row(SWAPPED, [&close, &open], [&closed, &opened]);
    let (group, side) = (page("open", CLOSE), paged("open", CLOSE));
    row(SWAPPED, [&open, &group], [&opened, &side]);
    let (group, side) = (page("close", OPEN), paged("close", OPEN));
    row(SWAPPED, [&group, &close], [&side, &closed]);
    // A sequence of 0 is no publication: an open of 0 under a close of 1, which is above it
    // and in order, and a close of 0 behind an open of 3, where the sequence of 0 is the cause
    // ahead of a close's sequence that is not above the open's.
    for [open, close] in [[0, 1], [3, 0]] {
        let sequenced = |reading: Reading, sequence: u64| Reading {
            stamps: [reading.stamps[0], reading.stamps[1], sequence],
            ..reading
        };
        let (open, close) = (sequenced(OPEN, open), sequenced(CLOSE, close));
        let (groups, sides) = ([page("open", open), page("close", close)], [open, close]);
        let sides = [paged("open", sides[0]), paged("close", sides[1])];
        row(
            UNPUBLISHED,
            [&groups[0], &groups[1]],
            [&sides[0], &sides[1]],
        );
    }
    // A close of the open's sequence, one of a lower one, and one whose stamps are out of
    // order as well: the sequence is the cause ahead of the stamps.
    let stale = [[8_100_000, 8_100_090, 3], [8_100_000, 8_100_090, 2]];
    for stamps in stale.into_iter().chain([[7_000_150, 7_000_160, 3]]) {
        let close = Reading { stamps, ..CLOSE };
        let (group, side) = (page("close", close), paged("close", close));
        row(STALE, [&open, &group], [&opened, &side]);
    }
    // The close asked ahead of the open's return, the open returned ahead of its request, and
    // the close returned ahead of its request.
    let unordered = [
        (OPEN.stamps, [7_000_179, 8_100_090, 4]),
        ([7_000_180, 7_000_100, 3], CLOSE.stamps),
        (OPEN.stamps, [8_100_090, 8_100_000, 4]),
    ];
    for (open, close) in unordered {
        let open = Reading {
            stamps: open,
            ..OPEN
        };
        let close = Reading {
            stamps: close,
            ..CLOSE
        };
        let (groups, sides) = ([page("open", open), page("close", close)], [open, close]);
        let sides = [paged("open", sides[0]), paged("close", sides[1])];
        row(UNORDERED, [&groups[0], &groups[1]], [&sides[0], &sides[1]]);
    }
    table
}

/// Holds the record's whole member of each file of the table under `cause`, the members of
/// all its files at once.
fn each(cause: &str, files: usize) {
    let table = table().into_iter().filter(|(named, ..)| *named == cause);
    let table: Vec<_> = table.collect();
    assert_eq!(table.len(), files, "the files of {cause}");
    let members = table.into_iter().map(|(_, open, close, expected)| {
        let recorded = recorded_around(&open, &close).1;
        (recorded, expected)
    });
    let (recorded, expected): (Vec<String>, Vec<String>) = members.unzip();
    assert_eq!(recorded, expected);
}

#[test]
fn a_pair_of_pages_around_the_saturation_span_stands_in_the_record_with_no_note() {
    each("pair", 1);
}

/// A missing open, a missing close and both missing, and a missing side at either place beside
/// one that holds no page.
#[test]
fn a_side_the_file_does_not_hold_is_missing_and_the_span_has_no_attribution() {
    each(MISSING_SIDE, 5);
}

/// Each of the five states at the open place and at the close place, one beside a group in
/// the other's place, and two sides that each gave no page.
#[test]
fn a_side_of_each_state_that_gave_no_page_leaves_the_span_without_attribution() {
    each(NO_PAGE, 12);
}

/// The two groups in each other's place, two of the word `open` and two of the word `close`.
#[test]
fn two_groups_of_which_one_stands_in_the_other_s_place_are_out_of_order() {
    each(SWAPPED, 3);
}

/// The statistics page's first publication holds the sequence number 1, so a page that states
/// 0 is no publication: at the open under a close that is above it, and at the close, where
/// the cause stands ahead of the stale one.
#[test]
fn a_side_whose_sequence_is_0_is_no_publication_and_the_span_has_no_attribution() {
    each(UNPUBLISHED, 2);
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
/// the line that stands there; and a file that ends inside a group, behind a page's first
/// line or behind its first line of bins, is refused as a file with no closing line, with no
/// line number.
#[test]
fn a_group_stands_at_its_two_places_of_a_file_that_states_counters_alone() {
    let driver = driver();
    let (open, close) = (page("open", OPEN), page("close", CLOSE));
    let saturation = rows(&driver, "saturation");
    let (opening, closing) = (saturation.start - 1, saturation.end);
    let early = earlier(&driver);
    let early_opening = rows(&early, "saturation").start - 1;
    let twice = |group: &[String]| [group, group].concat();
    let (asked, word) = (r#""asked_us":7000100,"#, r#""page":"open","#);
    let reordered = open[0].replacen(&format!("{word}{asked}"), &format!("{asked}{word}"), 1);
    assert_ne!(reordered, open[0]);
    let refused = |lines: Vec<String>, line: usize, refusal: &str| {
        let refused = read(text(&lines).as_bytes()).expect_err("the file is refused");
        assert_eq!(refused, format!("line {line}: {refusal}"));
    };
    let unadmitted = "is no phase line the file's order admits";
    refused(around(&early, &open, &[]), early_opening + 1, unadmitted);
    refused(
        around(&driver, &twice(&open), &close),
        opening + 4,
        unadmitted,
    );
    refused(
        around(&driver, &open, &twice(&close)),
        closing + 8,
        unadmitted,
    );
    // Ahead of the read-back's opening line, and behind the saturation's.
    refused(
        inserted(&driver, opening - 2, &open),
        opening - 1,
        unadmitted,
    );
    refused(
        inserted(&driver, opening + 1, &open),
        opening + 2,
        unadmitted,
    );
    let stalled = pageless("close", "stalled", REASON);
    refused(around(&driver, &[], &stalled), closing + 2, unadmitted);
    let middle = pageless("middle", "failed", REASON);
    refused(around(&driver, &middle, &[]), opening + 1, unadmitted);
    refused(around(&driver, &[reordered], &[]), opening + 1, unadmitted);
    let bins = "of at most 64 bins behind a reading's counters";
    let (read_bins, write_bins) = ("page_read_latency", "page_write_latency");
    let first = around(&driver, &open[..1], &[]);
    refused(
        first,
        opening + 2,
        &format!("is no line {read_bins} {bins}"),
    );
    let second = around(&driver, &open[..2], &[]);
    refused(
        second,
        opening + 3,
        &format!("is no line {write_bins} {bins}"),
    );
    for held in 1..3 {
        let ends = text(&[&driver[..opening], &open[..held]].concat());
        let refused = read(ends.as_bytes()).expect_err("the file is refused");
        assert_eq!(refused, "the file holds no closing line", "{held}");
    }
}

/// The stand-in with a volume: it answers the driver's ask of the page at each bound of the
/// saturation with the lines of one group.
struct Answering {
    inner: StandIn,
    groups: [Vec<String>; 2],
}

impl Client for Answering {
    fn get(&mut self, token: u64, key: u64) -> Admission {
        self.inner.get(token, key)
    }

    fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
        self.inner.put(token, key, metadata, body)
    }

    fn poll(&mut self, decided: &mut Vec<Decided>) {
        self.inner.poll(decided);
    }

    fn members(&self) -> BTreeMap<String, u64> {
        self.inner.members()
    }

    fn now_us(&self) -> u64 {
        self.inner.now_us()
    }

    fn unix_us(&self) -> u64 {
        self.inner.unix_us()
    }

    fn bound(&mut self, phase: Phase, bound: Bound) -> Counters {
        self.inner.bound(phase, bound)
    }

    fn page(&mut self, bound: Bound) -> Option<Vec<String>> {
        Some(self.groups[usize::from(bound == Bound::End)].clone())
    }
}

/// The groups that `read` returns of the file the measuring driver writes for the tape of the
/// driver's file cases on a stand-in that answers `groups`, the open's and the close's.
fn driven_by(groups: [Vec<String>; 2]) -> [Option<Group>; 2] {
    let mut client = Answering {
        inner: StandIn::default(),
        groups,
    };
    let mut samples = Vec::new();
    let ended = drive(&mut client, &taped().1, false, None, &mut samples);
    assert!(ended.is_ok(), "{ended:?}");
    let driven = read(&samples).expect("the reader takes the driver's file");
    driven.pages
}

/// The fixture's open reading as the reader returns it.
fn opened() -> raw::Counters {
    raw::Counters {
        asked_us: 7_000_100,
        returned_us: 7_000_180,
        sequence: 3,
        read: [100, 409_600, 5_000],
        write: [10, 40_960, 700],
        exceeded: [1, 2, 3, 4],
        read_latency: vec![[0, 100, 7], [100, 200, 93]],
        write_latency: vec![[0, 100, 10]],
    }
}

/// The reader takes the groups of a file that the measuring driver itself wrote. The driver
/// runs the tape of the driver's file cases on a stand-in that answers the fixture's open
/// reading and its
/// close reading, and `read` returns the two as the groups of the file's two places, each
/// under its word with the numbers of its three lines. A writer that put a group at another
/// place, or wrote a line the reader does not take, leaves this file refused or its groups
/// other than these.
#[test]
fn the_reader_takes_the_two_groups_of_a_file_the_driver_wrote() {
    let driven = driven_by([page("open", OPEN), page("close", CLOSE)]);
    let close = raw::Counters {
        asked_us: 8_100_000,
        returned_us: 8_100_090,
        sequence: 4,
        read: [2_600, 10_649_600, 131_000],
        write: [35, 143_360, 2_450],
        exceeded: [11, 22, 33, 44],
        read_latency: vec![[0, 100, 57], [100, 200, 2_443], [200, 400, 100]],
        write_latency: vec![[0, 100, 31], [100, 200, 4]],
    };
    let groups = [(false, opened()), (true, close)].map(|(close, page)| {
        let page = Ok(page);
        Some(Group { close, page })
    });
    assert_eq!(driven, groups);
}

/// A reading that gave none reaches the record's side through the driver and the reader. At a
/// close that its command does not answer, the client of `kestrike-end-to-end` answers one
/// line of the state `unanswered` with one of four reasons, which its own cases hold to
/// these literals. The driver writes that line behind the saturation's closing line, and
/// `read` returns that side under the word `close` with its state and its reason, beside the
/// open's page. A driver that dropped a one-line group, or a reader that took the line's
/// reason for its state or read a side with no page as missing, gives other groups.
#[test]
fn the_reader_takes_a_reading_that_gave_none_of_a_file_the_driver_wrote() {
    for reason in [
        "page_command took no ask",
        "page_command passed its wait",
        "page_command ended with another status than 0",
        "page_command answered outside the form",
    ] {
        let line = format!(r#"{{"page":"close","state":"unanswered","failed":"{reason}"}}"#);
        let driven = driven_by([page("open", OPEN), vec![line]]);
        let side = Err(("unanswered".to_owned(), reason.to_owned()));
        let groups = [(false, Ok(opened())), (true, side)];
        let groups = groups.map(|(close, page)| Some(Group { close, page }));
        assert_eq!(driven, groups, "{reason}");
    }
}
