//! The cases of the arrival's form, on open parts made row by row: each form by the walk's rule, the tie at the
//! microsecond of an end, the share's rounding and its count, the rows each figure takes and the sentences word
//! for word.

use super::{IDLE_US, notes};
use crate::heap::limited;
use crate::tools::measure_raw_pair::derive::Roomless;
use crate::tools::measure_raw_pair::raw::tests::{
    overdue, page_lines, paged, part, read as taken, samples, silent, silent_from, started,
    workload,
};
use crate::tools::measure_raw_pair::raw::{Sample, Which};

/// The sentence that says what the figures are.
const WHAT: &str = "arrival: the volume's open part by body size, an observation that enters no line and no record: beside is read from requests and not from commands, so a large hit counts as holding between two of its commands, and none in flight says that no sampled request, a row of the part, was in flight";

/// A read of `class` that started `lag_us` behind its intended send and ended `ok`.
fn read(start_us: u64, end_us: u64, lag_us: u64, class: u8) -> Sample {
    started(
        start_us,
        end_us,
        end_us - start_us + lag_us,
        (class, false, true),
    )
}

/// The sentences of an open part of `rows`, which stand in the order they started, of a run that held no read
/// and whose file states each failed page line's state.
fn stated(bodies: &[u64], rows: Vec<Sample>) -> Vec<String> {
    let end_us = rows.iter().map(Sample::end_us).max().unwrap_or(1000);
    let open = part("open", 0, (1000, end_us), rows);
    notes(bodies, &open, false, false).expect("the lists of the reads' figures find memory")
}

/// Twelve rows in the order they started, by the greatest end of the rows before each. The first read has no
/// predecessor. The second starts 200 microseconds below the first's end: beside. The third starts at the
/// microsecond of the second's end, which has ended by then: a gap of 0, short. The fourth starts 249 behind
/// the third's end: short; the fifth 250 behind the fourth's: idle. A write follows, in flight from 2,900 to
/// 3,900, and stands in no figure. Two reads start inside it, the second behind the first one's end at 3,100:
/// both beside, since the write is the greatest end before them. A read that ended otherwise follows 300
/// behind the write: it stands in no form's count, in the count of reads that ended otherwise and, as the
/// latest end, ahead of the next read, which starts 100 behind it: short, where the write's end would give 500.
/// The next read starts 550 behind that one: idle. The last row is the one read of the second body size, 700
/// behind: idle, and not first. So the first size holds 3 beside (spans 300, 100 and 100), 3 short (200, 51
/// and 50), 2 idle (350 and 300) and 1 first (400): its medians are 100, 51, 300 and 400 by nearest rank, and
/// 2 idle of the 8 reads that ended `ok` with a known form is 0.250: the read that ended otherwise stands in
/// neither count. Its ten reads' lags are 0 to 8 and the 100 of the read that ended otherwise:
/// the median is the fifth, 4, and the p99 and the greatest are 100; the write's lag of 1,000 stands in none.
#[test]
fn each_read_arrives_by_the_greatest_end_of_the_rows_before_it() {
    assert_eq!(IDLE_US, 250);
    let failed = started(4200, 4300, 200, (0, false, false));
    let write = started(2900, 3900, 2000, (0, true, true));
    let rows = vec![
        read(1000, 1400, 0, 0),
        read(1200, 1500, 1, 0),
        read(1500, 1700, 2, 0),
        read(1949, 2000, 3, 0),
        read(2250, 2600, 4, 0),
        write,
        read(3000, 3100, 5, 0),
        read(3500, 3600, 6, 0),
        failed,
        read(4400, 4450, 7, 0),
        read(5000, 5300, 8, 0),
        read(6000, 6900, 20, 1),
    ];
    let first = "arrival: 100 bytes: beside a request in flight 3 hits, median 100 us; behind a gap shorter than 250 microseconds with none in flight 3 hits, median 51 us; idle behind 250 microseconds or more with none in flight 2 hits, median 300 us; first or with an unknown predecessor 1 hits, median 400 us; idle share 0.250 of the 8 successful reads whose form is known; ended otherwise 1; lag of a start behind its intended time, median 4 us, p99 100 us, greatest 100 us";
    let second = "arrival: 200 bytes: beside a request in flight 0 hits, median none; behind a gap shorter than 250 microseconds with none in flight 0 hits, median none; idle behind 250 microseconds or more with none in flight 1 hits, median 900 us; first or with an unknown predecessor 0 hits, median none; idle share 1.000 of the 1 successful reads whose form is known; ended otherwise 0; lag of a start behind its intended time, median 20 us, p99 20 us, greatest 20 us";
    assert_eq!(stated(&[100, 200], rows), [WHAT, first, second]);
}

