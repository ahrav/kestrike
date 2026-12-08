//! `pins` prints the registry entries of a credited run, `derive` prints the report and the receipt to
//! standard output alone, `profile-cases` and `model-files` list the checkout's cases and model files,
//! and a usage fault exits 2.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::path::Path;

use kestrike_tools::json::{self, Value};

use super::fixture::{
    Fixture, Ran, checkout, completes, get, int, member, parsed, put, ran, text, texts,
};

fn run(fixture: &Fixture, words: &[&str]) -> Ran {
    let words: Vec<OsString> = words.iter().map(OsString::from).collect();
    ran(&mut fixture.command(&words))
}

fn evidence(fixture: &Fixture) -> &str {
    fixture.evidence.to_str().expect("UTF-8")
}

/// `entries` panics where a line of `ran`'s standard output lacks the four-space indent or reads as
/// no single JSON member.
fn entries(ran: &Ran) -> Vec<(String, Value)> {
    let out = ran.out();
    let body = out.strip_suffix('\n').expect("the output ends a line");
    body.split(",\n")
        .map(|line| {
            let pair = line.strip_prefix("    ").expect("the line's indent");
            let Value::Object(object) = parsed(format!("{{{pair}}}").as_bytes()) else {
                panic!("{pair} reads as a member");
            };
            let [(name, entry)] = &object.iter().collect::<Vec<_>>()[..] else {
                panic!("{pair} holds one member");
            };
            (name.to_string(), entry.clone())
        })
        .collect()
}

fn listing(directory: &Path) -> BTreeSet<String> {
    fs::read_dir(directory)
        .expect("the directory lists")
        .map(|entry| {
            let entry = entry.expect("the directory lists");
            entry.file_name().to_str().expect("UTF-8").to_owned()
        })
        .collect()
}

/// `pins` on a healthy `pr` run prints the registry's entry of each `pr` case in name order, and a
/// completing case's entry carries the `distinct` count of its `tlc.log`. `pins` prints a count that
/// differs from the registry's pin, where `judge` refuses that count as a mismatch.
#[test]
fn pins_prints_the_registry_entry_of_each_credited_case() {
    let mut fixture = Fixture::new();
    fixture.write();
    let printed = run(&fixture, &["pins", "--evidence", evidence(&fixture)]);
    assert_eq!((printed.code, printed.err()), (Some(0), String::new()));
    let listed = entries(&printed);
    let names: Vec<String> = listed.iter().map(|(name, _)| name.clone()).collect();
    assert_eq!(names, checkout().names("pr"));
    let declared = member(&checkout().registry, "cases");
    for (name, entry) in &listed {
        let pin = get(entry, "distinct");
        if completes(checkout().case(name)) {
            assert_eq!(pin, Some(&int(checkout().pinned(name))), "{name}");
        } else {
            assert_eq!(pin, None, "{name}");
        }
        let sorted = json::line_sorted(member(declared, name));
        assert_eq!(json::line_sorted(entry), sorted, "{name}");
    }
    let pinned = checkout().pinned("put");
    fixture.rewrite("put", "tlc.log", |log| {
        log.replacen(
            &format!(", {pinned} distinct states found"),
            &format!(", {} distinct states found", pinned + 1),
            1,
        )
    });
    let states = texts(&[&(pinned + 3).to_string(), &(pinned + 1).to_string()]);
    put(fixture.result("put"), "states", states);
    fixture.write();
    let printed = run(&fixture, &["pins", "--evidence", evidence(&fixture)]);
    assert_eq!(printed.code, Some(0), "{printed}");
    let (_, entry) = entries(&printed)
        .into_iter()
        .find(|(name, _)| name == "put")
        .expect("put's entry");
    assert_eq!(member(&entry, "distinct"), &int(pinned + 1));
    fixture.judged().refused(1, "the registry pins");
}

