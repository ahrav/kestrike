//! The cases hold [`NativeView`] to what the judge reads of a case of each kind: its argv, its input
//! texts, its constants, whether it replays traces, and the runner's verdict on a log.

use std::fs;
use std::path::{Path, PathBuf};

use super::result::RunnerView;
use super::view::NativeView;
use crate::genmc::refusal::Error;
use crate::json;
use crate::paths::tests::Scratch;
use crate::quint_check::Case;

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A case with what the view gives for it. `argv` stands for the case started with the program
/// `/q/quint` in the directory `/out/<name>`. The input texts are the model `model` as it stands
/// under `quint/`, an instance module `module` that binds `constants` in their order and, behind
/// it, each model of `further` as it stands under `quint/`.
struct Row {
    name: &'static str,
    port: Option<u16>,
    argv: &'static [&'static str],
    model: &'static str,
    module: &'static str,
    constants: &'static [(&'static str, &'static str)],
    /// The models behind `case.qnt`: each model that a trace the case binds names beside its own.
    further: &'static [&'static str],
    replays: bool,
}

const ROWS: [Row; 3] = [
    Row {
        name: "typecheck",
        port: None,
        argv: &["/q/quint", "typecheck", "session.qnt"],
        model: "session",
        module: "q1case",
        constants: &session("2"),
        further: &[],
        replays: false,
    },
    Row {
        name: "safety",
        port: Some(7001),
        argv: &[
            "/q/quint",
            "verify",
            "case.qnt",
            "--main",
            "q1case",
            "--backend",
            "tlc",
            "--server-endpoint",
            "127.0.0.1:7001",
            "--tlc-config",
            "/out/safety/tlc.json",
            "--invariant",
            "safety",
        ],
        model: "session",
        module: "q1case",
        constants: &session("3"),
        further: &[],
        replays: false,
    },
    Row {
        name: "detect-replay",
        port: None,
        argv: &[
            "cargo",
            "test",
            "-p",
            "kestrike",
            "--lib",
            "--",
            "--ignored",
            "--exact",
            "failover::detect_route_replay_tests::generated_detect_traces_replay",
            "--nocapture",
        ],
        model: "detect",
        module: "coreCase",
        constants: &[("BOUND", "7")],
        further: &["route"],
        replays: true,
    },
];

const fn session(faults: &'static str) -> [(&'static str, &'static str); 8] {
    [
        ("CLIENTS", r#"Set("c1", "c2")"#),
        ("BOOTS", "2"),
        ("REKEYS", "1"),
        ("FAULTS", faults),
        ("CAP_TO_OWNER", "2"),
        ("CAP_TO_CLIENT", "1"),
        ("COPIES", "2"),
        ("REPEATS", "2"),
    ]
}

fn case<'v>(view: &'v NativeView, name: &str) -> &'v Case {
    let mut cases = view.cases().expect("the cases load").iter();
    cases
        .find(|case| case.fields().name == name)
        .unwrap_or_else(|| panic!("no case is named {name}"))
}

/// `object` writes `pairs` as a JSON object of texts in their order.
fn object(pairs: &[(&str, &str)]) -> String {
    let quoted = |text: &str| format!("\"{}\"", text.replace('"', "\\\""));
    let members: Vec<String> = pairs
        .iter()
        .map(|(key, value)| format!("{}: {}", quoted(key), quoted(value)))
        .collect();
    format!("{{{}}}", members.join(", "))
}

