//! P4 ONE-ROW on the stand-in: the file of a run holds the header, the three phases and the
//! closing line in the form of the samples file, one row for each request and fill with its stamps
//! in order on a clock that reads 0 as the driver starts, and the outcome the client decided. The
//! closed loops hold `concurrency` requests in flight and never more.

use super::support_tests::{
    Asked, CONCURRENCY, Case, Change, File, MEMBER, POPULATION, Rig, Sample, UNIX_US, WORKLOAD,
    content, drive, owner,
};
use super::{Decision, TURN_US};
use crate::measure::sha256;

/// A row of a closed loop: its intended time and its first attempt are its start.
fn closed_loop(row: &Sample) -> bool {
    row.intended_us == row.start_us && row.attempted_us == row.start_us
}

/// What a row holds of its tape row: the key, the body size and, for a hit, every byte compared.
fn holds(row: &Sample, asked: &Asked, op: &str, outcome: &str) {
    let compared = (outcome == "hit").then_some((asked.metadata + asked.body) as u64);
    let found = (row.op.as_str(), row.outcome.as_str(), row.key);
    assert_eq!(found, (op, outcome, asked.key), "{}", row.line);
    let sizes = (row.bytes, row.compared);
    assert_eq!(sizes, (asked.body as u64, compared), "{}", row.line);
}

/// The counts the rows of `file` give for the closing line's `hits`, `compared_bytes` and `fills`.
fn counted(file: &File) -> [u64; 3] {
    let rows = || file.spans.iter().flat_map(|span| &span.rows);
    let hits = rows().filter(|row| row.outcome == "hit").count() as u64;
    let compared = rows().filter_map(|row| row.compared).sum();
    let fills = rows().filter(|row| row.op == "fill" && row.outcome == "acked");
    [hits, compared, fills.count() as u64]
}

#[test]
fn the_file_of_a_run_holds_the_three_phases_one_row_for_each_request_and_fill_and_its_counts() {
    let case = Case::new();
    let mut rig = Rig::default();
    let (file, ended) = case.run(&mut rig, drive);
    assert!(ended.is_ok(), "{ended:?}");
    // The header holds the client's member and its wall clock, read as the driver starts.
    let digest = sha256::hex(WORKLOAD.as_bytes());
    let (member, number) = MEMBER;
    let header = format!(
        "{{\"form\":2,\"kind\":\"io2\",\"seed\":1,\"workload_sha256\":\"{digest}\",\"run\":\"case\",\"members\":{{\"{member}\":{number}}},\"zero_unix_us\":{UNIX_US}}}"
    );
    assert_eq!(file.lines[0], header);
    let names: Vec<&str> = file.spans.iter().map(|span| span.name.as_str()).collect();
    assert_eq!(names, ["load", "steady", "saturation"]);
    // The sample clock reads 0 as the driver starts, whatever the client's clock reads there.
    assert_eq!(file.span("load").begin_us, 0);
    let mut clock_us = 0;
    for span in &file.spans {
        let end_us = span.end_us.expect("each phase closes");
        assert!(clock_us <= span.begin_us && span.begin_us <= end_us);
        clock_us = end_us;
        for row in &span.rows {
            let stamps = [row.intended_us, row.attempted_us, row.start_us, row.end_us];
            assert!(stamps.is_sorted(), "{}", row.line);
            assert!(span.begin_us <= row.intended_us && row.end_us <= end_us);
            assert_eq!(row.owner, owner(row.key), "{}", row.line);
        }
    }
    let load = &file.span("load").rows;
    assert_eq!(load.len(), case.load.len());
    for (row, asked) in load.iter().zip(&case.load) {
        holds(row, asked, "fill", "acked");
        assert!(closed_loop(row), "{}", row.line);
    }
    // A steady request of a loaded key hits, and one of a key above them misses and is filled.
    let mut steady = file.span("steady").rows.iter();
    for asked in &case.steady {
        let get = steady.next().expect("a GET row for each request");
        if asked.key < POPULATION {
            holds(get, asked, "get", "hit");
        } else {
            holds(get, asked, "get", "miss");
            let fill = steady.next().expect("a fill directly behind its miss");
            holds(fill, asked, "fill", "acked");
            let fill_stamps = (fill.intended_us, fill.attempted_us, fill.start_us);
            assert_eq!(fill_stamps, (get.intended_us, get.end_us, get.end_us));
        }
    }
    assert_eq!(steady.next(), None, "no row beside the requests and fills");
    let saturation = file.span("saturation");
    let asked = case.saturation.iter().cycle();
    assert!(saturation.rows.len() > case.saturation.len());
    for (row, asked) in saturation.rows.iter().zip(asked) {
        holds(row, asked, "get", "hit");
        assert!(closed_loop(row), "{}", row.line);
        assert!(
            row.start_us - saturation.begin_us < 1_000_000,
            "{}",
            row.line
        );
    }
    assert!(saturation.end_us.unwrap() - saturation.begin_us >= 1_000_000);
    // The closing line holds the counts the rows give.
    let rows = || file.spans.iter().flat_map(|span| &span.rows);
    let fills = rows().filter(|row| row.outcome == "acked").count() as u64;
    let misses = rows().filter(|row| row.outcome == "miss").count() as u64;
    assert_eq!(file.closed()[..3], counted(&file));
    assert_eq!(
        file.closed()[3],
        misses,
        "every miss is filled and read back"
    );
    // Every object the driver put is its key's content, by the second copy of the rule.
    assert_eq!(rig.puts.len() as u64, fills);
    let sizes = case.load.iter().chain(&case.steady);
    for (key, metadata, body) in &rig.puts {
        let asked = sizes.clone().find(|asked| asked.key == *key).unwrap();
        assert_eq!((metadata.len(), body.len()), (asked.metadata, asked.body));
        let expected = content(*key, asked.metadata + asked.body);
        assert_eq!([&metadata[..], &body[..]].concat(), expected, "key {key}");
    }
}

