use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use super::{GRANTS, parse_samples, per_request, reserve, summarize};
use crate::decimal::Decimal;
use crate::heap::{asked, limited, refusals};
use crate::hit_gate::judgment::reason;
use crate::hit_gate::test_support::UNFIT_LIMIT;
use crate::hit_gate::{Kind, QUANTILES, Refusal, Sample, microseconds};
use crate::json::{self, Integer, Object, Value};
use crate::measurement_frame::edits_support::apply;
use crate::measurement_frame::numbers_support::word as text_of;
use crate::measurement_frame::records_support::committed;
use crate::measurement_frame::samples_support::{qualification, samples_file};
use crate::measurement_frame::test_support::{items, members};
use crate::measurement_frame::vocabulary::{H, TAIL};
use crate::measurement_frame::{RecordKind, floor_kind};
use crate::text::Text;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("recorded_samples.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

/// The rows whose outcome under the script is a value and under the library a fault.
const STATED: [&str; 4] = [
    "a routed hit of a record that is a text",
    "a routed hit of records that are a text",
    "an edge naming a member that is a text",
    "a tail threshold that is a text",
];

/// The rows where the script writes U+0378 inside a list as `\u0378`, and the library writes U+0378
/// literally.
const ESCAPED: [&str; 2] = [
    "the protocol's count as a list of an unassigned code point",
    "a routed hit of a size that is a list of an unassigned code point",
];

fn rows(name: &str) -> &'static [Value] {
    items(
        RECORDED
            .get(name)
            .unwrap_or_else(|| panic!("the recorded document holds {name}")),
    )
}

fn case(name: &str) -> &'static Object {
    rows("cases")
        .iter()
        .map(members)
        .find(|row| row.get("name") == Some(&word(name)))
        .unwrap_or_else(|| panic!("the recorded document holds the case {name}"))
}

fn word(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn number(n: u64) -> Value {
    Value::Integer(Integer::from(n))
}

fn count(value: &Value) -> u64 {
    match value {
        Value::Integer(count) => count.to_string().parse().expect("a count below 2^64"),
        other => panic!("a count, not {other:?}"),
    }
}

fn double(value: &Value) -> f64 {
    match text_of(value) {
        "nan" => f64::NAN,
        digits => f64::from_bits(u64::from_str_radix(digits, 16).expect("hexadecimal digits")),
    }
}

/// The members of a summary entry that the recorded document writes as the bits of a double.
const DOUBLES: [&str; 4] = ["threshold_ms", "rate", "low", "high"];

/// `as_recorded` writes each float of `value` as the 16 hexadecimal digits of its bits, and every NaN
/// as `nan`, the form of the recorded document. It panics where an object holding `exceedances` holds
/// a member named in [`DOUBLES`] with a non-float value.
fn as_recorded(value: Value) -> Value {
    match value {
        Value::Float(float) if float.is_nan() => word("nan"),
        Value::Float(float) => word(&format!("{:016x}", float.to_bits())),
        Value::Array(values) => Value::Array(values.into_iter().map(as_recorded).collect()),
        Value::Object(object) => {
            let edge = object.get("exceedances").is_some();
            let mut out = Object::new();
            for (key, value) in object.iter() {
                assert!(
                    !edge
                        || !DOUBLES.iter().any(|name| *key == *name)
                        || matches!(value, Value::Float(_)),
                    "{key} is a float, not {value:?}"
                );
                out.insert(key.clone(), as_recorded(value.clone()));
            }
            Value::Object(out)
        }
        other => other,
    }
}

fn policy() -> &'static Value {
    committed().0.get(RecordKind::Policy).document()
}

fn edited(document: &Value, edits: &Value) -> Value {
    let mut document = document.clone();
    apply(&mut document, edits);
    document
}

fn expand(runs: &Value) -> Vec<(u64, &str, u64)> {
    let mut rows = Vec::new();
    for run in items(runs) {
        let [n, base, step, stratum, source] = items(run) else {
            panic!("a run of five values, not {run:?}");
        };
        for j in 0..count(n) {
            rows.push((
                count(base) + (j * count(step)) % 997,
                text_of(stratum),
                count(source),
            ));
        }
    }
    rows
}

fn sample(sample: &Sample) -> Value {
    Value::Array(vec![
        number(sample.intended()),
        number(sample.attempted()),
        number(sample.admitted()),
        number(sample.end()),
        number(sample.record()),
        word(sample.stratum().name()),
        number(sample.source()),
    ])
}

fn fields(fields: BTreeMap<&'static str, (Object, Vec<Text>)>) -> Value {
    let mut out = Object::new();
    for field in [H, TAIL] {
        let (summary, reasons) = fields[field].clone();
        let reasons = reasons.into_iter().map(Value::String).collect();
        out.insert(
            field,
            Value::Array(vec![Value::Object(summary), Value::Array(reasons)]),
        );
    }
    Value::Object(out)
}

