//! Shared declarations bind the selected property, action count and scheduler to the same case.

use super::case_tests::{array, object, text, violation};
use super::dispatch::DETECT_WITNESS_REPLAY;
use super::{
    Case, CaseFields, Command, DISPATCH, Expected, Refused, SessionModel, forms::*, judge,
    recorded_tests,
};
use crate::fixtures::case::{grouped, module, turned};
use crate::json::{Integer, Value};
use crate::paths::tests::Scratch;
use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

#[test]
fn family_templates_declare_the_exact_cases_in_recipe_order() {
    let f = |name: &str| CaseFields {
        family: "f".into(),
        ..CaseFields::new(name)
    };
    assert_eq!(
        typecheck("f").unwrap().fields(),
        &CaseFields {
            command: Command::Typecheck,
            ..f("f-typecheck")
        }
    );
    assert_eq!(
        safety("f").unwrap().fields(),
        &CaseFields {
            invariant: Some("safety".into()),
            ..f("f-safety")
        }
    );
    assert_eq!(
        reach("f", "seen").unwrap().fields(),
        &CaseFields {
            invariant: Some("unreached".into()),
            expected: Expected::Violation,
            extra: "  val unreached = not(seen)\n".into(),
            ..f("f-reach-seen")
        }
    );
    let recipe = ["seal", "drop", "check"];
    let cases = directed("f", "path", &recipe, "done").unwrap();
    let mut base = f("path");
    base.settings.insert("BOUND".into(), "3".into());
    base.recipe = recipe.map(String::from).to_vec();
    assert_eq!(
        cases[0].fields(),
        &CaseFields {
            invariant: Some("runSafety".into()),
            extra: "  val runSafety = safety and (turn == 3 implies (done))\n".into(),
            ..base.clone()
        }
    );
    assert_eq!(
        cases[1].fields(),
        &CaseFields {
            name: "path-reached".into(),
            invariant: Some("runWitness".into()),
            expected: Expected::Violation,
            trace: Some(Integer::from(4usize)),
            extra: "  val runWitness = not(turn == 3 and (done))\n".into(),
            ..base
        }
    );
}

/// An empty recipe would place the `runWitness` check at turn 0, where a true outcome would violate the
/// invariant in the initial state.
#[test]
fn a_directed_run_refuses_an_empty_recipe_by_name_and_takes_a_recipe_of_one_action() {
    let refused = directed("f", "f-run-idle", &[], "done").unwrap_err();
    assert_eq!(
        refused.to_string(),
        "f-run-idle: a directed run takes a recipe of one action or more"
    );
    let [run, reached] = directed("f", "f-run-one", &["a"], "done").unwrap();
    assert_eq!(run.fields().recipe, ["a"]);
    assert_eq!(reached.fields().trace, Some(Integer::from(2usize)));
    assert_eq!(
        reached.fields().extra,
        "  val runWitness = not(turn == 1 and (done))\n"
    );
}

#[test]
fn an_instance_takes_its_main_name_bindings_and_scheduler_separately() {
    assert_eq!(grouped(Some(&[])), "");
    assert_eq!(turned(Some(&[])), "");
    let recipe = Some(["a", "b", "a"].as_slice());
    assert_eq!(
        grouped(recipe),
        "  action recipe = any {\n    all { Set(0, 2).contains(turn), a },\n    all { Set(1).contains(turn), b },\n  }\n"
    );
    assert_eq!(
        turned(recipe),
        "  action recipe = any {\n    all { turn == 0, a },\n    all { turn == 1, b },\n    all { turn == 2, a },\n  }\n"
    );
    assert_eq!(
        module("chosen", "model", "X = 7, Y = 8", "  val p = true\n"),
        "module chosen {\n  import model(X = 7, Y = 8).* from \"./model\"\n  val p = true\n}\n"
    );
}

#[test]
fn later_mutations_require_one_target_in_the_edited_model() {
    for (model, first, target, expected) in [
        ("a", "b", "b", Some("done")),
        ("ab", "b", "b", None),
        ("a", "b", "a", None),
    ] {
        let mut f = safety("board").unwrap().fields().clone();
        f.mutations = vec![("a".into(), first.into()), (target.into(), "done".into())];
        let result = mutate(&Case::try_from(f).unwrap(), model.into());
        match expected {
            Some(text) => assert_eq!(result.unwrap(), text),
            None => assert_eq!(
                result.unwrap_err().to_string(),
                "board-safety: mutation target is not unique"
            ),
        }
    }
}

