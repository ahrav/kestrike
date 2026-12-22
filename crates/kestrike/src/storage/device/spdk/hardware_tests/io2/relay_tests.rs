//! The targets copies, the capture lines' names and the capture arm's part of a run's end.

use serde_json::{Value, json};

use super::super::cell::json::{self as read, Value as Read};
use super::super::cell::ops::{Op, Outcome};
use super::super::cell::owner::{Cut, FORM, OpenRecord, Opened};
use super::super::cell::record::Ended;
use super::super::cell::samples::{FILE_LIMIT, Samples};
use super::super::cell::tools;
use super::judged::resulted;
use super::pass::{Flight, GAP_S};
use super::relay::{
    CAPTURED, Copied, Copies, Driven, NONE, Owed, Phased, REPEATED, RETIRED, SUFFIX, Saturated,
    Windowed, amended, capture_withheld, copies, copy_of, line_value, none_withheld, owed_of,
    record, renamed,
};
use super::tenure::{Captured, Counted, CutSpan, SHARE_PERCENT, Spanned};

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

/// The rows of a targets file or of a copy of one, as the cell's reader reads them.
fn rows(text: &[u8]) -> Vec<Read> {
    let Ok(Read::Object(root)) = read::parse(text) else {
        panic!("no object: {}", String::from_utf8_lossy(text));
    };
    match root.into_iter().find(|(name, _)| name == "targets") {
        Some((_, Read::Array(rows))) => rows,
        other => panic!("no rows: {other:?}"),
    }
}

#[unit_fixture]
/// The text of a row's member `id`.
fn id(row: &Read) -> String {
    let Read::Object(members) = row else {
        panic!("no object: {row:?}");
    };
    match members.iter().find(|(name, _)| name == "id") {
        Some((_, Read::Text(id))) => id.clone(),
        other => panic!("no id: {other:?}"),
    }
}

/// Each copy holds the file's kind. A row of a capture measure with `-capture` behind its id stands in the capture arm's copy under its twin's id, with its other members as they were, and a row of a measure of the arm "none" stands unchanged in that arm's copy. The copies are read here by the cell's reader and by their bytes: each row's members stand in the file's order and each number as the file spelled it. A file that is no object of a kind and of rows, or that the judge's grammar refuses (a key twice in one object, at the root or in a row of either arm or of neither, or an integer past 64 bits), gives no copy.
#[test]
fn the_targets_copies_hold_each_arm_s_rows_and_take_the_capture_suffix_off() {
    let Copies { none, capture } = copies(TARGETS.as_bytes()).unwrap();
    let file = rows(TARGETS.as_bytes());
    assert_eq!(rows(&none), [file[0].clone(), file[2].clone()]);
    let twin = |row: &Read, id: &str| {
        let Read::Object(members) = row else {
            panic!("no object: {row:?}");
        };
        let renamed = members.iter().map(|(name, value)| match name == "id" {
            true => (name.clone(), Read::Text(id.to_owned())),
            false => (name.clone(), value.clone()),
        });
        Read::Object(renamed.collect())
    };
    let twins = [
        twin(&file[1], "io2.hit-latency-p50"),
        twin(&file[3], "io2.hit-throughput"),
    ];
    assert_eq!(rows(&capture), twins);
    for copy in [&none, &capture] {
        let suffixed = rows(copy).iter().any(|row| id(row).ends_with(SUFFIX));
        assert!(!suffixed, "{}", String::from_utf8_lossy(copy));
    }
    assert_eq!(
        String::from_utf8(none).unwrap(),
        r#"{"kind":"io2","targets":[{"id":"io2.hit-latency-p50","unit":"ms","value":0.347,"runs":5},{"id":"io2.fill-throughput","direction":"above","value":91000000}]}"#
    );
    assert_eq!(
        String::from_utf8(capture).unwrap(),
        r#"{"kind":"io2","targets":[{"id":"io2.hit-latency-p50","unit":"ms","value":0.351,"evidence":[{"record":"runs.jsonl","id":"series-io2-1"}]},{"id":"io2.hit-throughput","direction":"above","value":1.25e9}]}"#
    );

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

/// Each copy holds the rows its arm measures and no other row of the file: a file of the case's eight rows with rows of the file's kind that are another case's, by their endings, of a measure neither arm measures and of a capture twin the capture arm does not measure, two rows of the journal tenure's endings among them, gives the copies of the eight rows alone. A file that lacks one of the case's rows gives a copy that lacks it.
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
    let ids = |copy: &[u8]| -> Vec<String> { rows(copy).iter().map(id).collect() };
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
        "io2.hit-throughput-journal",
        "io2.hit-throughput-capture-capture",
        "io2.hit-throughputt",
    ] {
        more.push(row(other.to_owned()));
    }
    assert_eq!(copies(&file(&more)).unwrap(), own);

    let lacking = copies(&file(&eight[1..])).unwrap();
    assert_eq!(ids(&lacking.none), named(&NONE[1..]));
    assert_eq!(lacking.capture, own.capture);
}

/// A row that is no row of the file's kind refuses the file for both arms, by the words of a refused targets file, and leaves no copy: a row of another kind, a row with no dot behind the kind, a row that ends at the dot, and a row whose name behind the dot holds a byte outside lower-case letters, digits and hyphens (a space at its end or inside it, a second dot, a capital, an underscore), each beside the case's eight rows and each by itself. The judge refuses a file with such a row, so a split that left the row out would pass a file the judge would not.
#[test]
fn a_row_that_is_no_row_of_the_file_s_kind_refuses_the_file_for_both_arms() {
    let row = |id: &str| json!({"id": id, "value": 1});
    let none = NONE.iter().map(|name| row(&format!("io2.{name}")));
    let capture = (CAPTURED.iter()).map(|name| row(&format!("io2.{name}-capture")));
    let eight: Vec<Value> = none.chain(capture).collect();
    let file = |rows: &[Value]| {
        json!({"kind": "io2", "targets": rows})
            .to_string()
            .into_bytes()
    };
    assert!(copies(&file(&eight)).is_ok(), "premise: the eight rows");
    let unread = "the targets file: no object of a kind and of rows that each hold an id";
    let wrong = [
        "ebs.hit-throughput",
        "io2hit-throughput",
        "io2",
        "io2.",
        "hit-throughput",
        "",
        "io2.hit-throughput ",
        "io2.hit throughput",
        "io2.hit.throughput",
        "io2.Hit-throughput",
        "io2.hit_throughput-capture",
    ];
    for id in wrong {
        let mut beside = eight.clone();
        beside.insert(4, row(id));
        for rows in [beside, vec![row(id)]] {
            let file = file(&rows);
            assert_eq!(copies(&file), Err(unread.to_owned()), "{id:?}");
            for arm in [Copied::None, Copied::Capture] {
                assert_eq!(copy_of(&file, arm), Err(unread.to_owned()), "{id:?}");
            }
        }
    }
}

#[unit_fixture]
/// The case's eight rows, the arm "none"'s five and the capture arm's three, each with one value.
fn eight() -> Vec<Value> {
    let row = |id: String| json!({"id": id, "value": 1});
    let none = NONE.iter().map(|name| row(format!("io2.{name}")));
    let capture = (CAPTURED.iter()).map(|name| row(format!("io2.{name}-capture")));
    none.chain(capture).collect()
}

#[unit_fixture]
/// A targets file of the kind `io2` that holds `rows`.
fn filed(rows: &[Value]) -> Vec<u8> {
    json!({"kind": "io2", "targets": rows})
        .to_string()
        .into_bytes()
}

/// A row that holds the retired member `target` refuses the file for both arms, by the split's words for it with the row's place in the file, through the pair and through each arm's copy: a row of a measure that neither arm lists, which the split leaves out of both copies where it is well formed, with the member as a text, as null and as a number, a row with the member and no `id`, and a row of each arm. Each stands beside the case's other rows and by itself. The judge refuses the whole file for such a row, so a split that left the row out would hand its two runs copies of a file the judge refuses. A row of a measure that neither arm lists, with no such member, is left out as before.
#[test]
fn a_retired_member_refuses_the_file_for_both_arms_also_on_a_row_that_neither_arm_keeps() {
    let eight = eight();
    let plain = copies(&filed(&eight)).expect("premise: the eight rows");
    let mut beside = eight.clone();
    beside.insert(4, json!({"id": "io2.origin-load", "value": 1}));
    assert_eq!(copies(&filed(&beside)), Ok(plain), "a row of neither arm");
    for retired in [
        json!({"id": "io2.origin-load", "target": "io2.origin-load", "value": 1}),
        json!({"id": "io2.origin-load", "target": null}),
        json!({"id": "io2.hit-throughput-journal", "value": 1, "target": 7}),
        json!({"target": "io2.origin-load", "value": 1}),
        json!({"id": "io2.fill-throughput", "target": "io2.fill-throughput"}),
        json!({"id": "io2.hit-throughput-capture", "target": "io2.hit-throughput"}),
    ] {
        let others = eight.iter().filter(|row| row["id"] != retired["id"]);
        let mut beside: Vec<Value> = others.cloned().collect();
        beside.insert(4, retired.clone());
        for (rows, at) in [(beside, 4), (vec![retired.clone()], 0)] {
            let file = filed(&rows);
            let refusal = Some(format!("{RETIRED}: targets[{at}]"));
            assert_eq!(copies(&file).err(), refusal, "{retired}");
            for arm in [Copied::None, Copied::Capture] {
                assert_eq!(copy_of(&file, arm).err(), refusal, "{retired}: {arm:?}");
            }
        }
    }
}