/// The figures of one body size, behind the size and its colon, of the sentence `at` of `sentences`.
fn figures(sentences: &[String], at: usize) -> &str {
    let sentence = sentences[at].strip_prefix("arrival: ");
    let figures = sentence.and_then(|sentence| sentence.split_once(" bytes: "));
    figures.expect("a sentence of a body size").1
}

/// The idle share is the idle reads over the successful reads whose form is known, as a decimal of three
/// places rounded down, ahead of that count: 2 idle of 3 known print 0.666 of the 3 and 1 of 3 prints 0.333,
/// the first read standing in neither count. A size whose one
/// read is the part's first holds no arrival of a known form, and its sentence says that none is known in the
/// share's place. The classes of one
/// body size are one size: the reads of the two classes of 100 bytes are counted together, in the sentence of
/// their size, which stands once. A size with no read holds no figure. A part that opens with a write holds no
/// first read: the read behind it has a predecessor.
#[test]
fn the_idle_share_rounds_down_and_the_classes_of_one_body_size_are_one_size() {
    let thirds = |gap: u64, span: u64| {
        let start_us = 3100 + gap;
        let rows = vec![
            read(1000, 1100, 0, 0),
            read(2000, 2100, 0, 1),
            read(3000, 3100, 0, 0),
            read(start_us, start_us + span, 0, 1),
        ];
        stated(&[100, 100, 200], rows)
    };
    let (two, one) = (thirds(250, 100), thirds(249, 51));
    assert_eq!((two.len(), one.len()), (3, 3), "one sentence for each size");
    let share = |known: &str, idle: &str, short: &str| {
        format!(
            "beside a request in flight 0 hits, median none; behind a gap shorter than 250 microseconds with none in flight {short}; idle behind 250 microseconds or more with none in flight {idle}; first or with an unknown predecessor 1 hits, median 100 us; idle share {known} of the 3 successful reads whose form is known; ended otherwise 0; lag of a start behind its intended time, median 0 us, p99 0 us, greatest 0 us"
        )
    };
    let none = "0 hits, median none";
    assert_eq!(
        figures(&two, 1),
        share("1.000", "3 hits, median 100 us", none)
    );
    // The fourth read starts 249 microseconds behind the third's end and lasts 51.
    assert_eq!(
        figures(&one, 1),
        share("0.666", "2 hits, median 100 us", "1 hits, median 51 us")
    );
    let empty = "beside a request in flight 0 hits, median none; behind a gap shorter than 250 microseconds with none in flight 0 hits, median none; idle behind 250 microseconds or more with none in flight 0 hits, median none; first or with an unknown predecessor 0 hits, median none; no successful read's form is known, so no idle share is given; ended otherwise 0; lag of a start behind its intended time, median none, p99 none, greatest none";
    assert_eq!(figures(&two, 2), empty);
    let third = vec![
        read(1000, 1100, 0, 0),
        read(1100, 1200, 0, 0),
        read(1500, 1600, 0, 0),
        read(1700, 1800, 0, 0),
    ];
    let third = stated(&[100], third);
    assert!(
        figures(&third, 1)
            .contains("; idle share 0.333 of the 3 successful reads whose form is known;"),
        "{}",
        figures(&third, 1)
    );
    let lone = stated(&[100, 200], vec![read(1000, 1100, 0, 1)]);
    let first = "first or with an unknown predecessor 1 hits, median 100 us; no successful read's form is known, so no idle share is given;";
    assert!(figures(&lone, 2).contains(first), "{}", figures(&lone, 2));
    assert_eq!(figures(&lone, 1), empty);
    let write = started(1000, 1100, 100, (0, true, true));
    let behind = stated(&[100], vec![write, read(1050, 1200, 0, 0)]);
    let beside = "beside a request in flight 1 hits, median 150 us;";
    assert!(
        figures(&behind, 1).starts_with(beside)
            && figures(&behind, 1).contains("predecessor 0 hits")
    );
}

