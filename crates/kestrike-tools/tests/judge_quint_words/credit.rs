//! Each case lays one evidence directory with every case of a run or of a shard, starts `pins`
//! and `derive` on it and then `judge`, which writes into it.

use std::collections::BTreeMap;

use kestrike_tools::json::{self, Value};
use kestrike_tools::python::hexdigest;
use kestrike_tools::quint_check::Command as Form;

use super::evidence::{
    GITHUB, HOST, JOINED, Made, Run, declared, object, runner, shard_name, shards_of,
};
use super::observed::{Observed, Passed, Stated, indented, laid, observed, parsed};
use super::scenarios::{Lay, Scenario, Variables, refused, shards_directory};
use super::{derive, judge, pins};

fn blocked() -> BTreeMap<String, String> {
    let gates = object(
        runner().registry.get("blocked").expect("blocked"),
        "blocked",
    );
    gates
        .iter()
        .map(|(name, gate)| (name.to_string(), json::line(gate)))
        .collect()
}

/// The bounds a credited report states for `case`: its command, what it ran under, its seconds and
/// its result's facts, with the distinct count of `states` under `distinct` and without the jar.
fn bounds(case: &Made, blocked: &BTreeMap<String, String>) -> String {
    let command = match case.form {
        Form::Tlc => "tlc",
        Form::Typecheck => "typecheck",
        Form::Replay => "replay",
        Form::Simulate => "simulate",
    };
    let mut members = format!(
        "\"command\": \"{command}\", {}, \"seconds\": 1.0{}",
        case.stated, case.tail
    );
    if let Some(gate) = blocked.get(&case.name) {
        members.push_str(&format!(", \"blocked\": {gate}, \"credited\": false"));
    }
    let Ok(Value::Object(stated)) = json::parse_unique(&format!("{{{members}}}")) else {
        panic!("{}: {members} holds no members", case.name);
    };
    let mut bounds = json::Object::new();
    for (key, value) in stated.iter() {
        match (key.to_str(), value) {
            (Some("states"), Value::Array(counts)) => bounds.insert("distinct", counts[1].clone()),
            (Some("tools_jar"), _) => {}
            _ => bounds.insert(key.clone(), value.clone()),
        }
    }
    json::line_sorted(&Value::Object(bounds))
}

/// The `cases` of a credited report, as one line of JSON in name order.
fn cases() -> String {
    let (runner, blocked) = (runner(), blocked());
    let entries: Vec<String> = runner
        .names(None)
        .iter()
        .map(|name| format!("\"{name}\": {}", bounds(runner.case(name), &blocked)))
        .collect();
    format!("{{{}}}", entries.join(", "))
}

/// What `pins` prints for a credited run in which `other` stands in the place of a case's entry.
fn entries(other: Option<(&str, &str)>) -> String {
    let runner = runner();
    let lines: Vec<String> = runner
        .names(None)
        .iter()
        .map(|name| {
            let own = other.filter(|(held, _)| held == name);
            let pin = own.map_or(runner.case(name).pin.as_str(), |(_, pin)| pin);
            format!("    \"{name}\": {pin}")
        })
        .collect();
    format!("{}\n", lines.join(",\n"))
}

/// The manifest entries and the provenance lines of the shards `indexes` of `run`, read from the
/// entries `before` of the scratch directory.
fn passed(before: &BTreeMap<String, String>, run: Variables, indexes: &[usize]) -> Passed {
    let runner = runner();
    let tree = |tool: &str| {
        format!(
            "{tool} {} tree sha256 {}",
            declared(tool, "version"),
            declared(tool, "install")
        )
    };
    let tools = ["java", "node", "apalache", "quint"].map(tree).join("; ");
    let mut entries = Vec::new();
    for index in indexes {
        let name = shard_name(*index, run);
        let logs: String = runner
            .names(Some((*index, shards_of(run))))
            .iter()
            .map(|case| hexdigest(runner.case(case).log.as_bytes()))
            .collect();
        let inputs: Vec<String> = [
            "identity.json",
            "quint.argv",
            "quint.exit",
            "quint.txt",
            "results.json",
        ]
        .iter()
        .map(|file| {
            let held = &before[&format!("evidence/shards/{name}/{file}")];
            format!(
                "\"{file}\": \"{}\"",
                held.strip_prefix("file ").expect("a file")
            )
        })
        .collect();
        entries.push(format!(
            "\"{name}\": {{\"case_logs_sha256\": \"{}\", \"cases\": {}, \"inputs\": {{{}}}}}",
            hexdigest(logs.as_bytes()),
            runner.names(Some((*index, shards_of(run)))).len(),
            inputs.join(", ")
        ));
    }
    Passed {
        manifest: format!("{{{}}}", entries.join(", ")),
        provenance: indexes
            .iter()
            .map(|index| format!("- Quint shard {index}: {tools}"))
            .collect(),
    }
}

fn whole(name: &'static str, lay: Lay) -> Scenario {
    let mut scenario = refused(name, 0, "", lay);
    scenario.completion = "completed";
    scenario
}

