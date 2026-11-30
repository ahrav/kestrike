use std::sync::LazyLock;

use super::*;
use crate::heap::asked;
use crate::hit_gate::Kind;
use crate::json;
use crate::measurement_frame::edits_support::{apply, line_of, string as string_of};
use crate::measurement_frame::test_support::{items, members};

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("recorded_cell.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

pub(crate) fn recorded() -> &'static Object {
    &RECORDED
}

pub(crate) fn rows(section: &str) -> &'static [Value] {
    items(
        RECORDED
            .get(section)
            .expect("the recorded document holds the section"),
    )
}

pub(crate) fn row(section: &str, name: &str) -> &'static Object {
    rows(section)
        .iter()
        .map(members)
        .find(|row| {
            row.get("name")
                .is_some_and(|named| matches!(named, Value::String(named) if *named == name))
        })
        .unwrap_or_else(|| panic!("{section} holds a row named {name}"))
}

pub(crate) fn edits_in(section: &str, name: &str) -> &'static Value {
    row(section, name)
        .get("edits")
        .expect("a row holds its edits")
}

fn edits(name: &str) -> &'static Value {
    edits_in("judge_cell", name)
}

pub(crate) fn name(row: &Object) -> String {
    string_of(row.get("name").expect("a row has a name")).to_string()
}

pub(crate) fn input<'a>(row: &'a Object, key: &str) -> &'a Value {
    row.get(key)
        .unwrap_or_else(|| panic!("{} holds its input {key}", name(row)))
}

/// The recorded outcome holds `value` where the script returned and `raises` where it raised; a raise
/// is a fault of the library.
pub(crate) fn assert_outcome(row: &Object, got: Result<Value, Refusal>) {
    let outcome = members(row.get("outcome").expect("a row records its outcome"));
    match (outcome.get("value"), got) {
        (Some(expected), Ok(got)) => {
            assert_eq!(json::line(&got), json::line(expected), "{}", name(row));
        }
        (None, Err(refusal)) => {
            assert!(outcome.get("raises").is_some(), "{}", name(row));
            assert_eq!(refusal.kind(), Kind::Fault, "{}: {refusal}", name(row));
        }
        (expected, got) => panic!("{}: recorded {expected:?}, got {got:?}", name(row)),
    }
}

fn inputs(edits: &Value) -> Object {
    let mut inputs = RECORDED
        .get("base")
        .expect("the document holds the base")
        .clone();
    apply(&mut inputs, edits);
    match inputs {
        Value::Object(inputs) => inputs,
        other => panic!("the edited base is an object, not {other:?}"),
    }
}

fn judge(
    inputs: &Object,
    summarize_samples: impl FnOnce(&Value, &Value) -> Result<Summarized, Refusal>,
) -> Result<Object, Refusal> {
    let input = |key: &str| {
        inputs
            .get(key)
            .unwrap_or_else(|| panic!("the base holds {key}"))
    };
    judge_cell(
        input("cell"),
        input("term"),
        input("host"),
        input("header"),
        input("envelope"),
        input("offered"),
        input("platforms"),
        members(input("bound")),
        summarize_samples,
    )
}

fn judged(edits: &Value) -> (Result<Object, Refusal>, Vec<Value>) {
    let inputs = inputs(edits);
    let summarized = items(inputs.get("summarized").expect("the base holds summarized"));
    let summaries = match &summarized[0] {
        Value::Null => None,
        Value::Object(summaries) => Some(summaries.clone()),
        other => panic!("summaries are an object or null, not {other:?}"),
    };
    let faults = items(&summarized[1])
        .iter()
        .map(|fault| match fault {
            Value::String(fault) => fault.clone(),
            other => panic!("a reason is a text, not {other:?}"),
        })
        .collect();
    let mut calls = Vec::new();
    let entry = judge(&inputs, |samples, workload| {
        calls.push(Value::Array(vec![samples.clone(), workload.clone()]));
        Ok((summaries, faults))
    });
    (entry, calls)
}

fn entry_of(name: &str) -> Object {
    let (entry, _) = judged(edits(name));
    entry.unwrap_or_else(|refusal| panic!("{name} gives an entry, not {refusal}"))
}

fn reasons(entry: &Object) -> Vec<String> {
    items(entry.get("reasons").expect("an entry holds its reasons"))
        .iter()
        .map(|reason| match reason {
            Value::String(reason) => reason.to_string(),
            other => panic!("a reason is a text, not {other:?}"),
        })
        .collect()
}