fn run(row: &Object) -> Result<Value, Refusal> {
    let get = |key: &str| {
        row.get(key)
            .unwrap_or_else(|| panic!("the case holds {key}"))
    };
    let workload = text_of(get("workload"));
    let mut data = match row.get("runs") {
        Some(runs) => samples_file(&[], "hit", workload, 0, &expand(runs)),
        None => text_of(get("data")).as_bytes().to_vec(),
    };
    data.resize(data.len() + count(get("padding")) as usize, b'\n');
    let argument = Text::from(row.get("argument").map_or(workload, text_of));
    let q = edited(qualification(), get("qualification"));
    let value = match text_of(get("call")) {
        "parse_samples" => {
            let (header, samples) = parse_samples(&data, &argument, &q)?;
            Value::Array(vec![
                Value::Object(header),
                Value::Array(samples.iter().map(sample).collect()),
            ])
        }
        "per_request" => {
            let held = edited(policy(), get("policy"));
            fields(per_request(&data, &argument, &held, &q, double(get("z")))?)
        }
        other => panic!("a call of parse_samples or per_request, not {other}"),
    };
    Ok(as_recorded(value))
}

const NOT_JSON: &str = " is not JSON: ";

/// `checked` runs the recorded case `name` and holds its outcome to the recorded one: a value to the
/// recorded value and a refusal to the recorded sentence. For a recorded `raised` outcome, `checked`
/// accepts any [`Kind::Fault`]. When the recorded sentence contains ` is not JSON: `, `checked`
/// compares the prefix through that marker, because the JSON reader supplies the rest.
fn checked(name: &str) -> Result<Value, Refusal> {
    let row = case(name);
    let observed = run(row);
    let recorded = members(row.get("outcome").expect("the case holds an outcome"));
    let (kind, expected) = recorded.iter().next().expect("an outcome of one member");
    match (kind.to_str(), &observed) {
        (Some("value"), Ok(value)) => assert_eq!(value, expected, "{name}"),
        (Some("refused"), Err(refusal)) if refusal.kind() == Kind::Refused => {
            let expected = text_of(expected);
            let sentence = refusal.sentence().to_string();
            match expected.find(NOT_JSON) {
                Some(at) => assert!(
                    sentence.starts_with(&expected[..at + NOT_JSON.len()]),
                    "{name}: {sentence} against {expected}"
                ),
                None => assert_eq!(sentence, expected, "{name}"),
            }
        }
        (Some("raised"), Err(refusal)) if refusal.kind() == Kind::Fault => {}
        (kind, observed) => {
            panic!("{name}: the script gives {kind:?} {expected:?}, the library {observed:?}")
        }
    }
    observed
}

fn refused(name: &str) -> String {
    match checked(name) {
        Err(refusal) if refusal.kind() == Kind::Refused => refusal.sentence().to_string(),
        other => panic!("{name} is refused, not {other:?}"),
    }
}

fn fault(name: &str) -> String {
    match checked(name) {
        Err(refusal) if refusal.kind() == Kind::Fault => refusal.sentence().to_string(),
        other => panic!("{name} is a fault, not {other:?}"),
    }
}

fn taken(name: &str) -> Value {
    checked(name).unwrap_or_else(|refusal| panic!("{name} is taken, not refused: {refusal}"))
}

const SHAPE: &str =
    "a sample is not [intended_us, attempted_us, admitted_us, end_us, record, stratum, source]";
const HEADER: &str = "the samples header is not the hit gate's header of workload request-weighted";
const LINES: &str = "the samples file holds another line count than a header and the protocol's None requests, at most 4194304";

fn limits(members: &[(&str, Decimal)]) -> BTreeMap<Text, Decimal> {
    members
        .iter()
        .map(|(name, limit)| (Text::from(*name), limit.clone()))
        .collect()
}

fn exact(us: u64) -> Decimal {
    Decimal::from_integer(&Integer::from(us))
}

fn entry<'a>(summary: &'a Object, name: &str) -> &'a Object {
    members(
        summary
            .get(name)
            .unwrap_or_else(|| panic!("the summary holds {name}")),
    )
}

fn object(members: &[(&str, Value)]) -> Object {
    let mut out = Object::new();
    for (key, value) in members {
        out.insert(*key, value.clone());
    }
    out
}

fn float(value: &Value) -> f64 {
    match value {
        Value::Float(float) => *float,
        other => panic!("a float, not {other:?}"),
    }
}

fn request_weighted() -> Text {
    Text::from("request-weighted")
}