#[test]
fn pins_refuses_a_run_without_a_profile_or_a_credit() {
    let mut fixture = Fixture::new();
    let refused = |fixture: &mut Fixture, code: i32, words: &str| {
        fixture.write();
        let printed = run(fixture, &["pins", "--evidence", evidence(fixture)]);
        assert_eq!(
            (printed.code, printed.out()),
            (Some(code), String::new()),
            "{printed}"
        );
        let err = printed.err();
        assert!(
            err.starts_with(&format!("judge-tlc: {words}")),
            "{err:?} holds {words:?}"
        );
        assert_eq!(err.lines().count(), 1, "{err:?}");
    };
    let argv = fixture.argv.as_mut().expect("a command");
    argv.retain(|word| word != "--tier" && word != "pr");
    refused(
        &mut fixture,
        2,
        "the lane recorded no runner command with a profile: [",
    );
    fixture.argv = None;
    refused(&mut fixture, 2, "the lane recorded no runner command: ");
    fixture.reset();
    fixture.exit = 124;
    refused(&mut fixture, 3, "the run was interrupted (exit 124)");
    fixture.reset();
    let expected = checkout().case("put").expected.clone();
    put(fixture.result("NoPublication"), "expected", text(&expected));
    refused(&mut fixture, 1, "NoPublication exited");
}

fn derived(fixture: &Fixture, words: &[&str]) -> Value {
    let before = listing(&fixture.evidence);
    let printed = run(fixture, words);
    assert_eq!((printed.code, printed.err()), (Some(0), String::new()));
    let pair = parsed(&printed.stdout);
    assert_eq!(printed.out(), json::line_sorted(&pair) + "\n");
    let Value::Object(members) = &pair else {
        panic!("derive prints an object");
    };
    let keys: Vec<String> = members.iter().map(|(key, _)| key.to_string()).collect();
    assert_eq!(keys, ["receipt", "report"]);
    assert_eq!(listing(&fixture.evidence), before);
    pair
}

/// `derive` prints the report and the receipt `judge` writes, on one line with sorted keys, and leaves
/// the evidence directory's entries as they stand; `judge` on the same evidence adds `report.json` and
/// `receipt.json`. Without `--revision` the receipt's `revision` is null.
#[test]
fn derive_prints_the_judgment_and_leaves_the_evidence_as_it_stands() {
    let mut fixture = Fixture::new();
    fixture.write();
    let pair = derived(
        &fixture,
        &[
            "derive",
            "--profile",
            "pr",
            "--evidence",
            evidence(&fixture),
        ],
    );
    assert_eq!(member(member(&pair, "receipt"), "revision"), &Value::Null);
    let words = fixture.words("derive");
    let words: Vec<&str> = words
        .iter()
        .map(|word| word.to_str().expect("UTF-8"))
        .collect();
    let pair = derived(&fixture, &words);
    let receipt = member(&pair, "receipt");
    assert_eq!(member(receipt, "revision"), &text(super::fixture::REVISION));
    assert_eq!(get(member(receipt, "inputs"), "report.json"), None);
    let before = listing(&fixture.evidence);
    let judged = fixture.judged();
    let added: BTreeSet<String> = listing(&fixture.evidence)
        .difference(&before)
        .cloned()
        .collect();
    assert_eq!(
        added,
        BTreeSet::from(["receipt.json", "report.json"].map(str::to_owned))
    );
    let report = member(&pair, "report");
    assert_eq!(json::line_sorted(report), json::line_sorted(&judged.report));
    assert_eq!(member(report, "code"), &int(0));
}

