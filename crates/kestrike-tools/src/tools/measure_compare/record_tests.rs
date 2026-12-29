//! The cases of the record's reader. [`RECORD`] is written by hand. One table takes one member
//! out of it at a time, at each depth of the form, and requires the refusal that names the
//! member; a second changes one point of it at a time, for a member that is unknown or of
//! another type, for a digest outside its form and for a figure or a spread that the runs do not
//! give.

use super::Record;
use crate::json::{self, Value};

/// A whole record of one row. In order, its five values are 0.398, 0.401, 0.405, 0.412 and
/// 0.420: the third is the figure, and 0.420 less 0.398, 0.022, is the spread.
const RECORD: &str = r#"{"form": 1, "kind": "k",
 "hosts": {"client": "c7g", "owner": "r8gb", "volume": "io2"},
 "workload_sha256": "00000000000000000000000000000000000000000000000000000000000000aa",
 "seal": {"id": "s", "sha256": "00000000000000000000000000000000000000000000000000000000000000bb"},
 "commit": "cc",
 "runs": [
  {"id": "r1", "seed": 1, "values": {"k.p50": 0.412}, "sizes": {"8192": 7}},
  {"id": "r2", "seed": 2, "values": {"k.p50": 0.398}, "sizes": {}},
  {"id": "r3", "seed": 3, "values": {"k.p50": 0.405}, "sizes": {}},
  {"id": "r4", "seed": 4, "values": {"k.p50": 0.420}, "sizes": {}},
  {"id": "r5", "seed": 5, "values": {"k.p50": 0.401}, "sizes": {}}],
 "gate_runs": ["g1", "g2", "g3", "g4", "g5"],
 "rows": [{"target": "k.p50", "figure": 0.405, "spread": 0.022}],
 "floors_read_on": "the cell's hosts"}"#;

/// Each member of the form, by the names and places that lead to it and by the path a refusal
/// gives it.
const MISSING: [(&[&str], &str); 22] = [
    (&["form"], "form"),
    (&["kind"], "kind"),
    (&["hosts"], "hosts"),
    (&["hosts", "client"], "hosts.client"),
    (&["hosts", "owner"], "hosts.owner"),
    (&["hosts", "volume"], "hosts.volume"),
    (&["workload_sha256"], "workload_sha256"),
    (&["seal"], "seal"),
    (&["seal", "id"], "seal.id"),
    (&["seal", "sha256"], "seal.sha256"),
    (&["commit"], "commit"),
    (&["runs"], "runs"),
    (&["runs", "0", "id"], "runs[0].id"),
    (&["runs", "4", "seed"], "runs[4].seed"),
    (&["runs", "2", "values"], "runs[2].values"),
    (&["runs", "1", "sizes"], "runs[1].sizes"),
    (&["gate_runs"], "gate_runs"),
    (&["rows"], "rows"),
    (&["rows", "0", "target"], "rows[0].target"),
    (&["rows", "0", "figure"], "rows[0].figure"),
    (&["rows", "0", "spread"], "rows[0].spread"),
    (&["floors_read_on"], "floors_read_on"),
];

/// [`RECORD`] without the member that `path` leads to.
fn without(path: &[&str]) -> String {
    fn cut(value: &mut Value, path: &[&str]) {
        match (value, path) {
            (Value::Object(object), [name]) => drop(object.remove(name).expect("a member")),
            (Value::Object(object), [name, rest @ ..]) => {
                cut(object.get_mut(name).expect("a member"), rest);
            }
            (Value::Array(items), [at, rest @ ..]) => {
                cut(&mut items[at.parse::<usize>().expect("a place")], rest);
            }
            _ => panic!("premise: {path:?} leads to a member of the record"),
        }
    }
    let mut record = json::parse(RECORD).expect("premise: the record is JSON");
    cut(&mut record, path);
    json::line(&record)
}

