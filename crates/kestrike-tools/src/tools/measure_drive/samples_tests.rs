//! Given the values of the form's fixture rows, the samples writer writes those lines byte for
//! byte.

use std::collections::BTreeMap;

use super::samples::{Op, Outcome, Phase, Row, Samples};

/// The fixture rows of the form, with 64 digits in the place of the workload's digest.
const FIXTURE: &str = r#"{"form":2,"kind":"io2-served","seed":1,"workload_sha256":"0000000000000000000000000000000000000000000000000000000000000000","run":"fixture","members":{},"zero_unix_us":0,"caller":"polling","debug_assertions":false}
{"phase":"load","begin_us":0}
[0,0,40,"fill",0,8192,"acked",null,0,0]
{"phase":"load","end_us":50}
{"phase":"steady","begin_us":100}
[100,100,160,"get",0,8192,"hit",8240,100,0]
[1766,1770,1800,"get",1,8192,"miss",null,1768,0]
[1766,1800,1900,"fill",1,8192,"acked",null,1800,0]
{"phase":"steady","end_us":2000}
{"phase":"saturation","begin_us":2000}
[2000,2000,2050,"get",0,8192,"hit",8240,2000,0]
{"phase":"saturation","end_us":2100}
{"closed":{"hits":2,"compared_bytes":16480,"fills":2,"read_back":1}}
"#;

#[test]
fn the_samples_writer_writes_the_fixture_lines_byte_for_byte() {
    let row = |stamps: [u64; 4], op, key, outcome, compared, owner| Row {
        intended_us: stamps[0],
        start_us: stamps[1],
        end_us: stamps[2],
        op,
        key,
        bytes: 8192,
        outcome,
        compared,
        attempted_us: stamps[3],
        owner,
    };
    let hit = |stamps| row(stamps, Op::Get, 0, Outcome::Hit, Some(8240), Some(0));
    let acked = |stamps, key| row(stamps, Op::Fill, key, Outcome::Acked, None, Some(0));
    let missed = row(
        [1766, 1770, 1800, 1768],
        Op::Get,
        1,
        Outcome::Miss,
        None,
        Some(0),
    );
    let mut out = Vec::new();
    let mut samples = Samples::new(&mut out, false);
    let digest = "0".repeat(64);
    let lines = [
        samples.header("io2-served", 1, &digest, "fixture", &BTreeMap::new(), 0),
        samples.begin(Phase::Load, 0),
        samples.row(&acked([0, 0, 40, 0], 0)),
        samples.end(Phase::Load, 50),
        samples.begin(Phase::Steady, 100),
        samples.row(&hit([100, 100, 160, 100])),
        samples.row(&missed),
        samples.row(&acked([1766, 1800, 1900, 1800], 1)),
        samples.end(Phase::Steady, 2000),
        samples.begin(Phase::Saturation, 2000),
        samples.row(&hit([2000, 2000, 2050, 2000])),
        samples.end(Phase::Saturation, 2100),
        samples.closed(1),
    ];
    assert!(lines.iter().all(Result::is_ok), "{lines:?}");
    assert_eq!(String::from_utf8(out).expect("UTF-8"), FIXTURE);
    // A header with members, written by a driver built with debug assertions, and a row that no
    // owner answered, which the fixture leaves out. Under either word on the build the header
    // states the caller's form, `polling`, ahead of it.
    let mut out = Vec::new();
    let mut samples = Samples::new(&mut out, true);
    let members = BTreeMap::from([("window".to_owned(), 8), ("a \"b\"".to_owned(), 7)]);
    let refused = row([5, 6, 7, 5], Op::Get, 3, Outcome::Refused, None, None);
    let lines = [
        samples.header(
            "io2-served",
            2,
            &digest,
            "r-1",
            &members,
            1_797_300_000_000_000,
        ),
        samples.row(&refused),
    ];
    assert!(lines.iter().all(Result::is_ok), "{lines:?}");
    let text = String::from_utf8(out).expect("UTF-8");
    let (header, row) = text.split_once('\n').expect("two lines");
    let members = r#""run":"r-1","members":{"a \"b\"":7,"window":8},"zero_unix_us":1797300000000000,"caller":"polling","debug_assertions":true}"#;
    assert!(header.ends_with(members), "{header}");
    assert_eq!(row, "[5,6,7,\"get\",3,8192,\"refused\",null,5,null]\n");
}