fn reasons_of(name: &str) -> Vec<String> {
    reasons(&entry_of(name))
}

fn recorded_reasons(name: &str) -> Vec<String> {
    let outcome = members(row("judge_cell", name).get("outcome").expect("an outcome"));
    reasons(members(outcome.get("value").expect("an entry")))
}

const TAKEN: &str = "a taken cell";

/// The row on which `python::repr` and Python 3.9 part: the library writes U+0378, which Unicode 13.0
/// leaves unassigned, as it is between the quotes, where the script writes its escape.
pub(crate) const UNASSIGNED: &str = "an undeclared host whose name holds an unassigned code point";

#[test]
fn every_recorded_entry_and_call_is_the_scripts() {
    for recorded in rows("judge_cell") {
        let recorded = members(recorded);
        if name(recorded) == UNASSIGNED {
            continue;
        }
        let (entry, calls) = judged(recorded.get("edits").expect("a row holds its edits"));
        assert_outcome(recorded, entry.map(Value::Object));
        let outcome = members(recorded.get("outcome").expect("a row records its outcome"));
        assert_eq!(
            json::line(&Value::Array(calls)),
            json::line(outcome.get("calls").expect("a row records its calls")),
            "{}",
            name(recorded)
        );
    }
}

#[test]
fn every_recorded_platform_problem_is_the_scripts() {
    for recorded in rows("platform_problem") {
        let recorded = members(recorded);
        let problem = platform_problem(input(recorded, "row"), input(recorded, "platforms"));
        assert_outcome(
            recorded,
            problem.map(|problem| problem.map_or(Value::Null, Value::String)),
        );
    }
}

