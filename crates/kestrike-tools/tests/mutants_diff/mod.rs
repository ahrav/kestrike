//! The cases of the `mutants-diff` tool. Each process case starts the built binary against the stand-ins
//! of [`standins`] over a fixture repository; four cases call the tool's functions, two of them in a
//! process of their own.
#![cfg(target_os = "linux")]

mod default_base;
mod fixture;
mod functions;
mod inputs;
mod signals;
mod standins;

use std::ffi::OsStr;
use std::fs;

use kestrike_tools::json::Value;
use kestrike_tools::text::Text;

use fixture::{Fixture, Plan, SOURCE, lib_rs, listed, registered, t, two_mutants};

use crate::restart::shell_word;
use crate::scratch_support::{FILE_SIZE, MARK, delegating};

fn integer(value: &Value) -> String {
    match value {
        Value::Integer(integer) => integer.to_string(),
        other => panic!("{other:?} is an integer"),
    }
}

fn string(value: &Value) -> String {
    match value {
        Value::String(text) => text.to_string(),
        other => panic!("{other:?} is a string"),
    }
}

fn get<'a>(report: &'a kestrike_tools::json::Object, key: &str) -> &'a Value {
    report
        .get(key)
        .unwrap_or_else(|| panic!("the report holds {key}"))
}

fn outcomes_of(report: &kestrike_tools::json::Object) -> Vec<String> {
    let Value::Array(mutants) = get(report, "mutants") else {
        panic!("mutants is an array");
    };
    mutants
        .iter()
        .map(|mutant| match mutant {
            Value::Object(mutant) => string(get(mutant, "outcome")),
            other => panic!("{other:?} is a mutant"),
        })
        .collect()
}

/// `counts` reads `counts` in the order listed, caught, missed, timeout, unviable, not-run.
fn counts(report: &kestrike_tools::json::Object) -> [String; 6] {
    let Value::Object(counts) = get(report, "counts") else {
        panic!("counts is an object");
    };
    [
        "listed", "caught", "missed", "timeout", "unviable", "not-run",
    ]
    .map(|kind| integer(get(counts, kind)))
}

fn reason(report: &kestrike_tools::json::Object) -> Option<String> {
    match get(report, "reason") {
        Value::Null => None,
        value => Some(string(value)),
    }
}

fn complete(report: &kestrike_tools::json::Object) -> bool {
    get(report, "complete") == &Value::Bool(true)
}

fn strings(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) => items.iter().map(string).collect(),
        other => panic!("{other:?} is an array"),
    }
}

fn one_mutant(name: &str) -> Vec<(Text, Text)> {
    listed(&lib_rs(), &[format!("{SOURCE}/lib.rs:{name}")])
}

fn short(id: &str) -> &str {
    &id[..12]
}

fn help_command() -> std::process::Command {
    let mut command = std::process::Command::new(fixture::BINARY);
    command
        .arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .args(["mutants-diff", "--help"])
        .stdin(std::process::Stdio::null());
    command
}

#[test]
fn a_complete_run_with_missed_mutants_exits_0_and_prints_each_missed() {
    let fx = Fixture::new("complete");
    let mut mutants = two_mutants();
    mutants.extend(listed(
        &format!("{SOURCE}/other.rs"),
        &[format!(
            "{SOURCE}/other.rs:1:1: replace three -> u32 with 0"
        )],
    ));
    let outcomes = [
        (mutants[0].1.clone(), "MissedMutant"),
        (mutants[1].1.clone(), "MissedMutant"),
        (mutants[2].1.clone(), "CaughtMutant"),
    ];
    fx.plan(&Plan {
        exit: 2,
        stray: true,
        ..Plan::new(&mutants, &outcomes)
    });
    let before = fx.snapshot();
    let out = fx.start().run();
    assert_eq!(out.code, 0, "{}", out.all());
    let line = format!(
        "mutants: {} against {} on aarch64: 3 listed, 1 caught, 2 missed, 0 timeout, 0 unviable; complete",
        short(&fx.head),
        short(&fx.base)
    );
    assert_eq!(
        out.lines(),
        [
            line,
            format!("missed: {}", mutants[0].1),
            format!("missed: {}", mutants[1].1)
        ]
    );
    let report = fx.report(Some(&out));
    assert!(complete(&report));
    assert_eq!(
        strings(get(&report, "flagged")),
        [lib_rs()],
        "the file with a caught mutant is not flagged"
    );
    assert_eq!(integer(get(&report, "tool_exit")), "2");
    let Value::Array(entries) = get(&report, "mutants") else {
        panic!("mutants is an array")
    };
    let Value::Object(first) = &entries[0] else {
        panic!("a mutant is an object")
    };
    assert_eq!(
        kestrike_tools::json::text(get(first, "phase_seconds")),
        r#"{"build":1.25,"test":0.5}"#
    );
    let listings: Vec<_> = fs::read_dir(&fx.artifacts)
        .expect("the artifacts directory holds the run")
        .map(|entry| entry.expect("an entry").path().join("list.json"))
        .filter(|path| path.is_file())
        .collect();
    let [listing] = listings.as_slice() else {
        panic!("one list.json: {listings:?}")
    };
    let Value::Array(rows) =
        kestrike_tools::json::parse(&fs::read_to_string(listing).expect("UTF-8")).expect("JSON")
    else {
        panic!("the listing is an array")
    };
    let kept: Vec<(String, String)> = rows
        .iter()
        .map(|row| match row {
            Value::Object(row) => (string(get(row, "name")), string(get(row, "diff"))),
            other => panic!("{other:?}"),
        })
        .collect();
    let expected: Vec<(String, String)> = mutants
        .iter()
        .map(|(_, name)| (name.to_string(), format!("--- {name}")))
        .collect();
    assert_eq!(kept, expected, "list.json keeps each mutant's diff");
    let run_dir = listing.parent().expect("a run directory");
    let name = run_dir
        .file_name()
        .and_then(|name| name.to_str())
        .expect("a UTF-8 name");
    let (stamp, letters) = name.split_at(name.len() - 8);
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    assert!(
        stamp.len() == 17 && digits(&stamp[..8]) && &stamp[8..9] == "T" && digits(&stamp[9..15]),
        "{name}"
    );
    assert_eq!(&stamp[15..], "Z-", "{name}");
    let letter = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_';
    assert!(letters.bytes().all(letter), "{name}");
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(run_dir)
        .expect("the run directory exists")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o700, "the run directory is private");
    assert_eq!(fx.snapshot(), before);
    fx.assert_gone("grandchild.pid");
}

#[test]
fn a_listed_mutant_without_an_outcome_makes_the_run_incomplete() {
    let fx = Fixture::new("unjudged");
    let mutants = two_mutants();
    fx.plan(&Plan::new(
        &mutants,
        &[(mutants[0].1.clone(), "CaughtMutant")],
    ));
    let out = fx.start().run();
    assert_eq!(out.code, 1, "{}", out.all());
    assert!(
        out.lines()[0].ends_with("1 caught, 0 missed, 0 timeout, 0 unviable; incomplete"),
        "{}",
        out.all()
    );
    let report = fx.report(Some(&out));
    assert!(!complete(&report));
    assert_eq!(
        reason(&report).as_deref(),
        Some("1 listed mutants have no outcome and 0 judged mutants were not listed")
    );
    assert_eq!(outcomes_of(&report), ["caught", "not-run"]);
    assert_eq!(counts(&report)[5], "1");
}

#[test]
fn a_failed_baseline_credits_no_kill() {
    let fx = Fixture::new("baseline");
    let mutants = one_mutant("2:1: replace two -> u32 with 0");
    let plan = Plan::new(&mutants, &[(mutants[0].1.clone(), "CaughtMutant")]);
    fx.plan(&Plan {
        baseline: Some("Failure"),
        exit: 4,
        ..plan
    });
    let out = fx.start().run();
    assert_eq!(out.code, 1, "{}", out.all());
    let report = fx.report(Some(&out));
    assert_eq!(string(get(&report, "baseline")), "failed");
    assert!(!complete(&report));
    assert_eq!(reason(&report).as_deref(), Some("the baseline failed"));
    assert_eq!(
        counts(&report),
        ["1", "0", "0", "0", "0", "1"].map(str::to_owned)
    );
    assert!(
        out.stdout.contains("reason: the baseline failed"),
        "{}",
        out.all()
    );
}

fn phase(duration: Value) -> Value {
    let mut phase = kestrike_tools::json::Object::new();
    phase.insert("phase", Value::String(t("Test")));
    phase.insert("duration", duration);
    Value::Array(vec![Value::Object(phase)])
}

fn record(scenario: Value, summary: &str, duration: Value) -> Value {
    let mut record = kestrike_tools::json::Object::new();
    record.insert("scenario", scenario);
    record.insert("summary", Value::String(t(summary)));
    record.insert("phase_results", phase(duration));
    Value::Object(record)
}

fn baseline(summary: &str, duration: Value) -> Value {
    record(Value::String(t("Baseline")), summary, duration)
}

fn mutant(name: &str, summary: &str, duration: Value) -> Value {
    let mut inner = kestrike_tools::json::Object::new();
    inner.insert("name", Value::String(t(name)));
    inner.insert("file", Value::String(Text::from(lib_rs())));
    let mut scenario = kestrike_tools::json::Object::new();
    scenario.insert("Mutant", Value::Object(inner));
    record(Value::Object(scenario), summary, duration)
}

fn outcome_file(records: Vec<Value>) -> String {
    let mut file = kestrike_tools::json::Object::new();
    file.insert("outcomes", Value::Array(records));
    kestrike_tools::json::text(&Value::Object(file))
}

fn half() -> Value {
    Value::Float(0.5)
}

/// A mutant record whose summary is `null` earns no verdict and leaves the file readable, so an unlisted
/// mutant with a null summary beside a listed one the tool caught gives a complete run with that one
/// caught. A boolean or a number as a summary reads the same way; an array or an object makes the file
/// unreadable.
#[test]
fn an_unlisted_mutant_with_a_null_summary_leaves_the_run_complete() {
    let fx = Fixture::new("null-summary");
    let a = format!("{SOURCE}/lib.rs:2:1: replace two -> u32 with 0");
    let mut unlisted = match mutant("b", "CaughtMutant", half()) {
        Value::Object(object) => object,
        other => panic!("{other:?}"),
    };
    unlisted.insert("summary", Value::Null);
    fx.plan(&Plan {
        raw_outcomes: Some(outcome_file(vec![
            baseline("Success", half()),
            mutant(&a, "CaughtMutant", half()),
            Value::Object(unlisted),
        ])),
        ..Plan::new(&listed(&lib_rs(), std::slice::from_ref(&a)), &[])
    });
    let out = fx.start().run();
    assert_eq!(out.code, 0, "{}", out.all());
    let report = fx.report(Some(&out));
    assert!(complete(&report), "{:?}", reason(&report));
    assert_eq!(outcomes_of(&report), ["caught"]);
    assert_eq!(counts(&report)[..2], ["1", "1"]);
}