#[test]
fn config_arguments_use_lexical_path_bytes() {
    for (dir, expected) in [
        (b".".as_slice(), b"tlc.json".as_slice()),
        (b"./out", b"out/tlc.json"),
        (b"a//b", b"a/b/tlc.json"),
        (b"a/./b", b"a/b/tlc.json"),
        (b"//a/../\xff", b"//a/../\xff/tlc.json"),
        (b"///a", b"/a/tlc.json"),
    ] {
        let argv = verify_argv(
            OsStr::new("q"),
            Path::new(OsStr::from_bytes(dir)),
            None,
            "m",
            "safe",
            None,
        );
        assert_eq!(argv[9], "--tlc-config");
        assert_eq!(argv[10].as_bytes(), expected);
    }
}

#[test]
fn family_argv_preserve_each_argument_and_its_order() {
    let q = OsStr::new("some quint");
    assert_eq!(
        typecheck_argv(q, "demo.qnt"),
        ["some quint", "typecheck", "demo.qnt"]
    );
    assert_eq!(
        replay_argv("suite::replay"),
        [
            "cargo",
            "test",
            "-p",
            "kestrike",
            "--lib",
            "--",
            "--ignored",
            "--exact",
            "suite::replay",
            "--nocapture"
        ]
    );
    let dir = Path::new("a b");
    let base = [
        "some quint",
        "verify",
        "case.qnt",
        "--main",
        "chosen",
        "--server-endpoint",
        "127.0.0.1:17",
        "--backend",
        "tlc",
        "--tlc-config",
        "a b/tlc.json",
        "--invariant",
        "safe",
    ];
    assert_eq!(verify_argv(q, dir, Some(17), "chosen", "safe", None), base);
    let mut directed = base.map(OsString::from).to_vec();
    directed[6] = "127.0.0.1:None".into();
    directed.extend(["--step".into(), "recipe".into()]);
    assert_eq!(
        verify_argv(q, dir, None, "chosen", "safe", Some("recipe")),
        directed
    );
}

fn declared(name: &str) -> CaseFields {
    CaseFields {
        family: "f".into(),
        invariant: Some("safety".into()),
        ..CaseFields::new(name)
    }
}

/// Of the 159 directed reach twins, 155 have `trace: null` in their frozen rows. The four with non-null
/// traces belong to `watermark`.
const REACH_TWINS: [(&str, usize); 30] = [
    ("allowance", 2),
    ("board", 2),
    ("burst", 2),
    ("claims", 2),
    ("creation", 3),
    ("custody", 5),
    ("episode", 4),
    ("escrow", 4),
    ("extent", 4),
    ("fill", 2),
    ("gate", 4),
    ("grace", 4),
    ("identity", 2),
    ("keyops", 8),
    ("lookup", 3),
    ("loss", 10),
    ("marklog", 3),
    ("mempool", 4),
    ("parked", 6),
    ("pool", 5),
    ("put", 3),
    ("read", 9),
    ("reclaim", 4),
    ("register", 3),
    ("report", 10),
    ("settle", 5),
    ("visit", 2),
    ("watchdog", 2),
    ("watermark", 30),
    ("window", 12),
];

const TRACED_TWINS: [(&str, usize); 4] = [
    ("mint", 3),
    ("standbys", 25),
    ("suffix", 30),
    ("tenure", 80),
];