#[derive(Clone, Copy)]
enum Place {
    Alone,
    BeforeTheRun,
    With(&'static str),
}

#[test]
fn each_way_out_and_reason_fires_alone_beside_the_taken_cell() {
    use Place::{Alone, BeforeTheRun, With};
    let named = "the cell names no frame field, class or evidence kind";
    let unbound =
        "the hit gate admitted these samples for no non-null candidate-arm run of a decided cell";
    let cases = [
        ("no term", named, Alone),
        ("a class outside CLASSES", named, Alone),
        ("an evidence outside EVIDENCE", named, Alone),
        (
            "a term without the cell's kind",
            "field hit_latency admits no hardware evidence; a column credits only its own kind",
            Alone,
        ),
        (
            "an undeclared host",
            "the cell names an undeclared host 'h1'",
            With("host h1 is not hit-gate run run-2's client instance i-h1"),
        ),
        (
            "a host that is not admitted",
            "host h1 is not admitted",
            BeforeTheRun,
        ),
        (
            "an untrusted clock",
            "host h1's clock is untrusted, so its cells read degraded",
            BeforeTheRun,
        ),
        (
            "a campaign header value that is null",
            "header iops is undeclared for hardware evidence",
            BeforeTheRun,
        ),
        (
            "a header value off its type",
            "header rate 'fast' is off its type",
            BeforeTheRun,
        ),
        (
            "a header value that differs from the envelope's",
            "header e_max is not the envelope's 2",
            BeforeTheRun,
        ),
        (
            "a rate that differs from the offered rate",
            "header rate 1000 is not the qualification's offered rate 999",
            BeforeTheRun,
        ),
        (
            "a CPU family other than the host's",
            "header cpu_family Graviton is not host h1's Intel",
            BeforeTheRun,
        ),
        (
            "a platform row outside the manifest",
            "platform row 'riscv-ebs' is not in the manifest",
            BeforeTheRun,
        ),
        (
            "a platform row supported as false",
            "Inconclusive: platform row unsupported",
            BeforeTheRun,
        ),
        (
            "a field no judge reads",
            "no judge on this revision reads fill_latency evidence",
            Alone,
        ),
        ("no samples", unbound, Alone),
        ("samples no run binds", unbound, Alone),
        ("a bound run that is null", unbound, Alone),
        (
            "a stratum other than the run's phase",
            "the cell's stratum publish is not hit-gate run run-2's phase idle",
            Alone,
        ),
        (
            "a host other than the run's client",
            "host h1 is not hit-gate run run-2's client instance i-h1",
            Alone,
        ),
    ];
    let taken = recorded_reasons(TAKEN);
    for (name, reason, place) in cases {
        assert_eq!(items(edits(name)).len(), 1, "{name} changes one property");
        assert!(!taken.iter().any(|got| got == reason), "{name}");
        let reason = reason.to_string();
        let expected = match place {
            Alone => vec![reason],
            BeforeTheRun => [vec![reason], taken.clone()].concat(),
            With(companion) => vec![reason, companion.to_string()],
        };
        assert_eq!(reasons_of(name), expected, "{name}");
    }
}

/// The two sentences that follow a matching run, and the run's summary, stand in the taken cell's
/// entry and leave it where the cell's stratum differs from the run's phase, the one property that
/// row changes; `summarize_samples` then has no call.
#[test]
fn the_summary_and_its_two_sentences_follow_a_matching_run_alone() {
    let unbound = recorded_reasons(TAKEN);
    assert_eq!(unbound.len(), 2);
    let taken = entry_of(TAKEN);
    assert_eq!(reasons(&taken), unbound);
    assert!(taken.get("summary").is_some());
    let (_, calls) = judged(&Value::Array(Vec::new()));
    assert_eq!(calls.len(), 1);
    let name = "a stratum other than the run's phase";
    let other = entry_of(name);
    assert!(other.get("summary").is_none() && other.get("run").is_some());
    assert!(
        !reasons(&other)
            .iter()
            .any(|reason| unbound.contains(reason))
    );
    let (_, calls) = judged(edits(name));
    assert!(calls.is_empty());
}

/// An effective header value reads the envelope's sentence where the envelope's value is not null
/// and unequal, whether the value is the campaign's or the cell's own; an envelope value equal as a
/// float, and one of a key outside the cell's kind, read none.
#[test]
fn a_header_value_off_a_declared_envelope_value_reads_the_envelopes() {
    let envelope = |name: &str| {
        reasons_of(name)
            .into_iter()
            .filter(|reason| reason.contains("is not the envelope's"))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        envelope("a header value that differs from the envelope's"),
        ["header e_max is not the envelope's 2"]
    );
    assert_eq!(
        envelope("an envelope value of a cell's own header"),
        ["header e_max is not the envelope's 268435456"]
    );
    assert!(envelope("an envelope value equal as a float").is_empty());
    assert_eq!(
        envelope("a text envelope value that differs"),
        ["header cpu_family is not the envelope's Xeon"]
    );
    assert!(envelope("a text envelope value that is equal").is_empty());
    assert!(envelope("an envelope with a key outside the kind").is_empty());
    assert!(envelope(TAKEN).is_empty());
}

#[test]
fn a_supported_of_one_null_or_absent_reads_the_hardware_label() {
    let label = "Inconclusive: platform row unsupported";
    for name in [
        "a platform row supported as false",
        "a platform row supported as 1",
        "a platform row supported as null",
        "a platform row without supported",
    ] {
        assert!(
            reasons_of(name).iter().any(|reason| reason == label),
            "{name}"
        );
    }
    assert!(!reasons_of(TAKEN).iter().any(|reason| reason == label));
}

#[test]
fn the_pairs_reasons_join_ahead_of_the_samples_reasons() {
    let paired = entry_of("summaries whose pair holds reasons");
    let mut expected = recorded_reasons(TAKEN);
    expected.extend(["only 3 requests".to_string(), "late".to_string()]);
    assert_eq!(reasons(&paired), expected);
    assert!(paired.get("summary").is_some());
}

#[test]
fn the_effective_header_takes_the_cells_values_in_the_headers_order() {
    let name = "a cell header in another key order";
    let entry = entry_of(name);
    let header = members(entry.get("header").expect("an entry holds its header"));
    let outcome = members(row("judge_cell", name).get("outcome").expect("an outcome"));
    let recorded = members(
        members(outcome.get("value").expect("an entry"))
            .get("header")
            .expect("a header"),
    );
    let keys = |header: &Object| {
        header
            .iter()
            .map(|(key, _)| key.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(keys(header), keys(recorded));
    assert_ne!(keys(header).first(), Some(&Text::from("platform_row")));
    assert_eq!(
        header.get("b_pages"),
        Some(&Value::Integer(crate::json::Integer::from(3_u64)))
    );
}

const JUDGE_FAULTS: [(&str, &str); 46] = [
    (
        "a class that is a list",
        "the cell's class is of type list, which names no key",
    ),
    (
        "a term whose evidence is a number",
        "the term's evidence is of type int, which cannot hold a value of type str",
    ),
    (
        "a term without evidence",
        "the term lacks the member evidence",
    ),
    ("an empty host", "the host lacks the member instance"),
    (
        "a host without admitted",
        "the host lacks the member admitted",
    ),
    ("a host without a clock", "the host lacks the member clock"),
    ("a cell without a host", "the cell lacks the member host"),
    (
        "a cell that is no object",
        "the cell is of type list, not an object",
    ),
    (
        "a host without a CPU family",
        "the host lacks the member cpu_family",
    ),
    (
        "a platform row that is no object",
        "the manifest's platforms hold no object under platform row 'x86_64-nitro-ebs'",
    ),
    (
        "platforms that are a list holding the row",
        "the manifest's platforms hold no object under platform row 'x86_64-nitro-ebs'",
    ),
    ("a cell without a field", "the cell lacks the member field"),
    (
        "samples whose digest is a list",
        "the samples' sha256 is of type list, which names no key",
    ),
    (
        "samples without a digest",
        "the cell's samples lacks the member sha256",
    ),
    (
        "samples that are a text",
        "the cell's samples is of type str, not an object",
    ),
    (
        "a bound run without a phase",
        "the bound run lacks the member phase",
    ),
    (
        "a bound run without a client",
        "the bound run lacks the member client",
    ),
    (
        "a bound run without a client on an undeclared host",
        "the bound run lacks the member client",
    ),
    (
        "a bound run that is a text",
        "the bound run is of type str, not an object",
    ),
    (
        "a bound run without a workload",
        "the bound run lacks the member workload",
    ),
    (
        "a bound run without a run",
        "the bound run lacks the member run",
    ),
    (
        "summaries whose pair is a number",
        "the summary of field hit_latency is of type int, not a pair",
    ),
    (
        "a campaign header that is a list",
        "the campaign's header is of type list, not an object",
    ),
    (
        "summaries without the cell's field",
        "the summaries hold no field hit_latency",
    ),
    (
        "summaries whose pair holds three members",
        "the summary of field hit_latency holds 3 members, not 2",
    ),
    (
        "summaries whose reasons are a number",
        "the summary of field hit_latency holds reasons of type int, not a list",
    ),
    (
        "a campaign header without a key",
        "the campaign's header lacks the member iops",
    ),
    (
        "a campaign header without a key the cell's header holds",
        "the campaign's header lacks the member iops",
    ),
    (
        "a cell header that is null",
        "the cell's header is of type NoneType, not an object",
    ),
    (
        "a cell header that is a list",
        "the cell's header is of type list, not an object",
    ),
    (
        "an envelope that is a list",
        "the envelope is of type list, not an object",
    ),
    ("a cell without a class", "the cell lacks the member class"),
    (
        "a cell without evidence",
        "the cell lacks the member evidence",
    ),
    (
        "a term that is no object",
        "the term is of type int, not an object",
    ),
    (
        "a cell without a field on a term without its kind",
        "the cell lacks the member field",
    ),
    (
        "a host that is a text",
        "the host is of type str, not an object",
    ),
    (
        "a falsy host that is no object",
        "the host is of type int, not an object",
    ),
    (
        "a cell without a stratum",
        "the cell lacks the member stratum",
    ),
    (
        "a class that is a list on a cell without evidence",
        "the cell's class is of type list, which names no key",
    ),
    ("an empty term", "the term lacks the member evidence"),
    ("an empty bound run", "the bound run lacks the member run"),
    ("empty summaries", "the summaries hold no field hit_latency"),
    (
        "a host that is not admitted on a cell without a host",
        "the cell lacks the member host",
    ),
    (
        "an untrusted clock on a cell without a host",
        "the cell lacks the member host",
    ),
    (
        "a CPU family other than the host's on a cell without a host",
        "the cell lacks the member host",
    ),
    (
        "a host other than the run's client on a cell without a host",
        "the cell lacks the member host",
    ),
];

const PLATFORM_FAULTS: [(&str, &str); 6] = [
    (
        "a row that is no object",
        "the manifest's platforms hold no object under platform row 'x'",
    ),
    (
        "a row whose entry is a list",
        "the manifest's platforms hold no object under platform row 'x'",
    ),
    (
        "platforms that are a list holding the row",
        "the manifest's platforms hold no object under platform row 'x'",
    ),
    (
        "platforms that are a text holding the row",
        "the manifest's platforms hold no object under platform row 'x'",
    ),
    (
        "platforms that are a number",
        "the manifest's platforms is of type int, which cannot hold a value of type str",
    ),
    (
        "platforms that are null",
        "the manifest's platforms is of type NoneType, which cannot hold a value of type str",
    ),
];

/// `faults` lists the name of each row whose recorded outcome is a raise, so a table that names every
/// such row once covers each fault of the section.
pub(crate) fn faults(section: &str) -> Vec<String> {
    rows(section)
        .iter()
        .map(members)
        .filter(|row| {
            members(row.get("outcome").expect("a row records its outcome"))
                .get("raises")
                .is_some()
        })
        .map(name)
        .collect()
}

pub(crate) fn assert_fault<T: std::fmt::Debug>(
    name: &str,
    got: Result<T, Refusal>,
    sentence: &str,
) {
    let refusal = got.expect_err(name);
    assert_eq!(
        (refusal.kind(), refusal.to_string()),
        (Kind::Fault, sentence.to_string()),
        "{name}"
    );
}

/// For each recorded raise in `judge_cell` and `platform_problem`, the test requires `Kind::Fault`
/// and the exact message from the corresponding table.
#[test]
fn each_fault_names_the_value_read() {
    let named: Vec<&str> = JUDGE_FAULTS.iter().map(|(name, _)| *name).collect();
    assert_eq!(faults("judge_cell"), named);
    for (name, sentence) in JUDGE_FAULTS {
        assert_fault(name, judged(edits(name)).0, sentence);
    }
    let named: Vec<&str> = PLATFORM_FAULTS.iter().map(|(name, _)| *name).collect();
    assert_eq!(faults("platform_problem"), named);
    for (name, sentence) in PLATFORM_FAULTS {
        let recorded = row("platform_problem", name);
        assert_fault(
            name,
            platform_problem(input(recorded, "row"), input(recorded, "platforms")),
            sentence,
        );
    }
}

#[test]
fn a_refusal_of_the_samples_summary_reaches_the_caller() {
    let base = inputs(&Value::Array(Vec::new()));
    for refusal in [
        Refusal::refused(Text::from("the samples are withheld")),
        Refusal::fault(Text::from("the samples are unreadable")),
    ] {
        let expected = (refusal.kind(), refusal.to_string());
        let got = judge(&base, |_, _| Err(refusal)).expect_err("the refusal returns");
        assert_eq!((got.kind(), got.to_string()), expected);
    }
    assert!(judged(&Value::Array(Vec::new())).0.is_ok());
}

#[test]
fn an_unassigned_code_point_stands_as_it_is_where_the_script_writes_its_escape() {
    let recorded = recorded_reasons(UNASSIGNED);
    assert_eq!(recorded[0], "the cell names an undeclared host '\\u0378'");
    let (entry, calls) = judged(edits(UNASSIGNED));
    let mut entry = entry.expect("an entry");
    let got = reasons(&entry);
    assert_eq!(got[0], "the cell names an undeclared host '\u{378}'");
    assert_eq!(got[1..], recorded[1..]);
    let outcome = members(input(row("judge_cell", UNASSIGNED), "outcome"));
    let mut expected = members(input(outcome, "value")).clone();
    entry.remove("reasons");
    expected.remove("reasons");
    assert_eq!(
        json::line(&Value::Object(entry)),
        json::line(&Value::Object(expected))
    );
    assert_eq!(
        json::line(&Value::Array(calls)),
        json::line(input(outcome, "calls"))
    );
}

#[test]
fn a_host_the_samples_reasons_and_a_pairs_reasons_each_fire_beside_their_controls() {
    let unhosted = "no samples on an undeclared host";
    assert_eq!(
        reasons_of(unhosted),
        [
            vec!["the cell names an undeclared host 'h1'".to_string()],
            recorded_reasons("no samples"),
        ]
        .concat()
    );
    assert!(judged(edits(unhosted)).1.is_empty());
    assert!(judged(edits("no samples")).1.is_empty());
    let none = entry_of("no summaries");
    let with = entry_of("no summaries with a reason");
    assert!(none.get("summary").is_none() && with.get("summary").is_none());
    assert_eq!(reasons(&none), recorded_reasons("no summaries"));
    assert_eq!(
        reasons(&with),
        [
            recorded_reasons("no summaries"),
            vec!["cell samples 'x' is unreadable".to_string()]
        ]
        .concat()
    );
    let taken = members(
        members(row("judge_cell", TAKEN).get("outcome").expect("an outcome"))
            .get("value")
            .expect("an entry"),
    );
    let paired = entry_of("summaries whose pair alone holds reasons");
    assert_eq!(paired.get("summary"), taken.get("summary"));
    assert_eq!(
        reasons(&paired),
        [recorded_reasons(TAKEN), vec!["only 3 requests".to_string()]].concat()
    );
}

#[test]
fn the_first_header_test_that_holds_gives_the_keys_one_reason() {
    let header = |name: &str| {
        reasons_of(name)
            .into_iter()
            .filter(|reason| reason.starts_with("header "))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        header("a value off its type and off the envelope's"),
        ["header e_max 'x' is off its type"]
    );
    assert_eq!(
        header("a CPU family off its type on a host of another family"),
        ["header cpu_family 5 is off its type"]
    );
    assert_eq!(
        header("a CPU family off the envelope's and the host's"),
        ["header cpu_family is not the envelope's Xeon"]
    );
    assert_eq!(
        header("a campaign header in reversed order with two null keys"),
        [
            "header rate is undeclared for hardware evidence",
            "header iops is undeclared for hardware evidence"
        ]
    );
}

#[test]
fn a_text_that_holds_a_quote_is_written_between_double_quotes() {
    assert_eq!(
        reasons_of("an undeclared host whose name holds a quote")[0],
        "the cell names an undeclared host \"it's\""
    );
    assert_eq!(
        reasons_of("a header value off its type that holds a quote")[0],
        "header rate \"it's\" is off its type"
    );
}

#[test]
fn the_document_names_its_commit_and_interpreter() {
    let (name, recorded) = RECORDED.iter().next().expect("the document has members");
    assert_eq!(*name, "recorded");
    let recorded = members(recorded);
    let commit = match recorded.get("commit") {
        Some(Value::String(commit)) => commit,
        other => panic!("a commit, not {other:?}"),
    };
    assert!(super::super::COMMIT.fullmatch(commit), "{commit}");
    assert_eq!(*commit, "d2e3613afd5e6e8fb3a4914b20a3a272db435df1");
    assert_eq!(recorded.get("python"), Some(&string("3.9.25")));
}

/// A row's `line` is a line of the function its section judges, or 1495, where the lookup of a
/// platform row raises; a row that returns may hold null, and a row that raises holds the line.
#[test]
fn each_rows_line_stands_in_its_functions_lines() {
    for (section, lines) in [
        ("judge_cell", 1498..=1553),
        ("platform_problem", 1488..=1495),
        ("columns", 2132..=2155),
        ("frame_gaps", 2162..=2168),
        ("hardware_gaps", 2171..=2177),
    ] {
        for recorded in rows(section) {
            let line = line_of(recorded);
            let recorded = members(recorded);
            let raises = members(recorded.get("outcome").expect("a row records its outcome"))
                .get("raises")
                .is_some();
            match line {
                None => assert!(!raises, "{}: a raise names its line", name(recorded)),
                Some(line) => assert!(
                    lines.contains(&line) || (line == 1495 && section != "frame_gaps"),
                    "{}: {line}",
                    name(recorded)
                ),
            }
        }
    }
}

const PAIRED: &str = "the summary of field hit_latency";

/// A pair of 10,000 code points or keys faults with that count, and its rejection asks the allocator
/// for less than 4,096 bytes in all.
#[test]
fn a_pair_of_another_length_faults_before_its_members_are_listed() {
    let summaries = |pair: Value| {
        let mut summaries = Object::new();
        summaries.insert("hit_latency", pair);
        summaries
    };
    let long = Value::String(Text::from("\u{e9}".repeat(10_000)));
    let wide = json::parse(&format!(
        "{{{}}}",
        (0..10_000)
            .map(|key| format!("\"{key}\": {key}"))
            .collect::<Vec<_>>()
            .join(", ")
    ))
    .expect("a wide object");
    for pair in [long, wide] {
        let summaries = summaries(pair);
        let (got, bytes) = asked(|| pair_of(summaries));
        assert_fault(
            "a long pair",
            got,
            &format!("{PAIRED} holds 10000 members, not 2"),
        );
        assert!(bytes < 4096, "{bytes}");
    }
    let (summary, more) =
        pair_of(summaries(Value::String(Text::from("\u{e9}a")))).expect("a text of two");
    assert_eq!((summary, more), (string("\u{e9}"), vec![string("a")]));
}

fn pair_of(summaries: Object) -> Result<(Value, Vec<Value>), Refusal> {
    pair(summaries, "hit_latency")
}
