use std::cell::OnceCell;
use std::fs;
use std::path::{Path, PathBuf};

use super::super::checker::Run;
use super::super::credit::CheckerAnswers;
use super::super::envelope_tests::{ASAN, QEMU, READY, console, recorded_reports, top as host};
use super::super::fuzz_tests::{Lane as FuzzLane, ROWS};
use super::super::policy::{PENDING_JOBS, selected_jobs};
use super::super::quint_cases::Runner;
use super::super::quint_declaration::QuintDeclaration;
use super::super::receipt::build_receipt;
use super::super::rejudge::{Expectation, LaneJudges, recredit};
use super::*;
use crate::selector;

const REVISION: &str = "0123456789abcdef0123456789abcdef01234567";
const OTHER: &str = "89abcdef0123456789abcdef0123456789abcdef";

const OUTSIDE: [&str; 6] = [
    "comment-policy",
    "lane-script",
    "rust-format",
    "preflight",
    "quint",
    "barriers",
];

const TESTS: [&str; 6] = [
    "long-run",
    "campaigns",
    "search",
    "search-nightly",
    "isa-x86-64",
    "isa-aarch64",
];
const FUZZED: [&str; 2] = ["fuzz", "fuzz-smoke"];
const CHECKED: [(&str, Option<&str>); 7] = [
    ("rc11", None),
    ("verus", None),
    ("genmc", Some("pr")),
    ("kani", Some("pr")),
    ("tlc", Some("pr")),
    ("tag-compare-x86-64", None),
    ("tag-compare-aarch64", None),
];

const HEADER: &str =
    "     Running unittests src/lib.rs (target/debug/deps/kestrike-0123456789abcdef)\n";
const SCRIPT: &str = "CONTRACT_CASE=a::one\nLIBRARY_PEAK_MIB=64\nLIBRARY_TREE_PEAK_MIB=64\nUNIT_TEST_PROCESSES=('kestrike-[0-9a-f]+')\nMOUNT_CASE=(\n  a::one\n)\nLAB_CASES=(\n  a::one\n)\n";
const PINS: &str = "- rustc 1.99.0\n";

fn parsed(text: &str) -> Value {
    json::parse(text).expect("the case's JSON")
}

fn listed(tests: &[&str]) -> String {
    let lines: String = tests.iter().map(|test| format!("{test}: test\n")).collect();
    let plural = if tests.len() == 1 { "" } else { "s" };
    format!(
        "{HEADER}{lines}\n{} test{plural}, 0 benchmarks\n",
        tests.len()
    )
}

fn suite(lines: &str, ignored: usize, filtered: usize) -> String {
    let count = ignored + 1;
    let plural = if count == 1 { "" } else { "s" };
    format!(
        "\nrunning {count} test{plural}\n{lines}\ntest result: ok. 1 passed; 0 failed; {ignored} ignored; 0 measured; {filtered} filtered out; finished in 0.01s\n"
    )
}

fn inventory() -> String {
    let lane = |job: &str| {
        format!(
            r#""{job}": {{"crate": "kestrike", "target": "kestrike", "ignored": false, "tier": "pr", "rows": [{{"id": "{job}-row", "kind": "campaign", "tests": ["a::one"], "witnesses": ["^cycles 1$"]}}]}}"#
        )
    };
    let fuzz = |job: &str| {
        let rows = ROWS.replace("fuzz-", &format!("{job}-"));
        format!(r#""{job}": {{"tier": "pr", "rows": {rows}}}"#)
    };
    let qualified = [TESTS.map(lane).join(", "), FUZZED.map(fuzz).join(", ")].join(", ");
    let baseline = "1".repeat(40);
    format!(
        r#"{{"baseline": "{baseline}",
        "loom": {{"model": {{"target": "kestrike", "tests": ["a::one"]}}}},
        "miri": {{"crate": "kestrike", "target": "kestrike", "tests": ["a::one"],
                  "controls": [{{"test": "a::negative_control", "diagnostic": "Undefined Behavior"}}]}},
        "miri_sweep": {{"seeds": 2, "tests": ["a::one"]}},
        "ordinary": {{"kestrike": {{"targets": ["kestrike"],
            "required": {{"kestrike": {{"modules": ["a"], "tests": ["a::one"]}}}}}}}},
        "qemu": {{"crate": "kestrike", "target": "kestrike", "tests": ["bind::guest"],
                  "namespace_cases": [{{"id": "ns::one", "deadline_seconds": 30}}],
                  "member_drain_seconds": 10}},
        "asan": {{"targets": ["kestrike"],
                  "required": {{"kestrike": {{"modules": ["a"], "tests": ["a::one"]}}}}}},
        "qualified": {{{qualified}}}}}"#
    )
}