#[test]
fn a_4000_request_stratum_reports_p99_and_a_wilson_edge_rate_not_a_p999_quantile() {
    let values: Vec<u64> = (500..4500).collect();
    let summary =
        summarize(&values, 2.0, Some(&limits(&[("p999", exact(4000))]))).expect("a summary");
    assert_eq!(
        entry(&summary, "p99"),
        &object(&[
            ("kind", word("quantile")),
            ("value_us", number(values[3959]))
        ])
    );
    let p999 = entry(&summary, "p999");
    assert_eq!(p999.get("kind"), Some(&word("edge")));
    assert_eq!(p999.get("value_us"), None);
    assert_eq!(
        (
            p999.get("exceedances"),
            p999.get("rate"),
            p999.get("threshold_ms")
        ),
        (
            Some(&number(500)),
            Some(&Value::Float(500.0 / 4000.0)),
            Some(&Value::Float(4.0))
        )
    );
    let rate = 500.0 / 4000.0;
    assert!(float(p999.get("low").expect("a low edge")) < rate);
    assert!(float(p999.get("high").expect("a high edge")) > rate);
}

#[test]
fn expected_exceedances_decide_the_floor_kind_at_each_boundary() {
    let (name, p999) = QUANTILES[3];
    assert_eq!(name, "p999");
    let kinds: Vec<&str> = [999, 1000, 9999, 10_000]
        .into_iter()
        .map(|requests| floor_kind(requests, p999))
        .collect();
    assert_eq!(kinds, ["beyond the sample", "edge", "edge", "quantile"]);
    let summary = summarize(&[], 2.0, None).expect("a summary");
    assert_eq!(
        entry(&summary, "p50"),
        &object(&[("kind", word("beyond the sample"))])
    );
}

#[test]
fn an_edge_without_a_declared_threshold_names_the_missing_input() {
    let values: Vec<u64> = (0..4000).collect();
    let summary =
        summarize(&values, 2.0, Some(&limits(&[("p99", exact(3000))]))).expect("a summary");
    assert_eq!(
        entry(&summary, "p999"),
        &object(&[
            ("kind", word("edge")),
            (
                "reason",
                word("the policy declares no edge threshold for this quantile")
            ),
        ])
    );
}

#[test]
fn a_value_at_the_ceiling_is_an_exceedance() {
    let mut values = vec![700; 3999];
    values.push(3000);
    let ceiling = microseconds(&Value::Float(3.0)).expect("a number of milliseconds");
    let summary = summarize(&values, 2.0, Some(&limits(&[("p999", ceiling)]))).expect("a summary");
    let p999 = entry(&summary, "p999");
    assert_eq!(
        (p999.get("exceedances"), p999.get("threshold_ms")),
        (Some(&number(1)), Some(&Value::Float(3.0)))
    );
}

fn field(data: &[u8], held: &Value, name: &str) -> (Object, Vec<Text>) {
    let mut fields = per_request(data, &request_weighted(), held, qualification(), 2.0)
        .expect("both reader fields");
    fields.remove(name).expect("the reader field")
}

fn tail_p999(summary: &Object) -> &Object {
    entry(members(summary.get("tails").expect("the tails")), "hit")
        .get("p999")
        .map(members)
        .expect("the hit tail's p999")
}

#[test]
fn the_request_tail_rates_its_edge_against_a_declared_threshold() {
    let mut latencies = vec![500; 3995];
    latencies.extend([5000; 5]);
    let data = samples_file(&latencies, "hit", "request-weighted", 0, &[]);
    let mut held = policy().clone();
    let (summary, _) = field(&data, &held, TAIL);
    assert_eq!(
        tail_p999(&summary).get("reason"),
        Some(&word(
            "the policy declares no edge threshold for this quantile"
        ))
    );
    let Value::Object(record) = &mut held else {
        panic!("the policy is an object");
    };
    let Some(Value::Object(edges)) = record.get_mut("request_tail_edge_ms") else {
        panic!("the policy holds request_tail_edge_ms");
    };
    edges.insert("p999", Value::Float(4.0));
    let (summary, _) = field(&data, &held, TAIL);
    let p999 = tail_p999(&summary);
    assert_eq!(
        (p999.get("threshold_ms"), p999.get("exceedances")),
        (Some(&Value::Float(4.0)), Some(&number(5)))
    );
}

#[test]
fn an_h_cell_holding_errors_names_them() {
    let data = samples_file(
        &[500; 3990],
        "hit",
        "request-weighted",
        0,
        &[(9, "error", 0); 10],
    );
    let (h, reasons) = field(&data, policy(), H);
    assert_eq!(entry(&h, "strata").get("error"), Some(&number(10)));
    assert_eq!(
        reasons,
        [Text::from(
            "the samples format records no timeout or deadline, so 10 error outcomes cannot be censored at a deadline"
        )]
    );
}

