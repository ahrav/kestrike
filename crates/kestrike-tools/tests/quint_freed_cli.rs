#![cfg(target_os = "linux")]

use std::fs;

use kestrike_tools::json::{self, Value};

use crate::quint_check::tree;
use crate::quint_family_cli::member;
use crate::quint_starting_cli::{SILENT, declared, listing, run};

fn verify(case: &str, invariant: &str, step: &[&str]) -> Vec<String> {
    let config = format!("{{dir}}/out/{case}/tlc.json");
    let words = [
        "verify",
        "case.qnt",
        "--main",
        "freedCase",
        "--server-endpoint",
        "127.0.0.1:{port}",
        "--backend",
        "tlc",
        "--tlc-config",
        config.as_str(),
        "--invariant",
        invariant,
    ];
    let words = words.iter().chain(step);
    words.map(|word| (*word).to_owned()).collect()
}

fn changed_lines<'t>(tracked: &'t str, checked: &'t str) -> Vec<(&'t str, &'t str)> {
    assert_eq!(tracked.lines().count(), checked.lines().count());
    let pairs = tracked.lines().zip(checked.lines());
    pairs
        .filter(|(tracked, checked)| tracked != checked)
        .collect()
}

#[test]
fn the_tool_starts_each_kind_of_the_family_s_cases_on_its_invariant_its_share_and_its_model() {
    let (run, argv) = self::run(SILENT, "freed-typecheck");
    assert_eq!(run.code, Some(0), "{run:?}");
    let passed = "Evidence: {dir}/out\nRUN  freed-typecheck\nPASS freed-typecheck\nAll 1 expected outcomes verified.\n";
    assert_eq!((run.out.as_str(), run.err.as_str()), (passed, ""));
    let typecheck = ["typecheck".to_owned(), "freed.qnt".to_owned()];
    assert_eq!(argv.as_deref(), Some(&typecheck[..]));
    let tracked = fs::read_to_string(tree().join("quint/freed.qnt")).expect("the model reads");
    assert_eq!(run.files["out/freed-typecheck/freed.qnt"], tracked);
    let Ok(Value::Object(record)) = json::parse_unique(&run.files["out/results.json"]) else {
        panic!("the record is an object");
    };
    let Value::Array(results) = member(&record, "results") else {
        panic!("the record holds its results");
    };
    let [Value::Object(result)] = &results[..] else {
        panic!("one case ran: {results:?}");
    };
    let constants = json::text(member(result, "constants"));
    assert_eq!(constants, r#"{"BOUND":"14","SLOTS":"2","SHARE":"1"}"#);

    let violation = "expected 'Error: Invariant q_inv is violated.' (exit 0)";
    let completed = "expected a completed check without violation (exit 0)";
    let recipe = ["--step", "recipe"];
    #[rustfmt::skip]
    let rows: [(&str, &str, &str, bool, &str, usize); 7] = [
        ("freed-safety", completed, "safety", false, "BOUND = 14, SLOTS = 2, SHARE = 1", 0),
        ("freed-safety-share-2", completed, "safety", false, "BOUND = 14, SLOTS = 2, SHARE = 2", 0),
        ("freed-reach-witnessExpired", violation, "unreached", false, "BOUND = 14, SLOTS = 2, SHARE = 1", 0),
        ("freed-run-ladder", completed, "runSafety", true, "BOUND = 20, SLOTS = 2, SHARE = 1", 0),
        ("freed-run-lone-ack-reached", violation, "runWitness", true, "BOUND = 7, SLOTS = 2, SHARE = 2", 0),
        ("freed-mutant-lowest-free-slot-first", violation, "NoAckWhileGets", true, "BOUND = 13, SLOTS = 2, SHARE = 2", 1),
        ("freed-mutant-the-ack-ahead-chosen-at-the-poll", violation, "NoRefusalAtShare", true, "BOUND = 8, SLOTS = 2, SHARE = 1", 2),
    ];
    for (case, wanted, invariant, stepped, bindings, mutated) in rows {
        let step = if stepped { &recipe[..] } else { &[] };
        let (run, argv) = self::run(SILENT, case);
        assert_eq!(run.code, Some(1), "{case}: {run:?}");
        assert_eq!(run.out, format!("Evidence: {{dir}}/out\nRUN  {case}\n"));
        assert_eq!(run.err, format!("quint-check: {case}: {wanted}\n"));
        assert_eq!(argv, Some(verify(case, invariant, step)), "{case}");
        let instance = &run.files[&format!("out/{case}/case.qnt")];
        let import = format!("import freed({bindings}).* from \"./freed\"");
        assert!(instance.contains(&import), "{case}: {instance}");
        let changed = changed_lines(&tracked, &run.files[&format!("out/{case}/freed.qnt")]);
        assert_eq!(changed.len(), mutated, "{case}: {changed:?}");
    }
    let (run, _) = self::run(SILENT, "freed-mutant-lowest-free-slot-first");
    let checked = &run.files["out/freed-mutant-lowest-free-slot-first/freed.qnt"];
    let [(was, is)] = changed_lines(&tracked, checked)[..] else {
        panic!("one changed line");
    };
    assert!(
        was.ends_with("if (waiting.size() > 0) earliest else lowest(free)"),
        "{was}"
    );
    assert!(is.ends_with("def chosen: int = lowest(free)"), "{is}");
}

#[rustfmt::skip]
const CASES: [(&str, &str); 59] = [
    ("freed-typecheck", "ok"),
    ("freed-safety", "ok safety"),
    ("freed-safety-share-2", "ok safety"),
    ("freed-reach-witnessAdmitted", "violation unreached"),
    ("freed-reach-witnessStoodIn", "violation unreached"),
    ("freed-reach-witnessStoodInUnsent", "violation unreached"),
    ("freed-reach-witnessAckEnded", "violation unreached"),
    ("freed-reach-witnessStaleAck", "violation unreached"),
    ("freed-reach-witnessAckAhead", "violation unreached"),
    ("freed-reach-witnessLoneAck", "violation unreached"),
    ("freed-reach-witnessRefused", "violation unreached"),
    ("freed-reach-witnessRefusedCalm", "violation unreached"),
    ("freed-reach-witnessRefusedAgain", "violation unreached"),
    ("freed-reach-witnessAdmittedBehindRefusal", "violation unreached"),
    ("freed-reach-witnessOlder", "violation unreached"),
    ("freed-reach-witnessDuplicate", "violation unreached"),
    ("freed-reach-witnessEndedGet", "violation unreached"),
    ("freed-reach-witnessKept", "violation unreached"),
    ("freed-reach-witnessPressure", "violation unreached"),
    ("freed-reach-witnessAnswered", "violation unreached"),
    ("freed-reach-witnessDropped", "violation unreached"),
    ("freed-reach-witnessResent", "violation unreached"),
    ("freed-reach-witnessExpired", "violation unreached"),
    ("freed-reach-witnessLost", "violation unreached"),
    ("freed-reach-witnessPassed", "violation unreached"),
    ("freed-reach-witnessRetried", "violation unreached"),
    ("freed-reach-witnessReceiptDraws", "violation unreached"),
    ("freed-reach-witnessOver", "violation unreached"),
    ("freed-run-stands-in", "ok runSafety"),
    ("freed-run-stands-in-reached", "violation runWitness"),
    ("freed-run-ack-ahead", "ok runSafety"),
    ("freed-run-ack-ahead-reached", "violation runWitness"),
    ("freed-run-retired-between", "ok runSafety"),
    ("freed-run-retired-between-reached", "violation runWitness"),
    ("freed-run-waiting-receipt", "ok runSafety"),
    ("freed-run-waiting-receipt-reached", "violation runWitness"),
    ("freed-run-passed-ack", "ok runSafety"),
    ("freed-run-passed-ack-reached", "violation runWitness"),
    ("freed-run-ladder", "ok runSafety"),
    ("freed-run-ladder-reached", "violation runWitness"),
    ("freed-run-earliest-receipt", "ok runSafety"),
    ("freed-run-earliest-receipt-reached", "violation runWitness"),
    ("freed-run-receipt-alone", "ok runSafety"),
    ("freed-run-receipt-alone-reached", "violation runWitness"),
    ("freed-run-later-get", "ok runSafety"),
    ("freed-run-later-get-reached", "violation runWitness"),
    ("freed-run-other-data", "ok runSafety"),
    ("freed-run-other-data-reached", "violation runWitness"),
    ("freed-run-lone-ack", "ok runSafety"),
    ("freed-run-lone-ack-reached", "violation runWitness"),
    ("freed-mutant-no-ack-ahead-for-a-held-slot", "violation NoRefusalAtShare"),
    ("freed-mutant-the-ack-ahead-chosen-at-the-poll", "violation NoRefusalAtShare"),
    ("freed-mutant-a-receipt-whose-ack-left-draws-the-next-get", "violation NoRefusalAtShare"),
    ("freed-mutant-the-ladder-s-end-ends-no-record", "violation RefusalEndsInLadder"),
    ("freed-mutant-the-record-ended-by-a-doubled-get", "violation AnsweredByItsOwnRecord"),
    ("freed-mutant-data-taken-by-wire-slot-alone", "violation AnsweredByItsOwnRecord"),
    ("freed-mutant-lowest-free-slot-first", "violation NoAckWhileGets"),
    ("freed-mutant-an-ack-ahead-for-every-receipt", "violation NoAckWhileGets"),
    ("freed-mutant-no-lone-ack-behind-the-gap-wait", "violation NoSlotStaysUnusable"),
];

#[test]
fn the_tool_lists_the_family_s_cases_at_their_place_with_the_outcomes_the_registry_pins() {
    let pairs: Vec<&str> = (CASES.iter())
        .flat_map(|(name, _)| ["--case", *name])
        .collect();
    let (code, out, err) = listing(&pairs);
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let Ok(Value::Array(listed)) = json::parse_unique(&out) else {
        panic!("the listing is an array");
    };
    let registry = fs::read_to_string(tree().join("verification/quint/expected.json"))
        .expect("the registry reads");
    let Ok(Value::Object(registry)) = json::parse_unique(&registry) else {
        panic!("the registry is an object");
    };
    let Value::Object(pins) = member(&registry, "cases") else {
        panic!("the registry holds its cases");
    };
    assert_eq!(listed.len(), CASES.len());
    for (case, (name, outcome)) in listed.iter().zip(CASES) {
        let Value::Object(case) = case else {
            panic!("a listed case is an object");
        };
        assert_eq!(json::text(member(case, "name")), format!("\"{name}\""));
        assert_eq!(json::text(member(case, "family")), r#""freed""#, "{name}");
        assert_eq!(declared(case), outcome, "{name}");
        let Value::Object(pin) = member(pins, name) else {
            panic!("the registry pins {name}");
        };
        let pinned = format!("\"{outcome}\"");
        assert_eq!(json::text(member(pin, "outcome")), pinned, "{name}");
        let counted = outcome.starts_with("ok ");
        assert_eq!(pin.get("distinct").is_some(), counted, "{name}");
        assert_eq!(pin.len(), 1 + usize::from(counted), "{name}");
    }
    let prefixed = |name: &&str| name.starts_with("freed-");
    let named: Vec<&str> = CASES.iter().map(|(name, _)| *name).collect();
    let pinned: Vec<&str> = pins.iter().filter_map(|(name, _)| name.to_str()).collect();
    let mut sorted = named.clone();
    sorted.sort_unstable();
    assert_eq!(
        pinned.into_iter().filter(prefixed).collect::<Vec<_>>(),
        sorted
    );
    let Value::Array(tests) = member(&registry, "tests") else {
        panic!("the registry holds its tests");
    };
    let tests = tests.iter().filter_map(|name| match name {
        Value::String(name) => name.to_str(),
        _ => None,
    });
    assert_eq!(tests.filter(prefixed).collect::<Vec<_>>(), named);

    let (code, out, err) = listing(&["--fields"]);
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let Ok(Value::Array(fields)) = json::parse_unique(&out) else {
        panic!("the fields are an array");
    };
    let whole: Vec<(String, String)> = (fields.iter())
        .map(|case| match case {
            Value::Object(case) => {
                let word = |key| json::text(member(case, key)).trim_matches('"').to_owned();
                (word("name"), word("family"))
            }
            _ => panic!("a listed case is an object"),
        })
        .collect();
    let own = |(name, family): &(String, String)| name.starts_with("freed-") || family == "freed";
    let first = whole.iter().position(own);
    let first = first.expect("the listing holds the family");
    let listed: Vec<&str> = whole[first..]
        .iter()
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(listed, named, "the family's cases end the listing");
    assert!(
        whole[first - 1].0.starts_with("starting-"),
        "{}",
        whole[first - 1].0
    );
    assert_eq!(whole.iter().filter(|case| own(case)).count(), CASES.len());

    let (code, out, err) = listing(&["--case", "freed-typecheck", "--case", "freed-replay"]);
    assert_eq!((code, out.as_str()), (Some(2), ""));
    assert_eq!(err, "quint-check: error: unknown cases: ['freed-replay']\n");
}
