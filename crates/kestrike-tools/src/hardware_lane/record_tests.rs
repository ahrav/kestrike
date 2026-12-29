//! The cases of the rules that read a host and one recorded case against the manifest. The first member
//! of `record_recorded.json` names the commit, the interpreter's release, the machine, the recording
//! command, the blob ID of each loaded file and the recorder's program text. Each row holds a rule's
//! arguments and the value it returned or the class and message of the exception it raised there; one
//! case holds the rules to every row. The other cases hold each sentence alone beside a control, and
//! the constants.
//!
//! A change that departs by intent from a rule these rows decide retires those rows in the same pull
//! request and names them there with the reason. The retired rows stay in the repository's history.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use super::{
    MAPPINGS_FORMAT, PATH_INPUTS, acknowledged_exchange, case_arguments, declared_inputs_differ,
    envelope_gaps, function_gap, manifest_refusal, mappings_identity, mappings_path, ordinal,
    platform_defect, recorded_row, sorted, stray_untracked,
};
use crate::hardware_lane::recorded::{fault_words, provenance};
use crate::hardware_lane::{DISPOSITIONS, OBSERVED};
use crate::json::{self, Object, Value};
use crate::text::Text;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse(include_str!("record_recorded.json")).expect("the recorded file is JSON") {
        Value::Object(top) => top,
        other => panic!("the recorded file is an object, not {other:?}"),
    }
});

fn value(text: &str) -> Value {
    json::parse(text).unwrap_or_else(|error| panic!("{text} is JSON: {}", error.reason()))
}

fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

fn parsed(text: &str) -> Object {
    object(&value(text)).clone()
}

fn text(value: &Value) -> &Text {
    match value {
        Value::String(text) => text,
        other => panic!("a string, not {other:?}"),
    }
}

fn optional(text: Option<&Text>) -> Value {
    text.map_or(Value::Null, |text| Value::String(text.clone()))
}

fn texts(items: Vec<Text>) -> Value {
    Value::Array(items.into_iter().map(Value::String).collect())
}

/// Unicode 13.0 leaves U+0378 unassigned: Python's `repr` escapes it and [`Text::repr`] writes the
/// code point. Each entry holds a row's place among the recorded rows, a part of the row's recorded
/// value with that escape, and the part as the rule writes it. The document marks each of these rows
/// with a `stated` of `unassigned`.
const WRITTEN: [(usize, &str, &str); 5] = [
    (
        175,
        r"['a', '\u0378', '\udcff']",
        "['a', '\u{378}', '\\udcff']",
    ),
    (196, r"kernel '\u0378\udcff'", "kernel '\u{378}\\udcff'"),
    (
        270,
        r"names machine aarch64, not the host's '\u0378'",
        "names machine aarch64, not the host's '\u{378}'",
    ),
    (
        308,
        r"devices ['0000:00:1f.0', '\u0378', '\udcff']",
        "devices ['0000:00:1f.0', '\u{378}', '\\udcff']",
    ),
    (
        330,
        r"names machine \u0378, not the host's '\u0378'",
        "names machine \\u0378, not the host's '\u{378}'",
    ),
];