/// The first two words of the content of key 0, computed apart from this crate: `splitmix(0)` is
/// 0xE220A8397B1DCDAF, and the words are the first SplitMix64 outputs of that state and of the
/// state one above it.
const CONTENT_OF_KEY_0: [u64; 2] = [0xA706_DD2F_4D19_7E6F, 0x2A98_F501_AF37_E97F];

#[test]
fn the_content_of_key_0_opens_with_the_words_of_its_stream() {
    let words = CONTENT_OF_KEY_0.iter();
    let expected: Vec<u8> = words.flat_map(|word| word.to_le_bytes()).collect();
    assert_eq!(content(0, 16), expected);
    let mut rig = Rig::default();
    let case = Case::new();
    let (_, ended) = case.run(&mut rig, drive);
    assert!(ended.is_ok(), "{ended:?}");
    let (key, metadata, body) = &rig.puts[0];
    assert_eq!(*key, 0);
    assert_eq!([&metadata[..], &body[..]].concat()[..16], expected[..]);
}

#[test]
fn a_closed_loop_holds_concurrency_requests_in_flight_and_never_more() {
    let case = Case::new();
    let mut rig = Rig::default();
    let (file, ended) = case.run(&mut rig, drive);
    assert!(ended.is_ok(), "{ended:?}");
    let load = file.span("load");
    let (steady, saturation) = (file.span("steady"), file.span("saturation"));
    let read_back = file.closed()[3] as usize;
    let loops = [
        (load.begin_us..load.end_us.unwrap(), load.rows.len()),
        (steady.end_us.unwrap()..saturation.begin_us, read_back),
        (
            saturation.begin_us..saturation.end_us.unwrap(),
            saturation.rows.len(),
        ),
    ];
    for (span_us, requests) in loops {
        let turns = rig
            .turns
            .iter()
            .filter(|(at_us, _)| span_us.contains(at_us));
        let flying: Vec<usize> = turns.map(|(_, flying)| *flying).collect();
        let (last, full) = flying.split_last().expect("the loop takes a turn");
        assert!(
            full.iter().all(|flying| *flying == CONCURRENCY),
            "{flying:?}"
        );
        assert!((1..=CONCURRENCY).contains(last), "{flying:?}");
        assert_eq!(flying.iter().sum::<usize>(), requests, "{flying:?}");
    }
}

#[test]
fn a_closed_loop_offers_a_busy_request_again_and_counts_a_held_request_in_flight() {
    let case = Case::new();
    // The client is busy for the first two turns and holds the first fill for five turns.
    let mut rig = Rig::put(case.load[0].key, 0, Change::Hold(5));
    rig.busy_us = 0..2 * TURN_US;
    let (file, ended) = case.run(&mut rig, drive);
    assert!(ended.is_ok(), "{ended:?}");
    let load = file.span("load");
    assert_eq!(load.rows.len(), case.load.len());
    for (row, asked) in load.rows.iter().zip(&case.load) {
        holds(row, asked, "fill", "acked");
        assert!(closed_loop(row), "{}", row.line);
    }
    assert_eq!(load.rows[0].start_us, 2 * TURN_US);
    assert_eq!(load.rows[0].end_us - load.rows[0].start_us, 6 * TURN_US);
    let span_us = load.begin_us..load.end_us.unwrap();
    let turns = rig
        .turns
        .iter()
        .filter(|(at_us, _)| span_us.contains(at_us));
    let flying: Vec<usize> = turns.map(|(_, flying)| *flying).collect();
    // No request is in flight while the client is busy; behind that the loop is full while it
    // has a request to start, the held fill counted with the two beside it.
    assert_eq!(flying[..6], [0, 0, 3, 3, 3, 3], "{flying:?}");
    assert!(
        flying.iter().all(|flying| *flying <= CONCURRENCY),
        "{flying:?}"
    );
}

#[test]
fn a_failed_load_fill_a_refused_steady_get_and_a_saturation_miss_are_rows_and_the_file_closes() {
    let case = Case::new();
    let loaded = |asked: &&Asked| asked.key < POPULATION;
    let steady = *case
        .steady
        .iter()
        .find(loaded)
        .expect("a loaded key is read");
    let (key, place) = case.saturation_get(1);
    let plants = [
        (
            Rig::put(case.load[1].key, 0, Change::To(Decision::Failed)),
            "load",
            1,
            "fill",
            "error",
        ),
        (
            Rig::get(steady.key, 0, Change::To(Decision::Refused)),
            "steady",
            0,
            "get",
            "refused",
        ),
        (
            Rig::get(key, place, Change::To(Decision::Miss)),
            "saturation",
            1,
            "get",
            "miss",
        ),
    ];
    for (mut rig, phase, at, op, outcome) in plants {
        let (file, ended) = case.run(&mut rig, drive);
        assert!(ended.is_ok(), "{phase}: {ended:?}");
        assert!(
            file.last().starts_with("{\"closed\":"),
            "{phase}: {}",
            file.last()
        );
        assert_eq!(file.closed()[..3], counted(&file), "{phase}");
        let rows = &file.span(phase).rows;
        let found = (
            rows[at].op.as_str(),
            rows[at].outcome.as_str(),
            rows[at].compared,
        );
        assert_eq!(found, (op, outcome, None), "{}", rows[at].line);
        // The driver tries the request once and answers neither end with a fill.
        assert_eq!(
            rows[at + 1].op,
            if phase == "load" { "fill" } else { "get" }
        );
        assert_ne!(rows[at + 1].key, rows[at].key, "{}", rows[at + 1].line);
    }
}