#[test]
fn a_malformed_listing_or_outcome_file_makes_the_run_incomplete() {
    let fx = Fixture::new("malformed");
    let names: Vec<String> = (0..2)
        .map(|n| format!("{SOURCE}/lib.rs:2:1: replace two -> u32 with {n}"))
        .collect();
    let mutants = listed(&lib_rs(), &names);
    let (a, b) = (names[0].as_str(), names[1].as_str());
    let unreadable = "the tool wrote no readable outcome file";
    let failed = "the baseline failed";
    let absent = "the outcome file holds no baseline";
    let listing = "the listing does not parse: expected an array of mutants";
    let ok = || baseline("Success", half());
    let caught = || {
        vec![
            mutant(a, "CaughtMutant", half()),
            mutant(b, "CaughtMutant", half()),
        ]
    };
    let with = |mut head: Vec<Value>, tail: Vec<Value>| {
        head.extend(tail);
        head
    };
    let huge = kestrike_tools::json::Integer::from_digits(false, &format!("1{}", "0".repeat(400)))
        .expect("digits");
    let mut empty_phases = match mutant(a, "CaughtMutant", half()) {
        Value::Object(object) => object,
        other => panic!("{other:?}"),
    };
    empty_phases.insert(
        "phase_results",
        Value::Object(kestrike_tools::json::Object::new()),
    );
    let listing_of = |rows: &str| Plan {
        raw_listing: Some(rows.as_bytes().to_vec()),
        ..Plan::new(&mutants, &[])
    };
    let outcomes_of_file = |records: Vec<Value>, exit: i32| Plan {
        raw_outcomes: Some(outcome_file(records)),
        exit,
        ..Plan::new(&mutants, &[])
    };
    #[rustfmt::skip]
    let rows: Vec<(&str, Plan, &str)> = vec![
        ("{}", listing_of("{}"), listing),
        ("a name that is no string", listing_of(r#"[{"name": ["x"], "file": "f"}]"#), listing),
        ("a repeated name", listing_of(&format!(r#"[{{"name": "{a}", "file": "f"}}, {{"name": "{a}", "file": "f"}}]"#)),
         "the listing does not parse: a mutant name repeats"),
        ("200,000 open brackets", Plan { raw_outcomes: Some("[".repeat(200_000)), ..Plan::new(&mutants, &[]) }, unreadable),
        ("a repeated mutant", outcomes_of_file(vec![ok(), mutant(a, "CaughtMutant", half()), mutant(a, "MissedMutant", half()), mutant(b, "CaughtMutant", half())], 0), unreadable),
        ("an unjudged mutant repeated later", outcomes_of_file(with(vec![ok(), mutant(a, "Failure", half())], caught()), 0), unreadable),
        ("a judged mutant repeated unjudged", outcomes_of_file(with(with(vec![ok()], caught()), vec![mutant(a, "Failure", half())]), 0), unreadable),
        ("a failed baseline repeated", outcomes_of_file(with(vec![baseline("Failure", half()), ok()], caught()), 0), unreadable),
        ("a passed baseline repeated", outcomes_of_file(with(vec![ok(), baseline("Failure", half())], caught()), 0), unreadable),
        ("a NaN phase time", outcomes_of_file(vec![ok(), mutant(a, "CaughtMutant", Value::Float(f64::NAN)), mutant(b, "CaughtMutant", half())], 0), unreadable),
        ("a negative phase time", outcomes_of_file(vec![ok(), mutant(a, "CaughtMutant", Value::Integer(kestrike_tools::json::Integer::from_digits(true, "1").expect("-1"))), mutant(b, "CaughtMutant", half())], 0), unreadable),
        ("a phase time of 10 ** 400", outcomes_of_file(vec![ok(), mutant(a, "CaughtMutant", Value::Integer(huge)), mutant(b, "CaughtMutant", half())], 0), unreadable),
        ("a NaN baseline time", outcomes_of_file(with(vec![baseline("Success", Value::Float(f64::NAN))], caught()), 0), unreadable),
        ("phase results that are an object", outcomes_of_file(vec![ok(), Value::Object(empty_phases), mutant(b, "CaughtMutant", half())], 0), unreadable),
        ("no baseline", outcomes_of_file(caught(), 0), absent),
        ("an unlisted mutant", outcomes_of_file(with(with(vec![ok()], caught()), vec![mutant("unlisted", "CaughtMutant", half())]), 0),
         "0 listed mutants have no outcome and 1 judged mutants were not listed"),
        ("one listed and one unlisted", outcomes_of_file(vec![ok(), mutant(a, "CaughtMutant", half()), mutant("unlisted", "CaughtMutant", half())], 0),
         "1 listed mutants have no outcome and 1 judged mutants were not listed"),
        ("an unjudged summary", outcomes_of_file(vec![ok(), mutant(a, "CaughtMutant", half()), mutant(b, "Failure", half())], 0),
         "1 listed mutants have no outcome and 0 judged mutants were not listed"),
        ("a failed baseline", outcomes_of_file(with(vec![baseline("Failure", half())], caught()), 0), failed),
        ("a tool exit of 4", outcomes_of_file(with(vec![ok()], caught()), 4), failed),
        ("a tool exit of 4 with one judged", outcomes_of_file(vec![ok(), mutant(a, "CaughtMutant", half())], 4), failed),
    ];
    assert_eq!(rows.len(), 21);
    for (label, plan, expected) in rows {
        fx.clear();
        let from_listing = plan.raw_listing.is_some();
        fx.plan(&plan);
        let out = fx.start().run();
        assert_eq!(out.code, 1, "{label}: {}", out.all());
        assert!(!out.stderr.contains("panicked"), "{label}: {}", out.all());
        let report = fx.report(Some(&out));
        assert!(!complete(&report), "{label}");
        let found = reason(&report).unwrap_or_default();
        assert!(found.starts_with(expected), "{label}: {found}");
        if [unreadable, failed, absent].contains(&expected) {
            assert_eq!(counts(&report)[1], "0", "{label}");
        }
        if from_listing {
            assert!(fx.builds().is_empty(), "{label}");
            assert_eq!(counts(&report)[0], "0", "{label}");
        }
        if [failed, absent].contains(&expected) {
            assert!(
                outcomes_of(&report)
                    .iter()
                    .all(|outcome| outcome == "not-run"),
                "{label}"
            );
        }
    }
}

#[test]
fn timeout_and_unviable_are_counted_apart_and_the_tool_totals_are_recomputed() {
    let fx = Fixture::new("counts");
    let names: Vec<String> = (0..4)
        .map(|n| format!("{SOURCE}/lib.rs:{n}:1: replace two -> u32 with {n}"))
        .collect();
    let mutants = listed(&lib_rs(), &names);
    let summaries = ["Timeout", "Unviable", "CaughtMutant", "MissedMutant"];
    let outcomes: Vec<(Text, &str)> = mutants
        .iter()
        .zip(summaries)
        .map(|((_, name), s)| (name.clone(), s))
        .collect();
    let totals = vec![
        ("total_mutants", 9),
        ("caught", 4),
        ("missed", 0),
        ("timeout", 0),
        ("unviable", 0),
    ];
    fx.plan(&Plan {
        totals,
        exit: 3,
        ..Plan::new(&mutants, &outcomes)
    });
    let out = fx.start().run();
    assert_eq!(out.code, 0, "{}", out.all());
    assert!(
        out.stdout
            .contains(": 4 listed, 1 caught, 1 missed, 1 timeout, 1 unviable; complete"),
        "{}",
        out.all()
    );
    let report = fx.report(Some(&out));
    assert_eq!(
        counts(&report),
        ["4", "1", "1", "1", "1", "0"].map(str::to_owned)
    );
    assert!(
        strings(get(&report, "flagged")).is_empty(),
        "a file whose viable mutants include a timeout is not flagged"
    );
}

#[test]
fn a_file_whose_viable_mutants_were_all_missed_is_flagged() {
    let fx = Fixture::new("flagged");
    let (missed, unviable) = (
        format!("{SOURCE}/gated.rs"),
        format!("{SOURCE}/unviable.rs"),
    );
    let (caught, timeout) = (
        format!("{SOURCE}/caught.rs"),
        format!("{SOURCE}/timeout.rs"),
    );
    let plan = [
        (format!("{missed}:1:1: a"), "MissedMutant"),
        (format!("{missed}:2:1: b"), "Unviable"),
        (format!("{unviable}:1:1: c"), "Unviable"),
        (format!("{caught}:1:1: d"), "CaughtMutant"),
        (format!("{caught}:2:1: e"), "MissedMutant"),
        (format!("{timeout}:1:1: f"), "Timeout"),
        (format!("{timeout}:2:1: g"), "MissedMutant"),
    ];
    let mutants: Vec<(Text, Text)> = plan
        .iter()
        .map(|(name, _)| (t(name.split(':').next().expect("a file")), t(name)))
        .collect();
    let outcomes: Vec<(Text, &str)> = plan
        .iter()
        .map(|(name, summary)| (t(name), *summary))
        .collect();
    fx.plan(&Plan {
        exit: 3,
        ..Plan::new(&mutants, &outcomes)
    });
    let out = fx.start().run();
    assert_eq!(out.code, 0, "{}", out.all());
    assert_eq!(
        strings(get(&fx.report(Some(&out)), "flagged")),
        [missed],
        "a caught or timed-out mutant beside a missed one keeps its file unflagged"
    );
}

#[test]
fn an_empty_diff_and_an_excluded_only_diff_list_nothing_and_build_nothing() {
    let fx = Fixture::new("empty");
    fx.write("README.md", "changed\n");
    let docs = fx.commit("docs");
    fx.write(&format!("{SOURCE}/bind/host.rs"), "pub fn host() {}\n");
    let excluded = fx.commit("excluded");
    fx.plan(&Plan::default());
    let none = format!("mutants: the range changes no file under {SOURCE}\n");
    let one = format!(
        "mutants: the range changes 1 file under {SOURCE} and the listing holds no mutant; \
         .cargo/mutants.toml names the files and the mutants a run leaves out\n"
    );
    for (base, head, listings, files, said) in [
        (&fx.head, &docs, 0, "0", &none),
        (&docs, &docs, 0, "0", &none),
        (&docs, &excluded, 1, "1", &one),
    ] {
        for stale in fx.reports() {
            fs::remove_file(stale).expect("a stale report is removed");
        }
        let out = fx.start().base(base).head(head).run();
        assert_eq!(
            (out.code, out.stdout.as_str()),
            (0, "mutants: 0 listed\n"),
            "{}",
            out.all()
        );
        let report = fx.report(Some(&out));
        assert!(complete(&report));
        assert!(outcomes_of(&report).is_empty());
        assert_eq!(counts(&report)[0], "0");
        assert_eq!(integer(get(&report, "diff_files")), files, "{}", out.all());
        let lines: Vec<&str> = out.stderr.split_inclusive('\n').collect();
        assert_eq!(lines.len(), 2, "{}", out.all());
        assert!(lines[0].starts_with("report: "), "{}", out.all());
        assert_eq!(lines[1], said.as_str(), "{}", out.all());
        assert_eq!(fx.listings().len(), listings);
    }
    assert!(fx.builds().is_empty());
}

#[test]
fn a_run_with_mutants_records_the_count_of_its_files_and_prints_its_lines_as_before() {
    let fx = Fixture::new("counted");
    fx.plan(&Plan::caught(&two_mutants()));
    let out = fx.start().run();
    assert_eq!(out.code, 0, "{}", out.all());
    let report = fx.report(Some(&out));
    assert_eq!(integer(get(&report, "diff_files")), "1");
    let line = format!(
        "mutants: {} against {} on aarch64: 2 listed, 2 caught, 0 missed, 0 timeout, 0 unviable; complete\n",
        short(&fx.head),
        short(&fx.base)
    );
    assert_eq!(out.stdout, line);
    let openings: Vec<&str> = out
        .stderr
        .lines()
        .map(|line| line.split_once(' ').map_or(line, |(opening, _)| opening))
        .collect();
    assert_eq!(openings, ["mutants:", "report:"], "{}", out.all());
    assert!(
        out.stderr.starts_with("mutants: testing 2 mutants; "),
        "{}",
        out.all()
    );
}

#[test]
fn a_run_of_the_checkout_s_head_says_that_it_judges_the_commit_where_the_working_tree_differs() {
    let fx = Fixture::new("working-tree");
    fx.plan(&Plan::caught(&two_mutants()));
    let judged = format!(
        "mutants: the working tree differs from HEAD under {SOURCE}; the run judges the commit {}\n",
        short(&fx.head)
    );
    let committed = fx.start().run();
    assert_eq!(committed.code, 0, "{}", committed.all());
    assert!(
        committed.stderr.starts_with("mutants: testing "),
        "{}",
        committed.all()
    );
    let said = |out: &fixture::Out| out.stderr.starts_with(&judged);

    fx.write("README.md", "a change outside the source\n");
    let outside = fx.start().run();
    assert!(!said(&outside), "{}", outside.all());

    fx.write(&lib_rs(), "pub fn one() -> u32 { 3 }\n");
    let edited = fx.start().run();
    assert!(said(&edited), "{}", edited.all());
    assert_eq!((edited.code, &edited.stdout), (0, &committed.stdout));
    let unjudged = fx.start().base(&fx.base).head(&fx.base).run();
    assert!(!said(&unjudged), "{}", unjudged.all());
    assert_eq!(unjudged.stdout, "mutants: 0 listed\n");

    fx.git(&["checkout", "-q", "--", lib_rs().as_str()]);
    fx.write(&format!("{SOURCE}/new.rs"), "pub fn new() {}\n");
    let untracked = fx.start().run();
    assert!(said(&untracked), "{}", untracked.all());

    let unread = format!(
        "mutants: the working tree's state under {SOURCE} could not be read; the run judges the \
         commit {}\n",
        short(&fx.head)
    );
    let refused = fx.start().env(fx.git_wrapper("fail-status")).run();
    assert!(refused.stderr.starts_with(&unread), "{}", refused.all());
    assert_eq!((refused.code, &refused.stdout), (0, &committed.stdout));
}

#[test]
fn a_tool_failure_is_incomplete_and_leaves_the_checkout_as_it_was() {
    let fx = Fixture::new("failure");
    let mutants = one_mutant("2:1: replace two -> u32 with 0");
    let before = fx.snapshot();
    let name = mutants[0].1.clone();
    let rows: Vec<(Plan, Option<fixture::Env>, &str, &str)> = vec![
        (
            Plan {
                no_outcomes: true,
                stray: true,
                ..Plan::new(&mutants, &[])
            },
            None,
            "0",
            "the tool wrote no readable outcome file",
        ),
        (
            Plan {
                list_exit: Some(1),
                ..Plan::new(&mutants, &[])
            },
            None,
            "0",
            "the listing exited 1",
        ),
        (
            Plan {
                exit: 70,
                stray: true,
                ..Plan::new(&mutants, &[(name, "CaughtMutant")])
            },
            None,
            "1",
            "the tool exited 70",
        ),
        (
            Plan::new(&mutants, &[]),
            Some(fx.git_wrapper("fail-add")),
            "0",
            "git worktree add exited 3",
        ),
    ];
    for (plan, env, caught, expected) in rows {
        fx.clear();
        let stray = plan.stray;
        fx.plan(&plan);
        let wrapped = env.is_some();
        let start = fx.start();
        let out = match env {
            Some(env) => start.env(env).run(),
            None => start.run(),
        };
        assert_eq!(out.code, 1, "{expected}: {}", out.all());
        let report = fx.report(Some(&out));
        assert!(!complete(&report), "{expected}");
        assert_eq!(reason(&report).as_deref(), Some(expected));
        assert_eq!(counts(&report)[1], caught, "{expected}");
        assert_eq!(fx.snapshot(), before, "{expected}");
        if stray {
            fx.assert_gone("grandchild.pid");
        }
        if wrapped {
            assert!(fx.calls().is_empty(), "{expected}");
        }
    }
}

#[test]
fn a_worktree_that_remains_after_removal_makes_the_run_incomplete() {
    let fx = Fixture::new("remains");
    fx.plan(&Plan::caught(&one_mutant("2:1: m")));
    let out = fx.start().env(fx.git_wrapper("fail-remove")).run();
    assert_eq!(out.code, 1, "{}", out.all());
    let report = fx.report(Some(&out));
    assert!(!complete(&report));
    let found = reason(&report).unwrap_or_default();
    assert!(found.starts_with("the worktree "), "{found}");
    assert!(found.contains("fatal: refused"), "{found}");
    assert_eq!(registered(&fx), 2);
}

/// `tree_entries` lists every path under `root` relative to it, sorted.
fn tree_entries(root: &std::path::Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).expect("the directory lists") {
            let path = entry.expect("an entry reads").path();
            let relative = path.strip_prefix(root).expect("under the root");
            found.push(relative.to_string_lossy().into_owned());
            if fs::symlink_metadata(&path).is_ok_and(|status| status.is_dir()) {
                pending.push(path);
            }
        }
    }
    found.sort();
    found
}

/// The removal of a worktree goes past each entry it cannot remove: with two directories of mode 0500
/// that each hold a file and a writable directory with a sentinel file, among twenty-four other entries
/// and the worktree's own, both sentinels and every other entry of
/// the worktree goes and the run is incomplete with the worktree that remains. Root removes the files
/// of a directory of mode 0500, so the case does not apply to uid 0 and says so.
#[test]
fn the_removal_of_a_worktree_goes_past_each_entry_it_cannot_remove() {
    // SAFETY: `geteuid` takes no argument and cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: uid 0 removes the files of a directory of mode 0500");
        return;
    }
    let fx = Fixture::new("locked-dirs");
    fx.plan(&Plan {
        locked: true,
        ..Plan::caught(&one_mutant("2:1: m"))
    });
    let out = fx.start().env(fx.git_wrapper("fail-remove")).run();
    assert_eq!(out.code, 1, "{}", out.all());
    let report = fx.report(Some(&out));
    assert!(!complete(&report));
    let found = reason(&report).unwrap_or_default();
    assert!(found.starts_with("the worktree "), "{found}");
    let run = only(fx.reports())
        .parent()
        .expect("a report stands in its run directory")
        .to_path_buf();
    let trees: Vec<std::path::PathBuf> = fs::read_dir(&run)
        .expect("the run directory lists")
        .map(|entry| entry.expect("an entry reads").path())
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("worktree-"))
        })
        .collect();
    let [tree] = trees.as_slice() else {
        panic!("one worktree remains: {trees:?}");
    };
    assert_eq!(
        tree_entries(tree),
        [
            "a-locked",
            "a-locked/kept",
            "a-locked/open",
            "z-locked",
            "z-locked/kept",
            "z-locked/open"
        ],
        "every entry the removal can remove is gone, each locked directory's sentinel included"
    );
}