/// `written` returns `value` with `script` replaced by `ours` in each string at its root or in its
/// arrays.
fn written(value: &Value, script: &str, ours: &str) -> Value {
    match value {
        Value::String(text) => Value::String(text.replace(&Text::from(script), &Text::from(ours))),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| written(item, script, ours))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// An unknown rule name causes `call` to panic; a rule's fault is its `Err`.
fn call(function: &str, arguments: &[Value]) -> Result<Value, Text> {
    let taken = match function {
        "declared_inputs_differ" | "stray_untracked" | "envelope_gaps" => 2,
        "manifest_refusal" | "function_gap" => 3,
        "platform_defect" => 4,
        _ => 1,
    };
    assert_eq!(arguments.len(), taken, "{function} {arguments:?}");
    let at = |index: usize| &arguments[index];
    Ok(match function {
        "ordinal" => Value::Bool(ordinal(at(0))),
        "recorded_row" => optional(recorded_row(object(at(0)))),
        "case_arguments" => Value::Array(case_arguments(object(at(0)))?.to_vec()),
        "declared_inputs_differ" => Value::Object(declared_inputs_differ(object(at(0)), at(1))?),
        "mappings_path" => mappings_path(object(at(0)))?,
        "mappings_identity" => Value::Bool(mappings_identity(object(at(0)))?),
        "acknowledged_exchange" => Value::Bool(acknowledged_exchange(object(at(0)))?),
        "stray_untracked" => Value::Array(stray_untracked(at(0), at(1))?),
        "envelope_gaps" => texts(envelope_gaps(object(at(0)), object(at(1)))?),
        "manifest_refusal" => {
            optional(manifest_refusal(text(at(0)), object(at(1)), object(at(2)))?.as_ref())
        }
        "platform_defect" => optional(
            platform_defect(text(at(0)), object(at(1)), object(at(2)), object(at(3)))?.as_ref(),
        ),
        "function_gap" => {
            optional(function_gap(text(at(0)), object(at(1)), object(at(2)))?.as_ref())
        }
        other => panic!("no rule {other}"),
    })
}

/// The count of each rule's rows that hold `returned` and that hold `raised`.
const COUNTS: [(&str, [usize; 2]); 12] = [
    ("acknowledged_exchange", [31, 5]),
    ("case_arguments", [7, 1]),
    ("declared_inputs_differ", [12, 6]),
    ("envelope_gaps", [63, 15]),
    ("function_gap", [40, 12]),
    ("manifest_refusal", [16, 6]),
    ("mappings_identity", [26, 5]),
    ("mappings_path", [16, 3]),
    ("ordinal", [11, 0]),
    ("platform_defect", [19, 5]),
    ("recorded_row", [8, 0]),
    ("stray_untracked", [22, 3]),
];

/// Each recorded row's rule returns the recorded value where the row holds `returned`, and a fault
/// where it holds `raised`. Values compare by `json::text`, which writes `1`, `1.0`, `true`, `-0.0` and
/// `0.0` apart and every NaN as `NaN`. A fault ends with the words [`fault_words`] gives for the
/// recorded class and message. A row holds `stated` exactly where [`WRITTEN`] names its place. The
/// rows of each rule count as [`COUNTS`] pins them, so a removed row fails the test.
#[test]
fn every_rule_returns_each_recorded_value_or_a_fault_where_the_script_raised() {
    for (left, right) in [("1", "1.0"), ("1", "true"), ("-0.0", "0.0")] {
        assert_ne!(json::text(&value(left)), json::text(&value(right)));
    }
    let Some(Value::Array(rows)) = RECORDED.get("rows") else {
        panic!("the recorded file holds its rows");
    };
    let mut counts: BTreeMap<String, [usize; 2]> = BTreeMap::new();
    let mut used = [0; WRITTEN.len()];
    for (place, row) in rows.iter().enumerate() {
        let row = object(row);
        let function = text(row.get("function").expect("a row names its rule"));
        let Some(Value::Array(arguments)) = row.get("arguments") else {
            panic!("a row holds its arguments");
        };
        let result = call(&function.to_string(), arguments);
        let entry = WRITTEN.iter().position(|(at, _, _)| *at == place);
        let stated = row.get("stated").map(|stated| text(stated).to_string());
        let marked = entry.map(|_| "unassigned".to_owned());
        assert_eq!(stated, marked, "{place}");
        let count = counts.entry(function.to_string()).or_default();
        match (row.get("returned"), row.get("raised"), &result) {
            (Some(returned), None, Ok(value)) => {
                let expected = match entry {
                    Some(entry) => {
                        used[entry] += 1;
                        let (_, script, ours) = WRITTEN[entry];
                        let ours = written(returned, script, ours);
                        assert_ne!(json::text(&ours), json::text(returned), "{place}");
                        ours
                    }
                    None => returned.clone(),
                };
                assert_eq!(
                    json::text(value),
                    json::text(&expected),
                    "{function} {arguments:?}"
                );
                count[0] += 1;
            }
            (None, Some(Value::String(_)), Err(fault)) => {
                let words = fault_words(row);
                assert!(
                    fault.to_string().ends_with(&words),
                    "{function} {arguments:?}: {fault}"
                );
                count[1] += 1;
            }
            _ => panic!("{function} {arguments:?} gives {result:?} against {row:?}"),
        }
    }
    assert_eq!(used, [1; WRITTEN.len()]);
    let pinned: BTreeMap<String, [usize; 2]> = COUNTS
        .iter()
        .map(|(rule, count)| ((*rule).to_owned(), *count))
        .collect();
    assert_eq!(counts, pinned);
}

#[test]
fn the_recorded_file_names_the_commit_and_the_blobs_of_its_recording() {
    assert_eq!(provenance(&RECORDED, "record_recorded.json", &[]), Ok(()));
}

#[test]
fn the_path_inputs_are_the_recorded_values() {
    let paths = Value::Array(
        PATH_INPUTS
            .iter()
            .map(|name| Value::String(Text::from(*name)))
            .collect(),
    );
    assert_eq!(RECORDED.get("PATH_INPUTS"), Some(&paths));
}

#[test]
fn the_judge_accepts_each_format_the_binder_reads() {
    let source =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../kestrike/src/bind/mappings.rs");
    let source = std::fs::read_to_string(&source).expect("the binder's mappings source reads");
    let declared = regex::Regex::new(r"(?m)^pub const READS: \(u32, u32\) = \((\d+), (\d+)\);$")
        .expect("the pattern compiles")
        .captures(&source)
        .expect("mappings.rs declares READS");
    let bound = |at: usize| declared[at].parse::<u32>().expect("a bound is a number");
    let read: Vec<String> = (bound(1)..=bound(2))
        .map(|format| format.to_string())
        .collect();
    assert_eq!(MAPPINGS_FORMAT.as_slice(), read);
}

/// An envelope whose observed fields read `approved <field>`, with one CPU feature, one PCI function
/// and a CPU family object, and the host facts inside it on `machine`.
fn approved(machine: &str) -> (Value, Object) {
    let mut envelope = Object::new();
    for field in OBSERVED {
        envelope.insert(
            field,
            Value::String(Text::from(format!("approved {field}"))),
        );
    }
    envelope.insert("cpu_features", value(r#"["fpu"]"#));
    envelope.insert("devices", value(r#"{"0000:00:1f.0": "0x1d0f:0x0065"}"#));
    let family = r#"{"vendor_id": "GenuineIntel", "cpu family": "6", "model": "143"}"#;
    envelope.insert("cpu_family", value(family));
    let mut host = envelope.clone();
    host.insert("machine", Value::String(Text::from(machine)));
    (Value::Object(envelope), host)
}

/// For every support flag and disposition, a manifest refusal is the defect itself on a host inside
/// the envelope and on a host of another machine, and a profile the manifest admits reaches the host
/// checks: a host inside the envelope passes and a host of another machine is refused for its machine.
#[test]
fn a_manifest_refusal_is_the_defect_every_host_reads() {
    let (envelope, inside) = approved("x86_64");
    let (_, foreign) = approved("aarch64");
    let name = Text::from("row");
    for supported in [true, false] {
        for disposition in DISPOSITIONS {
            let mut row = parsed(r#"{"machine": "x86_64", "owner": "owner"}"#);
            row.insert("supported", Value::Bool(supported));
            row.insert("envelope", envelope.clone());
            let profile = parsed(&format!(r#"{{"platforms": {{"row": "{disposition}"}}}}"#));
            let refusal =
                manifest_refusal(&name, &row, &profile).expect("the row and profile read");
            assert_eq!(refusal.is_none(), supported && disposition == "runs");
            let defect =
                |host| platform_defect(&name, &row, &profile, host).expect("the host reads");
            match refusal {
                Some(refusal) => {
                    let sentence = if supported {
                        format!(
                            "Inconclusive: the profile's disposition on platform row row is {disposition}"
                        )
                    } else {
                        "Inconclusive: platform row unsupported: row".to_owned()
                    };
                    assert_eq!(refusal.to_string(), sentence);
                    for host in [&inside, &foreign] {
                        assert_eq!(defect(host).as_ref(), Some(&refusal));
                    }
                }
                None => {
                    assert_eq!(defect(&inside), None);
                    let refused = defect(&foreign).expect("another machine is refused");
                    assert!(
                        refused
                            .to_string()
                            .contains("names machine x86_64, not the host's 'aarch64'"),
                        "{refused}"
                    );
                }
            }
        }
    }
}

const ENVELOPE: &str = r#"{"instance_type": "r8g", "cpu_features": ["fp", "asimd"],
    "cpu_family": "0x41:0xd4f", "kernel": "6.12", "firmware": "1.0", "vfio": "iommu",
    "numa_nodes": "0", "page_size": 4096, "hugepage_size": "2048 kB",
    "devices": {"0000:00:1f.0": "0x1d0f:0x0065"}}"#;

fn row(changes: &str) -> Object {
    let mut envelope = parsed(ENVELOPE);
    for (field, wanted) in parsed(changes).into_members() {
        envelope.insert(field, wanted);
    }
    let mut row = parsed(r#"{"machine": "aarch64", "supported": true}"#);
    row.insert("envelope", Value::Object(envelope));
    row
}

/// Host facts inside `row("{}")`'s envelope on `aarch64`, with `changes` written over them.
fn host(changes: &str) -> Object {
    let mut host = parsed(ENVELOPE);
    host.insert("cpu_features", value(r#"["fp", "asimd", "sve"]"#));
    host.insert("machine", value(r#""aarch64""#));
    for (field, seen) in parsed(changes).into_members() {
        host.insert(field, seen);
    }
    host
}

fn gaps(row: &Object, host: &Object) -> Vec<String> {
    let gaps = envelope_gaps(row, host).expect("the envelope reads");
    gaps.iter().map(Text::to_string).collect()
}

#[test]
fn a_cpu_feature_the_host_lacks_is_the_one_gap() {
    let wanted = row(r#"{"cpu_features": ["neon", "fp", "crc"]}"#);
    assert_eq!(
        gaps(&wanted, &host("{}")),
        ["the host lacks the envelope's cpu_features ['crc', 'neon']"]
    );
    let holding = host(r#"{"cpu_features": ["fp", "neon", "crc"]}"#);
    assert!(gaps(&wanted, &holding).is_empty());
}

/// A falsy wanted `cpu_features` is a gap written by `str()`, and a truthy one the host holds is none.
#[test]
fn a_falsy_wanted_cpu_features_is_the_one_gap() {
    for (wanted, written) in [("null", "None"), ("[]", "[]"), ("{}", "{}")] {
        let row = row(&format!(r#"{{"cpu_features": {wanted}}}"#));
        let gap = format!("the host lacks the envelope's cpu_features {written}");
        assert_eq!(gaps(&row, &host("{}")), [gap]);
    }
    assert!(gaps(&row(r#"{"cpu_features": ["fp"]}"#), &host("{}")).is_empty());
}

#[test]
fn a_device_the_host_presents_otherwise_is_the_one_gap() {
    let other = host(r#"{"devices": {"0000:00:1f.0": "0x1d0f:0x0066"}}"#);
    assert_eq!(
        gaps(&row("{}"), &other),
        [
            "the host's devices ['0000:00:1f.0'] are not the envelope's {'0000:00:1f.0': '0x1d0f:0x0065'}"
        ]
    );
    let same = host(r#"{"devices": {"0000:00:1f.0": "0x1d0f:0x0065"}}"#);
    assert!(gaps(&row("{}"), &same).is_empty());
}

/// A falsy wanted `devices` is a gap that writes it twice by `str()`, and a truthy one the host
/// presents is none.
#[test]
fn a_falsy_wanted_devices_is_the_one_gap() {
    for (wanted, written) in [("null", "None"), ("[]", "[]"), ("{}", "{}")] {
        let row = row(&format!(r#"{{"devices": {wanted}}}"#));
        let gap = format!("the host's devices {written} are not the envelope's {written}");
        assert_eq!(gaps(&row, &host("{}")), [gap]);
    }
    let declared = row(r#"{"devices": {"0000:00:1f.0": "0x1d0f:0x0065"}}"#);
    assert!(gaps(&declared, &host("{}")).is_empty());
}

/// For each field in `OBSERVED` except `cpu_features` and `devices`, a host value that differs is the
/// one gap, the host's value written by `repr` and the wanted value in the script's spelling from
/// `written`, and the wanted value is no gap.
#[test]
fn each_other_field_the_host_holds_otherwise_is_the_one_gap() {
    let written = [
        ("instance_type", "'r8g'"),
        ("cpu_family", "'0x41:0xd4f'"),
        ("kernel", "'6.12'"),
        ("firmware", "'1.0'"),
        ("vfio", "'iommu'"),
        ("numa_nodes", "'0'"),
        ("page_size", "4096"),
        ("hugepage_size", "'2048 kB'"),
    ];
    let mut fields: Vec<&str> = OBSERVED
        .into_iter()
        .filter(|field| !["cpu_features", "devices"].contains(field))
        .collect();
    fields.sort_unstable();
    let mut named: Vec<&str> = written.iter().map(|(field, _)| *field).collect();
    named.sort_unstable();
    assert_eq!(fields, named);
    let envelope = parsed(ENVELOPE);
    for (field, wanted) in written {
        let other = host(&format!(r#"{{"{field}": "other"}}"#));
        let gap = format!("the host's {field} 'other' is not the envelope's {wanted}");
        assert_eq!(gaps(&row("{}"), &other), [gap]);
        let same = host(&format!(
            r#"{{"{field}": {}}}"#,
            json::text(envelope.get(field).unwrap())
        ));
        assert!(gaps(&row("{}"), &same).is_empty(), "{field}");
    }
}

fn refusal(row: &Object, profile: &str) -> Option<String> {
    let refused = manifest_refusal(&Text::from("r"), row, &parsed(profile));
    refused
        .expect("the row and profile read")
        .map(|sentence| sentence.to_string())
}

const RUNS: &str = r#"{"platforms": {"r": "runs"}}"#;

#[test]
fn an_unsupported_row_is_the_refusal() {
    let mut unsupported = row("{}");
    unsupported.insert("supported", Value::Bool(false));
    assert_eq!(
        refusal(&unsupported, RUNS).as_deref(),
        Some("Inconclusive: platform row unsupported: r")
    );
    assert_eq!(refusal(&row("{}"), RUNS), None);
}

/// For a disposition other than `runs`, the refusal message includes `str(disposition)`. The message
/// uses `None` when the profile omits the platform row.
#[test]
fn a_disposition_other_than_runs_is_the_refusal() {
    for (platforms, written) in [
        (r#"{"r": "pending"}"#, "pending"),
        (r#"{"r": "excluded"}"#, "excluded"),
        (r#"{"other": "runs"}"#, "None"),
    ] {
        let profile = format!(r#"{{"platforms": {platforms}}}"#);
        let sentence =
            format!("Inconclusive: the profile's disposition on platform row r is {written}");
        assert_eq!(refusal(&row("{}"), &profile), Some(sentence));
    }
    assert_eq!(refusal(&row("{}"), RUNS), None);
}

fn defect(row: &Object, host: &Object) -> Option<String> {
    let defect = platform_defect(&Text::from("r"), row, &parsed(RUNS), host);
    defect
        .expect("the row and host read")
        .map(|sentence| sentence.to_string())
}

/// A host of another machine is the defect, ending in the host's machine by `repr`, or in a host that
/// records no machine where its `machine` is null or absent.
#[test]
fn a_host_of_another_machine_is_the_defect() {
    let named = "Inconclusive: platform row r names machine aarch64, not ";
    let other = defect(&row("{}"), &host(r#"{"machine": "x86_64"}"#));
    assert_eq!(other, Some(format!("{named}the host's 'x86_64'")));
    let mut unrecorded = host("{}");
    unrecorded.remove("machine");
    let none = Some(format!("{named}a host that records no machine"));
    assert_eq!(defect(&row("{}"), &unrecorded), none);
    assert_eq!(defect(&row("{}"), &host(r#"{"machine": null}"#)), none);
    assert_eq!(defect(&row("{}"), &host("{}")), None);
}

/// Of two gaps, the defect names the first in the order of the observed fields.
#[test]
fn a_host_outside_the_envelope_is_the_defect_of_its_first_gap() {
    let outside = host(r#"{"firmware": "2.0", "kernel": "6.1"}"#);
    assert_eq!(gaps(&row("{}"), &outside).len(), 2);
    assert_eq!(
        defect(&row("{}"), &outside).as_deref(),
        Some(
            "Inconclusive: the host is outside platform row r's envelope: the host's kernel '6.1' is \
             not the envelope's '6.12'"
        )
    );
    assert_eq!(defect(&row("{}"), &host("{}")), None);
}

/// A host whose CPU family is unreadable is outside an envelope that names one.
#[test]
fn an_unreadable_cpu_family_is_the_defect() {
    let unreadable = host(r#"{"cpu_family": "unreadable"}"#);
    let sentence = defect(&row("{}"), &unreadable).expect("an unreadable family is a defect");
    assert!(sentence.contains("cpu_family 'unreadable'"), "{sentence}");
    assert_eq!(
        defect(&row("{}"), &host(r#"{"cpu_family": "0x41:0xd4f"}"#)),
        None
    );
}

fn function_gap_of(entry: &str) -> Option<String> {
    let gap = function_gap(&Text::from("r"), &row("{}"), &parsed(entry));
    gap.expect("the row and case read")
        .map(|sentence| sentence.to_string())
}

const BOUND: &str = r#"{"mappings": {"functions": ["0000:00:1f.0"]}}"#;

/// A case that records no mappings object, an empty list of functions, or a list that holds a number
/// produces a gap message containing `repr` of the `functions` value (`None` for a missing `mappings`
/// object).
#[test]
fn a_case_that_records_no_function_is_the_gap() {
    for (entry, written) in [
        ("{}", "None"),
        (r#"{"mappings": {"functions": []}}"#, "[]"),
        (
            r#"{"mappings": {"functions": ["0000:00:1f.0", 1]}}"#,
            "['0000:00:1f.0', 1]",
        ),
    ] {
        let sentence = format!("records no PCI function its mappings file binds: {written}");
        assert_eq!(function_gap_of(entry), Some(sentence));
    }
    assert_eq!(function_gap_of(BOUND), None);
}

#[test]
fn a_function_outside_the_envelope_is_the_gap() {
    let outside = r#"{"mappings": {"functions": ["0000:00:1e.0", "0000:00:1f.0"]}}"#;
    assert_eq!(
        function_gap_of(outside).as_deref(),
        Some(
            "binds PCI functions ['0000:00:1e.0'] outside platform row r's envelope devices ['0000:00:1f.0']"
        )
    );
    assert_eq!(function_gap_of(BOUND), None);
}

#[test]
fn an_ordinal_is_an_integer_alone() {
    for (number, held) in [
        ("1", true),
        ("-5", true),
        ("1000000000000000000000000000000", true),
    ] {
        assert_eq!(ordinal(&value(number)), held);
    }
    for other in ["true", "false", "1.0", r#""1""#, "null"] {
        assert!(!ordinal(&value(other)), "{other}");
    }
}

/// `KESTRIKE_MAPPINGS` overrides the state-directory path even when its value is `null`.
#[test]
fn the_mappings_path_joins_as_a_posix_path_does() {
    let path = |inputs: &str| mappings_path(&parsed(inputs)).expect("the inputs read");
    let string = |text: &str| Value::String(Text::from(text));
    let directory = "KESTRIKE_RELEASE_STATE_DIR";
    assert_eq!(
        path(&format!(r#"{{"{directory}": "/s"}}"#)),
        string("/s/mappings")
    );
    assert_eq!(
        path(&format!(r#"{{"{directory}": "/s/"}}"#)),
        string("/s/mappings")
    );
    assert_eq!(
        path(&format!(r#"{{"{directory}": ""}}"#)),
        string("mappings")
    );
    let named = format!(r#"{{"KESTRIKE_MAPPINGS": null, "{directory}": "/s"}}"#);
    assert_eq!(path(&named), Value::Null);
    assert_eq!(path("{}"), Value::Null);
}

const IDENTIFIED: &str = r#"{"inputs": {"KESTRIKE_MAPPINGS": "/m"}, "mappings": {"path": "/m",
    "sha256": "0000000000000000000000000000000000000000000000000000000000000000", "format": "4"}}"#;

fn identified(member: &str, recorded: &str) -> bool {
    let mut entry = parsed(IDENTIFIED);
    let mut facts = object(entry.get("mappings").expect("the case records mappings")).clone();
    facts.insert(member, value(recorded));
    entry.insert("mappings", Value::Object(facts));
    mappings_identity(&entry).expect("the case reads")
}

/// A trailing line feed invalidates `sha256` even after 64 hexadecimal digits.
#[test]
fn each_conjunct_of_the_mappings_identity_fails_alone() {
    assert!(mappings_identity(&parsed(IDENTIFIED)).expect("the case reads"));
    let digest = "0000000000000000000000000000000000000000000000000000000000000000";
    let hex = "0123456789abcdef".repeat(4);
    assert!(identified("sha256", &format!(r#""{hex}""#)));
    assert!(identified("format", r#""5""#));
    for (member, recorded) in [
        ("path", r#""/n""#.to_owned()),
        ("sha256", format!(r#""{digest}\n""#)),
        ("sha256", format!(r#""{}""#, &digest[1..])),
        ("sha256", format!(r#""{digest}0""#)),
        ("sha256", format!(r#""{}""#, "g".repeat(64))),
        ("format", r#""3""#.to_owned()),
        ("format", r#""6""#.to_owned()),
        ("format", r#""45""#.to_owned()),
        ("format", "4".to_owned()),
    ] {
        assert!(!identified(member, &recorded), "{member} {recorded}");
    }
    let relative = IDENTIFIED.replace(r#""/m""#, r#""m""#);
    assert!(!mappings_identity(&parsed(&relative)).expect("the case reads"));
}

fn acknowledged(inputs: &str, exchange: &str) -> bool {
    let entry = format!(r#"{{"inputs": {inputs}, "channel": [{exchange}]}}"#);
    acknowledged_exchange(&parsed(&entry)).expect("the case reads")
}

/// The request names the mappings input by `str()`, so a case without `KESTRIKE_MAPPINGS` is
/// acknowledged by the request `contain None`, and `acknowledged` must be the JSON boolean `true`.
#[test]
fn each_conjunct_of_the_acknowledged_exchange_fails_alone() {
    let inputs = r#"{"KESTRIKE_MAPPINGS": "/m"}"#;
    let exchange = |request: &str, acknowledged: &str, census: &str| {
        format!(r#"{{"request": "{request}", "acknowledged": {acknowledged}, "census": {census}}}"#)
    };
    assert!(acknowledged(
        inputs,
        &exchange("contain /m", "true", r#"["x"]"#)
    ));
    assert!(!acknowledged(
        inputs,
        &exchange("contain /n", "true", r#"["x"]"#)
    ));
    assert!(!acknowledged(
        inputs,
        &exchange("contain /m", "1", r#"["x"]"#)
    ));
    assert!(!acknowledged(inputs, &exchange("contain /m", "true", "[]")));
    assert!(acknowledged(
        "{}",
        &exchange("contain None", "true", r#"["x"]"#)
    ));
    assert!(!acknowledged(
        "{}",
        &exchange("contain /m", "true", r#"["x"]"#)
    ));
    let numbered = r#"{"KESTRIKE_MAPPINGS": 5}"#;
    assert!(acknowledged(
        numbered,
        &exchange("contain 5", "true", r#"["x"]"#)
    ));
}

fn stray(untracked: &str, artifacts: &str) -> Value {
    Value::Array(stray_untracked(&value(untracked), &value(artifacts)).expect("the entries read"))
}

/// The entries outside the artifacts directory compare by the parts of a pure POSIX path: `//` is a
/// root of its own, empty and `.` names drop out, and an artifacts path of no part or under `..` leaves
/// every entry stray.
#[test]
fn the_stray_entries_stand_outside_the_artifacts_parts() {
    let entries = r#"["t//h/./x", "t/x", "t/h"]"#;
    assert_eq!(stray(entries, r#""t/h/""#), value(r#"["t/x"]"#));
    for outside in [r#""""#, r#"".""#, r#""..""#, r#""../t""#] {
        assert_eq!(stray(entries, outside), value(entries), "{outside}");
    }
    let rooted = r#"["/t/x", "//t/x", "///t/x"]"#;
    assert_eq!(stray(rooted, r#""//t""#), value(r#"["/t/x", "///t/x"]"#));
    let surrogate = r#"["t/h/\udcff", "\udcff/x"]"#;
    assert_eq!(stray(surrogate, r#""t/h""#), value(r#"["\udcff/x"]"#));
    assert_eq!(stray(entries, "null"), value(r#"["unrecorded"]"#));
    assert_eq!(stray(r#""t/x""#, r#""t""#), value(r#"["unrecorded"]"#));
}

fn fault<T: std::fmt::Debug>(result: Result<T, Text>) -> String {
    result.expect_err("the rule faults").to_string()
}

/// A missing member's fault names the key. A type mismatch's fault names the kind found, or the two
/// items that do not sort, and the operation that needed another type.
#[test]
fn a_fault_names_the_member_and_the_kind() {
    assert_eq!(
        fault(case_arguments(&Object::new())),
        "the case holds no `id`"
    );
    let mut unsupported = row("{}");
    unsupported.remove("supported");
    assert_eq!(
        fault(manifest_refusal(
            &Text::from("r"),
            &unsupported,
            &parsed(RUNS)
        )),
        "the platform row holds no `supported`"
    );
    assert_eq!(
        fault(manifest_refusal(
            &Text::from("r"),
            &row("{}"),
            &parsed(r#"{"platforms": []}"#)
        )),
        "the profile's `platforms`: an array stands where an object is read by key"
    );
    assert_eq!(
        fault(declared_inputs_differ(
            &parsed(r#"{"env": {"A": "1"}}"#),
            &Value::Null
        )),
        "the case's `inputs`: null stands where an object is read by key"
    );
    let directory = parsed(r#"{"KESTRIKE_RELEASE_STATE_DIR": 5}"#);
    assert_eq!(
        fault(mappings_path(&directory)),
        "the input `KESTRIKE_RELEASE_STATE_DIR`: an integer stands where a string is read"
    );
    assert_eq!(
        fault(stray_untracked(&value(r#"["t/a", 5]"#), &value(r#""t""#))),
        "an untracked entry: an integer stands where a string is read"
    );
    assert_eq!(
        fault(envelope_gaps(
            &row(r#"{"cpu_features": ["a", 1]}"#),
            &host("{}")
        )),
        "the envelope's `cpu_features`: 'a' and 1 stand where items are sorted"
    );
    assert_eq!(
        fault(envelope_gaps(
            &row(r#"{"cpu_features": [["fp"]]}"#),
            &host("{}")
        )),
        "the envelope's `cpu_features`: an array stands where a key or a set member is read"
    );
    assert_eq!(
        fault(function_gap(
            &Text::from("r"),
            &row(r#"{"devices": 5}"#),
            &parsed(BOUND)
        )),
        "the envelope's `devices`: an integer stands where items are read"
    );
    let mut envelope = row("{}");
    envelope.insert("envelope", value(r#"["x"]"#));
    assert_eq!(
        fault(envelope_gaps(&envelope, &host("{}"))),
        "the platform row's `envelope`: an array stands where an object is read by key"
    );
    envelope.insert("envelope", value(r#""x""#));
    assert_eq!(
        fault(function_gap(&Text::from("r"), &envelope, &parsed(BOUND))),
        "the platform row's `envelope`: a string stands where an object is read by key"
    );
    assert_eq!(
        fault(envelope_gaps(&row(r#"{"devices": 5}"#), &host("{}"))),
        "the envelope's `devices`: an integer stands where an object is read by key"
    );
    assert_eq!(
        fault(envelope_gaps(&row(r#"{"cpu_features": 5}"#), &host("{}"))),
        "the envelope's `cpu_features`: an integer stands where items are read"
    );
    assert_eq!(
        fault(function_gap(
            &Text::from("r"),
            &row(r#"{"devices": [["0000:00:1f.0"]]}"#),
            &parsed(BOUND)
        )),
        "the envelope's `devices`: an array stands where a key or a set member is read"
    );
    assert_eq!(
        fault(function_gap(
            &Text::from("r"),
            &row(r#"{"devices": [1, "a"]}"#),
            &parsed(BOUND)
        )),
        "the envelope's `devices`: 1 and 'a' stand where items are sorted"
    );
    let exchange = r#"[{"request": "contain /m", "acknowledged": true, "census": ["x"]}]"#;
    let listed = parsed(&format!(r#"{{"inputs": ["x"], "channel": {exchange}}}"#));
    assert_eq!(
        fault(acknowledged_exchange(&listed)),
        "the case's `inputs`: an array stands where an object is read by key"
    );
    assert_eq!(
        fault(declared_inputs_differ(
            &parsed(r#"{"env": []}"#),
            &Value::Object(Object::new())
        )),
        "the role's `env`: an array stands where an object is read by key"
    );
    assert_eq!(
        fault(manifest_refusal(
            &Text::from("r"),
            &row("{}"),
            &Object::new()
        )),
        "the profile holds no `platforms`"
    );
    let mut unnamed = row("{}");
    unnamed.remove("machine");
    assert_eq!(
        fault(platform_defect(
            &Text::from("r"),
            &unnamed,
            &parsed(RUNS),
            &host("{}")
        )),
        "the platform row holds no `machine`"
    );
    let unplaced =
        r#"{"sha256": "0000000000000000000000000000000000000000000000000000000000000000"}"#;
    assert_eq!(
        fault(mappings_identity(&parsed(&format!(
            r#"{{"mappings": {unplaced}}}"#
        )))),
        "the recorded mappings holds no `path`"
    );
}

/// Python's `sorted` raises on `[[0], [1, 2], [1, "a"]]` when it compares `"a"` with `2`, after the
/// first two items compare in order.
#[test]
fn a_later_pair_that_does_not_order_is_the_fault() {
    let items = value(r#"[[0], [1, 2], [1, "a"]]"#);
    let Value::Array(items) = &items else {
        panic!("an array");
    };
    assert_eq!(
        fault(sorted(items.iter().collect(), "x")),
        "x: [1, 2] and [1, 'a'] stand where items are sorted"
    );
    let ordered = value(r#"[[0], [1, 2], [1, 3]]"#);
    let Value::Array(ordered) = &ordered else {
        panic!("an array");
    };
    assert!(sorted(ordered.iter().collect(), "x").is_ok());
}

/// With `KESTRIKE_MAPPINGS` the array `["\u0378"]`, the expected request holds U+0378 itself, a code
/// point Unicode 13.0 leaves unassigned: a request with U+0378 is acknowledged, and a request with the
/// six characters `\u0378` is refused.
#[test]
fn an_unassigned_code_point_spells_the_request_with_the_code_point() {
    let inputs = r#"{"KESTRIKE_MAPPINGS": ["\u0378"]}"#;
    let exchange = |request: &str| {
        format!(r#"{{"request": {request}, "acknowledged": true, "census": ["x"]}}"#)
    };
    assert!(acknowledged(inputs, &exchange(r#""contain ['\u0378']""#)));
    assert!(!acknowledged(inputs, &exchange(r#""contain ['\\u0378']""#)));
}

#[test]
fn the_declared_devices_sort_by_the_run_and_the_insertion_or_name_the_pair_that_does_not_order() {
    let entry = parsed(r#"{"mappings": {"functions": ["z"]}}"#);
    for (devices, outcome) in [
        (r#"[2, 1, 3, "a"]"#, Err("2 and 'a'")),
        (r#"[2, 4, 1, 5, "a"]"#, Err("4 and 'a'")),
        ("[3, 1, 2, true]", Ok("[1, True, 2, 3]")),
        ("[2, 1, NaN, 0]", Ok("[0, 1, 2, nan]")),
        ("[2, 1, true, 0]", Ok("[0, 1, True, 2]")),
        ("[2, 1, 1.0]", Ok("[1, 1.0, 2]")),
    ] {
        let row = parsed(&format!(r#"{{"envelope": {{"devices": {devices}}}}}"#));
        let gap = function_gap(&Text::from("r"), &row, &entry)
            .map(|gap| gap.map(|gap| gap.to_string()))
            .map_err(|fault| fault.to_string());
        let expected = match outcome {
            Ok(sorted) => Ok(Some(format!(
                "binds PCI functions ['z'] outside platform row r's envelope devices {sorted}"
            ))),
            Err(pair) => Err(format!(
                "the envelope's `devices`: {pair} stand where items are sorted"
            )),
        };
        assert_eq!(gap, expected, "{devices}");
    }
}