/// `derive` on a run the judgment refuses exits 0 with an empty standard error and prints the refusal
/// as the report's code and reason.
#[test]
fn derive_prints_a_refused_run_s_report_at_exit_0() {
    let mut fixture = Fixture::new();
    fixture.exit = 124;
    fixture.write();
    let words = fixture.words("derive");
    let words: Vec<&str> = words
        .iter()
        .map(|word| word.to_str().expect("UTF-8"))
        .collect();
    let pair = derived(&fixture, &words);
    let (report, receipt) = (member(&pair, "report"), member(&pair, "receipt"));
    assert_eq!(member(report, "code"), &int(3));
    assert_eq!(member(report, "verdict"), &text("incomplete"));
    assert_eq!(member(report, "credited"), &Value::Bool(false));
    let reason = text("the run was interrupted (exit 124)");
    assert_eq!(member(report, "reason"), &reason);
    assert_eq!(member(receipt, "completion"), &text("timeout"));
    assert_eq!(member(receipt, "executed"), &Value::Array(Vec::new()));
}

fn printed_lines(fixture: &Fixture, words: &[&str]) -> Vec<String> {
    let printed = run(fixture, words);
    assert_eq!((printed.code, printed.err()), (Some(0), String::new()));
    let out = printed.out();
    assert!(out.ends_with('\n'), "{out:?}");
    out.lines().map(str::to_owned).collect()
}

/// `profile-cases` prints a profile's case names in name order, one a line: `pr` the `pr` tier's and
/// `scheduled` both tiers'.
#[test]
fn profile_cases_prints_the_names_of_the_profile_s_tiers() {
    let fixture = Fixture::new();
    let pr = checkout().names("pr");
    assert_eq!(
        printed_lines(&fixture, &["profile-cases", "--profile", "pr"]),
        pr
    );
    let mut both = pr;
    both.extend(checkout().names("scheduled"));
    both.sort();
    let scheduled = printed_lines(&fixture, &["profile-cases", "--profile", "scheduled"]);
    assert_eq!(scheduled, both);
}

/// `model-files` prints, one a line in name order, each path under `tla/` relative to the top whose
/// name ends in `.tla` or `.cfg`, plus the runner `tla/check.py`.
#[test]
fn model_files_prints_the_committed_model_files_relative_to_the_top() {
    let fixture = Fixture::new();
    let listed = printed_lines(&fixture, &["model-files"]);
    let mut names: Vec<String> = listing(&checkout().top.join("tla"))
        .into_iter()
        .filter(|name| name.ends_with(".tla") || name.ends_with(".cfg") || name == "check.py")
        .map(|name| format!("tla/{name}"))
        .collect();
    names.sort();
    assert_eq!(listed, names);
    for model in checkout().committed.keys() {
        assert!(listed.contains(&format!("tla/{model}")), "{model}");
    }
    for path in &listed {
        assert!(checkout().top.join(path).is_file(), "{path}");
    }
}

/// The command word `verdict` and `judge` without `--profile` each exit 2 with standard output empty
/// and the evidence holding no `report.json`; `judge` with `--profile pr` on the same evidence writes
/// `report.json`.
#[test]
fn a_usage_fault_exits_2_before_the_evidence_is_read() {
    let mut fixture = Fixture::new();
    fixture.write();
    let faulted = |words: &[&str], text: &str| {
        let printed = run(&fixture, words);
        assert_eq!(
            (printed.code, printed.out()),
            (Some(2), String::new()),
            "{printed}"
        );
        assert!(printed.err().contains(text), "{printed}");
        assert!(!fixture.evidence.join("report.json").exists());
    };
    let choices = "argument command: invalid choice: 'verdict' (choose from 'identity', 'judge', \
                   'pins', 'derive', 'profile-cases', 'model-files')";
    faulted(&["verdict", "--evidence", evidence(&fixture)], choices);
    let needs = "judge needs its arguments; see the usage";
    faulted(
        &["judge", "--evidence", evidence(&fixture), "--revision", "0"],
        needs,
    );
    let printed = run(
        &fixture,
        &[
            "judge",
            "--profile",
            "pr",
            "--evidence",
            evidence(&fixture),
            "--revision",
            "0",
        ],
    );
    assert_eq!(printed.code, Some(0), "{printed}");
    assert!(fixture.evidence.join("report.json").is_file());
}