/// A row whose `id` repeats the `id` of an earlier row refuses the file for both arms, by the split's words for it with the later row's place in the file, through the pair and through each arm's copy: two rows of a measure that neither arm lists, which the split leaves out of both copies where the row stands once, two of a journal twin, and two of one arm's measure, which would stand twice in that arm's copy alone. Each pair stands apart among the case's other rows and by itself. The judge refuses the whole file for such a row. The ids are compared whole: the case's eight rows hold three measures and their twins under `-capture`, and a row beside one whose id it opens, or whose id it ends, stands as well.
#[test]
fn a_repeated_id_refuses_the_file_for_both_arms_also_on_a_row_that_neither_arm_keeps() {
    let eight = eight();
    let plain = copies(&filed(&eight)).expect("premise: the eight rows");
    let row = |id: &str, value: u64| json!({"id": id, "value": value});
    for id in [
        "io2.origin-load",
        "io2.hit-latency-p50-journal",
        "io2.fill-throughput",
        "io2.hit-throughput-capture",
    ] {
        let others = eight.iter().filter(|row| row["id"] != id);
        let mut apart: Vec<Value> = others.cloned().collect();
        apart.insert(2, row(id, 1));
        apart.push(row(id, 2));
        let last = apart.len() - 1;
        for (rows, at) in [(apart, last), (vec![row(id, 1), row(id, 1)], 1)] {
            let file = filed(&rows);
            let refusal = Some(format!("{REPEATED}: targets[{at}]"));
            assert_eq!(copies(&file).err(), refusal, "{id}");
            for arm in [Copied::None, Copied::Capture] {
                assert_eq!(copy_of(&file, arm).err(), refusal, "{id}: {arm:?}");
            }
        }
    }
    let mut unique = eight.clone();
    for id in [
        "io2.origin-load",
        "io2.origin-load-capture",
        "io2.origin-loa",
        "io2.load",
        "io2.hit-throughput-capture-capture",
    ] {
        unique.push(row(id, 1));
    }
    assert_eq!(copies(&filed(&unique)), Ok(plain), "ids that differ");
}

/// The other side of the judge's two refusals over a whole file: the fault on a row that one arm takes. Each of the case's eight rows is one arm's own: a file that lacks it gives that arm a copy that lacks it and the other arm the copy it had. With the retired member `target` on that row, where the row stands, and with the row's `id` repeated on a row at the file's end, the file is refused for both arms, by the split's words with the faulty row's place, through the pair and through each arm's copy: for the arm that takes the row and for the other arm, whose copy holds nothing of it. A split that refused the file only for the arm whose copy the row stands in would hand the other judge run a copy of a file the judge refuses whole.
#[test]
fn a_retired_member_and_a_repeated_id_on_a_row_that_one_arm_takes_refuse_the_file_for_both_arms() {
    let eight = eight();
    let plain = copies(&filed(&eight)).expect("premise: the eight rows");
    for (at, row) in eight.iter().enumerate() {
        let id = row["id"].as_str().expect("premise: an id");
        let mut lacking = eight.clone();
        lacking.remove(at);
        let lacking = copies(&filed(&lacking)).expect("premise: seven rows");
        let taken = (lacking.none != plain.none, lacking.capture != plain.capture);
        let none_s = at < NONE.len();
        assert_eq!(taken, (none_s, !none_s), "premise: {id} is one arm's row");
        let mut retired = eight.clone();
        retired[at]["target"] = json!(id);
        let mut repeated = eight.clone();
        repeated.push(json!({"id": id, "value": 2}));
        for (rows, refusal) in [
            (retired, format!("{RETIRED}: targets[{at}]")),
            (repeated, format!("{REPEATED}: targets[{}]", eight.len())),
        ] {
            let file = filed(&rows);
            assert_eq!(copies(&file), Err(refusal.clone()), "{id}");
            for arm in [Copied::None, Copied::Capture] {
                assert_eq!(copy_of(&file, arm), Err(refusal.clone()), "{id}: {arm:?}");
            }
        }
    }
}