/// A directed reach twin's witness holds the initial state and one state for each action of its recipe, so
/// a shorter trace ends before the recipe's last action. Each family lists a twin of two actions or more,
/// which the judge refuses on a two-state trace.
#[test]
fn the_judge_passes_each_directed_reach_twin_on_its_recipe_s_whole_trace_and_on_no_other() {
    let listed = DISPATCH.cases(&checkout_quint()).unwrap();
    let session = SessionModel::no_session();
    let failed = Value::Integer(Integer::from(1u64));
    let mut twins = std::collections::BTreeMap::new();
    for case in &listed {
        let f = case.fields();
        if !recorded_tests::reach_twin(f) {
            continue;
        }
        let name = &f.name;
        let whole = f.recipe.len() + 1;
        let judged = |states: usize| judge(&DISPATCH, case, &violation(states), &failed, &session);
        let counted = Value::Integer(Integer::from(whole));
        assert_eq!(
            judged(whole).unwrap().get("trace"),
            Some(&counted),
            "{name}"
        );
        for states in [2, whole - 1, whole + 1] {
            let refusal = match states {
                1 => format!("{name}: the violation holds in the initial state"),
                states if states == whole => continue,
                _ => format!(
                    "{name}: the violation's trace holds {states} states, not states 1 to {whole} in order"
                ),
            };
            assert_eq!(judged(states), Err(Refused::Mismatch(refusal)), "{name}");
        }
        assert_eq!(f.trace, Some(Integer::from(whole)), "{name}");
        if super::names_tests::added(name) {
            continue;
        }
        let (count, refused_on_two) = twins.entry(f.family.as_str()).or_insert((0, false));
        *count += 1;
        *refused_on_two |= whole > 2;
    }
    let born = super::names_tests::born();
    twins.retain(|family, _| born.iter().all(|b| b.family != *family));
    let mut families: Vec<_> = REACH_TWINS.iter().chain(&TRACED_TWINS).copied().collect();
    families.sort_unstable();
    let found = twins.iter().map(|(family, (count, _))| (*family, *count));
    assert_eq!(found.collect::<Vec<_>>(), families);
    assert!(twins.values().all(|(_, refused_on_two)| *refused_on_two));
    let changed: usize = REACH_TWINS.iter().map(|(_, count)| count).sum();
    assert_eq!(changed, 159);
    let mut outside: Vec<_> = listed
        .iter()
        .map(Case::fields)
        .filter(|f| f.name.ends_with("-reached") && !recorded_tests::reach_twin(f))
        .map(|f| (f.name.as_str(), f.trace.is_some(), f.after.is_some()))
        .collect();
    outside.sort_unstable();
    assert_eq!(
        outside,
        [
            ("loss-guard-flip-refuses-foreign-spare-reached", false, true),
            ("loss-guard-flip-refuses-unnamed-spare-reached", false, true),
            (
                "tenure-mutant-reclaim-takeover-refuses-ended-holder-reached",
                true,
                false
            ),
            (
                "tenure-takeover-afterSupersededPreempt-reached",
                true,
                false
            ),
        ]
    );
}

#[test]
fn checked_lists_typecheck_safety_each_witness_then_each_run_pair() {
    let runs: [Run; 1] = [(("two_steps", &["a", "b"]), "done")];
    let mut expected = vec![
        typecheck("f").unwrap(),
        safety("f").unwrap(),
        reach("f", "w1").unwrap(),
        reach("f", "w0").unwrap(),
        reach("f", "w1").unwrap(),
    ];
    expected.extend(directed("f", "f-run-two-steps", &["a", "b"], "done").unwrap());
    assert_eq!(checked("f", ["w1", "w0", "w1"], &runs).unwrap(), expected);
}

#[test]
fn a_mutant_joins_its_recipe_parts_and_bounds_at_their_length() {
    let parts: [&[&str]; 3] = [&["a"], &[], &["b", "a"]];
    let trace = Some(Integer::from(2usize));
    let case = mutant(
        "f",
        "f-mutant-x".into(),
        "Inv",
        &parts,
        ("old", "new"),
        trace.clone(),
    );
    let mut f = declared("f-mutant-x");
    f.invariant = Some("Inv".into());
    f.expected = Expected::Violation;
    f.recipe = vec!["a".into(), "b".into(), "a".into()];
    f.settings.insert("BOUND".into(), "3".into());
    f.mutations = vec![("old".into(), "new".into())];
    f.trace = trace;
    assert_eq!(case.unwrap().fields(), &f);
}