/// Fails unless `read` takes [`RECORD`] and refuses it without each member of [`MISSING`] in
/// turn, by the refusal that names that member.
fn each_missing_member_refuses_the_record(read: fn(&[u8]) -> Result<Record, String>) {
    assert!(
        read(RECORD.as_bytes()).is_ok(),
        "premise: the whole record is taken"
    );
    for (path, named) in MISSING {
        let taken = read(without(path).as_bytes()).map(|_| ());
        let refusal = format!("{named}: the member is missing");
        assert_eq!(taken, Err(refusal), "the record without {named}");
    }
}

/// WHOLE-RECORD: a record that lacks one member of its form, at any depth, is refused.
#[test]
fn a_record_that_lacks_a_member_of_its_form_is_refused() {
    each_missing_member_refuses_the_record(Record::read);
}

/// The planted reader gives a missing member a default: it reads a record that lacks a member
/// as the whole record. It takes the record without `form`, the table's first row, and the
/// assertion of [`each_missing_member_refuses_the_record`] fails on that row.
#[test]
#[should_panic(expected = "the record without form")]
fn negative_control_a_reader_that_defaults_a_missing_member_takes_the_record() {
    each_missing_member_refuses_the_record(|bytes| {
        let read = Record::read(bytes);
        let lacks = matches!(&read, Err(why) if why.ends_with("the member is missing"));
        if lacks {
            Record::read(RECORD.as_bytes())
        } else {
            read
        }
    });
}

/// One change of [`RECORD`] a line: a text that stands in it once, the text in its place and
/// the refusal. The figure's two rows are a run's token that is not the median, and the
/// median's value under a token that no run printed. The two digests' rows are 64 digits with
/// one of them uppercase, and 63 digits.
const CHANGED: &str = r#""form": 1 => "form": 2 => form: is not 1
"kind": "k", => "kind": "k", "note": 1, => note: the member is unknown
"client": "c7g" => "client": 7 => hosts.client: is not a string
"volume": "io2"} => "volume": "io2", "zone": "z"} => hosts.zone: the member is unknown
000aa" => 000aA" => workload_sha256: is not 64 lowercase hexadecimal digits
000bb" => 00bb" => seal.sha256: is not 64 lowercase hexadecimal digits
"sizes": {"8192": 7} => "sizes": [] => runs[0].sizes: is not an object
"seed": 5 => "seed": 4 => runs[4].seed: repeats an earlier run's seed
"g1", => "g0", "g1", => gate_runs: holds another count of entries than five
"spread": 0.022}] => "spread": 0.022}, 1] => rows[1]: is not an object
[{"target": "k.p50", "figure": 0.405, "spread": 0.022}] => [] => rows: holds no row
"target": "k.p50" => "target": "j.p50" => rows[0].target: names another kind than the record's
{"k.p50": 0.398} => {"k.p99": 0.398} => rows[0].target: a run's values hold no such target
{"k.p50": 0.401} => {"k.p50": 0.401, "k.p99": 1} => runs[4].values: names other targets than the record's rows
"figure": 0.405 => "figure": 0.412 => rows[0].figure: is not the median of the five runs' values, as a run's token
"figure": 0.405 => "figure": 0.4050 => rows[0].figure: is not the median of the five runs' values, as a run's token
"spread": 0.022 => "spread": 0.021 => rows[0].spread: is not the greatest of the five runs' values less their least
0.412 => 0.4120000000000000001 => runs[0].values.k.p50: the number 0.4120000000000000001 holds more digits than a double carries"#;

/// WHOLE-RECORD: each change of one point of [`RECORD`] is refused by its own refusal.
#[test]
fn a_record_whose_member_is_unknown_or_of_another_type_or_off_its_runs_is_refused() {
    for change in CHANGED.lines() {
        let [from, to, refusal] = change.split(" => ").collect::<Vec<_>>()[..] else {
            panic!("premise: {change} holds three parts");
        };
        assert_eq!(
            RECORD.matches(from).count(),
            1,
            "premise: {from} stands once"
        );
        let taken = Record::read(RECORD.replacen(from, to, 1).as_bytes()).map(|_| ());
        assert_eq!(taken, Err(refusal.to_owned()), "{change}");
    }
}