#[test]
fn each_recorded_summary_gives_the_recorded_bits() {
    for row in rows("summarize") {
        let [n, z, declared, outcome] = items(row) else {
            panic!("a row of four values, not {row:?}");
        };
        let values: Vec<u64> = match n {
            Value::Array(given) => given.iter().map(count).collect(),
            n => {
                let mut values: Vec<u64> = (0..count(n)).map(|i| 100 + (i * 7919) % 5003).collect();
                values.sort_unstable();
                values
            }
        };
        let declared = match declared {
            Value::Null => None,
            Value::Object(declared) => Some(
                declared
                    .iter()
                    .map(|(name, ms)| (name.clone(), microseconds(ms).expect("a number")))
                    .collect::<BTreeMap<_, _>>(),
            ),
            other => panic!("limits or null, not {other:?}"),
        };
        let summary = summarize(&values, double(z), declared.as_ref()).expect("a summary");
        assert_eq!(
            Some(&as_recorded(Value::Object(summary))),
            members(outcome).get("value"),
            "{row:?}"
        );
    }
}

#[test]
fn each_recorded_case_gives_the_recorded_outcome() {
    for row in rows("cases") {
        let name = text_of(members(row).get("name").expect("a named case"));
        if !STATED.contains(&name) && !ESCAPED.contains(&name) {
            let _ = checked(name);
        }
    }
}

const GOOD: &str = "a final line feed";

#[test]
fn bytes_without_a_final_line_feed_are_refused_beside_bytes_that_end_in_one() {
    assert_eq!(refused("no final line feed"), LINES);
    taken(GOOD);
}

#[test]
fn a_header_alone_is_taken_under_null_protocol_requests_and_refused_under_one() {
    taken("a header alone");
    assert_eq!(
        refused("a header alone under one protocol request"),
        "the samples file holds another line count than a header and the protocol's 1 requests, at most 4194304"
    );
}

#[test]
fn a_header_alone_of_requests_null_is_refused_and_one_of_requests_0_taken() {
    assert_eq!(refused("a header alone of requests null"), HEADER);
    taken("a header alone");
}

#[test]
fn protocol_requests_take_the_count_of_samples_as_an_integer_or_a_float_and_refuse_another() {
    taken("the protocol's count of requests");
    taken("the protocol's count of requests as a float");
    taken("the protocol's count of one request as true");
    assert_eq!(
        refused("one request past the protocol's count"),
        "the samples file holds another line count than a header and the protocol's 9 requests, at most 4194304"
    );
    assert_eq!(
        refused("the protocol's count of requests as a text"),
        "the samples file holds another line count than a header and the protocol's ten requests, at most 4194304"
    );
}

#[test]
fn line_feeds_past_max_requests_are_refused_before_a_line_is_decoded() {
    assert_eq!(refused("2^22 + 2 line feeds"), LINES);
    assert!(refused("2^22 + 1 line feeds").starts_with("a sample is not JSON: "));
}

#[test]
fn a_first_line_that_is_no_json_is_refused_by_the_parse() {
    assert!(
        refused("a first line that is no JSON").starts_with("the samples header is not JSON: ")
    );
    taken(GOOD);
}

#[test]
fn a_header_off_the_hit_gates_keys_is_refused() {
    for name in [
        "a header key more",
        "a header key less",
        "a header key renamed",
        "a header that is a list",
    ] {
        assert_eq!(refused(name), HEADER, "{name}");
    }
    taken(GOOD);
}

#[test]
fn each_header_count_as_a_float_or_below_0_is_refused() {
    for key in [
        "rate",
        "requests",
        "seed",
        "slots",
        "source",
        "started_unix_ms",
    ] {
        assert_eq!(
            refused(&format!("a header {key} as a float")),
            HEADER,
            "{key}"
        );
    }
    assert_eq!(refused("a header rate below 0"), HEADER);
    taken(GOOD);
}

#[test]
fn a_header_previous_is_none_or_a_digest() {
    taken(GOOD);
    taken("a header previous digest");
    assert_eq!(refused("a header previous of another text"), HEADER);
    assert_eq!(refused("a header previous of a 64-digit integer"), HEADER);
}

#[test]
fn a_header_of_another_workload_records_or_weights_is_refused() {
    for name in [
        "a header of another workload",
        "a header of other records",
        "a header of other weights",
    ] {
        assert_eq!(refused(name), HEADER, "{name}");
    }
    taken(GOOD);
}

#[test]
fn a_sample_line_that_is_no_json_is_refused_by_the_parse_ahead_of_an_earlier_malformed_sample() {
    assert!(refused("a sample line that is no JSON").starts_with("a sample is not JSON: "));
    assert!(
        refused("a malformed sample before a line that is no JSON")
            .starts_with("a sample is not JSON: ")
    );
    assert_eq!(refused("a malformed sample before a sample"), SHAPE);
    taken(GOOD);
}

