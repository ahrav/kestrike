use std::collections::BTreeMap;
use std::sync::LazyLock;

use super::{parse_samples, per_request, summarize};
use crate::decimal::Decimal;
use crate::hit_gate::{Kind, QUANTILES, Refusal, Sample, microseconds};
use crate::json::{self, Integer, Object, Value};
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

fn text_of(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a text of scalar values"),
        other => panic!("a text, not {other:?}"),
    }
}

fn double(value: &Value) -> f64 {
    match text_of(value) {
        "nan" => f64::NAN,
        digits => f64::from_bits(u64::from_str_radix(digits, 16).expect("hexadecimal digits")),
    }
}

/// `as_recorded` writes each float of `value` as the 16 hexadecimal digits of its bits, and every NaN
/// as `nan`, the form of the recorded document.
fn as_recorded(value: Value) -> Value {
    match value {
        Value::Float(float) if float.is_nan() => word("nan"),
        Value::Float(float) => word(&format!("{:016x}", float.to_bits())),
        Value::Array(values) => Value::Array(values.into_iter().map(as_recorded).collect()),
        Value::Object(object) => {
            let mut out = Object::new();
            for (key, value) in object.iter() {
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

fn child<'a>(node: &'a mut Value, key: &Value) -> &'a mut Value {
    match (node, key) {
        (Value::Object(object), Value::String(key)) => object
            .get_mut(key.to_str().expect("a key of scalar values"))
            .unwrap_or_else(|| panic!("the document holds {key:?}")),
        (Value::Array(items), Value::Integer(at)) => {
            &mut items[usize::try_from(count(&Value::Integer(at.clone()))).expect("an index")]
        }
        (node, key) => panic!("{key:?} names no member of {node:?}"),
    }
}

fn edited(document: &Value, edits: &Value) -> Value {
    let mut document = document.clone();
    for edit in items(edits) {
        let [path, value] = items(edit) else {
            panic!("an edit of a path and a value, not {edit:?}");
        };
        let (last, parents) = items(path).split_last().expect("a path of one key or more");
        let mut node = &mut document;
        for key in parents {
            node = child(node, key);
        }
        let delete =
            matches!(value, Value::Object(o) if o.get("delete") == Some(&Value::Bool(true)));
        match (node, last) {
            (Value::Object(object), Value::String(key)) if delete => {
                object.remove(key.to_str().expect("a key of scalar values"));
            }
            (Value::Object(object), Value::String(key)) => {
                object.insert(key.clone(), value.clone())
            }
            (node, key) => *child(node, key) = value.clone(),
        }
    }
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
        if !STATED.contains(&name) {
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