#[test]
fn a_worktree_that_remains_under_a_path_with_a_line_break_makes_the_run_incomplete() {
    let fx = Fixture::new("line-break");
    fx.plan(&Plan::caught(&one_mutant("2:1: m")));
    for (count, name) in [(2, "arti\nfacts"), (3, "arti\rfacts")] {
        let artifacts = fx.state.join(name);
        let out = fx
            .start()
            .artifacts(&artifacts)
            .env(fx.git_wrapper("fail-remove"))
            .run();
        assert_eq!(out.code, 1, "{name:?}: {}", out.all());
        let report = fx.report_in(Some(&out), &artifacts);
        assert!(!complete(&report), "{name:?}");
        let found = reason(&report).unwrap_or_default();
        assert!(found.starts_with("the worktree "), "{name:?}: {found}");
        assert_eq!(registered(&fx), count, "{name:?}");
    }
}

#[test]
fn a_worktree_without_its_git_file_is_removed_once_its_directory_is_gone() {
    let fx = Fixture::new("dropped-git");
    let mutants = one_mutant("2:1: m");
    fx.plan(&Plan {
        drop_git: true,
        ..Plan::caught(&mutants)
    });
    let before = fx.snapshot();
    let out = fx.start().run();
    assert_eq!(out.code, 0, "{}", out.all());
    assert!(complete(&fx.report(Some(&out))));
    assert_eq!(fx.snapshot(), before);
}