#[test]
fn the_view_gives_the_argv_the_input_texts_and_the_constants_of_a_case_of_each_kind() {
    let view = NativeView::load(&top()).unwrap();
    for row in ROWS {
        let (name, case) = (row.name, case(&view, row.name));
        let directory = PathBuf::from(format!("/out/{name}"));
        let argv = view.command(case, Path::new("/q/quint"), &directory, row.port);
        let argv = argv.unwrap();
        let argv: Vec<&str> = argv.iter().map(|word| word.to_str().unwrap()).collect();
        assert_eq!(argv, row.argv, "{name}");
        let bound: Vec<String> = row
            .constants
            .iter()
            .map(|(constant, value)| format!("{constant} = {value}"))
            .collect();
        let (model, module) = (row.model, row.module);
        let instance = format!(
            "module {module} {{\n  import {model}({}).* from \"./{model}\"\n}}\n",
            bound.join(", ")
        );
        let read = |model: &str| {
            let file = format!("{model}.qnt");
            let text = fs::read_to_string(top().join("quint").join(&file)).unwrap();
            (file, text)
        };
        let mut inputs = vec![read(model), ("case.qnt".to_owned(), instance)];
        inputs.extend(row.further.iter().copied().map(read));
        assert!(view.inputs(case).unwrap() == inputs, "{name}: its inputs");
        let constants = json::Value::Object(view.constants(case).unwrap());
        assert_eq!(json::line(&constants), object(row.constants), "{name}");
        let (member, stated) = view.stated(case).unwrap();
        assert_eq!(member, "constants", "{name}");
        let stated = json::Value::Object(stated);
        assert_eq!(json::line(&stated), object(row.constants), "{name}");
        assert_eq!(view.replays(case).unwrap(), row.replays, "{name}");
    }
}

/// The names of the witnesses are those the session model defines, each on a line of its own.
#[test]
fn the_view_gives_the_runner_s_constants_and_the_session_model_s_actions_and_witnesses() {
    let view = NativeView::load(&top()).unwrap();
    assert_eq!(json::line(view.runner_constants()), object(&session("2")));
    assert_eq!((view.replay_traces(), view.samples()), (60, "400".into()));
    let actions = [
        "init",
        "retry",
        "deliverToOwner",
        "deliverToClient",
        "clientData",
        "ownerData",
        "reboot",
        "reopen",
        "lose",
        "duplicate",
        "rekey",
        "stabilize",
    ];
    assert_eq!(view.replay_actions().unwrap(), actions);
    let model = fs::read_to_string(top().join("quint/session.qnt")).unwrap();
    let defined: Vec<&str> = model
        .lines()
        .filter_map(|line| line.strip_prefix("  val ")?.split_once(" ="))
        .map(|(name, _)| name)
        .filter(|name| name.starts_with("witness"))
        .collect();
    assert!(!defined.is_empty());
    assert_eq!(view.witnesses().unwrap(), defined);
}

const PASSED: &str = "[ok] No violation found\n\
                      Model checking completed. No error has been found.\n\
                      7 states generated, 4 distinct states found, 0 states left on queue\n";
const VIOLATED: &str = "[violation] Found an issue\n\
                        Error: Invariant q_inv is violated.\n\
                        State 1: <Initial predicate>\n/\\ x = 0\n\n\
                        State 2: <step>\n/\\ x = 1\n\n\
                        5 states generated, 3 distinct states found, 1 states left on queue\n";

