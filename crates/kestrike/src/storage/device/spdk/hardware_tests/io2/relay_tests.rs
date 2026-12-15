//! The targets copies, the capture lines' names and the capture arm's part of a run's end.

use serde_json::{Value, json};

use super::super::cell::owner::Cut;
use super::super::cell::record::Ended;
use super::super::cell::samples::Samples;
use super::pass::{Flight, GAP_S};
use super::relay::{CAPTURED, Copies, NONE, SUFFIX, amended, copies, record, renamed};
use super::tenure::{Captured, SHARE_PERCENT, Spanned};

const TARGETS: &str = r#"{
 "kind": "io2",
 "targets": [
  {"id": "io2.hit-latency-p50", "unit": "ms", "value": 0.347, "runs": 5},
  {"id": "io2.hit-latency-p50-capture", "unit": "ms", "value": 0.351, "evidence": [{"record": "runs.jsonl", "id": "series-io2-1"}]},
  {"id": "io2.fill-throughput", "direction": "above", "value": 91000000},
  {"id": "io2.hit-throughput-capture", "direction": "above", "value": 1.25e9}
 ]
}"#;

fn judged(kind: &str) -> Vec<String> {
    let line = |name: &str, value: &str| {
        format!(
            "MEASURE {{\"target\": \"{kind}.{name}\", \"value\": {value}, \"low\": {value}, \"high\": {value}}}"
        )
    };
    vec![
        line("hit-latency-p50", "0.347"),
        line("hit-latency-p90", "0.420"),
        line("hit-latency-p99", "1.250"),
        line("hit-latency-large-p99", "2.500"),
        line("hit-throughput", "81920000"),
        line("first-recovered-hit", "60.000000"),
    ]
}