/// The first sentence names a page command the rows do not show as it names a held read. The open part of a
/// file whose first reading did not return, or came out of sequence, began behind that reading, so one page
/// command may have stood unanswered beside its rows, and the sentence says so. It says nothing of the kind
/// where every reading returned a page; where the part's own close reading failed for another reason, which
/// leaves the case asking pages; and where a later reading, the close reading of `read-1`,
/// came out of sequence: the open part had ended by then. A print that named the command for every part
/// with a reading that gave no page fails the second of these.
#[test]
fn the_first_sentence_names_a_page_command_that_may_stand_beside_the_part_s_rows() {
    let command = "; the part began behind a reading of the statistics page that did not return or came out of sequence, so one page command may have stood unanswered beside its rows, which is no row and stands in no form: each form is of the rows alone and none says that the volume was idle";
    let bodies = workload().object_bytes().to_vec();
    let first = |text: &str| {
        let raw = taken(Which::Volume, text).unwrap();
        let notes = notes(&bodies, raw.open(), false, raw.open_unread());
        notes.unwrap()[0].clone()
    };
    let plain = samples(Which::Volume, 3);
    let late = "the reading asked at 994 did not return inside 1000000 microseconds";
    let stray = "the reading came out of sequence, as number 7 behind number 5";
    let words = ["not ended", "ended", "ended", "ended"];
    for file in [
        silent(&overdue(), ("unanswered", late), words),
        silent(&plain, ("out-of-sequence", stray), words),
    ] {
        assert_eq!(first(&file), format!("{WHAT}{command}"));
    }
    let closed = page_lines("close", (6_021_001, 6_021_002, 2));
    let status = "{\"page\":\"close\",\"state\":\"failed\",\"failed\":\"the page command completed with the status word 0x0004\"}\n";
    let failed = paged(&plain).replacen(&closed, status, 1);
    assert!(failed.contains(status));
    let later = silent_from(&plain, 3, ("out-of-sequence", stray), &words[1..]);
    for file in [paged(&plain), failed, later] {
        assert_eq!(first(&file), WHAT);
    }
}

/// A size's list of lags takes its room as it grows, by a reservation that can fail. The
/// fixture's volume holds 577 and 690 reads of two of its body sizes, whose lags ask at the 513th for the
/// room of 1,024: under an allocator that refuses a request of those 8,192 bytes the form ends at a list of
/// 512 members, where a growth that cannot fail would end the process, and under one that takes them the
/// form is the one given under no limit. A size's lists of spans grow through the same function and hold no
/// more members than its lags, which are kept first, so no limit refuses a span's room ahead of a lag's:
/// the function's own case in the derivation's cases holds what they stand on.
#[test]
fn a_list_of_the_reads_figures_that_finds_no_memory_ends_the_arrival_s_form() {
    let bodies = workload().object_bytes().to_vec();
    let raw = taken(Which::Volume, &samples(Which::Volume, 3)).unwrap();
    let formed = |limit: usize| limited(limit, || notes(&bodies, raw.open(), false, false));
    assert_eq!(formed(8191), Err(Roomless(512)));
    let whole = formed(usize::MAX).expect("the form under no limit");
    assert_eq!((whole.len(), formed(8192)), (5, Ok(whole)));
}