#[test]
fn an_instance_frames_the_mutated_model_at_the_cases_bound_or_the_default() {
    let dir = Scratch::new("forms-instance");
    fs::write(dir.0.join("f.qnt"), "val a = 1\r\nval b = 2\r").unwrap();
    let mut f = declared("f-run");
    f.extra = "  val x = 1\n".into();
    f.recipe = vec!["a".into(), "b".into(), "a".into()];
    f.mutations = vec![("1\nval b = 2".into(), "1\nval b = 3".into())];
    let recipe = ["a", "b", "a"];
    let texts = |f: &CaseFields, frame: fn(Option<&[&str]>) -> String| {
        instance(&Case::try_from(f.clone()).unwrap(), &dir.0, "f", "9", frame)
    };
    let model = ("f.qnt".to_string(), "val a = 1\nval b = 3\n".to_string());
    type Frame = fn(Option<&[&str]>) -> String;
    let frames: [(Frame, &str); 2] = [(grouped, "9"), (turned, "007")];
    for (frame, bound) in frames {
        if bound != "9" {
            f.settings.insert("BOUND".into(), bound.into());
        }
        let extra = format!("  val x = 1\n{}", frame(Some(&recipe)));
        let case = module("fCase", "f", &format!("BOUND = {bound}"), &extra);
        let import = format!("  import f(BOUND = {bound}).* from \"./f\"\n");
        assert_eq!(case.lines().nth(1), Some(import.trim_end()));
        if bound == "007" {
            assert!(case.contains("  import f(BOUND = 007).* from \"./f\"\n"));
        }
        assert_eq!(
            texts(&f, frame).unwrap(),
            [model.clone(), ("case.qnt".into(), case)]
        );
    }
    f.mutations[0].0 = "val".into();
    assert_eq!(
        texts(&f, grouped).unwrap_err().to_string(),
        "f-run: mutation target is not unique"
    );
    let absent = dir.0.join("absent");
    let error = instance(&safety("f").unwrap(), &absent, "f", "9", grouped).unwrap_err();
    let path = absent.join("f.qnt");
    assert!(
        error
            .to_string()
            .starts_with(&format!("{}: ", path.display()))
    );
}

#[test]
fn an_instance_reads_the_model_as_the_recorded_rows_give_it() {
    let document = include_str!("burst_recorded.json");
    let rows = recorded_tests::rows(document, "reads").unwrap();
    assert_eq!(rows.len(), 2);
    let case = safety("burst").unwrap();
    let probes: Vec<_> = rows
        .iter()
        .map(|row| {
            let field =
                |key| super::case_tests::text(super::case_tests::object(row).get(key).unwrap());
            let (label, hex, result) = (field("label"), field("model"), field("result"));
            assert!(
                matches!(result, "ok" | "UnicodeDecodeError"),
                "{label}: result {result}"
            );
            assert!(
                hex.len() % 2 == 0 && hex.bytes().all(|b| b.is_ascii_hexdigit()),
                "{label}: model {hex}"
            );
            let bytes: Vec<u8> = (0..hex.len())
                .step_by(2)
                .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
                .collect();
            (result, bytes, row)
        })
        .collect();
    let mut results: Vec<_> = probes.iter().map(|(result, ..)| *result).collect();
    results.sort_unstable();
    assert_eq!(results, ["UnicodeDecodeError", "ok"]);
    for (result, bytes, row) in probes {
        let dir = Scratch::new("forms-reads");
        let path = dir.0.join("burst.qnt");
        fs::write(&path, bytes).unwrap();
        let got = instance(&case, &dir.0, "burst", "6", grouped);
        if result == "ok" {
            let text = super::case_tests::object(row).get("text").unwrap();
            assert_eq!(got.unwrap()[0].1, super::case_tests::text(text));
        } else {
            let error = got.unwrap_err().to_string();
            assert!(
                error.starts_with(&format!("{}: ", path.display())),
                "{error}"
            );
        }
    }
}

