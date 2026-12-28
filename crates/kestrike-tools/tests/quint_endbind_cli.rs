#![cfg(target_os = "linux")]

use std::fs;

use kestrike_tools::json::{self, Value};

use crate::quint_check::tree;
use crate::quint_family_cli::member;
use crate::quint_starting_cli::{SILENT, declared, listing, run};

pub(super) fn verify(family: &str, case: &str, invariant: &str, step: &[&str]) -> Vec<String> {
    let main = format!("{family}Case");
    let config = format!("{{dir}}/out/{case}/tlc.json");
    let words = [
        "verify",
        "case.qnt",
        "--main",
        main.as_str(),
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

fn model() -> String {
    fs::read_to_string(tree().join("quint/endbind.qnt")).expect("the model reads")
}

fn changed_lines<'t>(tracked: &'t str, checked: &'t str) -> Vec<(&'t str, &'t str)> {
    assert_eq!(tracked.lines().count(), checked.lines().count());
    let pairs = tracked.lines().zip(checked.lines());
    pairs
        .filter(|(tracked, checked)| tracked != checked)
        .collect()
}

#[test]
fn the_tool_starts_each_kind_of_the_family_s_cases_on_its_root_invariant_and_model() {
    let (run, argv) = self::run(SILENT, "endbind-typecheck");
    assert_eq!(run.code, Some(0), "{run:?}");
    let passed = "Evidence: {dir}/out\nRUN  endbind-typecheck\nPASS endbind-typecheck\nAll 1 expected outcomes verified.\n";
    assert_eq!((run.out.as_str(), run.err.as_str()), (passed, ""));
    let typecheck = ["typecheck".to_owned(), "endbind.qnt".to_owned()];
    assert_eq!(argv.as_deref(), Some(&typecheck[..]));
    let tracked = model();
    assert_eq!(run.files["out/endbind-typecheck/endbind.qnt"], tracked);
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
    assert_eq!(constants, r#"{"BOUND":"9","ROOT":"1"}"#);

    let violation = "expected 'Error: Invariant q_inv is violated.' (exit 0)";
    let completed = "expected a completed check without violation (exit 0)";
    let recipe = ["--step", "recipe"];
    #[rustfmt::skip]
    let rows: [(&str, &str, &str, bool, &str, bool); 5] = [
        ("endbind-free-safety", completed, "safety", false, "BOUND = 8, ROOT = 2", false),
        ("endbind-ended-reach-GoneMarked", violation, "unreached", false, "BOUND = 9, ROOT = 4", false),
        ("endbind-run-stored-record", completed, "runSafety", true, "BOUND = 15, ROOT = 3", false),
        ("endbind-mutant-end-drops-the-binding", violation, "EndBinds", true, "BOUND = 4, ROOT = 1", true),
        ("endbind-mutant-end-counts-a-gone-instance", completed, "unreached", false, "BOUND = 8, ROOT = 2", true),
    ];
    for (case, wanted, invariant, stepped, bindings, mutant) in rows {
        let step = if stepped { &recipe[..] } else { &[] };
        let (run, argv) = self::run(SILENT, case);
        assert_eq!(run.code, Some(1), "{case}: {run:?}");
        assert_eq!(run.out, format!("Evidence: {{dir}}/out\nRUN  {case}\n"));
        assert_eq!(run.err, format!("quint-check: {case}: {wanted}\n"));
        assert_eq!(
            argv,
            Some(verify("endbind", case, invariant, step)),
            "{case}"
        );
        let instance = &run.files[&format!("out/{case}/case.qnt")];
        let import = format!("import endbind({bindings}).* from \"./endbind\"");
        assert!(instance.contains(&import), "{case}: {instance}");
        let changed = changed_lines(&tracked, &run.files[&format!("out/{case}/endbind.qnt")]);
        assert_eq!(changed.len(), usize::from(mutant), "{case}: {changed:?}");
    }
    let (run, _) = self::run(SILENT, "endbind-mutant-end-drops-the-binding");
    let checked = &run.files["out/endbind-mutant-end-drops-the-binding/endbind.qnt"];
    let [(was, is)] = changed_lines(&tracked, checked)[..] else {
        panic!("one changed line");
    };
    assert!(was.contains(r#"kind: "ended", inst: p.lookup}"#), "{was}");
    assert!(is.contains(r#"kind: "ended", inst: 0}"#), "{is}");
}

const CASES: [(&str, &str); 69] = [
    ("endbind-typecheck", "ok"),
    ("endbind-stuck-safety", "ok safety"),
    ("endbind-stuck-reach-EndedAsItStands", "violation unreached"),
    (
        "endbind-stuck-reach-BoundInTheEndingWrite",
        "violation unreached",
    ),
    ("endbind-stuck-reach-EndReturned", "violation unreached"),
    (
        "endbind-stuck-reach-WriteBackRefused",
        "violation unreached",
    ),
    (
        "endbind-stuck-reach-WriteBackUnknownCommitted",
        "violation unreached",
    ),
    (
        "endbind-stuck-reach-HeldWriteBackCommitted",
        "violation unreached",
    ),
    (
        "endbind-stuck-reach-HeldWriteBackRefused",
        "violation unreached",
    ),
    (
        "endbind-stuck-reach-EndRefusedWithNoRow",
        "violation unreached",
    ),
    (
        "endbind-stuck-reach-EndRefusedOverALiveAttachsInstance",
        "violation unreached",
    ),
    (
        "endbind-stuck-reach-EndRefusedForTheOwner",
        "violation unreached",
    ),
    ("endbind-stuck-reach-EndWriteRefused", "violation unreached"),
    (
        "endbind-stuck-reach-GoneRefusedWithNoWitness",
        "violation unreached",
    ),
    (
        "endbind-stuck-reach-UnknownCommitted",
        "violation unreached",
    ),
    ("endbind-stuck-reach-UnknownLost", "violation unreached"),
    ("endbind-stuck-reach-Held", "violation unreached"),
    (
        "endbind-stuck-reach-DeliveryCommitted",
        "violation unreached",
    ),
    ("endbind-stuck-reach-DeliveryRefused", "violation unreached"),
    (
        "endbind-stuck-reach-FirstInstanceAsItStaysAnAttach",
        "violation unreached",
    ),
    (
        "endbind-stuck-reach-FirstInstanceInTheWriteThatEndsIt",
        "violation unreached",
    ),
    (
        "endbind-stuck-reach-SecondInstanceRefused",
        "violation unreached",
    ),
    (
        "endbind-stuck-reach-LostInstanceRefused",
        "violation unreached",
    ),
    (
        "endbind-stuck-reach-FirstInstanceRefusedOverALiveAttachsInstance",
        "violation unreached",
    ),
    ("endbind-free-safety", "ok safety"),
    (
        "endbind-free-reach-BoundToAGoneEntrysInstance",
        "violation unreached",
    ),
    (
        "endbind-free-reach-FirstInstanceAGoneEntryHeld",
        "violation unreached",
    ),
    ("endbind-stored-safety", "ok safety"),
    (
        "endbind-stored-reach-InstanceRefusedOnAnEndedEntry",
        "violation unreached",
    ),
    (
        "endbind-stored-reach-InstanceRefusedOnAHiddenAttach",
        "violation unreached",
    ),
    (
        "endbind-stored-reach-EndFoundAStoredEntry",
        "violation unreached",
    ),
    (
        "endbind-stored-reach-NoWitnessForAStoredEntry",
        "violation unreached",
    ),
    (
        "endbind-stored-reach-HiddenAttachStaysAsTheLiveOneEnds",
        "violation unreached",
    ),
    ("endbind-ended-safety", "ok safety"),
    (
        "endbind-ended-reach-EndFoundTheEntryEnded",
        "violation unreached",
    ),
    (
        "endbind-ended-reach-EndRefusedOverAnEndedEntrysInstance",
        "violation unreached",
    ),
    (
        "endbind-ended-reach-EndRefusedWithNoLiveEntry",
        "violation unreached",
    ),
    ("endbind-ended-reach-GoneMarked", "violation unreached"),
    ("endbind-ended-reach-GoneFound", "violation unreached"),
    (
        "endbind-ended-reach-FirstInstanceRefusedOverAnEndedEntrysInstance",
        "violation unreached",
    ),
    (
        "endbind-ended-reach-GoneWriteRefused",
        "violation unreached",
    ),
    ("endbind-run-binding-end", "ok runSafety"),
    ("endbind-run-binding-end-reached", "violation runWitness"),
    ("endbind-run-racing-ends", "ok runSafety"),
    ("endbind-run-racing-ends-reached", "violation runWitness"),
    ("endbind-run-gone-instance-is-free", "ok runSafety"),
    (
        "endbind-run-gone-instance-is-free-reached",
        "violation runWitness",
    ),
    ("endbind-run-stored-record", "ok runSafety"),
    ("endbind-run-stored-record-reached", "violation runWitness"),
    ("endbind-mutant-end-drops-the-binding", "violation EndBinds"),
    (
        "endbind-mutant-end-without-a-row-ends-unbound",
        "violation EndBinds",
    ),
    (
        "endbind-mutant-binding-ahead-of-the-end",
        "violation BindsInTheEndingWrite",
    ),
    (
        "endbind-mutant-end-binds-a-taken-instance-twice",
        "violation EndBindsAFreeInstance",
    ),
    (
        "endbind-mutant-held-end-lands-on-a-moved-record",
        "violation EndBindsAFreeInstance",
    ),
    ("endbind-mutant-end-without-a-row", "violation NoRowRefuses"),
    (
        "endbind-mutant-end-binds-a-taken-instance",
        "violation TakenRefuses",
    ),
    (
        "endbind-mutant-rule-binds-an-ended-entry",
        "violation EndedTakesNone",
    ),
    (
        "endbind-mutant-rule-binds-a-hidden-attach",
        "violation NoLiveAttachTakesNone",
    ),
    (
        "endbind-mutant-rule-binds-a-second-instance",
        "violation BoundTakesNoSecond",
    ),
    (
        "endbind-mutant-rule-binds-an-ended-entrys-instance",
        "violation OneEntryBindsAnInstance",
    ),
    (
        "endbind-mutant-rule-binds-a-live-attachs-instance",
        "violation OneEntryBindsAnInstance",
    ),
    (
        "endbind-mutant-rule-moves-a-witnessed-entry",
        "violation WitnessHolds",
    ),
    (
        "endbind-mutant-rule-rebinds-a-witnessed-entry",
        "violation WitnessHolds",
    ),
    (
        "endbind-mutant-rule-moves-an-attach-to-gone",
        "violation KindMovesForward",
    ),
    (
        "endbind-mutant-end-returns-over-a-refused-write-back",
        "violation EndReturnsBehindItsWriteBack",
    ),
    (
        "endbind-mutant-found-end-skips-the-write-back",
        "violation EndReturnsBehindItsWriteBack",
    ),
    (
        "endbind-mutant-end-drops-its-refusal",
        "violation RefusedWritesNothing",
    ),
    (
        "endbind-mutant-witness-without-an-instance",
        "violation GoneNamesItsInstance",
    ),
    ("endbind-mutant-end-counts-a-gone-instance", "ok unreached"),
];

#[test]
fn the_tool_lists_the_family_s_cases_at_their_place_with_the_outcomes_the_registry_pins() {
    listed_as_registered("endbind", &CASES, "creation-", Some("standbys-typecheck"));
}

pub(super) fn listed_as_registered(
    family: &str,
    cases: &[(&str, &str)],
    ahead: &str,
    next: Option<&str>,
) {
    let prefix = format!("{family}-");
    let pairs: Vec<&str> = (cases.iter())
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
    assert_eq!(listed.len(), cases.len());
    for (case, &(name, outcome)) in listed.iter().zip(cases) {
        let Value::Object(case) = case else {
            panic!("a listed case is an object");
        };
        assert_eq!(json::text(member(case, "name")), format!("\"{name}\""));
        let owner = json::text(member(case, "family"));
        assert_eq!(owner, format!("\"{family}\""), "{name}");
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
    let prefixed = |name: &&str| name.starts_with(&prefix);
    let named: Vec<&str> = cases.iter().map(|(name, _)| *name).collect();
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
    let own = |(name, owner): &(String, String)| name.starts_with(&prefix) || owner == family;
    let first = whole.iter().position(own);
    let first = first.expect("the listing holds the family");
    let behind = first + cases.len();
    let listed: Vec<&str> = whole[first..behind]
        .iter()
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(listed, named);
    let before = &whole[first - 1].0;
    assert!(before.starts_with(ahead), "{before}");
    assert_eq!(whole.get(behind).map(|(name, _)| name.as_str()), next);
    assert_eq!(whole.iter().filter(|case| own(case)).count(), cases.len());

    let (typecheck, unknown) = (format!("{family}-typecheck"), format!("{family}-unknown"));
    let (code, out, err) = listing(&["--case", &typecheck, "--case", &unknown]);
    assert_eq!((code, out.as_str()), (Some(2), ""));
    assert_eq!(
        err,
        format!("quint-check: error: unknown cases: ['{unknown}']\n")
    );
}
