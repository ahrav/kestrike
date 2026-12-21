//! Given the values of the form's fixture rows, the samples writer writes those lines byte for
//! byte, and a header's `patches` as its caller states them.

use std::collections::BTreeMap;

use super::samples::{Op, Outcome, Pair, Patches, Phase, Row, Samples};

/// The fixture rows of the form, with 64 digits in the place of the workload's digest. The run's
/// fifth admitted call is the read-back of the steady fill, which writes no row, so the rows'
/// `order` passes over 4.
const FIXTURE: &str = r#"{"form":2,"kind":"io2-served","seed":1,"workload_sha256":"0000000000000000000000000000000000000000000000000000000000000000","run":"fixture","members":{},"zero_unix_us":0,"patches":null,"caller":"polling","debug_assertions":false}
{"phase":"load","begin_us":0}
[0,0,40,"fill",0,8192,"acked",null,0,0,0,1,null]
{"phase":"load","end_us":50}
{"phase":"steady","begin_us":100}
[100,100,160,"get",0,8192,"hit",8240,100,0,1,1,130]
[1766,1770,1800,"get",1,8192,"miss",null,1768,0,2,1,null]
[1766,1800,1900,"fill",1,8192,"acked",null,1800,0,3,1,1850]
{"phase":"steady","end_us":2000}
{"phase":"saturation","begin_us":2000}
[2000,2000,2050,"get",0,8192,"hit",8240,2000,0,5,1,null]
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
        order: 0,
        in_flight: 1,
        engine_us: None,
    };
    // A row of the fixture with its place among the run's admitted calls and the instant of the
    // engine's admission, where the client reported one.
    let admitted = |row: Row, order, engine_us| Row {
        order,
        engine_us,
        ..row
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
    let mut samples = Samples::new(&mut out, false, None);
    let digest = "0".repeat(64);
    let lines = [
        samples.header("io2-served", 1, &digest, "fixture", &BTreeMap::new(), 0),
        samples.begin(Phase::Load, 0),
        samples.row(&acked([0, 0, 40, 0], 0)),
        samples.end(Phase::Load, 50),
        samples.begin(Phase::Steady, 100),
        samples.row(&admitted(hit([100, 100, 160, 100]), 1, Some(130))),
        samples.row(&admitted(missed, 2, None)),
        samples.row(&admitted(acked([1766, 1800, 1900, 1800], 1), 3, Some(1850))),
        samples.end(Phase::Steady, 2000),
        samples.begin(Phase::Saturation, 2000),
        samples.row(&admitted(hit([2000, 2000, 2050, 2000]), 5, None)),
        samples.end(Phase::Saturation, 2100),
        samples.closed(1),
    ];
    assert!(lines.iter().all(Result::is_ok), "{lines:?}");
    assert_eq!(String::from_utf8(out).expect("UTF-8"), FIXTURE);
    // A header with members, written by a driver built with debug assertions whose caller
    // states both pairs of the patch set, and a row that no owner answered, admitted beside two
    // others, which the fixture leaves out. Under either word on the build the header states
    // the caller's form, `polling`, ahead of it.
    let (install, commit) = ("1a".repeat(32), "2b".repeat(32));
    let client = Pair::new(Some(&install), &commit).expect("two digests");
    let owner = Pair::new(None, &commit).expect("a commit's digest");
    let patches = Patches {
        client: client.clone(),
        owner: Some(owner),
    };
    let mut out = Vec::new();
    let mut samples = Samples::new(&mut out, true, Some(&patches));
    let members = BTreeMap::from([("window".to_owned(), 8), ("a \"b\"".to_owned(), 7)]);
    let refused = Row {
        in_flight: 3,
        ..admitted(
            row([5, 6, 7, 5], Op::Get, 3, Outcome::Refused, None, None),
            9,
            Some(6),
        )
    };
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
    let members = format!(
        r#""run":"r-1","members":{{"a \"b\"":7,"window":8}},"zero_unix_us":1797300000000000,"patches":{{"client":{{"install":"{install}","commit":"{commit}"}},"owner":{{"install":null,"commit":"{commit}"}}}},"caller":"polling","debug_assertions":true}}"#
    );
    assert!(header.ends_with(&members), "{header}");
    assert_eq!(
        row,
        "[5,6,7,\"get\",3,8192,\"refused\",null,5,null,9,3,6]\n"
    );
    // A caller whose run's order states no pair for the owner.
    let unstated = Patches {
        client,
        owner: None,
    };
    let mut out = Vec::new();
    let mut samples = Samples::new(&mut out, false, Some(&unstated));
    let written = samples.header("io2", 2, &digest, "r-1", &BTreeMap::new(), 0);
    assert!(written.is_ok(), "{written:?}");
    let header = String::from_utf8(out).expect("UTF-8");
    let patches = format!(
        r#""patches":{{"client":{{"install":"{install}","commit":"{commit}"}},"owner":null}},"caller":"polling","debug_assertions":false}}"#
    );
    assert!(header.trim_end().ends_with(&patches), "{header}");
}

/// A pair holds each digest in the one form the header writes, 64 lowercase hexadecimal digits:
/// a text of another length, an upper-case digit and a letter past `f` are each refused, with
/// the name of the digest, so no caller's text stands in a header in a digest's place.
#[test]
fn a_pair_takes_a_digest_of_64_lowercase_hexadecimal_digits_alone() {
    let digest = "0f".repeat(32);
    assert!(Pair::new(Some(&digest), &digest).is_ok());
    assert!(Pair::new(None, &digest).is_ok());
    let others = [
        digest[1..].to_owned(),
        format!("{digest}0"),
        digest.to_uppercase(),
        digest.replacen('f', "g", 1),
        String::new(),
    ];
    let unformed = |name: &str| format!("{name} is not 64 lowercase hexadecimal digits");
    for other in &others {
        let install = Pair::new(Some(other), &digest);
        assert_eq!(install, Err(unformed("install")), "{other:?}");
        let commit = Pair::new(Some(&digest), other);
        assert_eq!(commit, Err(unformed("commit")), "{other:?}");
        // The install's digest is named ahead of the commit's.
        let both = Pair::new(Some(other), other);
        assert_eq!(both, Err(unformed("install")), "{other:?}");
    }
}