#[test]
fn an_instance_argv_typechecks_the_model_or_verifies_the_invariant_of_the_case() {
    let q = OsStr::new("quint");
    let dir = Path::new("/evidence");
    let argv = |f: CaseFields| instance_argv(&Case::try_from(f).unwrap(), q, dir, Some(1), "f");
    assert_eq!(
        argv(typecheck("f").unwrap().fields().clone()).unwrap(),
        typecheck_argv(q, "f.qnt")
    );
    let plain = verify_argv(q, dir, Some(1), "fCase", "safety", None);
    assert_eq!(argv(declared("f-safety")).unwrap(), plain);
    let mut f = declared("f-run");
    f.recipe = vec!["a".into()];
    let stepped = verify_argv(q, dir, Some(1), "fCase", "safety", Some("recipe"));
    assert_eq!(argv(f).unwrap(), stepped);
    for command in [Command::Simulate, Command::Replay] {
        let mut f = declared("f-other");
        f.command = command;
        assert_eq!(argv(f.clone()).unwrap(), plain);
        f.invariant = None;
        assert_eq!(
            argv(f.clone()).unwrap_err().to_string(),
            "f-other: the f command needs an invariant"
        );
        f.step = Some("next".into());
        assert_eq!(
            argv(f).unwrap_err().to_string(),
            "f-other: the f command needs an invariant"
        );
    }
    let mut f = declared("f-live");
    f.invariant = None;
    f.temporal = Some("live".into());
    assert_eq!(
        argv(f.clone()).unwrap_err().to_string(),
        "f-live: the f command needs an invariant"
    );
    f.step = Some(String::new());
    assert_eq!(
        argv(f.clone()).unwrap_err().to_string(),
        "f-live: the f command needs an invariant"
    );
    f.step = Some("next".into());
    assert_eq!(
        argv(f.clone()).unwrap_err().to_string(),
        "f-live: the f command drops the case's step next"
    );
    f.family = "burst".into();
    assert_eq!(
        super::DISPATCH
            .command(&Case::try_from(f).unwrap(), q, dir, Some(1), None)
            .unwrap_err()
            .to_string(),
        "f-live: the burst command drops the case's step next"
    );
}

#[test]
fn model_witnesses_lists_the_text_s_witnesses_and_refuses_no_text() {
    assert_eq!(
        model_witnesses("f", Some("  val witnessB = 1\n  val witnessA = 2\n"))
            .unwrap()
            .collect::<Vec<_>>(),
        ["witnessB", "witnessA"]
    );
    assert_eq!(model_witnesses("f", Some("")).unwrap().count(), 0);
    assert_eq!(
        model_witnesses("f", None).err().unwrap().to_string(),
        "f: the cases need the model's text"
    );
}

#[test]
fn framed_imports_the_model_with_the_given_bindings_behind_the_mutations() {
    let dir = Scratch::new("forms-framed");
    fs::write(dir.0.join("f.qnt"), "val a = 1\r\n").unwrap();
    let mut f = declared("f-run");
    f.extra = "  val x = 1\n".into();
    f.recipe = vec!["a".into(), "b".into(), "a".into()];
    f.mutations = vec![("a = 1".into(), "a = 2".into())];
    f.settings.insert("BOUND".into(), "3".into());
    let case = Case::try_from(f).unwrap();
    let bindings = "BOUND = 3, VOLUME = 315";
    let extra = format!("  val x = 1\n{}", grouped(Some(&["a", "b", "a"])));
    assert_eq!(
        framed(&case, &dir.0, "f", bindings, grouped).unwrap(),
        [
            ("f.qnt".into(), "val a = 2\n".into()),
            ("case.qnt".into(), module("fCase", "f", bindings, &extra)),
        ]
    );
    assert_eq!(
        instance(&case, &dir.0, "f", "9", grouped).unwrap(),
        framed(&case, &dir.0, "f", "BOUND = 3", grouped).unwrap()
    );
}

#[test]
fn bindings_keep_the_constants_order_with_settings_in_place_and_unknown_settings_behind() {
    let mut f = declared("f-run");
    f.settings.insert("NEW".into(), "7".into());
    f.settings.insert("LIMIT".into(), "1".into());
    let case = Case::try_from(f).unwrap();
    let constants = [("BOUND", "8"), ("LIMIT", "2"), ("LEASES", "3")];
    assert_eq!(
        bindings(&constants, &case),
        "BOUND = 8, LIMIT = 1, LEASES = 3, NEW = 7"
    );
    assert_eq!(setting(&case, "LIMIT", "2"), "1");
    assert_eq!(setting(&case, "BOUND", "8"), "8");
    assert_eq!(bindings(&[], &safety("f").unwrap()), "");
}