#[test]
fn each_malformed_sample_is_refused_beside_a_well_formed_one() {
    for name in [
        "a sample that is an object",
        "a sample of six fields",
        "a sample of eight fields",
        "a sample intended as a float",
        "a sample attempted as a float",
        "a sample admitted as a float",
        "a sample end as a float",
        "a sample source as a float",
        "a sample intended below 0",
        "a sample record as a float",
        "a sample stratum outside the strata",
        "a sample stratum that is no text",
    ] {
        assert_eq!(refused(name), SHAPE, "{name}");
    }
    taken(GOOD);
}

#[test]
fn a_sample_record_is_an_index_of_the_workloads_records() {
    assert_eq!(refused("a sample record of -1"), SHAPE);
    assert_eq!(refused("a sample record past the last index"), SHAPE);
    taken("a sample record at the last index");
}

#[test]
fn a_sample_time_is_an_integer_below_2_to_the_64() {
    taken("a sample end of 2^64 - 1");
    assert_eq!(refused("a sample end of 2^64"), SHAPE);
}

#[test]
fn a_samples_times_ascend_from_intended_to_end() {
    for name in [
        "a sample attempted before intended",
        "a sample admitted before attempted",
        "a sample end before admitted",
    ] {
        assert_eq!(refused(name), SHAPE, "{name}");
    }
    taken("a sample of equal times");
}

#[test]
fn a_qualification_without_protocol_requests_is_a_fault_ahead_of_the_line_count() {
    assert_eq!(
        fault("a qualification without protocol requests"),
        "the qualification holds no protocol.requests"
    );
    assert_eq!(refused("no final line feed"), LINES);
    assert_eq!(
        fault("a qualification without protocol requests over a taken file"),
        "the qualification holds no protocol.requests"
    );
    taken(GOOD);
}

#[test]
fn an_unknown_workload_is_a_fault_behind_the_line_count_and_the_headers_parse() {
    assert_eq!(
        fault("an unknown workload"),
        "the qualification holds no workload absent"
    );
    assert_eq!(refused("a header rate as a float"), HEADER);
    assert_eq!(refused("an unknown workload behind the line count"), LINES);
    assert!(
        refused("an unknown workload behind the header's parse")
            .starts_with("the samples header is not JSON: ")
    );
    assert_eq!(
        fault("a qualification without the file's workload"),
        "the qualification holds no workload request-weighted"
    );
    taken(GOOD);
}

#[test]
fn a_workload_without_records_or_weights_is_a_fault_behind_the_headers_keys_and_previous() {
    assert_eq!(
        fault("a workload without records"),
        "the qualification's workload request-weighted holds no records"
    );
    assert_eq!(
        fault("a workload without weights"),
        "the qualification's workload request-weighted holds no weights"
    );
    assert_eq!(
        fault("a workload without records under a header of another workload"),
        "the qualification's workload request-weighted holds no records"
    );
    for name in [
        "a workload without records behind the header's keys",
        "a workload without records behind a header rate as a float",
        "a workload without records behind the header's previous",
    ] {
        assert_eq!(refused(name), HEADER, "{name}");
    }
    taken(GOOD);
}

#[test]
fn records_without_a_length_are_a_fault_at_the_first_sample_that_reaches_the_record_test() {
    assert_eq!(
        fault("records without a length"),
        "the qualification's workload request-weighted holds records that have no length: 5"
    );
    assert_eq!(
        refused("records without a length behind a malformed sample"),
        SHAPE
    );
    assert!(
        refused("records without a length before a line that is no JSON")
            .starts_with("a sample is not JSON: ")
    );
    taken("records without a length under a header alone");
    assert_eq!(
        refused("records without a length and a sample time as a float"),
        SHAPE
    );
    for name in [
        "records without a length and a sample record as a float",
        "records without a length and a sample stratum outside the strata",
        "records without a length and a sample end before admitted",
    ] {
        assert_eq!(
            fault(name),
            "the qualification's workload request-weighted holds records that have no length: 5",
            "{name}"
        );
    }
}

fn stated(name: &str) -> String {
    let row = case(name);
    let recorded = members(row.get("outcome").expect("the case holds an outcome"));
    assert!(recorded.get("value").is_some(), "the script takes {name}");
    match run(row) {
        Err(refusal) if refusal.kind() == Kind::Fault => refusal.sentence().to_string(),
        other => panic!("{name} is a fault, not {other:?}"),
    }
}

const TEN_HITS: &str = "a samples file of ten hits";