/// `words` starts `pins` and `derive` on the scenario's evidence, and then `judge`.
fn words<'a>(scratch: &'a crate::paths::tests::Scratch, scenario: &Scenario) -> [Observed<'a>; 3] {
    let (printed, derived) = std::thread::scope(|scope| {
        let printed = scope.spawn(|| observed(scratch, scenario, "pins"));
        let derived = observed(scratch, scenario, "derive");
        (printed.join().expect("the start of pins ends"), derived)
    });
    [printed, derived, observed(scratch, scenario, "judge")]
}

/// In `report`, the credited results of the suffix replay and of the joins' replay state what each trace ran under and no
/// constants of the case, the suffix replay's apart from the steps it drives: the run whose uncertified limit binds, one
/// of the other limit, and two joint traces under two bounds.
fn states_each_trace_s_bounds(report: &str, of: &str) {
    let member = |held: &json::Object, key: &str| match held.get(key) {
        Some(Value::Object(member)) => member.clone(),
        other => panic!("{of}: {key} is no object: {other:?}"),
    };
    let cases = member(&parsed(report, of), "cases");
    let joined = JOINED;
    for (case, trace, own) in [
        (
            "suffix-replay",
            "uncertifiedCap",
            r#"{"BOUND": 9, "UNCERTIFIED": 2, "driven": 9}"#,
        ),
        (
            "suffix-replay",
            "tombLost",
            r#"{"BOUND": 8, "UNCERTIFIED": 4, "driven": 6}"#,
        ),
        (joined, "witnessReuseAfterDurable", r#"{"BOUND": 25}"#),
        (joined, "witnessLostMidPass", r#"{"BOUND": 11}"#),
    ] {
        let replay = member(&cases, case);
        assert_eq!(replay.get("constants"), None, "{of}: {case}");
        let bounds = member(&replay, "trace_bounds");
        let stated = json::line_sorted(&Value::Object(member(&bounds, trace)));
        assert_eq!(stated, own, "{of}: {trace}");
    }
}

/// `credits` lays the scenario's evidence and holds each word to whole credit: `pins` prints the
/// registry's entry of every case, and `judge` and `derive` report every case's bounds at code 0.
fn credits(scenario: &Scenario, run: Option<Variables>) {
    let of = scenario.name;
    let scratch = laid(scenario);
    let [printed, derived, judged] = words(&scratch, scenario);
    assert_eq!(
        (printed.ended.code, printed.ended.err.as_str()),
        (Some(0), ""),
        "{of}"
    );
    assert_eq!(printed.ended.out, entries(None), "{of}");
    assert_eq!(printed.changed(), Vec::<&str>::new(), "{of}");

    let passed = run.map(|run| {
        let indexes: Vec<usize> = (0..shards_of(run)).collect();
        passed(&judged.before, run, &indexes)
    });
    let shards = passed.as_ref().map_or(String::new(), |passed| {
        format!("\"shards\": {}, ", passed.manifest)
    });
    let cases = cases();
    let report = format!(
        "{{\"cases\": {cases}, \"code\": 0, \"credited\": true, \"reason\": null, \
         {shards}\"verdict\": \"credited\"}}"
    );
    assert_eq!(
        (judged.ended.code, judged.ended.err.as_str()),
        (Some(0), ""),
        "{of}"
    );
    assert_eq!(judged.ended.out, format!("{report}\n"), "{of}");
    states_each_trace_s_bounds(&judged.ended.out, of);
    assert_eq!(indented(&judged.read("report.json"), of), report, "{of}");
    let mut written = vec!["evidence/receipt.json", "evidence/report.json"];
    let mut evidence = judged.evidence_files(&judged.after);
    let mut before = derived.evidence_files(&derived.before);
    let provenance = match &passed {
        Some(passed) => {
            written.splice(0..0, ["evidence/pins.txt", "evidence/quint-shards.json"]);
            assert_eq!(judged.read("pins.txt"), passed.pins(), "{of}");
            assert_eq!(judged.read("quint-shards.json"), passed.written(), "{of}");
            let manifest = hexdigest(passed.written().as_bytes());
            evidence.insert("quint-shards.json".into(), manifest.clone());
            before.insert("quint-shards.json".into(), manifest);
            before.insert("pins.txt".into(), hexdigest(passed.pins().as_bytes()));
            passed.provenance.clone()
        }
        None => vec!["- quint".to_owned()],
    };
    assert_eq!(judged.changed(), written, "{of}");
    let blocked = blocked();
    let names = runner().names(None);
    let executed = names
        .iter()
        .copied()
        .filter(|name| !blocked.contains_key(*name));
    let mut stated = Stated {
        reason: None,
        completion: "completed",
        cases,
        executed: executed.collect(),
        provenance,
        revision: scenario.revision,
        evidence,
    };
    let receipt = parsed(&indented(&judged.read("receipt.json"), of), of);
    judged.receipt_holds(of, &receipt, &scenario.environment, &stated);

    assert_eq!(
        (derived.ended.code, derived.ended.err.as_str()),
        (Some(0), ""),
        "{of}"
    );
    assert_eq!(derived.changed(), Vec::<&str>::new(), "{of}");
    let line = derived.ended.out.strip_suffix('\n').expect("one line");
    let pair = parsed(line, of);
    let Some(Value::Object(receipt)) = pair.get("receipt") else {
        panic!("{of}: the document holds no receipt");
    };
    let printed = json::line_sorted(&Value::Object(receipt.clone()));
    assert_eq!(
        line,
        format!("{{\"receipt\": {printed}, \"report\": {report}}}"),
        "{of}"
    );
    stated.evidence = before;
    derived.receipt_holds(of, receipt, &scenario.environment, &stated);
}

fn join(run: Variables) -> Lay {
    Box::new(move |scratch| {
        shards_directory(scratch);
        for index in 0..shards_of(run) {
            Run::shard(scratch, index, run).whole().write();
        }
    })
}

#[test]
fn complete_evidence_of_a_single_run_credits_every_case_under_each_word() {
    let lay: Lay = Box::new(|scratch| Run::single(scratch).whole().write());
    credits(&whole("complete_evidence_credits_every_case", lay), None);
}

#[test]
fn a_join_under_a_github_run_credits_every_case_under_each_word() {
    let scenario = whole(
        "a_join_under_a_github_run_credits_every_case",
        join(&GITHUB),
    );
    let scenario = scenario
        .under(&GITHUB)
        .under(&[("GITHUB_JOB", "quint-join")]);
    credits(&scenario, Some(&GITHUB));
}

#[test]
fn a_join_under_a_host_run_credits_every_case_under_each_word() {
    let scenario = whole("a_join_under_a_host_run_credits_every_case", join(&HOST)).under(&HOST);
    credits(&scenario, Some(&HOST));
}

/// `pins` credits a run whatever counts it states and prints the run's count, where `judge` and
/// `derive` hold the count to the registry's pin.
#[test]
fn a_count_other_than_its_pin_is_a_mismatch_of_the_judgment_and_an_entry_of_pins() {
    let case = runner().first(None, |case| case.form == Form::Tlc && !case.violation);
    let pin = json::parse(&case.pin).expect("a pin");
    let Some(Value::Integer(pinned)) = object(&pin, "a pin").get("distinct") else {
        panic!("{} pins no count", case.name);
    };
    let pinned: u64 = pinned.to_string().parse().expect("a count");
    let count = |at: u64| format!("{at} distinct states found");
    assert!(case.log.contains(&count(pinned)), "{}", case.log);
    let lay: Lay = Box::new(move |scratch| {
        let mut run = Run::single(scratch).whole();
        let states = format!("[{}, {}, 0]", pinned + 11, pinned + 1);
        let result = case.result(
            &format!("{}/evidence/quint", scratch.display()),
            &[("states", Some(&states))],
        );
        run.replace.push((case.name.clone(), result));
        let generated = |at: u64| format!("{} states generated, {}", at + 10, count(at));
        let log = case.log.replace(&generated(pinned), &generated(pinned + 1));
        run.texts.push((case.name.clone(), "quint.log".into(), log));
        run.write();
    });
    let reason = format!(
        "{}'s quint.log records {} distinct states, the registry pins {pinned}",
        case.name,
        pinned + 1
    );
    let name = "a_count_other_than_its_pin_is_a_mismatch_and_pins_prints_it";
    let scenario = refused(name, 1, reason, lay);
    let scratch = laid(&scenario);
    let [printed, derived, judged] = words(&scratch, &scenario);
    assert_eq!(
        (printed.ended.code, printed.ended.err.as_str()),
        (Some(0), "")
    );
    let before = format!("\"distinct\": {pinned}");
    assert_eq!(case.pin.matches(&before).count(), 1, "{}", case.pin);
    let pin = case
        .pin
        .replace(&before, &format!("\"distinct\": {}", pinned + 1));
    assert_eq!(printed.ended.out, entries(Some((&case.name, &pin))));
    assert_eq!(printed.changed(), Vec::<&str>::new());
    derive::refused(&derived, &scenario, &Passed::none());
    judge::refused(&judged, &scenario, &Passed::none());
}

#[test]
fn a_refused_second_shard_leaves_the_first_in_the_manifest_and_the_pins() {
    let lay: Lay = Box::new(|scratch| {
        shards_directory(scratch);
        Run::shard(scratch, 0, &GITHUB).whole().write();
        let mut second = Run::shard(scratch, 1, &GITHUB);
        (second.exit, second.head) = (Some("1\n".into()), None);
        second.write();
    });
    let name = "a_refused_second_shard_leaves_the_first_in_the_manifest";
    let reason = "the runner exited 1 before recording a case outcome";
    let scenario = refused(name, 2, reason, lay).under(&GITHUB);
    let scratch = laid(&scenario);
    let [printed, derived, judged] = words(&scratch, &scenario);
    let first = passed(&judged.before, &GITHUB, &[0]);
    pins::refused(&printed, &scenario);
    derive::refused(&derived, &scenario, &first);
    judge::refused(&judged, &scenario, &first);
}