#[test]
fn settled_inserts_in_place_or_behind() {
    let mutant = mutant("f", "f-mutant-I".into(), "I", &[&["a"]], ("x", "y"), None).unwrap();
    let joined = settled(mutant, &[("VOLUME", "315"), ("BOUND", "4")]).unwrap();
    assert_eq!(
        joined.fields().settings.entries(),
        [
            ("BOUND".to_string(), "4".to_string()),
            ("VOLUME".into(), "315".into())
        ]
    );
    let mut f = declared("f-typecheck");
    f.command = Command::Typecheck;
    let typecheck = Case::try_from(f).unwrap();
    assert_eq!(settled(typecheck.clone(), &[]).unwrap(), typecheck);
}

pub(super) fn checkout_quint() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

pub(super) fn probe_unbound_replay(name: &str) {
    let quint = checkout_quint();
    let safety = safety(name).unwrap();
    let entry = super::DISPATCH.family_checks(&safety).unwrap();
    assert!(matches!(entry.binds_traces, super::Traces::None), "{name}");
    let wanted = super::DISPATCH.inputs(&safety, &quint).unwrap();
    let named = |case: &str, command| {
        let mut f = safety.fields().clone();
        f.name = case.into();
        f.command = command;
        Case::try_from(f).unwrap()
    };
    let replay = named(&format!("{name}-replay"), Command::Replay);
    let reserved = named(DETECT_WITNESS_REPLAY, Command::Tlc);
    for case in [&replay, &reserved] {
        let got = super::DISPATCH.inputs(case, &quint).unwrap();
        assert_eq!(got, wanted, "{name}");
    }
    let dir = Scratch::new("unbound-replay");
    let model = dir.0.join(format!("{name}.qnt"));
    let refused = || {
        let error = super::DISPATCH.inputs(&replay, &dir.0).unwrap_err();
        let error = error.to_string();
        let prefix = format!("{}: ", model.display());
        assert!(error.starts_with(&prefix), "{name}: {error}");
    };
    refused();
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&model)
        .unwrap()
        .write_all(b"module m {\xff}\n")
        .unwrap();
    refused();
    fs::write(
        &model,
        format!("module {name} {{\r\n  val probe = 1\r\n}}\r\n"),
    )
    .unwrap();
    let text = format!("module {name} {{\n  val probe = 1\n}}\n");
    assert_eq!(
        super::DISPATCH.inputs(&replay, &dir.0).unwrap(),
        [(format!("{name}.qnt"), text), wanted[1].clone()],
        "{name}"
    );
}

#[test]
#[should_panic(expected = "board: the recording holds no case")]
fn the_argv_probe_refuses_a_recording_that_holds_no_case() {
    use crate::json::Value;
    let document = include_str!("board_recorded.json");
    let Value::Object(mut doc) = crate::json::parse_unique(document).unwrap() else {
        panic!("the recording is an object")
    };
    for member in ["cases", "inputs"] {
        doc.insert(member, Value::Array(Vec::new()));
    }
    let emptied = crate::json::indented_in_order(&Value::Object(doc));
    assert_eq!(recorded_tests::rows(&emptied, "cases"), Ok(Vec::new()));
    assert_eq!(recorded_tests::rows(&emptied, "inputs"), Ok(Vec::new()));
    probe_unbound_argv(&emptied, "board");
}