#[test]
fn a_routed_hit_whose_record_holds_no_size_is_a_fault() {
    assert_eq!(
        stated("a routed hit of a record that is a text"),
        "the samples header's record 0 of workload request-weighted holds no size"
    );
    taken("a routed hit of a record that is a text, parsed");
    taken("a residual hit of a record that is a text");
    assert_eq!(
        fault("a routed hit of an empty record"),
        "the samples header's record 0 of workload request-weighted holds no size"
    );
    assert_eq!(
        stated("a routed hit of records that are a text"),
        "the samples header's record 0 of workload request-weighted holds no size"
    );
    taken(TEN_HITS);
}

#[test]
fn a_policy_without_h_edge_or_request_tail_edge_ms_is_a_fault() {
    assert_eq!(
        fault("a policy without h.edge"),
        "the policy holds no h.edge object"
    );
    assert_eq!(
        fault("a policy without request_tail_edge_ms"),
        "the policy holds no request_tail_edge_ms object"
    );
    taken(TEN_HITS);
}

#[test]
fn an_edge_limit_is_a_number_of_milliseconds_the_workload_holds() {
    assert_eq!(
        fault("an edge naming no member of the workload"),
        "the qualification's workload request-weighted holds no member 'p95_ms'"
    );
    assert_eq!(
        fault("an edge whose member name is no text"),
        "the qualification's workload request-weighted holds no member 5"
    );
    assert_eq!(
        stated("an edge naming a member that is a text"),
        "the qualification's workload request-weighted's p99_ms is no number of milliseconds: str"
    );
    assert_eq!(
        fault("an edge naming a member that is a boolean"),
        "the qualification's workload request-weighted's p99_ms is no number of milliseconds: True"
    );
    assert_eq!(
        fault("an edge naming a member that is null"),
        "the qualification's workload request-weighted's p99_ms is no number of milliseconds: None"
    );
    taken(TEN_HITS);
}

#[test]
fn a_tail_threshold_is_a_number_of_milliseconds() {
    assert_eq!(
        stated("a tail threshold that is a text"),
        "the policy's request_tail_edge_ms p50 is no number of milliseconds: str"
    );
    assert_eq!(
        fault("a tail threshold that is a boolean"),
        "the policy's request_tail_edge_ms p50 is no number of milliseconds: False"
    );
    taken(TEN_HITS);
}

#[test]
fn a_threshold_past_the_largest_double_in_milliseconds_is_a_fault() {
    let past = "the edge threshold of p50 has no double in milliseconds";
    assert_eq!(fault("a tail threshold past the largest double"), past);
    taken("a tail threshold below the largest double");
    assert_eq!(
        fault("a ceiling past the largest double"),
        "the edge threshold of p90 has no double in milliseconds"
    );
    taken(TEN_HITS);
}

fn reasons(value: &Value, name: &str) -> Value {
    items(members(value).get(name).expect("the reader field"))[1].clone()
}

#[test]
fn h_names_its_routed_errors_and_the_tail_every_error() {
    let sentence = word(
        "the samples format records no timeout or deadline, so 10 error outcomes cannot be censored at a deadline",
    );
    let routed = taken("routed errors");
    assert_eq!(reasons(&routed, H), Value::Array(vec![sentence.clone()]));
    assert_eq!(reasons(&routed, TAIL), Value::Array(vec![sentence.clone()]));
    let residual = taken("residual errors");
    assert_eq!(reasons(&residual, H), Value::Array(Vec::new()));
    assert_eq!(reasons(&residual, TAIL), Value::Array(vec![sentence]));
}

#[test]
fn the_line_count_is_refused_ahead_of_the_headers_parse_and_the_header_ahead_of_the_samples() {
    assert_eq!(
        refused("a first line that is no JSON without a final line feed"),
        LINES
    );
    assert_eq!(refused("no bytes"), LINES);
    assert_eq!(
        refused("2^22 + 2 line feeds behind a first line that is no JSON"),
        LINES
    );
    assert!(
        refused("2^22 + 1 line feeds behind a first line that is no JSON")
            .starts_with("the samples header is not JSON: ")
    );
    assert_eq!(
        refused("a header key more before a sample line that is no JSON"),
        HEADER
    );
    assert!(refused("a sample line that is no JSON").starts_with("a sample is not JSON: "));
}

#[test]
fn per_request_faults_in_the_order_it_reads_its_inputs() {
    assert_eq!(
        fault("a routed hit of an empty record under a policy without h.edge"),
        "the samples header's record 0 of workload request-weighted holds no size"
    );
    assert_eq!(
        fault("a policy without h.edge"),
        "the policy holds no h.edge object"
    );
    assert_eq!(
        fault("a ceiling past the largest double under a policy without request_tail_edge_ms"),
        "the edge threshold of p90 has no double in milliseconds"
    );
    assert_eq!(
        fault("a policy without request_tail_edge_ms"),
        "the policy holds no request_tail_edge_ms object"
    );
}

