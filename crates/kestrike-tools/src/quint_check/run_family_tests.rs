//! [`Runner::run_case`] over cases of every family of the run table, with stand-ins of Quint and of
//! Cargo. Each case is held to its declaration: the files in its directory are the dispatch's input
//! texts, its command is the family's argv, and its result states its constants, or each trace's own
//! bounds for a replay of the suffix family, and its log's facts.

use std::collections::BTreeSet;

use super::super::*;
use crate::fixtures::tests::script;
use crate::json::{self, Integer, Value};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::quint_check::{DISPATCH, RUN_TABLE, SessionModel};

/// The stand-in prints what its start gives it, then the file `$REPORT` as its log, and exits as
/// `$EXIT` says.
const STAND_IN: &str = "#!/bin/sh\n\
    printf '%s\\n' \"cwd=$PWD\" \"quint=$(command -v quint)\" \"tmp=${TMPDIR-none}\" \
    \"color=${FORCE_COLOR-none}\" \"$@\"\n\
    /bin/cat \"$REPORT\"\n\
    exit \"$EXIT\"\n";

const COUNTS: &str = "6 states generated, 4 distinct states found, 0 states left on queue\n";

/// The log of a run that reaches the outcome `case` declares, its exit status and the facts the runner
/// reads from it, as the members of a JSON object behind the constants. The control of a regeneration names its staged
/// model in its log, which the case's inputs from `source` give.
fn passing(case: &Case, source: &Path, model: &SessionModel) -> (String, u8, String) {
    let f = case.fields();
    let tested = "test result: ok. 1 passed;\n";
    match (f.command, f.expected) {
        (Command::Typecheck, _) => (String::new(), 0, String::new()),
        (Command::Tlc, Expected::Ok) => {
            let depth = f
                .depth
                .as_ref()
                .map_or("3".to_owned(), |depth| depth.as_str().to_owned());
            let log = format!(
                "[ok] No violation found\nModel checking completed. No error has been found.\n{COUNTS}\
                 The depth of the complete state graph search is {depth}\n"
            );
            (
                log,
                0,
                format!(r#", "states": [6, 4, 0], "depth": {depth}"#),
            )
        }
        (Command::Tlc, Expected::Violation) => {
            let whole = Integer::from(f.recipe.len() + 1);
            let states = f.trace.as_ref().unwrap_or(&whole).to_string();
            let count: usize = states.parse().unwrap();
            let states: String = (1..=count)
                .map(|at| format!("State {at}: <action>\n/\\ turn = {at}\n"))
                .collect();
            let log = format!(
                "[violation] Found an issue\nError: Invariant q_inv is violated.\n{COUNTS}{states}"
            );
            let facts = format!(r#", "states": [6, 4, 0], "depth": null, "trace": {count}"#);
            (log, 1, facts)
        }
        (Command::Replay, _) if f.family == "session" => {
            let traces = crate::quint_check::REPLAY_TRACES;
            let (actions, longest) = (traces * 2, 3);
            let per = |form: &dyn Fn(&String) -> String, between: &str| {
                model
                    .actions()
                    .iter()
                    .map(form)
                    .collect::<Vec<_>>()
                    .join(between)
            };
            let log = format!(
                "q1 connect replay: traces={traces} actions={actions} longest={longest} per_action={} \
                 agreement=all\n{tested}",
                per(&|action| format!("{action}:1"), ",")
            );
            let facts = format!(
                r#", "traces": {traces}, "actions": {actions}, "longest": {longest}, "per_action": {{{}}}"#,
                per(&|action| format!("\"{action}\": 1"), ", ")
            );
            (log, 0, facts)
        }
        (Command::Replay, Expected::Violation) => {
            let said = f.invariant.as_deref().unwrap();
            let (trace, _) = said.split_once(':').unwrap();
            let inputs = DISPATCH.inputs(case, source).unwrap();
            let read = hexdigest(inputs[0].1.as_bytes());
            let test = DISPATCH.replay_test(case).unwrap().unwrap();
            let log = format!(
                "quint-check: Quint reads the changed model {read} in {trace}\n\
                 thread '{test}' (7) panicked at a.rs:1:1:\n{said}\n\
                 test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n"
            );
            (log, 101, format!(r#", "model_sha256": "{read}""#))
        }
        (Command::Replay, _) => {
            let steps = DISPATCH
                .replay_steps(case)
                .unwrap()
                .expect("committed traces");
            let (traces, actions) = (steps.len(), Integer::sum(&steps).unwrap());
            let log =
                format!("core replay: traces={traces} actions={actions} agreement=all\n{tested}");
            (
                log,
                0,
                format!(r#", "traces": {traces}, "actions": {actions}"#),
            )
        }
        (Command::Simulate, _) => {
            let mut log = "[ok] No violation found\nTrace length statistics: max=41, min=41, \
                           average=41.0\n"
                .to_owned();
            for witness in model.witnesses() {
                log += &format!("{witness} was witnessed in 1 trace(s) out of 400 explored\n");
            }
            let counted = |name: &String| format!("\"{name}\": 1");
            let mut witnessed: Vec<String> = model.witnesses().iter().map(counted).collect();
            witnessed.sort_unstable();
            let facts = format!(
                r#", "traces": 400, "lengths": {{"max": 41, "min": 41, "average": 41.0}}, "witnessed": {{{}}}"#,
                witnessed.join(", ")
            );
            (log, 0, facts)
        }
    }
}

/// The cases the test runs: each case that is no search, and of the searches of a family the first
/// that passes and the first violation of a recipe.
fn chosen<'c>(cases: &'c [Case]) -> Vec<&'c Case> {
    let mut seen = BTreeSet::new();
    let kept = |case: &&'c Case| {
        let f = case.fields();
        let search = f.command == Command::Tlc;
        let scripted = !f.recipe.is_empty();
        let violated = f.expected == Expected::Violation;
        !search || (violated == scripted && !f.lasso && seen.insert((f.family.as_str(), violated)))
    };
    cases.iter().filter(kept).collect()
}

#[test]
fn a_case_of_each_kind_of_every_family_runs_on_its_own_files_command_and_constants() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let source = top.join("quint");
    let loaded = DISPATCH.load_cases(&source).unwrap();
    let session = loaded.model("session").unwrap();
    let session = SessionModel::new(session, &source.join("session.qnt")).unwrap();
    let cases = chosen(loaded.cases());
    let families = |search: bool| -> BTreeSet<&str> {
        let of = cases.iter().map(|case| case.fields());
        of.filter(|f| (f.command == Command::Tlc) == search)
            .map(|f| f.family.as_str())
            .collect()
    };
    assert!(
        families(false).iter().eq(RUN_TABLE),
        "a typecheck of each family runs"
    );
    assert!(
        families(true).iter().eq(RUN_TABLE),
        "a search of each family runs"
    );

    let scratch = Scratch::new("quint-run-family");
    let place = scratch.0.canonicalize().unwrap();
    let (tools, output, report) = (place.join("tools"), place.join("out"), place.join("report"));
    fs::create_dir(&tools).unwrap();
    fs::create_dir(&output).unwrap();
    let quint = place.join("quint 'stand-in");
    script(&quint, STAND_IN);
    script(&tools.join("cargo"), STAND_IN);
    for case in cases {
        let f = case.fields();
        let name = &f.name;
        let (log, exit, facts) = passing(case, &source, &session);
        fs::write(&report, &log).unwrap();
        let environ: Environ = vec![
            ("PATH".into(), tools.clone().into()),
            ("TMPDIR".into(), "/scratch".into()),
            ("REPORT".into(), report.clone().into()),
            ("EXIT".into(), exit.to_string().into()),
        ];
        let (interrupt, mut lines) = (Interrupt::new(), Vec::new());
        let workers = Integer::from(2u64);
        let end = Runner::new(&environ, &interrupt, &mut lines).run_case(
            &loaded,
            case,
            &source,
            &output,
            quint.as_os_str(),
            &workers,
        );
        let End::Passed(Value::Object(result)) = end else {
            panic!("{name}: {end:?}");
        };
        let directory = output.join(name);
        let inputs = DISPATCH.inputs(case, &source).unwrap();
        let port = match result.get("port") {
            Some(Value::Integer(port)) => port.to_string().parse().ok(),
            _ => None,
        };
        assert_eq!(port.is_some(), f.command == Command::Tlc, "{name}");
        let argv = loaded
            .command(case, quint.as_os_str(), &directory, port)
            .unwrap();
        let argv: Vec<&str> = argv.iter().map(|word| word.to_str().unwrap()).collect();

        let json_texts = |texts: &[&str]| {
            let texts = texts.iter().map(|text| Value::String((*text).into()));
            json::line(&Value::Array(texts.collect()))
        };
        let quoted = |pairs: &[(&str, &str)]| {
            let mut object = Object::new();
            for (key, value) in pairs {
                object.insert(*key, Value::String((*value).into()));
            }
            json::line(&Value::Object(object))
        };
        let digests: Vec<String> = inputs
            .iter()
            .map(|(_, text)| hexdigest(text.as_bytes()))
            .collect();
        let digests: Vec<(&str, &str)> = inputs
            .iter()
            .zip(&digests)
            .map(|((file, _), digest)| (file.as_str(), digest.as_str()))
            .collect();
        let constants = DISPATCH.constants(case).unwrap();
        let constants: Vec<(&str, &str)> = constants
            .entries()
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        // A replay of the suffix family states each trace's own bounds in the place of its constants.
        let (member, stated) = DISPATCH.stated(case).unwrap();
        let stated = match member {
            "constants" => quoted(&constants),
            _ => json::line(&Value::Object(stated)),
        };
        let seconds = json::line(result.get("seconds").unwrap());
        let wanted = format!(
            r#"{{"case": "{name}", "command": {}, "expected": "{}", "returncode": {exit}, "seconds": {seconds}, "port": {}, "{member}": {}{facts}, "inputs": {}}}"#,
            json_texts(&argv[1..]),
            if exit == 0 { "ok" } else { "violation" },
            port.map_or("null".to_owned(), |port| port.to_string()),
            stated,
            quoted(&digests),
        );
        assert_eq!(json::line(&Value::Object(result)), wanted, "{name}");
        let lines = String::from_utf8(lines).unwrap();
        assert_eq!(lines, format!("RUN  {name}\nPASS {name} ({seconds}s)\n"));

        let replay = f.command == Command::Replay;
        let mut files: BTreeSet<String> = inputs.iter().map(|(file, _)| file.clone()).collect();
        files.extend(["quint.log", "tlc.json"].map(str::to_owned));
        if replay {
            files.insert("bin".to_owned());
        }
        let listed = fs::read_dir(&directory).unwrap();
        let listed = listed.map(|entry| entry.unwrap().file_name().into_string().unwrap());
        assert_eq!(listed.collect::<BTreeSet<_>>(), files, "{name}");
        let read = |file: &str| {
            let path = directory.join(file);
            let kind = fs::symlink_metadata(&path).unwrap();
            assert!(kind.is_file(), "{name}: {file} is no regular file");
            fs::read_to_string(path).unwrap()
        };
        for (file, text) in &inputs {
            assert!(read(file) == *text, "{name}: {file}");
        }
        assert_eq!(read("tlc.json"), "{\"workers\": 2}\n");
        // A replay starts Cargo at the checkout's top with a `quint` of its own ahead on its PATH.
        let (cwd, found, tmp, color) = match replay {
            true => (
                &top,
                directory.join("bin/quint").display().to_string(),
                "none",
                "none",
            ),
            false => (&directory, String::new(), "/scratch", "0"),
        };
        let mut started = argv[1..].to_vec();
        if replay {
            started.insert(1, "--locked");
        }
        let opened = format!(
            "cwd={}\nquint={found}\ntmp={tmp}\ncolor={color}\n{}\n",
            cwd.display(),
            started.join("\n")
        );
        assert_eq!(read("quint.log"), format!("{opened}{log}"), "{name}");
    }
}