/// A number of a targets file stands in a copy as the file spelled it, and no number or key of a row refuses a file the judge's grammar takes. A value of more digits than a binary float holds and an integer past the floats' exact range stand in the arm "none"'s copy digit for digit. A decimal past every float's range, in a capture row and in a row that neither arm measures, and a member under a key that a JSON library keeps for its own raw values, refuse nothing: the capture row stands in its copy with both, and the arm "none"'s copy is the same bytes with those rows in the file and without them.
#[test]
fn the_targets_copies_keep_each_number_as_the_file_spelled_it() {
    let none = r#"{"id":"io2.hit-throughput","value":0.1000000000000000055511151231257827,"floor":9007199254740993}"#;
    let capture = r#"{"id":"io2.hit-latency-p50-capture","value":1e400,"$serde_json::private::RawValue":"{}"}"#;
    let other = r#"{"id":"io2.hit-latency-p90","note":1e400,"$serde_json::private::Number":"7"}"#;
    let file = |rows: &[&str]| format!(r#"{{"kind":"io2","targets":[{}]}}"#, rows.join(","));
    let all = copies(file(&[none, capture, other]).as_bytes()).unwrap();
    assert_eq!(String::from_utf8(all.none.clone()).unwrap(), file(&[none]));
    let twin = capture.replace("-capture", "");
    assert_eq!(String::from_utf8(all.capture).unwrap(), file(&[&twin]));
    let alone = copies(file(&[none]).as_bytes()).unwrap();
    assert_eq!(alone.none, all.none);
}

/// One arm's copy is made by itself and takes up none of the other arm's rows: the arm "none"'s copy of a file holds no byte of a capture row, and each arm's copy is that arm's copy of the pair. A file that the grammar refuses is refused for each arm alike.
#[test]
fn one_arm_s_targets_copy_is_made_without_the_other_arm_s_rows() {
    let none = r#"{"id":"io2.hit-throughput","value":9,"note":"the arm none's"}"#;
    let capture = r#"{"id":"io2.hit-throughput-capture","value":8,"note":"the capture arm's"}"#;
    let file = |rows: &[&str]| format!(r#"{{"kind":"io2","targets":[{}]}}"#, rows.join(","));
    let both = file(&[none, capture]);
    let pair = copies(both.as_bytes()).unwrap();
    let alone = copy_of(both.as_bytes(), Copied::None).unwrap();
    let other = copy_of(both.as_bytes(), Copied::Capture).unwrap();
    assert_eq!((&alone, &other), (&pair.none, &pair.capture));
    let text = String::from_utf8(alone).unwrap();
    assert!(
        text.contains("the arm none's") && !text.contains("capture"),
        "{text}"
    );
    let text = String::from_utf8(other).unwrap();
    assert!(
        text.contains("the capture arm's") && !text.contains("none's"),
        "{text}"
    );
    let refused = br#"{"kind":"io2","targets":[{"value":1}]}"#;
    let arms = [Copied::None, Copied::Capture].map(|arm| copy_of(refused, arm));
    assert!(arms[0].is_err() && arms[0] == arms[1], "{arms:?}");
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

/// A capture tenure of two spans; the pass stood released for the saturation's last `released_us` microseconds. Each span sampled a row for each 20 microseconds: all hits but two gets refused and one that failed.
fn spanned(cut: Option<&str>, released_us: u64) -> Captured {
    let span = |phase: &'static str, length_us: u64, released_us: u64| Spanned {
        phase,
        length_us,
        flight: Flight {
            in_flight_us: length_us - released_us,
            released_us,
        },
        rows: Counted {
            completed: length_us / 20,
            hits: length_us / 20 - 3,
            refused: 2,
            failed: 1,
            ..Counted::default()
        },
        cpu_us: Some(length_us - 7),
    };
    Captured {
        samples: Samples::bounded(0),
        open: None,
        spans: vec![
            span("steady", 300_000_100, 0),
            span("saturation", 60_000_000, released_us),
        ],
        units: 14_636,
        pace_us: 26_647,
        encode_us: Some(41_000),
        intact: cut.is_none(),
        cut: cut.map(Cut::new),
        ended: None,
        cut_span: None,
    }
}

fn captured(cut: Option<&str>) -> Captured {
    spanned(cut, 1_000)
}

/// A capture tenure that stands: no cut, an intact pass and two spans held whole.
fn held() -> Captured {
    let open = OpenRecord {
        open: Opened::Cold,
        reason_code: "Open".to_owned(),
        reason: None,
        stop: None,
        generation: None,
        session: None,
        owner_file: false,
        fallback: false,
        unproven: false,
        cut: None,
    };
    Captured {
        open: Some(open),
        ..spanned(None, 0)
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

/// What a driver hands `amended` for a run of the kind `io2` with no targets file at a rate of 1,200 and a restart span of 120 seconds: `saturation` as its saturation span and `install_run` as its executable's tick.
fn driven(saturation: Option<Saturated>, install_run: usize) -> Driven {
    Driven {
        saturation,
        spans: Vec::new(),
        owed: Owed::plain("io2"),
        restart_span_s: 120,
        rate: 1200,
        install_run,
    }
}

/// The five closed spans a run's driver counts from samples whose judge prints a line of each measure of the arm "none" and of the two recovery events: an acknowledged fill in `load`, a hit and a get that missed with its acknowledged fill in `steady`, a hit in `saturation`, a hit in `restart` and an acknowledged fill in `refill`. The restart span is `restart_us` long and the refill span `refill_us`, and each of the others a second.
fn closed(restart_us: u64, refill_us: u64) -> Vec<Phased> {
    let span = |phase: &'static str, length_us: u64, (completed, hits): (u64, u64)| Phased {
        phase,
        length_us,
        rows: Counted {
            completed,
            hits,
            ..Counted::default()
        },
    };
    vec![
        span("load", 1_000_000, (1, 0)),
        span("steady", 1_000_000, (3, 1)),
        span("saturation", 1_000_000, (1, 1)),
        span("restart", restart_us, (1, 1)),
        span("refill", refill_us, (1, 0)),
    ]
}

#[unit_fixture]
/// One arm's member of a record's `arms`: printed where `withheld` is `None`, with the ids it relayed and the ids it owes.
fn arm_stated(withheld: Option<&str>, targets: &[&str], owed: &Option<Vec<String>>) -> Value {
    json!({"printed": withheld.is_none(), "withheld": withheld, "targets": targets, "owed": owed})
}

/// The three ids under which a capture arm of the kind `io2` relays its lines.
const SUFFIXED: [&str; 3] = [
    "io2.hit-latency-p50-capture",
    "io2.hit-latency-p99-capture",
    "io2.hit-throughput-capture",
];

/// The capture arm's record states the samples digest, the open, each span's length with the microseconds in flight and released, the rows it sampled with the gets among them answered with a hit, refused and failed, and the serving thread's processor microseconds, the pass's units, pace and the microseconds of the poll that encoded its cut, the working values and what kept the lines back.
#[test]
fn the_capture_record_states_the_spans_the_pass_and_the_working_values() {
    let stated = record(&captured(None), Some("5a"), None, 1200);
    let expected = json!({
        "samples_sha256": "5a",
        "open": null,
        "spans": [
            {
                "phase": "steady", "length_us": 300_000_100u64, "in_flight_us": 300_000_100u64,
                "released_us": 0, "completed": 15_000_005, "hits": 15_000_002, "refused": 2,
                "failed": 1, "cpu_us": 300_000_093u64,
            },
            {
                "phase": "saturation", "length_us": 60_000_000, "in_flight_us": 59_999_000,
                "released_us": 1000, "completed": 3_000_000, "hits": 2_999_997, "refused": 2,
                "failed": 1, "cpu_us": 59_999_993,
            },
        ],
        "cut_span": null,
        "pass": {
            "units": 14_636, "pace_us": 26_647, "encode_us": 41_000, "intact": true,
            "ended": null,
        },
        "working": {"in_flight_share_percent": 95, "pace_gap_s": 30, "requests_per_second": 1200},
        "cut": null,
        "judge": null,
    });
    assert_eq!(stated, expected);
    assert_eq!((SHARE_PERCENT, GAP_S), (95, 30));

    let long = "x".repeat(300);
    let refused = Err("\"".repeat(300));
    let cut = record(&captured(Some(&long)), None, Some(&refused), 7);
    assert_eq!(cut.get("samples_sha256"), Some(&Value::Null));
    assert_eq!(cut["pass"]["intact"], false);
    assert_eq!(
        (&cut["cut"], &cut["judge"]),
        (&json!("x".repeat(256)), &json!("\"".repeat(128))),
        "each text holds 256 bytes of a JSON string's body at most"
    );
    let lines = Ok(vec!["a line".to_owned()]);
    let judged = record(&captured(None), None, Some(&lines), 7);
    assert_eq!(judged.get("judge"), Some(&Value::Null));
}

/// A run that ended with exit 0 prints the capture lines behind the arm "none"'s, each with the member, and the record's count states the lines of both arms. A run that ended otherwise prints no line. The capture arm's record stands in `RECORD` wherever a capture tenure ran, and `arms` states for each arm whether its lines were printed and one word of why not, with the ids it relayed, none for an arm that relayed no line, and the ids it owes.
#[test]
fn the_capture_lines_follow_the_arm_none_s_only_in_a_run_that_ended_with_exit_0() {
    let member = ", \"members\": {\"warm_install_run\": 1048576}}";
    let none = format!("MEASURE {{\"target\": \"io2.hit-throughput\", \"value\": 9{member}");
    let lines = renamed(&judged("io2"), "io2", (&CAPTURED[..], SUFFIX));
    let (whole, judged_lines) = (held(), Ok(lines.clone()));
    let arm = Some((&whole, Some("5a")));
    let stated = record(&whole, Some("5a"), Some(&judged_lines), 1200);
    let owed = Owed::plain("io2");
    // The arm "none" of these runs relayed its one line or none, and the capture arm its three or none.
    let arms = |none: Option<&str>, capture: Option<&str>| {
        let relayed: &[&str] = match none {
            None => &["io2.hit-throughput"],
            Some(_) => &[],
        };
        let added: &[&str] = match capture {
            None => &SUFFIXED,
            Some(_) => &[],
        };
        json!({
            "none": arm_stated(none, relayed, &owed.none),
            "capture": arm_stated(capture, added, &owed.capture),
        })
    };

    let both = amended(
        ended(0, &[&none]),
        arm,
        Some(&judged_lines),
        driven(None, 1 << 20),
    );
    let membered: Vec<String> = (lines.iter())
        .map(|line| format!("{}{member}", line.strip_suffix('}').unwrap()))
        .collect();
    assert_eq!(both.measures[0], none);
    assert_eq!(both.measures[1..], membered[..]);
    assert_eq!((both.exit, &both.record["measures"]), (0, &json!(4)));
    assert_eq!(both.record["capture"], stated);
    assert_eq!(both.record["arms"], arms(None, None));

    let alone = amended(ended(0, &[]), arm, Some(&judged_lines), driven(None, 16));
    assert_eq!(
        alone.measures.len(),
        3,
        "a targets file of capture rows alone"
    );
    assert_eq!(
        (&alone.record["measures"], alone.record.get("verdict")),
        (&json!(3), Some(&Value::Null))
    );
    assert!(alone.measures[0].ends_with(", \"members\": {\"warm_install_run\": 16}}"));
    assert_eq!(alone.record["arms"], arms(Some("lines"), None));

    let under = captured(None);
    let down = amended(
        ended(0, &[&none]),
        Some((&under, Some("5a"))),
        None,
        driven(None, 16),
    );
    assert_eq!(
        (down.measures, &down.record["measures"]),
        (vec![none.clone()], &json!(1))
    );
    assert_eq!(
        down.record["capture"],
        record(&under, Some("5a"), None, 1200)
    );
    assert_eq!(down.record["arms"], arms(None, Some("share")));

    let refused = Err("measure-judge exited 3".to_owned());
    let unjudged = amended(ended(0, &[]), arm, Some(&refused), driven(None, 16));
    assert_eq!(unjudged.record["verdict"], "none");
    assert_eq!(unjudged.record["arms"], arms(Some("lines"), Some("judge")));

    let cut = amended(ended(1, &[]), arm, Some(&judged_lines), driven(None, 16));
    assert_eq!(
        (cut.exit, cut.measures.len(), &cut.record["measures"]),
        (1, 0, &json!(0))
    );
    assert_eq!(cut.record["capture"], stated);
    assert_eq!(cut.record["arms"], arms(Some("exit"), Some("run")));
    assert_eq!(cut.record["kind"], "io2", "the cell's members stay");

    let unrun = amended(ended(0, &[&none]), None, None, driven(None, 16));
    assert_eq!(unrun.record.get("capture"), None);
    assert_eq!(unrun.record["arms"], arms(None, Some("unrun")));
    assert_eq!(unrun.measures, vec![none]);
}

/// Of what it is handed as the capture judge's lines the case prints the capture arm's alone. Handed that judge's output as the judge printed it, with no line kept or renamed, it prints none of it: no line under the arm "none"'s names and none of a measure the capture arm did not run, and the arm reads as one whose judge printed none of its measures. Handed the kept and renamed lines with a raw line among them, it prints the three and not the raw one.
#[test]
fn the_capture_arm_prints_no_line_that_is_not_of_its_measures_under_its_suffix() {
    let none = "MEASURE {\"target\": \"io2.hit-throughput\", \"value\": 9}";
    let whole = held();
    let arm = Some((&whole, Some("5a")));
    let raw = Ok(judged("io2"));
    let unkept = amended(ended(0, &[none]), arm, Some(&raw), driven(None, 16));
    assert_eq!(
        unkept.measures,
        vec![none.to_owned()],
        "the arm none's line"
    );
    assert_eq!(unkept.record["measures"], json!(1));
    let owed = Owed::plain("io2").capture;
    let withheld = arm_stated(Some("lines"), &[], &owed);
    assert_eq!(unkept.record["arms"]["capture"], withheld);

    let mut mixed = renamed(&judged("io2"), "io2", (&CAPTURED[..], SUFFIX));
    assert_eq!(mixed.len(), 3, "premise: the three renamed lines");
    mixed.push(judged("io2")[1].clone());
    let mixed = Ok(mixed);
    let kept = amended(ended(0, &[none]), arm, Some(&mixed), driven(None, 16));
    assert_eq!(kept.measures.len(), 4, "the arm none's line and the three");
    let suffixed = |line: &String| line.contains("-capture\", \"value\": ");
    assert!(
        kept.measures[1..].iter().all(suffixed),
        "{:?}",
        kept.measures
    );
    let printed = arm_stated(None, &SUFFIXED, &owed);
    assert_eq!(kept.record["arms"]["capture"], printed);
}

/// `arms` states for each arm the target ids of the lines it relayed, in the lines' order, and the ids of the rows it owes. The arm "none" of a run with no targets file relays its judge's lines as they stand, so the lines that are no row of the arm stand among its ids, in their place; the capture arm's ids are those of the lines the case adds, under the suffix; and an arm that relayed no line states an empty list. The ids an arm owes are the ones its driver hands over: the kind's own rows for a run with no targets file, the ids of the arm's sealed copy for a run with one, and null for an arm whose copy the run did not seal.
#[test]
fn each_arm_states_the_ids_it_relayed_in_their_order_and_the_ids_it_owes() {
    let member = ", \"members\": {\"warm_install_run\": 16}}";
    let line = |name: &str| format!("MEASURE {{\"target\": \"io2.{name}\", \"value\": 9{member}");
    let names = [
        "hit-latency-p50",
        "first-recovered-hit",
        "hit-throughput",
        "origin-load",
        "refill-time",
    ];
    let lines: Vec<String> = names.iter().map(|name| line(name)).collect();
    let given: Vec<&str> = lines.iter().map(String::as_str).collect();
    let (whole, capture) = (
        held(),
        renamed(&judged("io2"), "io2", (&CAPTURED[..], SUFFIX)),
    );
    let arm = Some((&whole, Some("5a")));
    let judged_lines = Ok(capture);

    let plain = amended(ended(0, &given), arm, Some(&judged_lines), driven(None, 16));
    let relayed: Vec<String> = names.iter().map(|name| format!("io2.{name}")).collect();
    let five = [
        "io2.hit-latency-p50",
        "io2.hit-latency-p99",
        "io2.hit-throughput",
        "io2.fill-latency-p99",
        "io2.fill-throughput",
    ];
    let arms = &plain.record["arms"];
    assert_eq!(
        (&arms["none"]["targets"], &arms["none"]["owed"]),
        (&json!(relayed), &json!(five)),
        "the diagnostic lines among the arm none's, and the five rows it owes"
    );
    assert_eq!(
        (&arms["capture"]["targets"], &arms["capture"]["owed"]),
        (&json!(SUFFIXED), &json!(SUFFIXED)),
        "the three lines the case added, and the three rows the arm owes"
    );
    assert_eq!(
        Owed::plain("io2").none,
        Some(five.map(str::to_owned).to_vec())
    );

    // A run with a targets file owes the ids of the copies it sealed, and an arm whose lines were withheld relayed none.
    let sealed = Owed {
        none: Some(vec![
            "io2.hit-latency-p50".to_owned(),
            "io2.fill-throughput".to_owned(),
        ]),
        capture: None,
    };
    let handed = Driven {
        owed: sealed.clone(),
        ..driven(None, 16)
    };
    let under = captured(None);
    let withheld = amended(
        ended(0, &given[..1]),
        Some((&under, Some("5a"))),
        None,
        handed,
    );
    let stated = json!({
        "none": arm_stated(None, &["io2.hit-latency-p50"], &sealed.none),
        "capture": arm_stated(Some("share"), &[], &None),
    });
    assert_eq!(withheld.record["arms"], stated);
    let cut = amended(ended(1, &[]), arm, Some(&judged_lines), driven(None, 16));
    let arms = &cut.record["arms"];
    assert_eq!(
        (&arms["none"]["targets"], &arms["capture"]["targets"]),
        (&json!([]), &json!([])),
        "a run that ended with another exit relayed no line of either arm"
    );
}

/// The `none` arm receives the relayed lines with `warm_install_run` set to 16.
fn taken(text: &str) -> Vec<String> {
    let lines = tools::relayed(text, "io2").expect("the cell's grammar takes each line");
    let member = ", \"members\": {\"warm_install_run\": 16}}";
    let membered = |line: &String| format!("{}{member}", line.strip_suffix('}').unwrap());
    lines.iter().map(membered).collect()
}

#[unit_fixture]
/// `checked` supplies the record fields the checker expects for `io2` run `run-1`, cycle 1.
fn checked(ended: &Ended) -> Value {
    let mut record = ended.record.clone();
    record["form"] = FORM.into();
    record["run"] = "run-1".into();
    record["cycle"] = 1.into();
    // The fixture's run was given no targets file: its class is no candidate's and its targets digest is null.
    record["class"] = "baseline".into();
    record["targets_sha256"] = Value::Null;
    let marks = [
        "cut",
        "teardown",
        "unstopped",
        "release",
        "judge",
        "limit",
        "undelivered",
    ];
    for mark in marks {
        record[mark] = Value::Null;
    }
    record["kernel_read"] = "read".into();
    record["samples_sha256"] = "5a".repeat(32).into();
    let clean = json!({"hit": 0});
    record["gets_reported_from_draining"] = json!({
        "load": clean, "steady": clean, "saturation": clean, "restart": clean, "refill": clean,
    });
    record["opens"] = json!([]);
    resulted(&record.to_string(), ("run-1", 1), "io2").expect("a record the checker reads")
}

/// Each arm lists its own target IDs in print order, and the checker accepts the run even when upper bounds reach `u64::MAX` and `u64::MAX + 1`.
#[test]
fn each_arm_states_the_id_of_a_printed_line_whose_bound_lies_past_64_bits() {
    let (most, past) = ("18446744073709551615", "18446744073709551616");
    assert_eq!(most, u64::MAX.to_string());
    let line = |name: &str, high: &str| {
        format!(
            "MEASURE {{\"target\": \"io2.{name}\", \"value\": 9, \"low\": 0, \"high\": {high}}}\n"
        )
    };
    let text = [
        line("hit-latency-p50", "9"),
        line("hit-latency-p99", most),
        line("hit-throughput", past),
        line("fill-latency-p99", "9"),
        line("fill-throughput", most),
    ]
    .concat();
    let none = taken(&text);
    let given: Vec<&str> = none.iter().map(String::as_str).collect();
    let judged = tools::relayed(&text, "io2").expect("the cell's grammar takes each line");
    let capture = Ok(renamed(&judged, "io2", (&CAPTURED[..], SUFFIX)));
    let whole = held();
    let digest = "5a".repeat(32);
    let arm = Some((&whole, Some(digest.as_str())));
    // The driver hands the spans it counts from the samples of such lines: the checker holds each relayed row to an entry of its phase.
    let driven = Driven {
        spans: closed(120_000_000, 1_000_000),
        ..driven(None, 16)
    };
    let run = amended(ended(0, &given), arm, Some(&capture), driven);

    assert_eq!(run.measures[..5], none[..], "the judge's lines as printed");
    let printed: Vec<String> = (run.measures.iter())
        .map(|line| {
            let line = line.strip_prefix("MEASURE ").expect("a measure");
            let measure: Value = serde_json::from_str(line).expect("an object");
            measure["target"].as_str().expect("a target").to_owned()
        })
        .collect();
    let five: Vec<String> = NONE.iter().map(|name| format!("io2.{name}")).collect();
    let three = SUFFIXED.map(str::to_owned);
    assert_eq!(printed, [&five[..], &three[..]].concat(), "eight lines");
    let arms = &run.record["arms"];
    assert_eq!(
        (&arms["none"]["targets"], &arms["capture"]["targets"]),
        (&json!(five), &json!(three)),
        "each arm's ids are those of its printed lines, in their order"
    );
    let result = checked(&run);
    assert_eq!(
        (&result["ok"], &result["reason_code"]),
        (&json!(true), &Value::Null),
        "a relayed line of every row each arm owes"
    );
}

#[unit_fixture]
fn bound_line(name: &str, value: &str, high: &str) -> String {
    format!(
        "MEASURE {{\"target\": \"io2.{name}\", \"value\": {value}, \"low\": 0, \"high\": {high}}}\n"
    )
}

#[unit_fixture]
/// For the `none` arm of a run without a targets file whose judge printed `text`, the tuple contains `first_recovered_hit`, `refill_time`, and `seen`, in that order.
fn recovery_stated(text: &str) -> (Value, Value, Value) {
    let none = taken(text);
    let given: Vec<&str> = none.iter().map(String::as_str).collect();
    let record = amended(ended(0, &given), None, None, driven(None, 16)).record;
    let stated = |member: &str| record.get(member).cloned().expect("the member is stated");
    (
        stated("first_recovered_hit"),
        stated("refill_time"),
        stated("seen"),
    )
}

/// With `high` at `u64::MAX` or `u64::MAX + 1`, the record preserves the exact `refill_time` value and sets `seen.refill_time` to `true`, up to a figure of 2^32 seconds, the most the record's checker takes. A figure above that bound, here `u64::MAX` under the larger bound, is refused by the member's name: the record states null for it and no word of its event. Each record is handed to the checker, which prints its line for all four and restates the figure where the record states one. The driver hands each record the spans it counts from the samples of such lines ([`closed`]), with a refill span as long as the figure: the checker holds a seen refill to one.
#[test]
fn a_refill_line_whose_bound_lies_past_64_bits_keeps_its_figure_up_to_the_checker_s_bound() {
    let (most, past) = (u64::MAX.to_string(), "18446744073709551616");
    let shown = json!({"first_recovered_hit": null, "refill_time": true});
    let unknown = json!({"first_recovered_hit": null, "refill_time": null});
    let read = |value: &str, high: &str| {
        let text = [
            bound_line("hit-throughput", "9", "9"),
            bound_line("refill-time", value, high),
        ]
        .concat();
        let none = taken(&text);
        let given: Vec<&str> = none.iter().map(String::as_str).collect();
        let seconds: u64 = value.parse().expect("an integer of 64 bits");
        let driven = Driven {
            spans: closed(120_000_000, seconds.saturating_mul(1_000_000)),
            ..driven(None, 16)
        };
        let run = amended(ended(0, &given), None, None, driven);
        let result = checked(&run);
        let line = line_value(&none, "io2", ("refill-time", "refill_time"));
        (recovery_stated(&text), line, result["refill_s"].clone())
    };
    for (value, high) in [("412", most.as_str()), ("412", past), ("4294967296", past)] {
        let figure: u64 = value.parse().expect("an integer of 64 bits");
        let (stated, line, restated) = read(value, high);
        let kept = (Value::Null, json!(figure), shown.clone());
        assert_eq!(stated, kept, "the figure {value} under the bound {high}");
        assert_eq!(line, Ok(json!(figure)), "the figure {value}");
        assert_eq!(restated, json!(figure as f64), "the checker's line");
    }
    for wide in ["4294967297", most.as_str()] {
        let (stated, line, restated) = read(wide, past);
        let refused = (Value::Null, Value::Null, unknown.clone());
        assert_eq!(stated, refused, "the figure {wide} above the bound");
        let refusal = line.expect_err("a figure above the checker's bound");
        assert!(refusal.starts_with("refill_time: ") && refusal.contains(wide));
        assert_eq!(restated, Value::Null, "the checker's line states none");
    }
}

/// With `high` at `u64::MAX + 1`, the record preserves the `first_recovered_hit` value, and `seen.first_recovered_hit` is `true` below the 120 s restart span, `false` at it and null above it.
#[test]
fn a_first_hit_line_whose_bound_lies_past_64_bits_keeps_its_figure_and_seen_follows_it() {
    let past = "18446744073709551616";
    assert_eq!(driven(None, 16).restart_span_s, 120, "the span of the run");
    let read = [
        ("60", json!(true)),
        ("119", json!(true)),
        ("120", json!(false)),
        ("121", Value::Null),
    ];
    for (value, hit) in read {
        let text = [
            bound_line("hit-throughput", "9", "9"),
            bound_line("first-recovered-hit", value, past),
        ]
        .concat();
        let figure: u64 = value.parse().expect("an integer of 64 bits");
        let shown = json!({"first_recovered_hit": hit, "refill_time": false});
        assert_eq!(
            recovery_stated(&text),
            (json!(figure), Value::Null, shown),
            "the figure {value} under a bound past 64 bits"
        );
    }
}

/// When `first-recovered-hit` and `refill-time` both have `value` equal to `u64::MAX + 1`, the record contains null for both recovery values and their corresponding `seen` flags.
#[test]
fn a_recovery_line_whose_own_value_lies_past_64_bits_states_no_figure() {
    let past = "18446744073709551616";
    let text = [
        bound_line("hit-throughput", "9", "9"),
        bound_line("first-recovered-hit", past, past),
        bound_line("refill-time", past, past),
    ]
    .concat();
    let unknown = json!({"first_recovered_hit": null, "refill_time": null});
    assert_eq!(
        recovery_stated(&text),
        (Value::Null, Value::Null, unknown),
        "two figures past 64 bits"
    );
    let lines = taken(&text);
    for (measure, member) in [
        ("first-recovered-hit", "first_recovered_hit"),
        ("refill-time", "refill_time"),
    ] {
        assert_eq!(
            line_value(&lines, "io2", (measure, member)),
            Ok(Value::Null),
            "{member}: no figure of the line"
        );
    }
}

/// Recovery records null for both cases. A valid JSON string, array, object, or boolean yields a member-specific numeric error; malformed JSON yields `Ok(Value::Null)`. The other member retains its value.
#[test]
fn a_recovery_line_whose_value_is_no_number_is_refused_whatever_its_token_holds() {
    let texts = [
        r#""412""#,
        r#""4, 12""#,
        r#""4}12""#,
        r#""4\"12, ""#,
        r#""412\\""#,
        r#"[412, "]", [7]]"#,
        r#"{"seconds": 412, "of": "}"}"#,
        "true",
    ];
    for token in texts {
        let [first, refill] = recovery("60", token);
        assert_eq!(first, (json!(60), Ok(json!(60))), "the other member");
        let refusal = Err("refill_time: the judge's figure is no number".to_owned());
        assert_eq!(refill, (Value::Null, refusal), "{token}");
    }
    for token in [r#""4\q12""#, "4 12", "0412", "nul", "[412"] {
        let [first, refill] = recovery(token, "412");
        assert_eq!(first, (Value::Null, Ok(Value::Null)), "{token}");
        assert_eq!(refill, (json!(412), Ok(json!(412))), "the other member");
    }
}

/// `line_value` skips matching lines with invalid value tokens. If another member separates `target` from `value` on a matching line, `line_value` immediately returns `Ok(Value::Null)`.
#[test]
fn a_line_whose_token_the_reader_refuses_is_passed_over_for_the_next_line_of_its_head() {
    let read = |lines: &[String]| line_value(lines, "io2", ("refill-time", "refill_time"));
    let line = |value: &str| bound_line("refill-time", value, "9").trim_end().to_owned();
    let later = read(&[line("0412"), line("412")]);
    assert_eq!(later, Ok(json!(412)), "a refused token, then a figure");
    let refused = read(&[line("0412"), line("nul")]);
    assert_eq!(refused, Ok(Value::Null), "two refused tokens");
    let first = read(&[line("412"), line("7")]);
    assert_eq!(first, Ok(json!(412)), "the first line's figure");
    let bare = r#"MEASURE {"target": "io2.refill-time", "low": 0, "value": 412}"#;
    let ended = read(&[bare.to_owned(), line("412")]);
    assert_eq!(ended, Ok(Value::Null), "a head with another member next");
}

/// A printed `refill-time` line whose figure exceeds `u64::MAX` reads as unknown under `seen`; judge lines with such a figure and without a `refill-time` line read false.
#[test]
fn a_refill_line_whose_figure_lies_past_64_bits_reads_as_unknown_under_seen() {
    let line = |name: &str| {
        let past = "18446744073709551616";
        format!(
            "MEASURE {{\"target\": \"io2.{name}\", \"value\": {past}, \"low\": {past}, \"high\": {past}}}\n"
        )
    };
    let read = |text: &str| {
        let none = taken(text);
        let given: Vec<&str> = none.iter().map(String::as_str).collect();
        let record = amended(ended(0, &given), None, None, driven(None, 16)).record;
        let seen = record["seen"]["refill_time"].clone();
        (seen, record["arms"]["none"]["targets"].clone())
    };
    let present = [line("hit-throughput"), line("refill-time")].concat();
    assert_eq!(
        read(&present),
        (
            Value::Null,
            json!(["io2.hit-throughput", "io2.refill-time"])
        ),
        "a present line with a figure the record leaves unstated"
    );
    assert_eq!(
        read(&line("hit-throughput")),
        (json!(false), json!(["io2.hit-throughput"])),
        "lines of the judge with no line of the refill"
    );
}

/// `capture.spans` contains closed spans. When a cut interrupts a span, `capture.cut_span` records its phase, its `completed`, `hits`, `refused` and `failed` counts through the cut and, as `hits_from_draining`, the count of its hits that reported from the draining state, and the capture arm withholds its lines with the word `cut`: a span that the clock cut states the count of such a hit, and one with no such hit states 0. When both spans close, `capture.cut_span` is null.
#[test]
fn a_cut_capture_span_stands_in_the_record_with_its_phase_and_its_counts() {
    let run = |tenure: &Captured| {
        let arm = Some((tenure, None));
        amended(ended(0, &[]), arm, None, driven(None, 16)).record
    };
    let closed = run(&held());
    assert_eq!(
        closed["capture"].get("cut_span"),
        Some(&Value::Null),
        "a capture whose spans both closed"
    );

    let mut cut = spanned(Some("clock"), 0);
    cut.spans.truncate(1);
    let rows = Counted {
        completed: 9,
        hits: 5,
        refused: 3,
        failed: 1,
        ..Counted::default()
    };
    cut.cut_span = Some(CutSpan {
        phase: "saturation",
        rows,
        drained_hits: 2,
    });
    let record = run(&cut);
    let capture = &record["capture"];
    assert_eq!(
        capture["cut_span"],
        json!({"phase": "saturation", "completed": 9, "hits": 5, "refused": 3, "failed": 1, "hits_from_draining": 2})
    );
    let undrained = Captured {
        cut_span: cut.cut_span.map(|span| CutSpan {
            drained_hits: 0,
            ..span
        }),
        ..spanned(Some("clock"), 0)
    };
    assert_eq!(
        run(&undrained)["capture"]["cut_span"]["hits_from_draining"],
        0,
        "a cut span with no hit from draining"
    );
    let closed: Vec<&Value> = (capture["spans"].as_array().unwrap().iter())
        .map(|span| &span["phase"])
        .collect();
    assert_eq!(closed, [&json!("steady")], "the closed spans alone");
    assert_eq!(capture["cut"], "clock");
    let arm = &record["arms"]["capture"];
    assert_eq!(
        (&arm["printed"], &arm["withheld"]),
        (&json!(false), &json!("cut"))
    );
}

/// `capture.pass.ended` records the pass's clipped early-end cause beside `capture.cut`. A proof refusal that ends the tenure stands under both members. A later `limit`, `clock`, or `stop-driver` cut takes precedence in `capture.cut`, and `capture.pass.ended` retains the refusal. An owner cut alone and a successful proof both leave `capture.pass.ended` null.
#[test]
fn the_record_states_the_pass_s_own_early_end_beside_the_tenure_s_cut() {
    let stated = |cut: Option<&str>, early: Option<&str>| {
        let tenure = Captured {
            intact: false,
            ended: early.map(Cut::new),
            ..spanned(cut, 0)
        };
        let arm = Some((&tenure, None));
        let record = amended(ended(0, &[]), arm, None, driven(None, 16)).record;
        let capture = &record["capture"];
        (capture["cut"].clone(), capture["pass"]["ended"].clone())
    };
    let proof = "capture-proof Released";
    assert_eq!(
        stated(Some(proof), Some(proof)),
        (json!(proof), json!(proof)),
        "a refused proof with no tenure cut behind it"
    );
    for tenure in ["limit", "clock", "stop-driver"] {
        assert_eq!(
            stated(Some(tenure), Some(proof)),
            (json!(tenure), json!(proof)),
            "a refused proof that the tenure's {tenure} follows"
        );
        assert_eq!(
            stated(Some(tenure), None),
            (json!(tenure), Value::Null),
            "a pass that its owner cut at the tenure's {tenure}"
        );
    }
    let long = "x".repeat(300);
    assert_eq!(
        stated(Some("limit"), Some(&long)).1,
        json!("x".repeat(256)),
        "clipped as the cut is"
    );
    let proven = record(&held(), Some("5a"), None, 1200);
    assert_eq!(
        proven["pass"],
        json!({
            "units": 14_636, "pace_us": 26_647, "encode_us": 41_000, "intact": true,
            "ended": null,
        }),
        "a pass that ended with its proof"
    );
}

/// The ids an arm owes with a targets file are those of the rows its copy holds, in the copy's order and as the file spells them: the arm "none"'s as they stand in its copy, and the capture arm's with the suffix its copy takes off put back. Bytes that are no copy give none.
#[test]
fn the_ids_of_a_copy_are_its_rows_ids_as_the_targets_file_spells_them() {
    let split = copies(TARGETS.as_bytes()).unwrap();
    let ids = |ids: &[&str]| Some(ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>());
    assert_eq!(
        owed_of(&split.none, Copied::None),
        ids(&["io2.hit-latency-p50", "io2.fill-throughput"])
    );
    assert_eq!(
        owed_of(&split.capture, Copied::Capture),
        ids(&["io2.hit-latency-p50-capture", "io2.hit-throughput-capture"])
    );
    let empty = copy_of(br#"{"kind": "io2", "targets": []}"#, Copied::Capture).unwrap();
    assert_eq!(owed_of(&empty, Copied::Capture), Some(Vec::new()));
    for unread in [
        &b"not json"[..],
        br#"{"kind":"io2"}"#,
        br#"{"kind":"io2","targets":[{"id":7}]}"#,
        br#"{"kind":"io2","targets":["io2.hit-throughput"]}"#,
    ] {
        assert_eq!(owed_of(unread, Copied::None), None, "{unread:?}");
    }
}

/// Each arm's withheld word names the first cause that kept its lines back: for the arm "none" the cell's own members of the record in the order the cell's end takes them, and for the capture arm the tenure's cut, the pass, the samples file, the share rule, the judge, its lines and the run.
#[test]
fn each_arm_s_withheld_word_names_what_kept_its_lines_back() {
    let line = "MEASURE {\"target\": \"io2.hit-throughput\", \"value\": 9}";
    assert_eq!(none_withheld(&ended(0, &[line])), None);
    assert_eq!(none_withheld(&ended(0, &[])), Some("lines"));
    assert_eq!(none_withheld(&ended(1, &[])), Some("exit"));
    let words = ["cut", "release", "teardown", "unstopped", "limit", "judge"];
    for (at, word) in words.iter().enumerate() {
        let mut refused = ended(1, &[]);
        for later in &words[at..] {
            refused.record[*later] = "stated".into();
        }
        assert_eq!(
            none_withheld(&refused),
            Some(*word),
            "{word} and each later"
        );
    }

    let (whole, lines) = (held(), Ok(vec!["a line".to_owned()]));
    fn arm(captured: &Captured) -> Option<(&Captured, Option<&str>)> {
        Some((captured, Some("5a")))
    }
    assert_eq!(capture_withheld(arm(&whole), Some(&lines), 0), None);
    assert_eq!(capture_withheld(None, None, 0), Some("unrun"));
    let cut = spanned(Some("capture-unit 1: Abandoned"), 1_000);
    assert_eq!(capture_withheld(arm(&cut), Some(&lines), 0), Some("cut"));
    let broken = Captured {
        intact: false,
        ..held()
    };
    assert_eq!(
        capture_withheld(arm(&broken), Some(&lines), 0),
        Some("pass")
    );
    assert_eq!(
        capture_withheld(Some((&whole, None)), Some(&lines), 0),
        Some("samples"),
        "a samples file that was not published"
    );
    let mut open = held();
    open.samples = Samples::bounded(FILE_LIMIT);
    open.samples.begin("load", 1, None).unwrap();
    assert_eq!(
        capture_withheld(arm(&open), Some(&lines), 0),
        Some("samples")
    );
    let released = spanned(None, 1);
    assert_eq!(
        capture_withheld(arm(&released), Some(&lines), 0),
        Some("share")
    );
    let mut empty = held();
    (empty.spans[0].length_us, empty.spans[0].flight.in_flight_us) = (0, 0);
    assert_eq!(
        capture_withheld(arm(&empty), Some(&lines), 0),
        Some("share"),
        "a span of no length"
    );
    (empty.spans[0].length_us, empty.spans[0].flight.in_flight_us) = (1, 1);
    assert_eq!(
        capture_withheld(arm(&empty), Some(&lines), 0),
        None,
        "a span of one microsecond, in flight for it and released for none"
    );
    let refused = Err("measure-judge exited 3".to_owned());
    assert_eq!(
        capture_withheld(arm(&whole), Some(&refused), 0),
        Some("judge")
    );
    let no_line = Ok(Vec::new());
    assert_eq!(
        capture_withheld(arm(&whole), Some(&no_line), 0),
        Some("lines")
    );
    assert_eq!(capture_withheld(arm(&whole), Some(&lines), 1), Some("run"));
    assert_eq!(capture_withheld(arm(&whole), None, 0), Some("run"));
}

/// The record states the run's first recovered hit and its refill time as the arm "none"'s judge lines give them, null where the judge printed no such line, and the arm "none"'s saturation span as it was handed, or null: the count of its rows, its length, and its processor time with the interval that time was read over, both null where the span holds none.
#[test]
fn the_record_states_the_recovery_figures_of_the_arm_none_s_lines_and_its_saturation() {
    let member = ", \"members\": {\"warm_install_run\": 16}}";
    let line = |name: &str, value: &str| {
        format!(
            "MEASURE {{\"target\": \"io2.{name}\", \"value\": {value}, \"low\": 0, \"high\": 9{member}"
        )
    };
    let lines = [
        line("hit-throughput", "81920000"),
        line("first-recovered-hit", "60.250000"),
        line("refill-time", "412.5"),
    ];
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let saturation = Saturated {
        rows: Counted {
            completed: 2_400_000,
            hits: 2_399_000,
            refused: 40,
            failed: 2,
            ..Counted::default()
        },
        length_us: 60_000_500,
        cpu: Some(Windowed {
            cpu_us: 59_980_000,
            window_us: 59_990_000,
        }),
        cpu_grain_us: 10_000,
    };
    let stated = amended(ended(0, &lines), None, None, driven(Some(saturation), 16));
    assert_eq!(stated.record["first_recovered_hit"], json!(60.25));
    assert_eq!(stated.record["refill_time"], json!(412.5));
    let both = json!({"first_recovered_hit": true, "refill_time": true});
    assert_eq!(
        stated.record["seen"], both,
        "a first figure below the span of 120 s, and the line of the refill"
    );
    let span = json!({
        "completed": 2_400_000, "hits": 2_399_000, "refused": 40, "failed": 2,
        "length_us": 60_000_500, "cpu_us": 59_980_000, "cpu_window_us": 59_990_000,
        "cpu_grain_us": 10_000,
    });
    assert_eq!(stated.record["saturation"], span);
    let unread = Saturated {
        cpu: None,
        ..saturation
    };
    let stated = amended(ended(0, &lines), None, None, driven(Some(unread), 16));
    let span = &stated.record["saturation"];
    assert_eq!(
        (span.get("cpu_us"), span.get("cpu_window_us")),
        (Some(&Value::Null), Some(&Value::Null)),
        "a span with fewer than two readings inside states null for both"
    );
    assert_eq!(
        (&span["cpu_grain_us"], &span["completed"], &span["hits"]),
        (&json!(10_000), &json!(2_400_000), &json!(2_399_000)),
        "and its grain and its rows"
    );

    let other = amended(ended(0, &lines[..1]), None, None, driven(None, 16));
    let nulls = (
        other.record.get("first_recovered_hit"),
        other.record.get("refill_time"),
        other.record.get("saturation"),
    );
    let null = Some(&Value::Null);
    assert_eq!(nulls, (null, null, null), "each member stated as null");
    let unshown = json!({"first_recovered_hit": null, "refill_time": false});
    assert_eq!(
        other.record["seen"], unshown,
        "no line of the first hit shows nothing, and lines with no line of the refill show none"
    );
    let ebs = "MEASURE {\"target\": \"ebs.first-recovered-hit\", \"value\": 3}";
    let foreign = amended(ended(0, &[ebs]), None, None, driven(None, 16));
    assert_eq!(
        foreign.record.get("first_recovered_hit"),
        Some(&Value::Null),
        "another kind's line"
    );
    assert_eq!(foreign.record["seen"], unshown, "another kind's line");
}

/// `seen` states for each of the two recovery figures whether its event was seen. A first figure below the restart span states the recovered hit as seen, and one equal to the span as not seen, as a whole number or with its six places: the judge's line reads the span where no hit was recovered inside it. A figure above the span is no figure of that judge and states null. Lines that hold the line of the refill state it as seen, and lines of a run with no targets file that hold none state it as not seen. A run with a targets file, an end that took no line and a figure the record does not restate each state null: no line of theirs can show the event.
#[test]
fn the_record_states_whether_each_recovery_event_was_seen() {
    let member = ", \"members\": {\"warm_install_run\": 16}}";
    let line = |name: &str, value: &str| {
        format!(
            "MEASURE {{\"target\": \"io2.{name}\", \"value\": {value}, \"low\": 0, \"high\": 9{member}"
        )
    };
    let seen = |first: Option<&str>, refill: Option<&str>| {
        let mut lines = vec![line("hit-throughput", "81920000")];
        lines.extend(first.map(|value| line("first-recovered-hit", value)));
        lines.extend(refill.map(|value| line("refill-time", value)));
        let given: Vec<&str> = lines.iter().map(String::as_str).collect();
        let record = amended(ended(0, &given), None, None, driven(None, 16)).record;
        (
            record["seen"]["first_recovered_hit"].clone(),
            record["seen"]["refill_time"].clone(),
        )
    };
    let refill = Some("412.500000");
    assert_eq!(
        driven(None, 16).restart_span_s,
        120,
        "the span of these runs"
    );
    for below in ["60.250000", "119.999999", "0.000001", "7"] {
        assert_eq!(
            seen(Some(below), refill),
            (json!(true), json!(true)),
            "{below}"
        );
    }
    for span in ["120.000000", "120"] {
        let at = seen(Some(span), refill);
        assert_eq!(
            at,
            (json!(false), json!(true)),
            "{span}: the span's own seconds"
        );
    }
    for above in ["120.000001", "121", "300.000000"] {
        let past = seen(Some(above), refill);
        assert_eq!(
            past,
            (Value::Null, json!(true)),
            "{above}: no figure of the judge"
        );
    }
    assert_eq!(
        seen(Some("60.250000"), None),
        (json!(true), json!(false)),
        "lines with no line of the refill"
    );
    assert_eq!(
        seen(None, None),
        (Value::Null, json!(false)),
        "no line of either"
    );
    // A figure the record does not restate is stated as null, and so is what it would show.
    assert_eq!(
        seen(Some("6.025e1"), Some("4.125e2")),
        (Value::Null, Value::Null),
        "two figures with an exponent"
    );

    let lines = [
        line("hit-throughput", "81920000"),
        line("first-recovered-hit", "60.250000"),
        line("refill-time", "412.500000"),
    ];
    let given: Vec<&str> = lines.iter().map(String::as_str).collect();
    let nulls = json!({"first_recovered_hit": null, "refill_time": null});
    let mut targeted = ended(0, &given[..1]);
    targeted.record["targets_sha256"] = "b".repeat(64).into();
    let targeted = amended(targeted, None, None, driven(None, 16));
    assert_eq!(targeted.record["seen"], nulls, "a run with a targets file");
    let mut both = ended(0, &given);
    both.record["targets_sha256"] = "b".repeat(64).into();
    let both = amended(both, None, None, driven(None, 16));
    assert_eq!(
        (&both.record["seen"], &both.record["first_recovered_hit"]),
        (&nulls, &json!(60.25)),
        "a run with a targets file states a figure it took and no word on its event"
    );
    let cut = amended(ended(1, &[]), None, None, driven(None, 16));
    assert_eq!(cut.record["seen"], nulls, "an end that took no line");
}

/// The two recovery figures of a record whose arm "none" printed `first` and `refill` as the values of its two recovery lines, with what [`line_value`] gave for each.
fn recovery(first: &str, refill: &str) -> [(Value, Result<Value, String>); 2] {
    let line = |name: &str, value: &str| {
        format!(
            "MEASURE {{\"target\": \"io2.{name}\", \"value\": {value}, \"low\": 0, \"high\": 9, \"members\": {{\"warm_install_run\": 16}}}}"
        )
    };
    let lines = [
        line("first-recovered-hit", first),
        line("refill-time", refill),
    ];
    let given: Vec<&str> = lines.iter().map(String::as_str).collect();
    let record = amended(ended(0, &given), None, None, driven(None, 16)).record;
    let read = |measure: &str, member: &str| {
        let stated = record.get(member).cloned().expect("the member is stated");
        (stated, line_value(&lines, "io2", (measure, member)))
    };
    [
        read("first-recovered-hit", "first_recovered_hit"),
        read("refill-time", "refill_time"),
    ]
}

/// A recovery figure is stated as the number it is where that number restates the judge's token and lies at or below 2^32 seconds, the most the record's checker takes: `60.000000` is the number 60, its trailing zeros and its bare point dropped, a decimal of six places is the number of the same six places, up to sixteen digits just below that bound, and an integer is that integer, up to the bound itself.
#[test]
fn a_recovery_figure_whose_number_restates_the_judge_s_token_is_stated_as_that_number() {
    let stated = |first: &str, refill: &str| {
        let [first, refill] = recovery(first, refill);
        assert_eq!(
            first.1.as_ref(),
            Ok(&first.0),
            "the record states the figure"
        );
        assert_eq!(
            refill.1.as_ref(),
            Ok(&refill.0),
            "the record states the figure"
        );
        (first.0, refill.0)
    };
    let (first, refill) = stated("60.000000", "412.500000");
    assert_eq!((first.as_f64(), refill.as_f64()), (Some(60.0), Some(412.5)));
    assert_eq!(first.to_string(), "60.0", "the number 60, as a decimal");
    let (first, refill) = stated("60.250001", "0.000001");
    assert_eq!(first.to_string(), "60.250001", "six places");
    assert_eq!(refill.as_f64(), Some(0.000_001), "six places");
    let (first, refill) = stated("4294967295.999999", "0.000000");
    assert_eq!(
        first.to_string(),
        "4294967295.999999",
        "sixteen digits, just below the bound"
    );
    assert_eq!(refill.as_f64(), Some(0.0));
    let (first, refill) = stated("3", "4294967296");
    assert_eq!(
        (first, refill),
        (json!(3), json!(1_u64 << 32)),
        "an integer by its digits"
    );
    let (first, refill) = stated("4294967296.000000", "0.000001");
    assert_eq!(first.as_f64(), Some(4_294_967_296.0), "the bound itself");
    assert_eq!(refill.as_f64(), Some(0.000_001));
}

/// A recovery figure is stated only at or below 2^32 seconds, the most the record's checker takes, which lies below 2^33: from 2^33 on two figures of six places can read as one double, and on such a tie the record's writer states another last digit than the check's formatter. `8589934592.007812` and `8589934592.007813` read as one double, 2^33 + 2^-7; each is refused by its member's name and the record states null for it, and so are 2^33 itself, a larger figure that a double holds exactly, the figures of six places just below 2^33, the figure of six places just above 2^32 and the whole number above it.
#[test]
fn a_recovery_figure_at_or_above_the_bound_of_a_tie_is_not_stated() {
    let [low, high] = ["8589934592.007812", "8589934592.007813"]
        .map(|token| token.parse::<f64>().expect("a decimal"));
    let tie = 8_589_934_592.0 + 1.0 / 128.0;
    assert!(low == high && low == tie, "premise: one double");
    for tied in [
        "8589934592.007813",
        "8589934592.007812",
        "8589934592.000000",
        "123456789012345.250000",
        "8589934591.999999",
        "8589934591.007812",
        "4294967296.000001",
        "4294967297",
    ] {
        let [first, refill] = recovery(tied, tied);
        let members = [("first_recovered_hit", first), ("refill_time", refill)];
        for (member, (stated, read)) in members {
            assert_eq!(stated, Value::Null, "{member}: no figure of {tied}");
            let refusal = read.expect_err("a figure above the bound");
            let named = refusal.starts_with(&format!("{member}: ")) && refusal.contains(tied);
            assert!(named, "{refusal}");
        }
    }
}

/// A recovery figure of more than six places behind its point is not stated, also below the bound of a tie, where two figures of seven places can read as one double. `536870912.0039062` and `536870912.0039063` read as one double, 2^29 + 2^-8, and the record's writer states that double by the first spelling whichever the judge wrote. The text the record is written with is held against the judge's token: for each figure here it states the member as that token, its trailing zeros dropped, or as null. Each figure of seven places is refused by its member's name and written as null. A figure of six places below the bound is stated with its own digits as before, and a figure whose seventh place is a zero is one of six places.
#[test]
fn a_recovery_figure_of_more_than_six_places_is_not_stated_below_the_bound_either() {
    let [low, high] = ["536870912.0039062", "536870912.0039063"]
        .map(|token| token.parse::<f64>().expect("a decimal"));
    let tie = 536_870_912.0 + 1.0 / 256.0;
    assert!(low == high && low == tie, "premise: one double");
    let spelled = (tie.to_string(), json!(tie).to_string());
    let parted = (
        "536870912.0039063".to_owned(),
        "536870912.0039062".to_owned(),
    );
    assert_eq!(
        spelled, parted,
        "premise: the check's formatter, the writer"
    );
    for seven in [
        "536870912.0039063",
        "536870912.0039062",
        "60.2500001",
        "0.0000001",
    ] {
        let [first, refill] = recovery(seven, seven);
        let members = [("first_recovered_hit", first), ("refill_time", refill)];
        for (member, (stated, read)) in members {
            let written = stated.to_string();
            assert!(
                written == "null" || written == seven,
                "{member}: the record writes {written} for the judge's {seven}"
            );
            assert_eq!(stated, Value::Null, "{member}: no figure of {seven}");
            let refusal = read.expect_err("a figure of seven places");
            let named = refusal.starts_with(&format!("{member}: ")) && refusal.contains(seven);
            assert!(named, "{refusal}");
        }
    }
    for six in [
        "536870912.003906",
        "536870912.0039060",
        "60.250001",
        "4294967295.999999",
    ] {
        let [first, refill] = recovery(six, six);
        for (stated, read) in [first, refill] {
            assert_eq!(read.as_ref(), Ok(&stated), "the record states {six}");
            let digits = six.trim_end_matches('0');
            assert_eq!(stated.to_string(), digits, "the record's text for {six}");
        }
    }
}

/// A recovery figure of twenty significant digits, which a double rounds, is refused by its member's name: the record states null for it and no rounded figure, and the other member's figure stands.
#[test]
fn a_recovery_figure_of_twenty_significant_digits_is_refused_by_its_member_s_name() {
    for long in ["60.123456789012345678", "12345678901234567890.5"] {
        let [first, refill] = recovery(long, "412.5");
        assert_eq!(first.0, Value::Null, "no rounded figure of {long}");
        let refusal = first.1.expect_err("a figure a double rounds");
        assert!(
            refusal.starts_with("first_recovered_hit: ") && refusal.contains(long),
            "{refusal}"
        );
        assert_eq!(refill, (json!(412.5), Ok(json!(412.5))), "the other member");
    }
    let [first, refill] = recovery("60.25", "0.1000000000000000055511151231257827");
    assert_eq!(first, (json!(60.25), Ok(json!(60.25))));
    assert_eq!(refill.0, Value::Null, "the digits of a double's own value");
    let refusal = refill.1.expect_err("more digits than the shortest decimal");
    assert!(refusal.starts_with("refill_time: "), "{refusal}");
}

/// A recovery figure with an exponent or a sign is refused by its member's name, also where a double holds its value exactly, and so is a figure that is no number: the record states null for each.
#[test]
fn a_recovery_figure_with_an_exponent_is_refused_by_its_member_s_name() {
    for token in [
        "4.125e2",
        "4125E-1",
        "6e1",
        "-412.5",
        "\"412.5\"",
        "[412.5]",
    ] {
        let [first, refill] = recovery("60.25", token);
        assert_eq!(first, (json!(60.25), Ok(json!(60.25))), "the other member");
        assert_eq!(refill.0, Value::Null, "no figure of {token}");
        let refusal = refill.1.expect_err("no plain decimal");
        assert!(refusal.starts_with("refill_time: "), "{token}: {refusal}");
    }
    let [first, refill] = recovery("null", "412.5");
    assert_eq!(
        first,
        (Value::Null, Ok(Value::Null)),
        "a line with no figure"
    );
    assert_eq!(refill, (json!(412.5), Ok(json!(412.5))));
}

/// A capture span's member of `RECORD` states every row the span sampled as `completed` and, of them, the gets answered with a hit, refused and failed as `hits`, `refused` and `failed`. The span here holds a hit, a miss with the fill it queues, two gets that were refused and one that failed, counted as the tenure's timed loop counts each row it hands over: `completed` counts all six and `hits` one. In a run the tenure cuts a capture span at its first miss, so the miss and its fill stand here for the count's rule and for no row of a span that closed.
#[test]
fn a_capture_span_states_every_row_it_sampled_as_completed_and_its_hit_alone_as_hits() {
    let mut rows = Counted::default();
    let sampled = [
        (Op::Get, Outcome::Hit),
        (Op::Get, Outcome::Miss),
        (Op::Fill, Outcome::Acked),
        (Op::Get, Outcome::Refused),
        (Op::Get, Outcome::Refused),
        (Op::Get, Outcome::Error),
    ];
    for (op, outcome) in sampled {
        rows.row(op, outcome);
    }
    let mut tenure = held();
    tenure.spans[1].rows = rows;
    let stated = record(&tenure, Some("5a"), None, 1200);
    let span = &stated["spans"][1];
    assert_eq!(span["phase"], "saturation");
    let counts = (
        &span["completed"],
        &span["hits"],
        &span["refused"],
        &span["failed"],
    );
    assert_eq!(counts, (&json!(6), &json!(1), &json!(2), &json!(1)));
    let steady = &stated["spans"][0];
    assert_eq!(
        (&steady["completed"], &steady["hits"]),
        (&json!(15_000_005), &json!(15_000_002)),
        "the other span keeps its own count"
    );
}