fn h_summary(fields: &Value) -> &Object {
    members(&items(members(fields).get(H).expect("the reader field H"))[0])
}

fn sizes(fields: &Value) -> Vec<String> {
    members(h_summary(fields).get("sizes").expect("the sizes"))
        .iter()
        .map(|(key, _)| key.to_string())
        .collect()
}

#[test]
fn a_header_equal_to_the_workload_as_numbers_is_taken_and_keys_its_sizes_by_its_own_numbers() {
    let fields = taken("a header of records and weights equal as numbers");
    assert_eq!(sizes(&fields), ["15743", "241011", "8076", "8192.0"]);
    taken("a header requests other than its count of samples");
    assert_eq!(sizes(&taken(TEN_HITS)), ["15743", "241011", "8076", "8192"]);
}

#[test]
fn h_routes_by_the_headers_source_and_keys_records_of_one_size_together() {
    let fields = taken("routed hits of distinct send, attempt and admission times");
    let h = h_summary(&fields);
    assert_eq!(
        members(h.get("strata").expect("the strata")).get("hit"),
        Some(&number(100))
    );
    assert_eq!(
        members(h.get("residual").expect("the residual")).get("hit"),
        Some(&number(15))
    );
    assert_eq!(sizes(&fields), ["15743", "241011", "8076", "8192"]);
    let fields = taken("routed hits of two records of one size");
    assert_eq!(sizes(&fields), ["15743", "241011", "8192"]);
    let joined = entry(
        members(h_summary(&fields).get("sizes").expect("the sizes")),
        "8192",
    );
    assert_eq!(joined.get("requests"), Some(&number(50)));
}

fn renamed(value: Value, from: &str, to: &str) -> Value {
    match value {
        Value::Array(values) => Value::Array(
            values
                .into_iter()
                .map(|value| renamed(value, from, to))
                .collect(),
        ),
        Value::Object(object) => {
            let mut out = Object::new();
            for (key, value) in object.iter() {
                let key = if *key == from {
                    Text::from(to)
                } else {
                    key.clone()
                };
                out.insert(key, renamed(value.clone(), from, to));
            }
            Value::Object(out)
        }
        other => other,
    }
}

#[test]
fn a_code_point_unicode_13_leaves_unassigned_inside_a_list_stands_unescaped() {
    let row = case(ESCAPED[0]);
    let outcome = members(row.get("outcome").expect("the case holds an outcome"));
    let recorded = text_of(outcome.get("refused").expect("the script refuses the case"));
    let sentence = match run(row) {
        Err(refusal) if refusal.kind() == Kind::Refused => refusal.sentence().to_string(),
        other => panic!("{} is refused, not {other:?}", ESCAPED[0]),
    };
    assert_ne!(sentence, recorded);
    assert_eq!(sentence, recorded.replace("\\u0378", "\u{378}"));
    let row = case(ESCAPED[1]);
    let outcome = members(row.get("outcome").expect("the case holds an outcome"));
    let recorded = outcome.get("value").expect("the script takes the case");
    let observed = run(row).expect("the library takes the case");
    assert_ne!(&observed, recorded);
    assert_eq!(&renamed(observed, "['\u{378}']", "['\\u0378']"), recorded);
}

#[test]
fn samples_file_writes_the_bytes_of_the_scripts_samples_file() {
    let recorded = |name: &str| text_of(case(name).get("data").expect("the case holds its bytes"));
    let file = samples_file(&[700; 10], "hit", "request-weighted", 0, &[]);
    assert_eq!(String::from_utf8(file).expect("UTF-8"), recorded(GOOD));
    let file = samples_file(&[], "hit", "request-weighted", 0, &[]);
    assert_eq!(
        String::from_utf8(file).expect("UTF-8"),
        recorded("a header alone")
    );
}

#[test]
fn the_recorded_document_holds_every_row_the_recorder_writes() {
    assert_eq!(rows("summarize").len(), 57);
    assert_eq!(rows("cases").len(), 112);
    let mut counts = BTreeMap::new();
    for row in rows("summarize") {
        if let n @ Value::Integer(_) = &items(row)[0] {
            *counts.entry(count(n)).or_insert(0) += 1;
        }
    }
    assert_eq!(
        counts,
        BTreeMap::from([(0, 9), (9, 9), (10, 9), (999, 9), (1000, 9), (10_000, 9)])
    );
    let rich: BTreeSet<&str> = rows("cases")
        .iter()
        .map(|row| text_of(members(row).get("name").expect("a named case")))
        .filter(|name| name.starts_with("every stratum"))
        .collect();
    assert_eq!(rich.len(), 5);
}