fn module(job: &str) -> Option<&'static str> {
    let checked = CHECKED.iter().find(|(named, _)| *named == job);
    checked.map_or((job == "loom").then_some("model"), |(_, module)| *module)
}

fn catalog(jobs: &[&str]) -> String {
    let records = jobs.iter().map(|job| {
        let tests = match *job {
            "qemu" => r#"["bind::guest"]"#,
            job if FUZZED.contains(&job) => "[]",
            _ => r#"["a::one"]"#,
        };
        let module = module(job).map_or("null".to_owned(), |module| format!("\"{module}\""));
        format!(r#"{{"id": "{job}", "job": "{job}", "module": {module}, "tests": {tests}, "controls": []}}"#)
    });
    let records: Vec<String> = records.collect();
    format!(r#"{{"records": [{}]}}"#, records.join(", "))
}

struct Checked;

impl CheckerAnswers for Checked {
    fn declaration(&mut self, _: &str) -> Result<Value, Fault> {
        Ok(parsed(r#"{"profiles": {"pr": ["c1"]}}"#))
    }

    fn profile_cases(&mut self, _: &str, _: &Value, _: &Text) -> Result<Vec<Value>, Fault> {
        Ok(vec![Value::String("c1".into())])
    }
}

struct Judges<'a> {
    checkout: Rejudges<'a>,
    raw: &'a Value,
    derived: Value,
}

impl Judges<'_> {
    fn checked(&self, job: &str) -> bool {
        CHECKED.iter().any(|(checker, _)| *checker == job)
    }
}

impl LaneJudges for Judges<'_> {
    fn malformed_records(&self) -> Result<Vec<Refused>, Fault> {
        Ok(Vec::new())
    }

    fn derive(
        &self,
        _: &Checker,
        _: Option<&Text>,
        _: &Path,
        _: &Text,
        _: &Run,
    ) -> Result<(Value, bool), Crash> {
        Ok((self.derived.clone(), true))
    }

    fn credit(
        &self,
        receipt: &Value,
        job: &Text,
        module: Option<&Text>,
        revision: &Text,
        evidence: &Path,
    ) -> Result<Vec<Refused>, Fault> {
        if !self.checked(job.to_str().unwrap()) {
            return self
                .checkout
                .credit(receipt, job, module, revision, evidence);
        }
        let checkout = self.checkout.checkout()?;
        let lane = Lane {
            job,
            module,
            revision,
            evidence,
            top: checkout.top,
            committed: &COMMITTED.map(Text::from),
            evidence_files: &lane_evidence(self.raw, job, &[])?,
            cfg: None,
            qualified: &checkout.qualified,
            fuzz: &checkout.fuzz,
            workspace: None,
        };
        let (catalog, inventory) = (&checkout.catalog, &checkout.inventory);
        credit(catalog, receipt, &lane, inventory, &mut Checked).map(|(_, refusals)| refusals)
    }
}

fn planted(top: &Path, job: &str) -> PathBuf {
    let evidence = top.join(format!("evidence-{job}"));
    let write = |name: &str, text: &str| fs::write(evidence.join(name), text).expect(name);
    fs::create_dir(&evidence).expect("the lane's evidence");
    if FUZZED.contains(&job) {
        for entry in fs::read_dir(&FuzzLane::honest().0.0).expect("the fuzz lane's logs") {
            let entry = entry.expect("a log");
            fs::copy(entry.path(), evidence.join(entry.file_name())).expect("the log is copied");
        }
    }
    let member = |receipt: &str, name: &str| {
        let Value::Object(receipt) = parsed(receipt) else {
            panic!("the receipt is an object");
        };
        json::line(receipt.get(name).expect(name))
    };
    let whole = "test a::one ... ok\ntest bind::guest ... ignored\n";
    let one = "test a::one ... ok\n";
    let seeds = (0..2).map(|seed| format!("Trying seed: {seed}\n{}", suite(one, 0, 0)));
    let (guest, run) = match job {
        "workspace" | "asan" => (true, format!("{HEADER}{}", suite(whole, 1, 0))),
        "qemu" => {
            let summary = suite("", 0, 1);
            let summary = summary.split_once("\n\n").expect("a summary").1;
            (true, console(READY, &recorded_reports(), summary, &["0"]))
        }
        "loom" | "miri" => (false, format!("{HEADER}{}", suite(one, 0, 0))),
        "sweep" => (false, format!("{HEADER}{}", seeds.collect::<String>())),
        _ => (
            true,
            format!("{HEADER}{}", suite("test a::one ... cycles 1\nok\n", 0, 1)),
        ),
    };
    let (tests, ignored): (&[&str], &[&str]) = match guest {
        true => (&["a::one", "bind::guest"], &["bind::guest"]),
        false => (&["a::one"], &[]),
    };
    write("commit.txt", &format!("{REVISION}\n"));
    write("pins.txt", PINS);
    write("exit.txt", "0\n");
    if !FUZZED.contains(&job) {
        write("list.txt", &listed(tests));
        write("ignored.txt", &listed(ignored));
        write("run.txt", &run);
    }
    match job {
        "workspace" => {
            write("contract.txt", one);
            write("unheld.txt", one);
            write(
                "lab-test.txt",
                "test a::one ... ok\nlab commands ended: every command returned 0\n",
            );
            let peak = "kestrike-0123456789abcdef\texit 0\t32768\t32768\n";
            write("peak-rss.txt", peak);
        }
        "loom" => write("loom-env.txt", ""),
        "miri" => {
            write("controls.txt", "a::negative_control\t1\tfound\n");
            let log = "running 1 test\ntest a::negative_control ... error: Undefined Behavior: x\nerror: test failed, to rerun pass `--lib`\n";
            write("control-1.txt", log);
        }
        "asan" => write("qualified.json", &member(ASAN, "qualified")),
        "qemu" => {
            write("qualified.json", &member(QEMU, "qualified"));
            write("guest.json", &member(QEMU, "guest"));
        }
        job if job.starts_with("tag-compare-") => write("end.txt", "0\n"),
        _ => {}
    }
    evidence
}

fn receipt(judges: &Judges<'_>, top: &Path, job: &str, evidence: &Path) -> Value {
    let (job_text, revision) = (Text::from(job), Text::from(REVISION));
    let module = module(job).map(Text::from);
    let Value::Object(ci) =
        parsed(r#"{"GITHUB_RUN_ID": "7", "GITHUB_RUN_ATTEMPT": "1", "GITHUB_JOB": null}"#)
    else {
        panic!("the run is an object");
    };
    if !judges.checked(job) {
        let words = super::super::receipt::selection_args(judges.raw, &job_text, module.as_ref());
        if let Some(words) = words.expect("the lane's words") {
            let mut args = vec![OsString::from("run")];
            args.extend(words.iter().map(|word| word.to_os().expect("a word")));
            for (option, name) in [("list", "list"), ("ignored", "ignored"), ("output", "run")] {
                args.push(format!("--{option}").into());
                args.push(evidence.join(format!("{name}.txt")).into());
            }
            args.extend(["--exit", "0"].map(OsString::from));
            let mut report = Vec::new();
            let code = selector::serve(top, &args, &mut report, &mut Vec::new());
            assert_eq!(code, 0, "{job}: {}", String::from_utf8_lossy(&report));
            fs::write(evidence.join("report.json"), report).expect("the lane's report");
        }
        let lane = LaneRun {
            top,
            inventory: judges.raw,
            job: &job_text,
            module: module.as_ref(),
            revision: &revision,
            ci: &ci,
        };
        return build_receipt(&lane, evidence).expect("the lane's receipt");
    }
    let mut inputs = Object::new();
    let files = lane_evidence(judges.raw, &job_text, &[]).expect("the lane's files");
    for name in files.iter().map(|name| name.to_str().unwrap()) {
        let path = evidence.join(name);
        if !path.exists() {
            fs::create_dir_all(path.parent().unwrap()).expect("the file's directory");
            fs::write(&path, "{}\n").expect("the judge's file");
        }
        let digest = python::hexdigest(&fs::read(&path).expect(name));
        inputs.insert(name, Value::String(digest.into()));
    }
    for name in COMMITTED {
        let digest = python::hexdigest(&fs::read(top.join(name)).expect(name));
        inputs.insert(name, Value::String(digest.into()));
    }
    let Value::Object(mut receipt) = parsed(
        r#"{"completion": "completed", "selection": {"credited": true}, "executions": 1,
            "tool": {"provenance": ["- rustc 1.99.0"]}, "executed": ["a::one"], "failed": []}"#,
    ) else {
        panic!("the receipt is an object");
    };
    receipt.insert("job", Value::String(job_text));
    receipt.insert("module", module.map_or(Value::Null, Value::String));
    receipt.insert("revision", Value::String(revision));
    receipt.insert("inputs", Value::Object(inputs));
    receipt.insert("ci", Value::Object(ci));
    Value::Object(receipt)
}

#[test]
fn a_passing_run_of_each_creditable_lane_is_refused_without_its_commit_or_beside_another() {
    let selected = selected_jobs(true).chain(PENDING_JOBS.iter().map(|(job, _)| *job));
    let jobs: Vec<&str> = selected.filter(|job| !OUTSIDE.contains(job)).collect();
    assert_eq!(jobs.len(), 21, "{jobs:?}");
    let scratch = host("credit-each-lane");
    let top = &scratch.0;
    for (name, text) in [
        (COMMITTED[0], inventory()),
        (
            COMMITTED[1],
            format!(
                r#"{{"baseline": "{}", "rows": [{{"cfg": "ordinary", "target": "kestrike", "id": "bind::guest", "class": "guest-privileged", "cause": "the guest's controller"}}]}}"#,
                "1".repeat(40)
            ),
        ),
        (COMMITTED[2], catalog(&jobs)),
        (LANE_SCRIPT, SCRIPT.to_owned()),
        (
            "crates/kestrike/Cargo.toml",
            "[package]\nname = \"kestrike\"\nversion = \"0.0.0\"\n".to_owned(),
        ),
    ] {
        let path = top.join(name);
        fs::create_dir_all(path.parent().unwrap()).expect("the directory");
        fs::write(path, text).expect(name);
    }
    let raw = parsed(&inventory());
    let [run, attempt, revision] = ["7", "1", REVISION].map(Text::from);
    let expected = Expectation {
        top,
        inventory: &raw,
        revision: &revision,
        run: &run,
        attempt: &attempt,
    };
    let texts = |names: &[&str]| -> Vec<Text> { names.iter().map(|name| (*name).into()).collect() };
    let mut judges = Judges {
        checkout: Rejudges {
            top,
            checkout: OnceCell::from(Ok(Checkout {
                top,
                quint: Runner::new(Starts::own(top)),
                declaration: QuintDeclaration::new(top),
                catalog: parsed(&catalog(&jobs)),
                committed: raw.clone(),
                inventory: raw.clone(),
                fuzz: texts(&FUZZED),
                qualified: texts(&TESTS),
            })),
            starts: Starts::own(top),
        },
        raw: &raw,
        derived: Value::Null,
    };
    for job in jobs {
        let evidence = planted(top, job);
        let saved = receipt(&judges, top, job, &evidence);
        judges.derived = saved.clone();
        let Value::Object(held) = &saved else {
            panic!("{job}: the receipt is an object");
        };
        let named = module(job).map(Text::from);
        let judged = |shows: &str| {
            let job_text = Text::from(job);
            let read = judges.credit(&saved, &job_text, named.as_ref(), &revision, &evidence);
            let again = recredit(&judges, &expected, held, &evidence);
            [read, again].map(|refusals| {
                let refusals = refusals.unwrap_or_else(|fault| panic!("{job}, {shows}: {fault}"));
                let said = |refused: &Refused| {
                    format!("{}: {}", refused.code, json::line(&refused.reason))
                };
                refusals.iter().map(said).collect::<Vec<String>>()
            })
        };
        assert_eq!(judged("whole"), [Vec::<String>::new(), Vec::new()], "{job}");
        let record = evidence.join("commit.txt");
        fs::remove_file(&record).expect("the record leaves");
        for refusals in judged("no record") {
            assert!(
                refusals.iter().any(|refused| {
                    refused.starts_with("unbound-revision: ")
                        && refused.contains("holds no commit.txt")
                }),
                "{job}: {refusals:?}"
            );
        }
        fs::write(&record, format!("{OTHER}\n")).expect("another commit");
        for refusals in judged("another commit") {
            assert!(
                !refusals.is_empty() && refusals.iter().any(|refused| refused.contains(OTHER)),
                "{job}: {refusals:?}"
            );
        }
    }
}