/// Compares each argv that family `name` builds for a given executable, directory and port with the row its
/// recording holds. A replay case's recorded argv is compared word for word, since its command starts the test
/// runner and names none of the three: the capture family, which binds its traces, is the caller whose
/// recording holds such a case.
pub(super) fn probe_unbound_argv(document: &str, name: &str) {
    let entry = super::DISPATCH
        .family_checks(&safety(name).unwrap())
        .unwrap();
    let inputs = recorded_tests::rows(document, "inputs").unwrap();
    let loaded = super::DISPATCH.load_cases(&checkout_quint()).unwrap();
    let cases: Vec<Case> = recorded_tests::rows(document, "cases")
        .unwrap()
        .iter()
        .map(|row| Case::try_from(super::case_tests::fields(row)).unwrap())
        .collect();
    assert!(!cases.is_empty(), "{name}: the recording holds no case");
    assert_eq!(cases.len(), inputs.len(), "{name}");
    let (program, directory) = (OsStr::new("/opt/q"), Path::new("/run/x"));
    for (case, row) in cases.iter().zip(&inputs) {
        let n = &case.fields().name;
        assert_eq!(text(object(row).get("name").unwrap()), n, "{name}");
        let recorded = array(object(row).get("argv").unwrap());
        // A replay's command starts the test runner and names none of the three.
        let replay = case.fields().command == Command::Replay;
        for (port, endpoint) in [(Some(4242), "127.0.0.1:4242"), (None, "127.0.0.1:None")] {
            let wanted: Vec<OsString> = recorded
                .iter()
                .enumerate()
                .map(|(at, word)| match (at, text(word)) {
                    (_, word) if replay => word.into(),
                    (0, _) => "/opt/q".into(),
                    (_, "/evidence/tlc.json") => "/run/x/tlc.json".into(),
                    (_, "127.0.0.1:9999") => endpoint.into(),
                    (_, word) => word.into(),
                })
                .collect();
            let through = loaded.command(case, program, directory, port).unwrap();
            assert_eq!(through, wanted, "{n}");
            let own = (entry.argv)(case, program, directory, port, None).unwrap();
            assert_eq!(own, wanted, "{n}");
        }
    }
}

fn model_of(family: &str) -> String {
    let source = super::extent::tests::source();
    crate::quint_check::sweep_tests::source_text(&source, &format!("{family}.qnt"))
}

fn listed(family: &str) -> Vec<Case> {
    let any = safety(family).unwrap();
    DISPATCH.family_cases(&any, None).unwrap()
}

/// The conjuncts of the model's `safety` are `rules` in number, and `broken`, the property of each control, holds
/// each of them.
pub(super) fn each_rule_has_a_control(family: &str, rules: usize, broken: &[&str]) {
    let model = model_of(family);
    let (_, text) = model
        .split_once("  val safety = ")
        .expect("the model declares safety");
    let text = text.split("\n\n").next().unwrap();
    let words: Vec<&str> = text.split_whitespace().collect();
    let words = words.join(" ");
    let held: BTreeSet<&str> = words.split(" and ").collect();
    assert_eq!(held.len(), rules, "{held:?}");
    assert_eq!(broken.iter().copied().collect::<BTreeSet<_>>(), held);
}

/// The model's step, whose text begins with `opening`, names `actions` actions, and the directed runs take each.
pub(super) fn the_runs_take_each_action(family: &str, opening: &str, actions: usize) {
    let model = model_of(family);
    let from = model.find(opening).expect("the step's head");
    let (declared, steps) = model.split_at(from);
    let steps = steps.split("  temporal ").next().unwrap();
    let steps: BTreeSet<&str> = steps
        .split(|letter: char| !letter.is_alphanumeric())
        .collect();
    let declared: BTreeSet<&str> = declared
        .lines()
        .filter_map(|line| line.strip_prefix("  action "))
        .filter_map(|line| line.split(['(', ':', ' ']).next())
        .filter(|name| steps.contains(name))
        .collect();
    assert_eq!(declared.len(), actions, "{declared:?}");
    let runs = listed(family);
    let reach = format!("{family}-reach-");
    let taken: BTreeSet<&str> = runs
        .iter()
        .filter(|case| case.fields().name.starts_with(&reach))
        .flat_map(|case| &case.fields().recipe)
        .map(|action| action.split('(').next().unwrap())
        .collect();
    assert_eq!(taken, declared);
}

pub(super) fn a_control_alone_changes_the_model(family: &str) {
    let model = model_of(family);
    let control = format!("{family}-control-");
    let source = super::extent::tests::source();
    for case in listed(family) {
        let name = &case.fields().name;
        if *name == format!("{family}-typecheck") {
            continue;
        }
        let texts = DISPATCH.inputs(&case, &source).unwrap();
        assert_eq!(texts[0].1 != model, name.starts_with(&control), "{name}");
        let bound = format!("import {family}(BOUND = {}, ", case.fields().recipe.len());
        assert!(texts[1].1.contains(&bound), "{name}");
    }
}