#[test]
#[should_panic(expected = "rate is a float")]
fn a_recorded_double_is_met_by_a_float_alone() {
    let mut entry = Object::new();
    entry.insert("exceedances", number(1));
    entry.insert("rate", word("3fe0000000000000"));
    as_recorded(Value::Object(entry));
}

fn granting<R>(grants: usize, call: impl FnOnce() -> R) -> R {
    GRANTS.with(|cell| cell.set(Some(grants)));
    let result = call();
    GRANTS.with(|cell| cell.set(None));
    result
}

fn refusal(result: Result<Value, Refusal>) -> (Kind, String) {
    match result {
        Err(refusal) => (refusal.kind(), refusal.sentence().to_string()),
        Ok(value) => panic!("a refusal, not {value:?}"),
    }
}

#[test]
fn a_refused_reservation_of_the_samples_is_a_fault_behind_every_refusal_of_the_lines() {
    let at = |name: &str, grants| granting(grants, || run(case(name)));
    let marked = at(GOOD, 0).expect_err("the samples' reservation is refused");
    assert_eq!(marked.kind(), Kind::Fault);
    assert!(marked.is_unfit(), "{marked:?}");
    let (kind, sentence) = refusal(at("a sample line that is no JSON", 0));
    assert_eq!(kind, Kind::Refused);
    assert!(sentence.starts_with("a sample is not JSON: "), "{sentence}");
    assert_eq!(
        refusal(at("a malformed sample before a sample", 0)),
        (Kind::Refused, SHAPE.to_owned())
    );
    taken(GOOD);
}

/// Each reservation of `per_request` that is refused, at its place in the count, ends the call in the
/// marked fault, which names no list; seven grants give both reader fields.
#[test]
fn each_refused_reservation_of_per_request_is_the_marked_fault() {
    let data = samples_file(&[700], "hit", "request-weighted", 0, &[]);
    let call = || {
        per_request(&data, &request_weighted(), policy(), qualification(), 2.0)
            .map(|fields| as_recorded(self::fields(fields)))
    };
    for (grants, list) in [
        (0, "the samples of the file"),
        (1, "the latencies of a stratum"),
        (5, "the hit latencies of a record size"),
        (6, "the routed hit latencies"),
    ] {
        let refused = granting(grants, call).expect_err(list);
        assert_eq!(refused.kind(), Kind::Fault, "{grants}, {list}");
        assert!(refused.is_unfit(), "{grants}, {list}: {refused:?}");
    }
    assert_eq!(
        granting(7, call).expect("both reader fields"),
        call().expect("both reader fields")
    );
}

/// A list of one latency asked for 1,024 more under a limit below that room: the one request is the
/// list's new room of 1,025 members, the limit refuses it, and the reservation returns the marked
/// fault with nothing more asked. Under a limit of 0 the same holds.
#[test]
fn a_reservation_the_allocator_refuses_is_the_marked_fault_and_asks_no_more() {
    for limit in [4096, 0] {
        let mut values: Vec<u64> = vec![7];
        values.shrink_to_fit();
        assert_eq!(values.capacity(), 1);
        let ((refused, turned_back), bytes) =
            limited(limit, || asked(|| refusals(|| reserve(&mut values, 1024))));
        let refusal = refused.expect_err("the list finds no room");
        assert!(refusal.is_unfit(), "{limit}: {refusal:?}");
        assert_eq!(turned_back, 1, "{limit}: requests the limit refused");
        assert_eq!(bytes, 1025 * size_of::<u64>(), "{limit}: bytes asked");
        assert_eq!(values, [7], "{limit}");
    }
}

#[test]
fn a_sample_line_whose_value_finds_no_room_is_a_fault_and_reads_as_a_reason_of_its_own() {
    let plain = samples_file(&[700], "hit", "request-weighted", 0, &[]);
    let mut data = plain.clone();
    data.extend(format!("[{}]\n", vec!["0"; 1_000_000].join(",")).bytes());
    let (workload, policy, qualification) = (request_weighted(), policy(), qualification());
    let raw = |data: &[u8]| per_request(data, &workload, policy, qualification, 2.0);
    let shown = |read: Result<_, Refusal>| read.map(|fields| as_recorded(self::fields(fields)));
    let read = |data: &[u8]| shown(raw(data));
    let fitting = shown(limited(UNFIT_LIMIT, || raw(&plain)));
    assert_eq!(fitting, read(&plain), "the file without the line");
    assert!(fitting.is_ok());
    let unfit = limited(UNFIT_LIMIT, || raw(&data)).expect_err("the line's value finds no room");
    assert!(unfit.is_unfit(), "{unfit:?}");
    assert_eq!(reason(&unfit), word("MemoryError: "));
    let (kind, sentence) = refusal(read(&data));
    assert_eq!((kind, sentence.as_str()), (Kind::Refused, SHAPE));
}