#[test]
fn each_printed_line_is_one_line_the_stream_can_encode() {
    let fx = Fixture::new("printed");
    let mut lone = Text::from(format!("{SOURCE}/lib.rs:2:1: lone "));
    lone.push_code_point(0xd800)
        .expect("a surrogate is a code point");
    lone.push_str(" surrogate");
    let forged = Text::from(format!("{SOURCE}/lib.rs:3:1: first\nmissed: forged\rline"));
    let names = [lone, forged];
    let mutants: Vec<(Text, Text)> = names
        .iter()
        .map(|name| (Text::from(lib_rs()), name.clone()))
        .collect();
    let outcomes: Vec<(Text, &str)> = names
        .iter()
        .map(|name| (name.clone(), "MissedMutant"))
        .collect();
    fx.plan(&Plan {
        exit: 2,
        ..Plan::new(&mutants, &outcomes)
    });
    let out = fx.start().run();
    assert_eq!(out.code, 0, "{}", out.all());
    assert!(!out.stderr.contains("panicked"), "{}", out.all());
    let report = fx.report(Some(&out));
    let Value::Array(entries) = get(&report, "mutants") else {
        panic!("mutants is an array")
    };
    let kept: Vec<Text> = entries
        .iter()
        .map(|entry| match entry {
            Value::Object(entry) => match get(entry, "name") {
                Value::String(name) => name.clone(),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        kept, names,
        "the report holds each name as the tool gave it"
    );
    assert_eq!(
        out.lines()[1..],
        [
            format!("missed: {SOURCE}/lib.rs:2:1: lone \\ud800 surrogate"),
            format!("missed: {SOURCE}/lib.rs:3:1: first\\nmissed: forged\\rline"),
        ]
    );
}

#[test]
fn a_checkout_path_that_is_not_utf_8_is_kept() {
    use std::os::unix::ffi::OsStringExt;
    let fx = Fixture::new("not-utf-8");
    let mut bytes = fx.state.join("repo").into_os_string().into_vec();
    bytes.push(0xff);
    let odd = std::path::PathBuf::from(std::ffi::OsString::from_vec(bytes));
    fx.git(&[
        OsStr::new("clone"),
        OsStr::new("-q"),
        OsStr::new("--template="),
        fx.repo.as_os_str(),
        odd.as_os_str(),
    ]);
    fx.plan(&Plan::caught(&one_mutant("2:1: m")));
    let clean = fx.start().cwd(&odd).run();
    assert_eq!(clean.code, 0, "{}", clean.all());
    fx.clear();
    let artifacts = odd.join("target/mutants");
    let left = fx
        .start()
        .cwd(&odd)
        .artifacts(&artifacts)
        .env(fx.git_wrapper("fail-remove"))
        .run();
    assert_eq!(left.code, 1, "{}", left.all());
    assert!(!left.stderr.contains("panicked"), "{}", left.all());
    assert!(
        left.stdout.contains("reason: the worktree "),
        "{}",
        left.all()
    );
    assert!(left.stdout.contains("repo\\udcff"), "{}", left.all());
}

#[test]
fn a_head_without_a_root_manifest_starts_no_listing() {
    let fx = Fixture::new("no-manifest");
    fs::remove_file(fx.repo.join("Cargo.toml")).expect("the manifest is removed");
    fx.write(
        &lib_rs(),
        "pub fn one() -> u32 { 1 }\npub fn three() -> u32 { 3 }\n",
    );
    let head = fx.commit("no root manifest");
    fx.git(&["checkout", "-q", "--detach", &fx.head]);
    fx.plan(&Plan::new(&one_mutant("2:1: m"), &[]));
    let before = fx.snapshot();
    let out = fx.start().base(&fx.head).head(&head).run();
    assert_eq!(out.code, 1, "{}", out.all());
    assert_eq!(
        reason(&fx.report(Some(&out))).as_deref(),
        Some("the head has no root Cargo.toml, so Cargo would take an enclosing workspace")
    );
    assert!(fx.calls().is_empty());
    assert_eq!(fx.snapshot(), before);
}

#[test]
fn a_configuration_the_runner_cannot_read_makes_the_run_incomplete() {
    let fx = Fixture::new("unread-config");
    let config = fixture::CONFIG.replace(
        "profile.dev.debug-assertions",
        "profile.test.debug-assertions",
    );
    fx.write(".cargo/mutants.toml", &config);
    fx.write(
        &lib_rs(),
        "pub fn one() -> u32 { 1 }\npub fn three() -> u32 { 3 }\n",
    );
    let head = fx.commit("an unread entry");
    fx.plan(&Plan::new(&one_mutant("2:1: m"), &[]));
    let out = fx.start().base(&fx.head).head(&head).run();
    assert_eq!(out.code, 1, "{}", out.all());
    let found = reason(&fx.report(Some(&out))).unwrap_or_default();
    assert!(
        found.starts_with("the worktree configuration does not parse"),
        "{found}"
    );
    assert!(fx.calls().is_empty());
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn only(paths: Vec<std::path::PathBuf>) -> std::path::PathBuf {
    let [path] = paths.as_slice() else {
        panic!("one path: {paths:?}")
    };
    path.clone()
}

/// `run_files` returns each `<artifacts>/*/<name>`.
fn run_files(artifacts: &std::path::Path, name: &str) -> Vec<std::path::PathBuf> {
    let Ok(entries) = fs::read_dir(artifacts) else {
        return Vec::new();
    };
    let mut found: Vec<_> = entries
        .map(|entry| entry.expect("an entry").path().join(name))
        .filter(|path| path.exists())
        .collect();
    found.sort();
    found
}

/// `assert_commands` checks all seven listing arguments and the first nine run arguments, ending at
/// `--`. Both commands must use the same `--in-diff` value.
fn assert_commands(listing: &fixture::Call, run: &fixture::Call) {
    let (diff, output) = (run.value("--in-diff"), run.value("--output"));
    let listed = [
        "mutants",
        "--list",
        "--json",
        "-p",
        "kestrike",
        "--in-diff",
        diff,
    ];
    assert_eq!(listing.argv, listed);
    let through = [
        "mutants",
        "--in-place",
        "-p",
        "kestrike",
        "--in-diff",
        diff,
        "--output",
        output,
        "--",
    ];
    let through = through.as_slice();
    assert_eq!(&run.argv[..through.len().min(run.argv.len())], through);
}

#[test]
fn the_report_binds_the_diff_the_configuration_and_the_test_arguments() {
    let fx = Fixture::new("binds");
    let config = fixture::CONFIG.replace(r#""--config", "profile.dev.debug-assertions=false""#, "");
    fx.write(".cargo/mutants.toml", &config);
    fx.write(
        &lib_rs(),
        "pub fn one() -> u32 { 1 }\npub fn three() -> u32 { 3 }\n",
    );
    let head = fx.commit("head with another configuration");
    fx.git(&["branch", "topic", &head]);
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    fx.write(
        &lib_rs(),
        "pub fn one() -> u32 { 1 }\npub fn main_side() -> u32 { 4 }\n",
    );
    fx.write(
        ".cargo/mutants.toml",
        &format!("{}# a later edit\n", fixture::CONFIG),
    );
    fx.write(
        ".github/workflows/agent-checks.yml",
        &fixture::WORKFLOW.replace("1.99.0", "1.99.1"),
    );
    let main = fx.commit("main side");
    fx.git(&["update-ref", "refs/remotes/origin/main", &main]);
    let mutants = one_mutant("2:1: replace three -> u32 with 0");
    fx.plan(&Plan {
        exit: 3,
        ..Plan::new(&mutants, &[(mutants[0].1.clone(), "Timeout")])
    });
    let inherited = fixture::with(
        &fx.env,
        &[
            ("CARGO_TARGET_DIR", OsStr::new("/inherited/target")),
            ("CARGO_BUILD_BUILD_DIR", OsStr::new("/inherited/build")),
            ("CARGO_PROFILE_DEV_OPT_LEVEL", OsStr::new("3")),
            ("CARGO_PROFILE_DEV_DEBUG", OsStr::new("full")),
        ],
    );
    let args = [
        OsStr::new("--head"),
        OsStr::new("topic"),
        OsStr::new("--artifacts"),
        OsStr::new("relative/artifacts"),
        OsStr::new("--cargo"),
        fx.cargo.as_os_str(),
        OsStr::new("--tests=--test sim_worker -- --exact 'a b'"),
    ];
    let out = fx.start().raw().args(args).env(inherited).run();
    assert_eq!(out.code, 0, "{}", out.all());
    let artifacts = fx.repo.join("relative/artifacts");
    let path = only(run_files(&artifacts, "report.json"));
    let report = fx.report_in(Some(&out), &artifacts);
    let diff = only(run_files(&artifacts, "diff.patch"));
    let diff_args = [
        fixture::DIFF[0],
        fixture::DIFF[1],
        &fx.base,
        &head,
        "--",
        SOURCE,
    ];
    assert_eq!(
        fs::read_to_string(&diff).expect("UTF-8"),
        fx.git(&diff_args),
        "the default base is the merge base of the head with refs/remotes/origin/main"
    );
    let fields = ["base", "head", "tool_version"].map(|key| string(get(&report, key)));
    assert_eq!(fields, [fx.base.clone(), head.clone(), "27.1.0".to_owned()]);
    assert_eq!(
        string(get(&report, "diff_sha256")),
        sha256(&fs::read(&diff).expect("the diff is readable"))
    );
    let head_config = fx.git(&["show", &format!("{head}:.cargo/mutants.toml")]);
    assert_eq!(
        string(get(&report, "config_sha256")),
        sha256(head_config.as_bytes())
    );
    let calls = fx.calls();
    let [listing, run] = calls.as_slice() else {
        panic!("a listing and a run: {calls:?}")
    };
    let tests = ["--test", "sim_worker", "--", "--exact", "a b"]
        .map(str::to_owned)
        .to_vec();
    assert_eq!(
        (strings(get(&report, "tests")), run.tests()),
        (tests.clone(), Some(tests))
    );
    assert_eq!(
        get(&report, "debug_assertions"),
        &Value::Null,
        "the head's configuration sets no debug-assertion entry"
    );
    assert_commands(listing, run);
    let build = fs::canonicalize(&artifacts)
        .expect("the artifacts directory exists")
        .join("build");
    let run_dir = fs::canonicalize(path.parent().expect("a run directory")).expect("it exists");
    for call in [listing, run] {
        assert_eq!(
            call.diff_sha256.as_deref(),
            Some(string(get(&report, "diff_sha256")).as_str())
        );
        assert_eq!(
            call.config_sha256.as_deref(),
            Some(string(get(&report, "config_sha256")).as_str())
        );
        let build = build.to_str().expect("UTF-8");
        assert_eq!(
            (
                call.var("CARGO_TARGET_DIR"),
                call.var("CARGO_BUILD_BUILD_DIR")
            ),
            (Some(build), Some(build))
        );
        assert_eq!(
            (
                call.var("CARGO_PROFILE_DEV_OPT_LEVEL"),
                call.var("CARGO_PROFILE_DEV_DEBUG")
            ),
            (Some("1"), Some("line-tables-only"))
        );
        assert_eq!(
            call.var("RUSTUP_TOOLCHAIN"),
            Some("1.99.1"),
            "the pin comes from the invoking checkout"
        );
        assert_eq!(
            call.lock.as_deref(),
            Some("# lock\n"),
            "the worktree holds the checkout's Cargo.lock"
        );
        assert!(std::path::Path::new(call.value("--in-diff")).is_absolute());
        let cwd = std::path::Path::new(&call.cwd);
        assert_eq!(
            cwd.parent(),
            Some(run_dir.as_path()),
            "the worktree sits in the run directory"
        );
    }
    let output = std::path::Path::new(run.value("--output"));
    assert!(output.is_absolute());
    assert_eq!(
        fs::canonicalize(output).expect("the tool output exists"),
        run_dir.join("tool")
    );
    fs::remove_file(fx.state.join("calls")).expect("the calls are cleared");
    let out = fx.start().run();
    assert_eq!(out.code, 0, "{}", out.all());
    let report = fx.report(Some(&out));
    let defaults = fixture::DEFAULT_TESTS.map(str::to_owned).to_vec();
    let calls = fx.calls();
    let [listing, run] = calls.as_slice() else {
        panic!("a listing and a run: {calls:?}")
    };
    assert_commands(listing, run);
    assert_eq!(
        (strings(get(&report, "tests")), run.tests()),
        (defaults.clone(), Some(defaults))
    );
    assert_eq!(string(get(&report, "debug_assertions")), "false");
}

/// The help wraps the ten default words over two lines, so the comparison reads each run of whitespace as
/// one space.
#[test]
fn the_help_states_the_default_test_arguments() {
    let out = help_command().output().expect("the tool runs");
    assert_eq!(out.status.code(), Some(0));
    let help = String::from_utf8(out.stdout).expect("the help is UTF-8");
    let unwrapped = help.split_whitespace().collect::<Vec<&str>>().join(" ");
    let defaults = fixture::DEFAULT_TESTS.join(" ");
    let stated = format!("with `{defaults}` after the tool's first `--`");
    assert!(unwrapped.contains(&stated), "{help}");
}

/// The default's words before its own `--` name the targets that `scripts/test-inventory.json` lists as
/// the `kestrike` crate's `unit_tests`, in that order: `--lib` for the entry `kestrike`, the library's
/// target, and `--test NAME` for each other entry.
#[test]
fn the_default_names_each_unit_test_target_of_the_inventory() {
    let selectors = |names: &[String]| -> Vec<String> {
        let words = |name: &String| match name.as_str() {
            "kestrike" => vec!["--lib".to_owned()],
            name => vec!["--test".to_owned(), name.to_owned()],
        };
        names.iter().flat_map(words).collect()
    };
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/test-inventory.json");
    let text = fs::read_to_string(path).expect("the inventory is UTF-8");
    let Ok(Value::Object(inventory)) = kestrike_tools::json::parse(&text) else {
        panic!("the inventory is a JSON object");
    };
    let Value::Object(ordinary) = get(&inventory, "ordinary") else {
        panic!("ordinary is an object");
    };
    let Value::Object(package) = get(ordinary, "kestrike") else {
        panic!("ordinary.kestrike is an object");
    };
    let names = strings(get(package, "unit_tests"));
    let named: Vec<&str> = fixture::DEFAULT_TESTS
        .into_iter()
        .take_while(|word| *word != "--")
        .collect();
    assert_eq!(
        selectors(&names),
        named,
        "the default names each unit-test target scripts/test-inventory.json lists for kestrike"
    );
    assert_eq!(
        selectors(&["kestrike".to_owned(), "other_unit".to_owned()]),
        ["--lib", "--test", "other_unit"]
    );
}

/// libtest matches `--skip` filters by substring. A filter that ends with `::` matches a module's path, so
/// the default skips the tests of the modules it names.
#[test]
fn each_default_skip_names_a_module() {
    let after = fixture::DEFAULT_TESTS
        .iter()
        .position(|word| *word == "--")
        .expect("the default holds `--`");
    let skipped: Vec<&str> = fixture::DEFAULT_TESTS[after + 1..]
        .chunks(2)
        .map(|pair| match pair {
            ["--skip", word] => *word,
            other => panic!("the default's filters are pairs of --skip and a word: {other:?}"),
        })
        .collect();
    assert_eq!(skipped, ["bind::", "native::", "soak::", "soak_tests::"]);
    for word in skipped {
        let module = word.strip_suffix("::").unwrap_or("");
        assert!(
            !module.is_empty() && module.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
            "{word:?} names one module and ends with `::`"
        );
    }
}

#[test]
fn an_inherited_cargo_build_jobs_reaches_the_listing_and_the_run() {
    let fx = Fixture::new("build-jobs");
    fx.plan(&Plan::caught(&one_mutant("2:1: m")));
    let unset: fixture::Env = fx
        .env
        .iter()
        .filter(|(name, _)| name != "CARGO_BUILD_JOBS")
        .cloned()
        .collect();
    let one = fixture::with(&unset, &[("CARGO_BUILD_JOBS", OsStr::new("1"))]);
    for (env, reached) in [(unset, None), (one, Some("1"))] {
        fx.clear();
        let out = fx.start().env(env).run();
        assert_eq!(out.code, 0, "{}", out.all());
        let calls = fx.calls();
        let jobs: Vec<Option<&str>> = calls
            .iter()
            .map(|call| call.var("CARGO_BUILD_JOBS"))
            .collect();
        assert_eq!(jobs, [reached, reached], "the listing, then the run");
    }
}

/// A `--tests` word outside UTF-8 is written to the report as the code points it was split into and
/// reaches the tool as its bytes: the bytes `e4 27 b8 27 ad` split into the one word of the three bytes
/// `e4 b8 ad`, which the report writes as three escaped code points and not as the character those bytes
/// spell in UTF-8.
#[test]
fn a_test_word_outside_utf_8_is_reported_as_it_was_split_and_passed_as_its_bytes() {
    use std::os::unix::ffi::OsStringExt;
    let fx = Fixture::new("tests-bytes");
    fx.plan(&Plan::caught(&one_mutant("2:1: m")));
    let mut tests = b"--tests=".to_vec();
    tests.extend_from_slice(b"\xe4'\xb8'\xad");
    let out = fx.start().args([std::ffi::OsString::from_vec(tests)]).run();
    assert_eq!(out.code, 0, "{}", out.all());
    let report = fs::read(only(fx.reports())).expect("the report reads");
    let report = String::from_utf8(report).expect("the report is ASCII");
    assert!(
        report.contains("\"tests\": [\n    \"\\udce4\\udcb8\\udcad\"\n  ]"),
        "{report}"
    );
    let calls = fs::read(fx.state.join("calls")).expect("the calls are recorded");
    assert!(
        calls
            .windows(7)
            .any(|window| window == b"--\0\xe4\xb8\xad\0"),
        "the word reaches the tool as its three bytes"
    );
}

/// The help's failed write prints one line on standard error and exits 120: a full standard output gives
/// the error of the write.
#[test]
fn a_failed_write_of_the_help_exits_120_with_one_line() {
    let full = fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .expect("/dev/full opens");
    let out = help_command().stdout(full).output().expect("the tool runs");
    assert_eq!(
        (out.status.code(), String::from_utf8_lossy(&out.stderr)),
        (
            Some(120),
            "mutants-diff: standard output: No space left on device (os error 28)\n".into()
        )
    );
    let read_only = fs::File::open("/dev/null").expect("/dev/null opens");
    let out = help_command()
        .stdout(read_only)
        .output()
        .expect("the tool runs");
    assert_eq!(
        (out.status.code(), String::from_utf8_lossy(&out.stderr)),
        (
            Some(120),
            "mutants-diff: standard output: Bad file descriptor (os error 9)\n".into()
        )
    );
}

/// A help written to a standard output at the soft file size limit fails with `EFBIG`, which ends no
/// process: one line on standard error and exit 120.
#[test]
fn a_help_past_the_file_size_limit_exits_120_with_one_line() {
    let scratch = kestrike_tools::temp_dir::make_temp_dir(
        "help-limit-",
        crate::scratch_support::scratch_root(),
    )
    .expect("the scratch is made");
    let sink = scratch.join("full.out");
    let limit = 64 * 1024;
    fs::write(&sink, vec![b'x'; limit]).expect("written");
    let out = fs::OpenOptions::new()
        .append(true)
        .open(&sink)
        .expect("opens");
    let mut command = help_command();
    command.stdout(out);
    fixture::limit_file_size(&mut command, u64::try_from(limit).expect("fits"));
    let out = command.output().expect("the tool runs");
    fs::remove_dir_all(&scratch).expect("the scratch is removed");
    assert_eq!(
        (out.status.code(), String::from_utf8_lossy(&out.stderr)),
        (
            Some(120),
            "mutants-diff: standard output: File too large (os error 27)\n".into()
        ),
        "{:?}",
        out.status
    );
}

/// A write past the soft file size limit fails with `EFBIG`, which ends no process: a diff longer than
/// the limit fails the run with an incomplete report that names `diff.patch` and holds no digest, and an
/// untracked `Cargo.lock` longer than it fails the copy with an incomplete report that names the
/// worktree's `Cargo.lock`; either way no worktree stays.
#[test]
fn a_write_past_the_file_size_limit_fails_the_run_with_a_report() {
    const LIMIT: u64 = 64 * 1024;
    let filler = "// filler\n".repeat(30_000);
    let fx = Fixture::new("diff-past-limit");
    fx.write(
        &lib_rs(),
        &format!("pub fn one() -> u32 {{ 1 }}\npub fn two() -> u32 {{ 2 }}\n{filler}"),
    );
    let head = fx.commit("long head");
    fx.plan(&Plan::caught(&one_mutant("2:1: m")));
    let out = fx.start().head(&head).file_limit(LIMIT).run();
    assert_eq!(out.code, 1, "{}", out.all());
    let report = fx.report(Some(&out));
    assert!(!complete(&report));
    let found = reason(&report).unwrap_or_default();
    assert!(
        found.contains("diff.patch") && found.contains("os error 27"),
        "{found}"
    );
    assert_eq!(get(&report, "diff_sha256"), &Value::Null);
    assert!(fx.calls().is_empty(), "no listing runs");
    assert_eq!(registered(&fx), 1);

    let fx = Fixture::new("lock-past-limit");
    fs::write(fx.repo.join("Cargo.lock"), &filler).expect("the lock is written");
    fx.plan(&Plan::caught(&one_mutant("2:1: m")));
    let out = fx.start().file_limit(LIMIT).run();
    assert_eq!(out.code, 1, "{}", out.all());
    let report = fx.report(Some(&out));
    assert!(!complete(&report));
    let found = reason(&report).unwrap_or_default();
    assert!(
        found.contains("Cargo.lock") && found.contains("os error 27"),
        "{found}"
    );
    assert!(fx.calls().is_empty(), "no listing runs");
    assert_eq!(registered(&fx), 1);
    let run = only(fx.reports());
    let run = run.parent().expect("the report has a run directory");
    let trees: Vec<_> = fs::read_dir(run)
        .expect("the run directory lists")
        .map(|entry| entry.expect("an entry reads").path())
        .filter(|path| path.is_dir())
        .collect();
    assert!(trees.is_empty(), "no worktree stays: {trees:?}");
}

/// Each captured or supervised Git or Cargo child starts with SIGXFSZ outside its ignored set,
/// whether the tool itself starts with the signal at its default or ignored. The Git stand-in started
/// under a shell that ignores SIGXFSZ records the signal in its set.
#[test]
fn every_child_starts_with_sigxfsz_at_its_default() {
    for ignored in [false, true] {
        let fx = Fixture::new("sigxfsz-default");
        fs::write(fx.state.join("record_sigign"), "").expect("written");
        fx.plan(&Plan::caught(&one_mutant("2:1: m")));
        let wrapped = fx.git_wrapper("");
        let out = fx
            .start()
            .env(wrapped.clone())
            .file_size_ignored(ignored)
            .run();
        assert_eq!(out.code, 0, "{ignored}: {}", out.all());
        let recorded = || -> Vec<u64> {
            let lines =
                fs::read_to_string(fx.state.join("sigign")).expect("the stand-ins recorded");
            lines
                .lines()
                .map(|line| {
                    let mask = line.strip_prefix("SigIgn:").expect("a SigIgn line");
                    u64::from_str_radix(mask.trim(), 16).expect("a mask")
                })
                .collect()
        };
        let masks = recorded();
        assert!(masks.len() >= 8, "{ignored}: {masks:x?}");
        for mask in &masks {
            assert_eq!(mask & FILE_SIZE, 0, "{ignored}: {masks:x?}");
        }
        fs::remove_file(fx.state.join("sigign")).expect("the record is removed");
        let ignoring = std::process::Command::new("/bin/sh")
            .args(["-c", "trap '' XFSZ; exec git --version"])
            .env_clear()
            .envs(wrapped)
            .output()
            .expect("the stand-in runs");
        assert!(ignoring.status.success(), "{ignoring:?}");
        let masks: Vec<u64> = recorded().iter().map(|mask| mask & FILE_SIZE).collect();
        assert_eq!(masks, [FILE_SIZE]);
    }
}

/// When the first `git` on `PATH` is a script without an interpreter line, the kernel returns `ENOEXEC`:
/// the run exits 2 at the first Git call, before the script executes. The same script with
/// `#!/bin/sh` writes the marker, and the run exits 0.
#[test]
fn a_git_without_an_interpreter_line_fails_its_start_and_no_shell_runs_it() {
    for interpreter in [false, true] {
        let fx = Fixture::new("refused-git");
        fx.plan(&Plan::caught(&one_mutant("2:1: m")));
        let first = fx.state.join("first");
        fs::create_dir(&first).expect("the directory is made");
        fixture::executable(
            &first.join("git"),
            &delegating(interpreter, MARK, "REAL_GIT"),
        );
        let out = fx.start().env(first_on_path(&fx, &first)).run();
        let ran = first
            .join("ran")
            .try_exists()
            .expect("the marker's entry reads");
        assert_eq!(ran, interpreter, "{}", out.all());
        if interpreter {
            assert_eq!(out.code, 0, "{}", out.all());
        } else {
            assert_eq!(out.code, 2, "{}", out.all());
            assert!(
                out.stderr.contains("Exec format error (os error 8): git"),
                "{}",
                out.all()
            );
            assert!(fx.calls().is_empty(), "no build runs");
        }
    }
}

fn first_on_path(fx: &Fixture, first: &std::path::Path) -> fixture::Env {
    let path = fx
        .env
        .iter()
        .find(|(name, _)| name == "PATH")
        .map(|(_, value)| value.clone())
        .expect("the fixture's environment holds PATH");
    let mut joined = first.as_os_str().to_owned();
    joined.push(":");
    joined.push(path);
    fixture::with(
        &fx.env,
        &[("PATH", &joined), ("REAL_GIT", fx.real_git().as_os_str())],
    )
}

/// Preflight uses the host's Git, so the version check makes the first attempt to execute the
/// `--cargo` script. If the script lacks an interpreter line, the kernel returns `ENOEXEC`, the run
/// exits 2 and the script never runs. The same script with `#!/bin/sh` writes the marker and becomes
/// the fixture's Cargo stand-in, and the run exits 0.
#[test]
fn a_cargo_without_an_interpreter_line_fails_its_start_and_no_shell_runs_it() {
    for interpreter in [false, true] {
        let fx = Fixture::new("refused-cargo");
        fx.plan(&Plan::caught(&one_mutant("2:1: m")));
        let first = fx.state.join("first");
        fs::create_dir(&first).expect("the directory is made");
        let stand_in = first.join("cargo");
        fixture::executable(&stand_in, &delegating(interpreter, MARK, "REAL_CARGO"));
        let env = fixture::with(&fx.env, &[("REAL_CARGO", fx.cargo.as_os_str())]);
        let out = fx
            .start()
            .env(env)
            .args([OsStr::new("--cargo"), stand_in.as_os_str()])
            .run();
        let ran = first
            .join("ran")
            .try_exists()
            .expect("the marker's entry reads");
        assert_eq!(ran, interpreter, "{}", out.all());
        if interpreter {
            assert_eq!(out.code, 0, "{}", out.all());
        } else {
            assert_eq!(out.code, 2, "{}", out.all());
            assert!(
                out.stderr.contains(" cannot run (")
                    && out.stderr.contains("Exec format error (os error 8)"),
                "{}",
                out.all()
            );
            assert!(fx.calls().is_empty(), "no build runs");
        }
    }
}

/// The diff is created as a new file: a link a child of the run left at `diff.patch` before the write
/// fails the run with an incomplete report that names the path and holds no digest, the file the link
/// names stays as it was, and no listing runs.
#[test]
fn a_link_at_the_diff_s_path_fails_the_run_and_its_target_stays() {
    let fx = Fixture::new("diff-link");
    let victim = fx.state.join("victim");
    fs::write(&victim, "victim before").expect("the victim is written");
    fx.plan(&Plan::caught(&one_mutant("2:1: m")));
    let out = fx.start().env(fx.git_wrapper("plant-diff")).run();
    let planted =
        fs::read_to_string(fx.state.join("planted")).expect("the stand-in planted a link");
    assert_eq!(planted.lines().count(), 1, "{planted}");
    assert_eq!(out.code, 1, "{}", out.all());
    let report = fx.report(Some(&out));
    assert!(!complete(&report));
    let found = reason(&report).unwrap_or_default();
    assert!(found.contains("diff.patch"), "{found}");
    assert_eq!(get(&report, "diff_sha256"), &Value::Null);
    assert_eq!(fs::read_to_string(&victim).expect("UTF-8"), "victim before");
    assert_eq!(
        fs::read_link(planted.trim_end()).expect("the planted link stays"),
        victim
    );
    assert!(fx.calls().is_empty(), "no listing runs");
}

/// The report is published through a new file renamed over its path: an entry at `report.json`, a link
/// a child of the run left there included, is replaced and the file it named stays as it was.
#[test]
fn the_report_replaces_an_entry_at_its_path_and_writes_through_no_link() {
    let fx = Fixture::new("report-link");
    let victim = fx.state.join("victim");
    fs::write(&victim, "victim before").expect("the victim is written");
    fx.plan(&Plan {
        report_link: true,
        ..Plan::caught(&one_mutant("2:1: m"))
    });
    let out = fx.start().run();
    assert_eq!(out.code, 0, "{}", out.all());
    assert_eq!(
        fs::read_to_string(&victim).expect("the victim reads"),
        "victim before"
    );
    let report = only(fx.reports());
    let linked = fs::read_to_string(fx.state.join("report_linked")).expect("the link was planted");
    let [linked] = linked.lines().collect::<Vec<_>>()[..] else {
        panic!("one link was planted: {linked}");
    };
    let linked = std::path::Path::new(linked);
    assert_eq!(
        (
            linked.file_name(),
            linked.parent().map(|parent| parent
                .canonicalize()
                .expect("the link's directory resolves"))
        ),
        (
            report.file_name(),
            report.parent().map(|parent| parent
                .canonicalize()
                .expect("the report's directory resolves"))
        ),
        "the link stood at the report's path"
    );
    assert!(
        fs::symlink_metadata(&report).is_ok_and(|status| status.is_file()),
        "the report is a regular file"
    );
    assert!(complete(&fx.report(Some(&out))));
}

#[test]
fn the_default_head_and_artifacts_come_from_the_invoking_checkout() {
    let fx = Fixture::new("defaults");
    fx.plan(&Plan::caught(&one_mutant("2:1: m")));
    let before = fx.snapshot();
    let args = [
        OsStr::new("--base"),
        OsStr::new(&fx.base),
        OsStr::new("--cargo"),
        fx.cargo.as_os_str(),
    ];
    let out = fx.start().raw().args(args).cwd(&fx.repo.join(SOURCE)).run();
    assert_eq!(out.code, 0, "{}", out.all());
    let artifacts = fx.repo.join("target/mutants");
    assert_eq!(
        string(get(&fx.report_in(Some(&out), &artifacts), "head")),
        fx.head
    );
    let build = fs::canonicalize(&artifacts)
        .expect("the artifacts directory exists")
        .join("build");
    let build = build.to_str().expect("UTF-8");
    for call in fx.calls() {
        assert_eq!(
            (
                call.var("CARGO_TARGET_DIR"),
                call.var("CARGO_BUILD_BUILD_DIR")
            ),
            (Some(build), Some(build))
        );
    }
    assert_eq!(fx.snapshot(), before);
}

#[test]
fn a_checkout_name_with_a_trailing_space_is_kept() {
    let fx = Fixture::new("trailing-space");
    let spaced = fx.state.join("repo ");
    fx.git(&[
        OsStr::new("clone"),
        OsStr::new("-q"),
        OsStr::new("--template="),
        fx.repo.as_os_str(),
        spaced.as_os_str(),
    ]);
    fs::write(spaced.join("src-note"), "only in the spaced clone\n").expect("the note is written");
    let head = fx.commit_in(&spaced, "spaced head");
    fx.plan(&Plan::default());
    let out = fx.start().head(&head).cwd(&spaced).run();
    assert_eq!(
        (out.code, out.stdout.as_str()),
        (0, "mutants: 0 listed\n"),
        "{}",
        out.all()
    );
    assert_eq!(string(get(&fx.report(Some(&out)), "head")), head);
}

#[test]
fn a_relative_cargo_path_names_the_same_program_in_the_worktree() {
    let fx = Fixture::new("relative-cargo");
    fs::create_dir(fx.repo.join("tools")).expect("the directory is made");
    crate::restart::executable(&fx.repo.join("tools/cargo"), standins::CARGO);
    fx.plan(&Plan::caught(&one_mutant("2:1: m")));
    let out = fx.start().args(["--cargo", "tools/cargo"]).run();
    assert_eq!(out.code, 0, "{}", out.all());
    assert_eq!(
        fx.calls().len(),
        2,
        "the listing and the run reach the invoking checkout's program"
    );
}

#[test]
fn a_relative_path_entry_names_the_same_program_in_the_worktree() {
    // `link/../tools` is `real/tools`, since the kernel follows the link before it applies `..`.
    let fx = Fixture::new("relative-path");
    fs::create_dir_all(fx.repo.join("real/sub")).expect("the directory is made");
    fs::create_dir(fx.repo.join("real/tools")).expect("the directory is made");
    std::os::unix::fs::symlink("real/sub", fx.repo.join("link")).expect("the link is made");
    crate::restart::executable(&fx.repo.join("real/tools/cargo"), standins::CARGO);
    fx.plan(&Plan::caught(&one_mutant("2:1: m")));
    let path = fx
        .env
        .iter()
        .find(|(name, _)| name == "PATH")
        .map(|(_, value)| value.clone())
        .unwrap_or_default();
    for (entry, program) in [
        ("real/tools", "cargo"),
        ("link/../tools", "cargo"),
        ("", "link/../tools/cargo"),
    ] {
        fx.clear();
        let mut joined = std::ffi::OsString::from(format!("{entry}:"));
        joined.push(&path);
        let env = fixture::with(&fx.env, &[("PATH", &joined)]);
        let out = fx.start().args(["--cargo", program]).env(env).run();
        assert_eq!(out.code, 0, "{entry} {program}: {}", out.all());
        let elsewhere: Vec<bool> = fx
            .calls()
            .iter()
            .map(|call| std::path::Path::new(&call.cwd) != fx.repo)
            .collect();
        assert_eq!(
            elsewhere,
            [true, true],
            "the listing and the run reach the invoking checkout's program from the worktree"
        );
    }
    fx.clear();
    let env = fixture::with(
        &fx.env,
        &[
            ("CARGO_HOME", OsStr::new("home")),
            ("RUSTUP_HOME", OsStr::new("link/../rustup")),
        ],
    );
    let out = fx.start().env(env).run();
    assert_eq!(out.code, 0, "{}", out.all());
    let homes: Vec<(Option<String>, Option<String>)> = fx
        .calls()
        .iter()
        .map(|call| {
            (
                call.var("CARGO_HOME").map(str::to_owned),
                call.var("RUSTUP_HOME").map(str::to_owned),
            )
        })
        .collect();
    let expected = (
        Some(fx.repo.join("home").to_string_lossy().into_owned()),
        Some(
            fx.repo
                .join("link/../rustup")
                .to_string_lossy()
                .into_owned(),
        ),
    );
    assert_eq!(homes, [expected.clone(), expected]);
}

#[test]
fn the_lock_copy_keeps_a_lock_file_or_link_the_head_tracks() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fixture::new("lock-copy");
    let lock = fx.repo.join("Cargo.lock");
    let mut heads = Vec::new();
    for (name, target) in [
        ("linked", fx.state.join("sentinel")),
        ("dangling", fx.state.join("absent")),
    ] {
        fs::remove_file(&lock).expect("the lock is removed");
        std::os::unix::fs::symlink(&target, &lock).expect("the link is made");
        fx.git(&["add", "-f", "Cargo.lock"]);
        heads.push((name, fx.commit(&format!("track a {name} lock"))));
        fx.git(&["rm", "-q", "--cached", "Cargo.lock"]);
        fs::remove_file(&lock).expect("the link is removed");
        fs::write(&lock, "# lock\n").expect("the lock is written");
        fx.commit(&format!("untrack the {name} lock"));
    }
    fs::write(fx.state.join("sentinel"), "sentinel\n").expect("the sentinel is written");
    fs::write(&lock, "# tracked\n").expect("the lock is written");
    fx.git(&["add", "-f", "Cargo.lock"]);
    fx.write(
        &lib_rs(),
        "pub fn one() -> u32 { 1 }\npub fn three() -> u32 { 3 }\n",
    );
    let tracked = fx.commit("track a lock");
    fx.git(&["rm", "-q", "--cached", "Cargo.lock"]);
    fs::write(&lock, "# lock\n").expect("the lock is written");
    fx.commit("untrack the lock");
    fx.plan(&Plan::default());
    for (name, head) in &heads {
        for stale in fx.reports() {
            fs::remove_file(stale).expect("a stale report is removed");
        }
        let out = fx.start().base(&fx.head).head(head).run();
        assert_eq!(
            (out.code, out.stdout.as_str()),
            (0, "mutants: 0 listed\n"),
            "{name}: {}",
            out.all()
        );
    }
    assert_eq!(
        fs::read_to_string(fx.state.join("sentinel")).expect("UTF-8"),
        "sentinel\n",
        "the copy does not write through a tracked link"
    );
    assert!(
        fs::symlink_metadata(fx.state.join("absent")).is_err(),
        "the copy does not create a dangling link's target"
    );
    fx.plan(&Plan::caught(&one_mutant("2:1: m")));
    // SAFETY: `geteuid` takes no argument and cannot fail.
    let unreadable = unsafe { libc::geteuid() } != 0;
    if unreadable {
        fs::set_permissions(&lock, fs::Permissions::from_mode(0o000)).expect("the mode is set");
    }
    let out = fx.start().base(&fx.head).head(&tracked).run();
    fs::set_permissions(&lock, fs::Permissions::from_mode(0o644)).expect("the mode is restored");
    assert_eq!(
        out.code,
        0,
        "a source the runner cannot read stays unread: {}",
        out.all()
    );
    assert_eq!(
        fx.calls()[0].lock.as_deref(),
        Some("# tracked\n"),
        "the head's own Cargo.lock stays"
    );
    assert_eq!(fs::read_to_string(&lock).expect("UTF-8"), "# lock\n");
    if !unreadable {
        eprintln!("the unreadable source row is skipped: uid 0 reads a file of mode 0000");
    }
}

#[test]
fn replace_refs_leave_the_compared_commits_as_they_are() {
    let fx = Fixture::new("replace");
    let tree = fx
        .git(&["rev-parse", &format!("{}^{{tree}}", fx.head)])
        .trim()
        .to_owned();
    let replacement = fx
        .git(&["commit-tree", &tree, "-m", "replacement"])
        .trim()
        .to_owned();
    fx.git(&["replace", &fx.base, &replacement]);
    fx.plan(&Plan::caught(&one_mutant("2:1: m")));
    let out = fx.start().run();
    assert_eq!(out.code, 0, "{}", out.all());
    let diff = only(run_files(&fx.artifacts, "diff.patch"));
    let expected = fx.git(&[
        "--no-replace-objects",
        fixture::DIFF[0],
        fixture::DIFF[1],
        &fx.base,
        &fx.head,
        "--",
        SOURCE,
    ]);
    assert!(!expected.is_empty());
    assert_eq!(fs::read_to_string(diff).expect("UTF-8"), expected);
}

#[test]
fn the_user_diff_settings_and_hooks_leave_the_patch_and_the_worktree_unchanged() {
    use crate::stand_in::executable;
    let fx = Fixture::new("diff-settings");
    let mut lines: Vec<String> = (1..31)
        .map(|n| {
            if n % 7 == 0 {
                String::new()
            } else {
                format!("line {n}")
            }
        })
        .collect();
    let mut moved: Vec<String> = (1..21).map(|n| format!("moved {n}")).collect();
    fx.write(
        &format!("{SOURCE}/long.rs"),
        &format!("{}\n", lines.join("\n")),
    );
    fx.write(
        &format!("{SOURCE}/old.rs"),
        &format!("{}\n", moved.join("\n")),
    );
    let base = fx.commit("long file");
    lines[9] = "changed 10".to_owned();
    lines[21] = "changed 22".to_owned();
    moved[4] = "edited 5".to_owned();
    fx.write(
        &format!("{SOURCE}/long.rs"),
        &format!("{}\n", lines.join("\n")),
    );
    fs::remove_file(fx.repo.join(SOURCE).join("old.rs")).expect("the old file is removed");
    fx.write(
        &format!("{SOURCE}/zz.rs"),
        &format!("{}\n", moved.join("\n")),
    );
    let head = fx.commit("two hunks and a rename");
    let expected = fx.git(&[
        fixture::DIFF[0],
        fixture::DIFF[1],
        &base,
        &head,
        "--",
        SOURCE,
    ]);
    assert_eq!(
        expected.matches("\n@@ ").count(),
        3,
        "the clean patch holds three hunks"
    );
    assert!(expected.contains("rename to crates/kestrike/src/zz.rs"));
    assert!(expected.find("long.rs") < expected.find("zz.rs"));
    for (name, body) in [
        ("convert", r#"tr a-z A-Z < "$1""#),
        ("external", "echo EXTERNAL"),
    ] {
        let script = fx.state.join(name);
        executable(&script, &format!("#!/bin/sh\n{body}\n"));
    }
    fs::write(fx.state.join("order"), format!("{SOURCE}/zz.rs\n"))
        .expect("the order file is written");
    let config = format!(
        "[color]\n    ui = always\n    diff = always\n[diff]\n    noprefix = true\n    mnemonicPrefix = true\n    \
         external = {}\n    algorithm = patience\n    context = 10\n    interHunkContext = 20\n    \
         suppressBlankEmpty = true\n    renames = false\n    orderFile = {}\n[diff \"conv\"]\n    textconv = {}\n\
         [core]\n    bigFileThreshold = 1\n    abbrev = 7\n",
        fx.state.join("external").display(),
        fx.state.join("order").display(),
        fx.state.join("convert").display()
    );
    fs::write(fx.state.join("gitconfig"), config).expect("the user configuration is written");
    fs::write(fx.repo.join(".git/info/attributes"), "*.rs diff=conv\n")
        .expect("the attributes are written");
    let hook = fx.repo.join(".git/hooks/post-checkout");
    executable(
        &hook,
        &format!(
            "#!/bin/sh\ntouch {}\n",
            shell_word(&fx.state.join("hooked"))
        ),
    );
    // The hook writes its mark when started by its path, so the mark's absence behind the run shows
    // that the worktree add started no hook.
    let hooked = fx.state.join("hooked");
    let control = std::process::Command::new(&hook)
        .status()
        .expect("the hook starts");
    assert!(control.success(), "the hook ends with status 0: {control}");
    assert!(hooked.exists(), "the hook writes its mark where it runs");
    fs::remove_file(&hooked).expect("the mark is removed");
    let name = format!("{SOURCE}/long.rs:10:1: m");
    fx.plan(&Plan::caught(&listed(
        &format!("{SOURCE}/long.rs"),
        &[name],
    )));
    let env = fixture::with(&fx.env, &[("GIT_DIFF_OPTS", OsStr::new("--unified=0"))]);
    let out = fx.start().base(&base).head(&head).env(env).run();
    assert_eq!(out.code, 0, "{}", out.all());
    let diff = only(run_files(&fx.artifacts, "diff.patch"));
    assert_eq!(fs::read_to_string(diff).expect("UTF-8"), expected);
    assert!(
        !fx.state.join("hooked").exists(),
        "the worktree add runs no hook"
    );
}

#[test]
fn a_shard_applies_the_limit_to_its_slice_and_records_k_and_n() {
    let fx = Fixture::new("shard");
    let names: Vec<String> = (0..5)
        .map(|n| format!("{SOURCE}/lib.rs:{n}:1: m"))
        .collect();
    fx.plan(&Plan {
        host: Some("x86_64-unknown-linux-gnu"),
        ..Plan::caught(&listed(&lib_rs(), &names))
    });
    assert_eq!(fx.start().args(["--max-mutants", "2"]).run().code, 2);
    let sliced = fx
        .start()
        .args(["--max-mutants", "2", "--shard", "0/2"])
        .run();
    assert_eq!(
        sliced.code,
        2,
        "a three-mutant slice is above the limit: {}",
        sliced.all()
    );
    assert!(fx.builds().is_empty());
    let out = fx
        .start()
        .args(["--max-mutants", "2", "--shard", "1/2"])
        .run();
    assert_eq!(out.code, 0, "{}", out.all());
    let line = format!(
        "mutants: {} against {} on x86_64, shard 1/2: 2 listed, 2 caught, 0 missed, 0 timeout, 0 unviable; complete",
        short(&fx.head),
        short(&fx.base)
    );
    assert_eq!(out.lines()[0], line);
    let report = fx.report(Some(&out));
    assert_eq!(
        kestrike_tools::json::text(get(&report, "shard")),
        r#"{"k":1,"n":2}"#
    );
    assert_eq!(string(get(&report, "machine")), "x86_64");
    let Value::Array(entries) = get(&report, "mutants") else {
        panic!("mutants is an array")
    };
    let kept: Vec<String> = entries
        .iter()
        .map(|entry| match entry {
            Value::Object(entry) => string(get(entry, "name")),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(kept, names[3..]);
    let calls = fx.calls();
    for call in &calls[calls.len() - 2..] {
        assert_eq!(call.value("--shard"), "1/2");
    }
}

#[test]
fn a_head_configuration_and_a_listing_that_are_not_utf_8_read_as_the_runner_reads_them() {
    let fx = Fixture::new("not-utf-8-files");
    let config = [b"# \xff a comment\n".as_slice(), fixture::CONFIG.as_bytes()].concat();
    fs::write(fx.repo.join(".cargo/mutants.toml"), &config).expect("the configuration is written");
    fx.write(
        &lib_rs(),
        "pub fn one() -> u32 { 1 }\npub fn three() -> u32 { 3 }\n",
    );
    let head = fx.commit("a configuration that is not UTF-8");
    fs::write(fx.repo.join(".cargo/mutants.toml"), fixture::CONFIG)
        .expect("the invoking checkout's copy");
    fx.plan(&Plan::caught(&one_mutant("2:1: m")));
    let out = fx.start().base(&fx.head).head(&head).run();
    assert_eq!(
        out.code,
        0,
        "the head's configuration is decoded with replacement: {}",
        out.all()
    );
    let report = fx.report(Some(&out));
    assert_eq!(string(get(&report, "debug_assertions")), "false");
    assert_eq!(
        string(get(&report, "config_sha256")),
        sha256(&config),
        "the digest is of the raw bytes"
    );
    fx.clear();
    fx.plan(&Plan {
        raw_listing: Some(b"\xff".to_vec()),
        ..Plan::new(&one_mutant("2:1: m"), &[])
    });
    let out = fx.start().base(&fx.head).head(&head).run();
    assert_eq!(out.code, 1, "{}", out.all());
    let found = reason(&fx.report(Some(&out))).unwrap_or_default();
    assert!(
        found.starts_with("the listing does not parse: "),
        "a listing that is not UTF-8: {found}"
    );
    assert!(fx.builds().is_empty());
}

/// Wrappers named `cargo` and `git` stand first on `PATH` and append the path each was started by,
/// with its arguments, to one file. Behind an entry that ends in a slash, and behind an empty
/// entry, which the run joins to the invoking directory for Cargo, each wrapper reads one path at
/// every start. The case holds the run's eleven starts in their order, each by its path and its
/// role: Cargo at its two probes, its listing and its run, and Git at the read of the top, the
/// check of the head and of the base, the diff, and the worktree's addition, removal and listing.
/// The path behind the entry that ends in a slash holds one slash.
///
/// A trailing NUL terminates the final field. When the first `PATH` entry ends in `/`, the
/// tool receives a test argument beginning with a line feed; NUL delimiters preserve the leading
/// line feed in the recorded Cargo argument.
#[test]
fn a_wrapper_on_the_path_is_started_by_one_spelling_at_each_probe_and_each_run() {
    for empty in [false, true] {
        let fx = Fixture::new("one-spelling");
        fx.plan(&Plan::caught(&one_mutant("2:1: m")));
        let first = if empty {
            fx.repo.clone()
        } else {
            fx.state.join("first")
        };
        if !empty {
            fs::create_dir(&first).expect("the directory is made");
        }
        let record = "printf '%s\\0' \"$#\" \"$0\" \"$@\" >> \"$NAMES\"";
        fixture::executable(
            &first.join("cargo"),
            &delegating(true, record, "REAL_CARGO"),
        );
        fixture::executable(&first.join("git"), &delegating(true, record, "REAL_GIT"));
        let names = fx.state.join("names");
        let path = fx
            .env
            .iter()
            .find(|(name, _)| name == "PATH")
            .map(|(_, value)| value.clone())
            .expect("the fixture's environment holds PATH");
        let mut joined = if empty {
            std::ffi::OsString::new()
        } else {
            let mut entry = first.clone().into_os_string();
            entry.push("/");
            entry
        };
        joined.push(":");
        joined.push(path);
        let env = fixture::with(
            &fx.env,
            &[
                ("PATH", &joined),
                ("NAMES", names.as_os_str()),
                ("REAL_CARGO", fx.cargo.as_os_str()),
                ("REAL_GIT", fx.real_git().as_os_str()),
            ],
        );
        let mut start = fx.start().env(env).args(["--cargo", "cargo"]);
        if !empty {
            start = start.args(["--tests=--lib '\nfed'"]);
        }
        let out = start.run();
        assert_eq!(out.code, 0, "{empty}: {}", out.all());
        let recorded = fs::read_to_string(&names).expect("the wrappers recorded their starts");
        assert!(
            recorded.ends_with('\0'),
            "the last record ends in a NUL: {recorded:?}"
        );
        let absolute = |name: &str| first.join(name).to_string_lossy().into_owned();
        let (cargo, git) = if empty {
            // The run joins the empty entry to the invoking directory as the kernel names it.
            let here = fs::canonicalize(&first).expect("the invoking directory resolves");
            let cargo = here.join("cargo").to_string_lossy().into_owned();
            (cargo, "./git".to_owned())
        } else {
            (absolute("cargo"), absolute("git"))
        };
        // A record holds the count of a wrapper's arguments, the path it was started by and
        // each argument, each behind a NUL. Its role is the command behind Git's leading `-C`
        // and `-c` pairs.
        let role = |fields: &[&str]| -> String {
            let mut rest = &fields[1..];
            while let [flag, _, tail @ ..] = rest
                && ["-C", "-c"].contains(flag)
            {
                rest = tail;
            }
            match rest {
                ["rev-parse", "--show-toplevel"] => "top".to_owned(),
                ["rev-parse", "--verify", .., revision] => format!("verify {revision}"),
                ["--no-optional-locks", "status", ..] => "status".to_owned(),
                ["diff", "--text", ..] => "diff".to_owned(),
                ["worktree", act, ..] => format!("worktree {act}"),
                ["mutants", "--version"] => "version".to_owned(),
                ["-vV"] => "-vV".to_owned(),
                ["mutants", "--list", ..] => "list".to_owned(),
                ["mutants", "--in-place", ..] => "run".to_owned(),
                other => format!("{other:?}"),
            }
        };
        let mut fields: Vec<&str> = recorded.split_terminator('\0').collect();
        let mut found: Vec<(&str, String)> = Vec::new();
        let mut run: Vec<&str> = Vec::new();
        while let [count, rest @ ..] = fields.as_slice() {
            let held: usize = count.parse().expect("a record opens with a count");
            let (record, behind) = rest.split_at(held + 1);
            found.push((record[0], role(record)));
            if role(record) == "run" {
                run = [&[*count], record].concat();
            }
            fields = behind.to_vec();
        }
        let expected = [
            (&git, "top".to_owned()),
            (&git, format!("verify {}^{{commit}}", fx.head)),
            (&git, format!("verify {}^{{commit}}", fx.base)),
            (&cargo, "version".to_owned()),
            (&cargo, "-vV".to_owned()),
            (&git, "verify HEAD^{commit}".to_owned()),
            (&git, "status".to_owned()),
            (&git, "diff".to_owned()),
            (&git, "worktree add".to_owned()),
            (&cargo, "list".to_owned()),
            (&cargo, "run".to_owned()),
            (&git, "worktree remove".to_owned()),
            (&git, "worktree list".to_owned()),
        ]
        .map(|(program, role)| (program.as_str(), role));
        assert_eq!(found, expected, "{empty}: {recorded}");
        if !empty {
            let (diff, output) = (run[7], run[9]);
            let whole = [
                "11",
                cargo.as_str(),
                "mutants",
                "--in-place",
                "-p",
                "kestrike",
                "--in-diff",
                diff,
                "--output",
                output,
                "--",
                "--lib",
                "\nfed",
            ];
            assert_eq!(run, whole, "the run's record, whole");
        }
    }
}
