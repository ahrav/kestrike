//! `pins` prints the registry entries of a credited run, `derive` prints the report and the receipt to
//! standard output alone, `profile-cases` and `model-files` list the checkout's cases and model files,
//! and a usage fault exits 2.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use kestrike_tools::json::{self, Value};

use super::fixture::{
    Fixture, Ran, checkout, copied, get, int, member, parsed, put, ran, text, texts,
};

fn run(fixture: &Fixture, words: &[&str]) -> Ran {
    let words: Vec<OsString> = words.iter().map(OsString::from).collect();
    ran(&mut fixture.command(&words))
}

fn evidence(fixture: &Fixture) -> &str {
    fixture.evidence.to_str().expect("UTF-8")
}

fn made(path: &Path) {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// `committed` maps each case name of the registry's `cases` to its line in `top`'s
/// `verification/tlc/expected.json` with any trailing comma removed.
fn committed(top: &Path) -> BTreeMap<String, String> {
    let path = top.join("verification/tlc/expected.json");
    let held = fs::read_to_string(&path).expect("the registry reads");
    let (_, body) = held
        .split_once("\n  \"cases\": {\n")
        .expect("the registry holds its cases");
    body.lines()
        .take_while(|line| line.starts_with("    \""))
        .map(|line| {
            let line = line.strip_suffix(',').unwrap_or(line);
            let (name, _) = line[5..].split_once("\": ").expect("the line names a case");
            (name.to_owned(), line.to_owned())
        })
        .collect()
}

fn printed_pins(lines: &BTreeMap<String, String>) -> String {
    let names = checkout().names("pr");
    let listed: Vec<&str> = names.iter().map(|name| lines[name].as_str()).collect();
    listed.join(",\n") + "\n"
}

/// `snapshot` records `None` for an entry that `fs::read` fails to read, a directory among them.
fn snapshot(directory: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
    fs::read_dir(directory)
        .expect("the directory lists")
        .map(|entry| {
            let entry = entry.expect("the directory lists");
            let name = entry.file_name().to_str().expect("UTF-8").to_owned();
            (name, fs::read(entry.path()).ok())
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

/// `pins` on a healthy `pr` run prints the committed registry line of each `pr` case in name order, so
/// the layout of each entry is the registry's own. A completing case's entry carries the `distinct`
/// count of its `tlc.log`: `pins` prints a count that differs from the registry's pin, where `judge`
/// refuses that count as a mismatch.
#[test]
fn pins_prints_the_registry_entry_of_each_credited_case() {
    let mut fixture = Fixture::new();
    fixture.write();
    let printed = run(&fixture, &["pins", "--evidence", evidence(&fixture)]);
    assert_eq!((printed.code, printed.err()), (Some(0), String::new()));
    let mut lines = committed(&checkout().top);
    assert_eq!(printed.out(), printed_pins(&lines));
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
    let line = lines.get_mut("put").expect("put's line");
    let count = format!("\"distinct\": {pinned}}}");
    assert!(line.ends_with(&count), "{line}");
    *line = line.replacen(&count, &format!("\"distinct\": {}}}", pinned + 1), 1);
    assert_eq!(printed.out(), printed_pins(&lines));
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
    fixture.write();
    let argv = fixture.evidence.join("tlc.argv");
    fs::write(&argv, b"\xff\n").expect("the command is written");
    let printed = run(&fixture, &["pins", "--evidence", evidence(&fixture)]);
    let undecodable =
        "judge-tlc: the lane recorded no runner command: the bytes are not UTF-8 from byte 0\n";
    assert_eq!(
        (printed.code, printed.out(), printed.err()),
        (Some(2), String::new(), undecodable.to_owned()),
    );
    fixture.reset();
    fixture.exit = 124;
    refused(&mut fixture, 3, "the run was interrupted (exit 124)");
    fixture.reset();
    let expected = checkout().case("put").expected.clone();
    put(fixture.result("NoPublication"), "expected", text(&expected));
    refused(&mut fixture, 1, "NoPublication exited");
}

fn derived(fixture: &Fixture, words: &[&str]) -> Value {
    let before = snapshot(&fixture.evidence);
    let printed = run(fixture, words);
    assert_eq!((printed.code, printed.err()), (Some(0), String::new()));
    let pair = parsed(&printed.stdout);
    assert_eq!(printed.out(), json::line_sorted(&pair) + "\n");
    let Value::Object(members) = &pair else {
        panic!("derive prints an object");
    };
    let keys: Vec<String> = members.iter().map(|(key, _)| key.to_string()).collect();
    assert_eq!(keys, ["receipt", "report"]);
    assert_eq!(snapshot(&fixture.evidence), before);
    pair
}

/// `scratch_top` copies the models, the registry and the receipt's committed inputs of the checkout
/// into `top` under the fixture's root and sets `fixture.top` to that path.
fn scratch_top(fixture: &mut Fixture) -> PathBuf {
    let top = fixture.scratch("top");
    for folder in ["tla", "verification/tlc", "scripts"] {
        let parent = Path::new(folder).parent().expect("a parent");
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(top.join(parent))
            .expect("the folder is made");
        if folder != "tla" {
            DirBuilder::new()
                .mode(0o700)
                .create(top.join(folder))
                .expect("the folder is made");
        }
    }
    for path in [
        "tla",
        "verification/tlc/expected.json",
        "verification/obligations.json",
        "scripts/test-inventory.json",
        "scripts/test-registry.json",
    ] {
        copied(&checkout().top.join(path), &top.join(path));
    }
    fixture.top = top.clone();
    top
}

/// `pins` checks the registry's static contract and derives each case's entry from the runner, so on
/// a top whose registry drops a case's entry or changes a case's outcome `pins` prints the entry of
/// every `pr` case, while `judge` on the same top refuses the registry as drift.
#[test]
fn pins_leaves_out_the_comparison_with_the_cases_map() {
    let mut fixture = Fixture::new();
    let top = scratch_top(&mut fixture);
    let wanted = printed_pins(&committed(&checkout().top));
    let registry = top.join("verification/tlc/expected.json");
    let held = fs::read_to_string(&registry).expect("the registry reads");
    let lines = committed(&top);
    let dropped = format!("{},\n", lines["NoPublication"]);
    let outcome = "\"outcome\": \"Error: Invariant DevNoBlankDevice is violated.\"";
    let edits = [
        (
            "an entry removed",
            held.replacen(&dropped, "", 1),
            "the registry's cases omit ['NoPublication'] and add []",
        ),
        (
            "an outcome changed",
            held.replacen(
                outcome,
                "\"outcome\": \"Error: Invariant Other is violated.\"",
                1,
            ),
            "DevNoBlankDevice: the registry declares outcome 'Error: Invariant Other is violated.', \
             the runner 'Error: Invariant DevNoBlankDevice is violated.'",
        ),
    ];
    for (label, edited, named) in edits {
        eprintln!("row: {label}");
        assert_ne!(edited, held, "{label}");
        fs::write(&registry, &edited).expect("the registry writes");
        fixture.write();
        let printed = run(&fixture, &["pins", "--evidence", evidence(&fixture)]);
        assert_eq!((printed.code, printed.err()), (Some(0), String::new()));
        assert_eq!(printed.out(), wanted, "{label}");
        fixture.judged().refused(2, named);
    }
}

/// `derive` prints the report and the receipt `judge` writes, on one line with sorted keys, and leaves
/// the evidence directory's entries as they stand; `judge` on the same evidence adds `report.json` and
/// `receipt.json`.
#[test]
fn derive_prints_the_judgment_and_leaves_the_evidence_as_it_stands() {
    let mut fixture = Fixture::new();
    fixture.write();
    let before = snapshot(&fixture.evidence);
    let path = evidence(&fixture).to_owned();
    let unrevised = run(&fixture, &["judge", "--evidence", &path, "--revision", "0"]);
    let usage = unrevised
        .err()
        .strip_suffix("judge-tlc: error: judge needs its arguments; see the usage\n")
        .expect("a usage fault ends with its line")
        .to_owned();
    let needs = format!("{usage}judge-tlc: error: derive needs its arguments; see the usage\n");
    let omitted = ["derive", "--profile", "pr", "--evidence", &path];
    let empty = [
        "derive",
        "--profile",
        "pr",
        "--evidence",
        &path,
        "--revision",
        "",
    ];
    for words in [&omitted[..], &empty[..]] {
        let printed = run(&fixture, words);
        let streams = (printed.code, printed.out(), printed.err());
        assert_eq!(
            streams,
            (Some(2), String::new(), needs.clone()),
            "{words:?}"
        );
        assert_eq!(snapshot(&fixture.evidence), before, "{words:?}");
    }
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
    for name in ["report.json", "receipt.json"] {
        fs::write(fixture.evidence.join(name), format!("stale {name}\n")).expect("it writes");
    }
    derived(&fixture, &words);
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

#[test]
fn derive_reads_an_evidence_path_that_is_a_file_as_holding_no_optional_input() {
    let fixture = Fixture::new();
    let file = fixture.scratch("evidence-file");
    fs::write(&file, b"x").expect("the file is written");
    let words = fixture.words_at("derive", &file);
    let words: Vec<&str> = words
        .iter()
        .map(|word| word.to_str().expect("UTF-8"))
        .collect();
    let pair = derived(&fixture, &words);
    let (report, receipt) = (member(&pair, "report"), member(&pair, "receipt"));
    assert_eq!(member(report, "code"), &int(2));
    let inputs = member(receipt, "inputs");
    for name in [
        "verification/tlc/expected.json",
        "verification/obligations.json",
    ] {
        assert!(super::fixture::get(inputs, name).is_some(), "{name}");
    }
    let reason = kestrike_tools::python::str_of(member(report, "reason")).to_string();
    assert!(
        !reason.contains("a receipt input is unreadable"),
        "{reason}"
    );
}

fn printed_lines(fixture: &Fixture, words: &[&str]) -> Vec<String> {
    let printed = run(fixture, words);
    assert_eq!((printed.code, printed.err()), (Some(0), String::new()));
    let out = printed.out();
    assert_eq!(out.matches('\n').count(), 1, "{out:?}");
    assert!(out.ends_with('\n'), "{out:?}");
    match super::fixture::parsed(out.as_bytes()) {
        Value::Array(items) => items
            .iter()
            .map(|item| kestrike_tools::python::str_of(item).to_string())
            .collect(),
        other => panic!("{other:?} is a list"),
    }
}

/// `profile-cases` prints a profile's case names in name order as one JSON array on one line: `pr`
/// the `pr` tier's and `scheduled` both tiers'.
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

#[test]
fn model_files_prints_the_committed_model_files_relative_to_the_top() {
    let fixture = Fixture::new();
    let listed = printed_lines(&fixture, &["model-files"]);
    let mut names: Vec<String> = listing(&checkout().top.join("tla"))
        .into_iter()
        .filter(|name| name.ends_with(".tla") || name.ends_with(".cfg"))
        .map(|name| format!("tla/{name}"))
        .collect();
    names.sort();
    names.extend(
        kestrike_tools::judges::files("tla_check")
            .unwrap()
            .iter()
            .map(|path| format!("crates/kestrike-tools/{path}")),
    );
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
    let choices = "argument command: invalid choice: 'verdict' (choose from 'installed', 'identity', \
                   'judge', 'pins', 'derive', 'profile-cases', 'model-files')";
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

/// For an empty evidence directory, `judge` writes `report.json` and `receipt.json` and identifies
/// the missing `identity.json` in its stdout report; a missing directory and a directory at
/// `report.json` cause `judge` to leave the evidence path unchanged and report the output error on
/// stderr. Each run exits 2.
#[test]
fn judge_refuses_an_evidence_directory_it_cannot_read_or_write() {
    let fixture = Fixture::new();
    let judged = |evidence: &Path| {
        let words = fixture.words_at("judge", evidence);
        ran(&mut fixture.command(&words))
    };
    let empty = fixture.scratch("empty");
    made(&empty);
    let printed = judged(&empty);
    let record = empty.join("identity.json");
    let unread = format!(
        "unreadable {0}: [Errno 2] No such file or directory: '{0}'",
        record.display()
    );
    assert_eq!(printed.code, Some(2), "{printed}");
    assert_eq!(printed.err(), format!("judge-tlc: {unread}\n"));
    let report = parsed(&printed.stdout);
    assert_eq!(member(&report, "reason"), &text(&unread));
    assert_eq!(member(&report, "verdict"), &text("tool failure"));
    let written: BTreeSet<String> = snapshot(&empty).into_keys().collect();
    assert_eq!(
        written,
        BTreeSet::from(["receipt.json".into(), "report.json".into()])
    );
    let missing = fixture.scratch("missing");
    let printed = judged(&missing);
    let output = missing.join("report.json");
    let unwritten = format!(
        "judge-tlc: --output '{}' is not written: the sibling's create: No such file or directory\n",
        output.display()
    );
    assert_eq!(
        (printed.code, printed.out(), printed.err()),
        (Some(2), String::new(), unwritten)
    );
    assert!(!missing.exists());
    let planted = fixture.scratch("planted");
    made(&planted.join("report.json"));
    let printed = judged(&planted);
    let occupied = format!(
        "judge-tlc: --output '{}' names an existing entry that is not a regular file\n",
        planted.join("report.json").display()
    );
    assert_eq!(
        (printed.code, printed.out(), printed.err()),
        (Some(2), String::new(), occupied)
    );
    let left: BTreeSet<String> = snapshot(&planted).into_keys().collect();
    assert_eq!(left, BTreeSet::from(["report.json".into()]));
    assert!(planted.join("report.json").is_dir());
}