/// Each copy holds the file's kind. A row of a capture measure with `-capture` behind its id stands in the capture arm's copy under its twin's id, with its other members as they were, and a row of a measure of the arm "none" stands unchanged in that arm's copy. A file that is no object of a kind and of rows, or that the judge's grammar refuses (a key twice in one object, at the root or in a row of either arm or of neither, or an integer past 64 bits), gives no copy.
#[test]
fn the_targets_copies_split_the_rows_by_the_capture_suffix_and_take_it_off() {
    let Copies { none, capture } = copies(TARGETS.as_bytes()).unwrap();
    let file: Value = serde_json::from_str(TARGETS).unwrap();
    let rows = file["targets"].as_array().unwrap();
    let none: Value = serde_json::from_slice(&none).unwrap();
    assert_eq!(none, json!({"kind": "io2", "targets": [rows[0], rows[2]]}));
    let twin = |row: &Value, id: &str| {
        let mut row = row.clone();
        row["id"] = id.into();
        row
    };
    let twins = [
        twin(&rows[1], "io2.hit-latency-p50"),
        twin(&rows[3], "io2.hit-throughput"),
    ];
    let capture: Value = serde_json::from_slice(&capture).unwrap();
    assert_eq!(capture, json!({"kind": "io2", "targets": twins}));
    for copy in [&none, &capture] {
        let ids = copy["targets"].as_array().unwrap().iter();
        let suffixed = |row: &Value| row["id"].as_str().unwrap().ends_with(SUFFIX);
        assert_eq!(ids.filter(|row| suffixed(row)).count(), 0, "{copy}");
    }

    let empty = copies(br#"{"kind": "io2", "targets": []}"#).unwrap();
    let bare = br#"{"kind":"io2","targets":[]}"#.to_vec();
    assert_eq!((empty.none, empty.capture), (bare.clone(), bare));
    let unread = "the targets file: no object of a kind and of rows that each hold an id";
    for refused in [
        "",
        "[]",
        r#"{"targets": []}"#,
        r#"{"kind": "io2"}"#,
        r#"{"kind": 2, "targets": []}"#,
        r#"{"kind": "io2", "targets": {}}"#,
        r#"{"kind": "io2", "targets": [{"measure": "hit-throughput"}]}"#,
        r#"{"kind": "io2", "targets": [{"id": 7}]}"#,
        r#"{"kind": "io2", "targets": [], "notes": 1}"#,
        r#"{"kind": "io2", "targets": [{"id": "io2.hit-throughput", "value": 1}], "targets": []}"#,
        r#"{"kind": "ebs", "kind": "io2", "targets": []}"#,
        r#"{"kind": "io2", "targets": [{"id": "io2.hit-throughput", "id": "io2.fill-throughput"}]}"#,
        r#"{"kind": "io2", "targets": [{"id": "ebs.hit-throughput", "value": 1, "value": 2}]}"#,
        r#"{"kind": "io2", "targets": [{"id": "io2.hit-throughput", "value": 18446744073709551616}]}"#,
    ] {
        assert_eq!(
            copies(refused.as_bytes()),
            Err(unread.to_owned()),
            "{refused}"
        );
    }
}

/// Each copy holds the rows its arm measures and no other row of the file: a file of the case's eight rows with rows of another case's endings, of a measure neither arm measures, of a capture twin the capture arm does not measure and of another kind gives the copies of the eight rows alone. A file that lacks one of the case's rows gives a copy that lacks it.
#[test]
fn the_targets_copies_hold_the_rows_each_arm_measures_and_no_other_row() {
    let row = |id: String| json!({"id": id, "value": 1});
    let none = NONE.iter().map(|name| row(format!("io2.{name}")));
    let capture = (CAPTURED.iter()).map(|name| row(format!("io2.{name}-capture")));
    let eight: Vec<Value> = none.chain(capture).collect();
    let file = |rows: &[Value]| {
        json!({"kind": "io2", "targets": rows})
            .to_string()
            .into_bytes()
    };
    let ids = |copy: &[u8]| -> Vec<String> {
        let copy: Value = serde_json::from_slice(copy).unwrap();
        let rows = copy["targets"].as_array().unwrap().iter();
        rows.map(|row| row["id"].as_str().unwrap().to_owned())
            .collect()
    };
    let own = copies(&file(&eight)).unwrap();
    let named = |names: &[&str]| -> Vec<String> {
        names.iter().map(|name| format!("io2.{name}")).collect()
    };
    assert_eq!(ids(&own.none), named(&NONE));
    assert_eq!(ids(&own.capture), named(&CAPTURED));

    let mut more = eight.clone();
    more.insert(3, row("io2.hit-latency-p50-journal".to_owned()));
    for other in [
        "io2.hit-latency-p50-journal-capture",
        "io2.hit-latency-p90",
        "io2.fill-throughput-capture",
        "ebs.hit-throughput",
        "io2.hit-throughput-capture-capture",
    ] {
        more.push(row(other.to_owned()));
    }
    assert_eq!(copies(&file(&more)).unwrap(), own);

    let lacking = copies(&file(&eight[1..])).unwrap();
    assert_eq!(ids(&lacking.none), named(&NONE[1..]));
    assert_eq!(lacking.capture, own.capture);
}

/// Of the judge's lines the case keeps the measures its caller names, in the judge's order, each under its target's name with the caller's suffix added and with its figures as the judge printed them: for the capture arm the three measures with `-capture`.
#[test]
fn the_capture_lines_are_the_three_measures_renamed_and_nothing_else() {
    assert_eq!(
        CAPTURED,
        ["hit-latency-p50", "hit-latency-p99", "hit-throughput"]
    );
    assert_eq!(
        NONE,
        [
            "hit-latency-p50",
            "hit-latency-p99",
            "hit-throughput",
            "fill-latency-p99",
            "fill-throughput"
        ],
        "the measures of the arm none, by the judge's names"
    );
    let capture = (&CAPTURED[..], SUFFIX);
    let renamed = renamed(&judged("io2"), "io2", capture);
    let line = |name: &str, value: &str| {
        format!(
            "MEASURE {{\"target\": \"io2.{name}\", \"value\": {value}, \"low\": {value}, \"high\": {value}}}"
        )
    };
    let three = [
        line("hit-latency-p50-capture", "0.347"),
        line("hit-latency-p99-capture", "1.250"),
        line("hit-throughput-capture", "81920000"),
    ];
    assert_eq!(renamed, three);
    assert_eq!(
        super::relay::renamed(&judged("ebs"), "io2", capture),
        Vec::<String>::new()
    );
    assert_eq!(
        super::relay::renamed(&renamed, "io2", capture),
        Vec::<String>::new(),
        "no name twice"
    );
    assert_eq!(
        super::relay::renamed(&[], "io2", capture),
        Vec::<String>::new()
    );
    let other = (&["hit-latency-p90", "first-recovered-hit"][..], "-journal");
    let others = [
        line("hit-latency-p90-journal", "0.420"),
        line("first-recovered-hit-journal", "60.000000"),
    ];
    assert_eq!(
        super::relay::renamed(&judged("io2"), "io2", other),
        others,
        "a caller's own names and suffix"
    );
}

fn captured(cut: Option<&str>) -> Captured {
    let span = |phase: &'static str, length_us: u64, in_flight_us: u64| Spanned {
        phase,
        length_us,
        flight: Flight {
            in_flight_us,
            released_us: length_us - in_flight_us,
        },
    };
    Captured {
        samples: Samples::bounded(0),
        open: None,
        spans: vec![
            span("steady", 300_000_100, 300_000_100),
            span("saturation", 60_000_000, 59_999_000),
        ],
        units: 14_636,
        pace_us: 26_647,
        intact: cut.is_none(),
        cut: cut.map(Cut::new),
    }
}