#[test]
fn the_view_gives_the_runner_s_facts_of_a_log_and_its_refusal_s_sentence() {
    let view = NativeView::load(&top()).unwrap();
    let judged = |name: &str, exit: &str, log: &str| {
        let Ok(json::Value::Integer(exit)) = json::parse(exit) else {
            panic!("{name}: {exit} is no integer");
        };
        let judged = view.judge(case(&view, name), log, &exit);
        judged
            .map(|facts| json::line(&json::Value::Object(facts)))
            .map_err(|error| match error {
                Error::Runtime(sentence) => sentence,
                other => panic!("{name}: another class: {other:?}"),
            })
    };
    assert_eq!(judged("typecheck", "0", "ok\n"), Ok("{}".into()));
    let facts = r#"{"states": [7, 4, 0], "depth": null}"#;
    assert_eq!(judged("safety", "0", PASSED), Ok(facts.into()));
    let violation = "mutant-reuse-epoch";
    let facts = r#"{"states": [5, 3, 1], "depth": null, "trace": 2}"#;
    assert_eq!(judged(violation, "1", VIOLATED), Ok(facts.into()));
    let control = "capture-replay-mutant-side-list-emptied";
    let said = "overflow: the committed trace differs from the model's";
    let test = "storage::capture_replay_tests::generated_capture_traces_replay";
    let read = "ab".repeat(32);
    let named = format!("quint-check: Quint reads the changed model {read} in overflow\n");
    let ended = |test: &str, said: &str| {
        format!(
            "thread '{test}' (7) panicked at a.rs:1:1:\n{said}\n\
             test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n"
        )
    };
    let facts = format!(r#"{{"model_sha256": "{read}"}}"#);
    let log = named.clone() + &ended(test, said);
    assert_eq!(judged(control, "101", &log), Ok(facts));
    let foreign = named.clone() + &ended("a::test", said);
    let behind_a_break = format!("{named}progress\u{2028}{}", ended("a::test", said));
    let broken_name = format!("{named}thread 'worker\u{2028}{}", ended(test, said));
    let thread =
        format!("the log holds the panic of the thread 'a::test', and the case's test is {test}");
    let earlier = named.clone() + &ended(test, &said.replace("overflow", "reuse"));
    let unmade = named + &ended(test, "trace generation completed");
    let expected = "expected the one failure 'overflow: the committed trace differs from the model's' (exit 101)";
    for (name, exit, log, reason) in [
        (control, "101", &*foreign, &*thread),
        (control, "101", &*behind_a_break, &*thread),
        (control, "101", &*broken_name, expected),
        (control, "101", &*earlier, expected),
        (control, "101", &*unmade, expected),
        ("typecheck", "0", "error\n", "the model does not typecheck"),
        (
            "safety",
            "0",
            "no outcome\n",
            "expected a completed check without violation (exit 0)",
        ),
        ("safety", "124", "", "interrupted exit 124"),
        (violation, "-1", VIOLATED, "interrupted exit -1"),
        (violation, "137", VIOLATED, "interrupted exit 137"),
        (
            "detect-replay",
            "0",
            "no replay report\n",
            "core replay failed or reported no agreement",
        ),
    ] {
        let sentence = format!("{name}: {reason}");
        assert_eq!(judged(name, exit, log), Err(sentence), "{name} at {exit}");
    }
}

fn made_view(words: &str, witnesses: usize) -> (Scratch, PathBuf, NativeView) {
    let scratch = Scratch::new("judge-quint-view");
    let quint = scratch.0.join("quint");
    std::fs::create_dir(&quint).unwrap();
    let path = quint.join("session.qnt");
    let declared = "  val witnessA =\n".repeat(witnesses);
    let model = format!("  action step = any {{\n{words}  }}\n{declared}");
    std::fs::write(&path, model).unwrap();
    let view = NativeView::load(&scratch.0).unwrap();
    (scratch, path, view)
}

#[test]
fn the_view_reads_the_tlc_registry_once_and_refuses_a_jar_with_no_whole_digest_or_no_banner() {
    let declared = |text: &str| {
        let (scratch, _, view) = made_view("", 0);
        let registry = scratch.0.join("verification/tlc/expected.json");
        fs::create_dir_all(registry.parent().unwrap()).unwrap();
        fs::write(&registry, text).unwrap();
        (scratch, registry, view)
    };
    let jar = |digit: &str| {
        let sha256 = digit.repeat(64);
        format!(r#"{{"jar": {{"sha256": "{sha256}", "banner": "TLC2 Version {digit}"}}}}"#)
    };
    let text = jar("a");
    let (_scratch, registry, view) = declared(&text);
    let digest = crate::python::hexdigest(text.as_bytes());
    let first = view.tools_jar().unwrap();
    assert_eq!(first.sha256, "a".repeat(64));
    assert_eq!(first.banner, "TLC2 Version a");
    fs::write(&registry, jar("b")).unwrap();
    assert_eq!(view.tools_jar().unwrap(), first);
    fs::remove_file(&registry).unwrap();
    assert_eq!(view.tools_registry().unwrap(), digest);
    for (sha256, found) in [
        ("null".to_owned(), "None".to_owned()),
        (r#""aa""#.to_owned(), "'aa'".to_owned()),
        (
            format!("\"{}\"", "A".repeat(64)),
            format!("'{}'", "A".repeat(64)),
        ),
    ] {
        let text = format!(r#"{{"jar": {{"sha256": {sha256}, "banner": "b"}}}}"#);
        let (_scratch, _, view) = declared(&text);
        let refused = view.tools_jar().unwrap_err().to_string();
        let words = format!(
            "verification/tlc/expected.json declares the jar's sha256 as {found}, not 64 lowercase hexadecimal digits"
        );
        assert!(refused.contains(&words), "{refused}");
        let digest = crate::python::hexdigest(text.as_bytes());
        assert_eq!(view.tools_registry().unwrap(), digest);
    }
    for banner in ["TLC2", "TLC2 Version 9\\nTLC2 Version 8"] {
        let digest = "a".repeat(64);
        let text = format!(r#"{{"jar": {{"sha256": "{digest}", "banner": "{banner}"}}}}"#);
        let (_scratch, _, view) = declared(&text);
        let refused = view.tools_jar().unwrap_err().to_string();
        let words = "not one line that holds `TLC2 Version`";
        assert!(refused.contains(words), "{refused}");
    }
    let (_scratch, registry, view) = declared("{}");
    fs::remove_file(&registry).unwrap();
    fs::create_dir(&registry).unwrap();
    let refused = view.tools_registry().unwrap_err().to_string();
    assert!(
        refused.contains("verification/tlc/expected.json"),
        "{refused}"
    );
    let unnamed = format!(r#"{{"jar": {{"sha256": "{}"}}}}"#, "a".repeat(64));
    let (_scratch, _, view) = declared(&unnamed);
    let refused = view.tools_jar().unwrap_err().to_string();
    assert!(refused.contains("banner"), "{refused}");
}

fn sentence(copied: Result<Vec<String>, Error>) -> Result<usize, String> {
    match copied {
        Ok(names) => Ok(names.len()),
        Err(Error::Os(error)) => {
            let class = (error.kind(), error.raw_os_error());
            assert_eq!(class, (std::io::ErrorKind::OutOfMemory, None));
            Err(error.to_string())
        }
        Err(other) => panic!("another class: {other:?}"),
    }
}

#[test]
fn the_view_reports_a_refused_reservation_for_its_copy_of_a_list_or_of_a_name() {
    let names = 4000;
    let (_scratch, path, view) = made_view(&"a\n".repeat(names - 1), names);
    assert_eq!(sentence(view.replay_actions()), Ok(names));
    assert_eq!(sentence(view.witnesses()), Ok(names));
    let refused = |path: &Path, what: &str| {
        let path = path.display();
        Err(format!("{path}: out of memory for the model's {what}"))
    };
    let list = names * size_of::<String>();
    let copied = crate::heap::limited(list / 2, || (view.replay_actions(), view.witnesses()));
    assert_eq!(sentence(copied.0), refused(&path, "actions"));
    assert_eq!(sentence(copied.1), refused(&path, "witnesses"));
    let long = 1 << 16;
    let (_scratch, path, view) = made_view(&format!("{}\n", "a".repeat(long)), 0);
    assert_eq!(sentence(view.replay_actions()), Ok(2));
    let copied = crate::heap::limited(long / 2, || view.replay_actions());
    assert_eq!(sentence(copied), refused(&path, "actions"));
    let unworded = crate::heap::limited(0, || view.replay_actions());
    assert_eq!(sentence(unworded), Err("out of memory".to_owned()));
}