fn ended(exit: i32, measures: &[&str]) -> Ended {
    let verdict = (exit == 0 && measures.is_empty()).then_some("none");
    Ended {
        exit,
        measures: measures.iter().map(|line| (*line).to_owned()).collect(),
        record: json!({"exit": exit, "measures": measures.len(), "verdict": verdict, "kind": "io2"}),
    }
}

/// The capture arm's record states the samples digest, the open, each span's length with the microseconds in flight and released, the pass's units and pace, the working values and what kept the lines back.
#[test]
fn the_capture_record_states_the_spans_the_pass_and_the_working_values() {
    let stated = record(&captured(None), Some("5a"), None, 1200);
    let expected = json!({
        "samples_sha256": "5a",
        "open": null,
        "spans": [
            {"phase": "steady", "length_us": 300_000_100u64, "in_flight_us": 300_000_100u64, "released_us": 0},
            {"phase": "saturation", "length_us": 60_000_000, "in_flight_us": 59_999_000, "released_us": 1000},
        ],
        "pass": {"units": 14_636, "pace_us": 26_647, "intact": true},
        "working": {"in_flight_share_percent": 95, "pace_gap_s": 30, "requests_per_second": 1200},
        "cut": null,
        "judge": null,
    });
    assert_eq!(stated, expected);
    assert_eq!((SHARE_PERCENT, GAP_S), (95, 30));

    let long = "x".repeat(300);
    let refused = Err("\"".repeat(300));
    let cut = record(&captured(Some(&long)), None, Some(&refused), 7);
    assert_eq!(cut["samples_sha256"], Value::Null);
    assert_eq!(cut["pass"]["intact"], false);
    assert_eq!(
        (&cut["cut"], &cut["judge"]),
        (&json!("x".repeat(256)), &json!("\"".repeat(128))),
        "each text holds 256 bytes of a JSON string's body at most"
    );
    let lines = Ok(vec!["a line".to_owned()]);
    assert_eq!(
        record(&captured(None), None, Some(&lines), 7)["judge"],
        Value::Null
    );
}

/// A run that ended with exit 0 prints the capture lines behind the arm "none"'s, each with the member, and the record's count states the lines of both arms. A run that ended otherwise prints no line. The capture arm's record stands in `RECORD` either way, as it was handed.
#[test]
fn the_capture_lines_follow_the_arm_none_s_only_in_a_run_that_ended_with_exit_0() {
    let member = ", \"members\": {\"warm_install_run\": 1048576}}";
    let none = format!("MEASURE {{\"target\": \"io2.hit-throughput\", \"value\": 9{member}");
    let lines = renamed(&judged("io2"), "io2", (&CAPTURED[..], SUFFIX));
    let stated = record(&captured(None), Some("5a"), None, 1200);

    let both = amended(ended(0, &[&none]), &lines, stated.clone(), 1 << 20);
    let membered: Vec<String> = (lines.iter())
        .map(|line| format!("{}{member}", line.strip_suffix('}').unwrap()))
        .collect();
    assert_eq!(both.measures[0], none);
    assert_eq!(both.measures[1..], membered[..]);
    assert_eq!((both.exit, &both.record["measures"]), (0, &json!(4)));
    assert_eq!(both.record["capture"], stated);

    let alone = amended(ended(0, &[]), &lines, stated.clone(), 16);
    assert_eq!(
        alone.measures.len(),
        3,
        "a targets file of capture rows alone"
    );
    assert_eq!(
        (&alone.record["measures"], &alone.record["verdict"]),
        (&json!(3), &Value::Null)
    );
    assert!(alone.measures[0].ends_with(", \"members\": {\"warm_install_run\": 16}}"));

    let down = amended(ended(0, &[&none]), &[], stated.clone(), 16);
    assert_eq!(
        (down.measures, &down.record["measures"]),
        (vec![none.clone()], &json!(1))
    );
    assert_eq!(down.record["capture"], stated);
    let unjudged = amended(ended(0, &[]), &[], stated.clone(), 16);
    assert_eq!(unjudged.record["verdict"], "none");

    let cut = amended(ended(1, &[]), &lines, stated.clone(), 16);
    assert_eq!(
        (cut.exit, cut.measures.len(), &cut.record["measures"]),
        (1, 0, &json!(0))
    );
    assert_eq!(cut.record["capture"], stated);
    assert_eq!(cut.record["kind"], "io2", "the cell's members stay");
}
