//! Receipt replay compares tip diagnostics with those of each ref line's base.

use std::fs;
use std::path::Path;

use kestrike_tools::judges;
use kestrike_tools::tools::chaos_receipt_replay::completion;

use super::chaos_checks::{JUDGES, RUN, TOOL, contract};
use super::push::{Fixture, Run, executable, finished};

const REPLAY: &str = "bash scripts/tool.sh chaos-receipt-replay";

const UNBUILT: &str =
    "chaos/runs/run/run.json has system_build None, not 64 lowercase hexadecimal digits";

fn refused(run: &Run) -> Vec<&str> {
    run.failures()
        .into_iter()
        .filter_map(|line| line.strip_prefix(REPLAY)?.strip_prefix(": "))
        .collect()
}

fn counted(base: &str, tip: usize, held: usize) -> String {
    format!(
        "pre-push: {REPLAY}: refs/heads/x: remote base {}: diagnostics: tip {tip}, base {held}\n",
        &base[..12]
    )
}

/// The hook accepts an inherited diagnostic and reports the counts on stderr. Each ref line
/// compares with its own base.
#[test]
fn inherited_diagnostics_alone_pass() {
    let fx = Fixture::new();
    let clean = contract(&fx);
    let stale = fx.commit(&[("chaos/runs/run/run.json", "{}\n")]);
    let inherited = fx.commit(&[("chaos/survey.md", "s\n\n")]);
    let run = fx.push(&[(&inherited, &stale)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(
        run.stderr.contains(&counted(&stale, 1, 1)),
        "{}",
        run.stderr
    );
    assert_eq!(run.stdout, "", "{}", run.stderr);
    let input = format!(
        "HEAD {inherited} refs/heads/one {stale}\nHEAD {inherited} refs/heads/two {clean}\n"
    );
    let run = finished(fx.start(&input));
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    let expected = format!(
        "refs/heads/two: remote base {}: new: {UNBUILT}",
        &clean[..12]
    );
    assert_eq!(refused(&run), [expected], "{}", run.stderr);
}

/// The hook rejects the push when the run path or reported value changes, even if the tip and
/// base diagnostic counts match.
#[test]
fn a_new_stale_or_failed_receipt_refuses_at_an_equal_count() {
    let fx = Fixture::new();
    contract(&fx);
    fx.commit(&[("chaos/runs/run/run.json", "{}\n")]);
    let inherited = fx.commit(&[("chaos/survey.md", "s\n\n")]);
    for (files, diagnostic) in [
        (
            [
                ("chaos/runs/run/run.json", RUN),
                ("chaos/runs/other/run.json", "{}\n"),
            ],
            UNBUILT.replace("runs/run/", "runs/other/"),
        ),
        (
            [
                ("chaos/runs/run/run.json", "{\"system_build\": \"x\"}\n"),
                ("chaos/survey.md", "s\n\n\n"),
            ],
            UNBUILT.replace("None", "'x'"),
        ),
    ] {
        fx.git(&["checkout", "-q", "--detach", &inherited]);
        let moved = fx.commit(&files);
        let run = fx.push(&[(&moved, &inherited)]);
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        assert!(
            run.stderr.contains(&counted(&inherited, 1, 1)),
            "{}",
            run.stderr
        );
        let expected = format!(
            "refs/heads/x: remote base {}: new: {diagnostic}",
            &inherited[..12]
        );
        assert_eq!(refused(&run), [expected], "{}", run.stderr);
        assert_eq!(
            run.stdout,
            format!("chaos-receipt-replay: {diagnostic}\n{}", completion(1)),
            "{}",
            run.stderr
        );
        assert_eq!(fx.worktrees(), 1);
    }
}

/// A replay that exits with a scratch error refuses the push at the tip and at the base. The
/// replay resolves a relative `TMPDIR` in its own worktree: `chaos` lies inside the replayed tree,
/// and `scratch` exists in the tip's tree alone.
#[test]
fn an_incomplete_or_erroring_replay_refuses() {
    let mut fx = Fixture::new();
    contract(&fx);
    let stale = fx.commit(&[("chaos/runs/run/run.json", "{}\n")]);
    let tip = fx.commit(&[("chaos/survey.md", "s\n\n"), ("scratch/keep", "k\n")]);
    for (parent, expected) in [
        (
            "chaos",
            format!(
                "tip {}: incomplete replay output or unexpected exit Some(1)",
                &tip[..12]
            ),
        ),
        (
            "scratch",
            format!(
                "refs/heads/x: remote base {}: incomplete replay output or unexpected exit Some(1)",
                &stale[..12]
            ),
        ),
    ] {
        fx.set("TMPDIR", parent);
        let run = fx.push(&[(&tip, &stale)]);
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        assert_eq!(refused(&run), [expected], "{}", run.stderr);
        let stopped =
            format!("chaos-receipt-replay: the scratch tree cannot be made under {parent}: ");
        assert!(run.stderr.contains(&stopped), "{}", run.stderr);
        assert_eq!(fx.worktrees(), 1);
    }
}

/// The replay judges nothing where a receipt holds no key, where the ledger holds no rows and
/// where a run's record is no JSON. The hook rejects each push although the base prints the same
/// diagnostic.
#[test]
fn a_diagnostic_of_an_unjudged_tree_refuses_beside_an_equal_base_diagnostic() {
    for (path, text, diagnostic) in [
        (
            "chaos/receipts/run/row.json",
            "{}\n",
            "chaos/receipts/run/row.json cannot be replayed: no member 'key'",
        ),
        (
            "chaos/ledger.json",
            "[]\n",
            "cannot read chaos/project.yaml, chaos/ledger.json or chaos/: chaos/ledger.json: a \
             list holds no member 'invariants'",
        ),
        (
            "chaos/runs/run/run.json",
            "x\n",
            "chaos/runs/run/run.json cannot be read: expected a value at byte 0",
        ),
    ] {
        let fx = Fixture::new();
        contract(&fx);
        let unjudged = fx.commit(&[(path, text)]);
        let tip = fx.commit(&[("chaos/survey.md", "s\n\n")]);
        let run = fx.push(&[(&tip, &unjudged)]);
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        assert!(
            run.stderr.contains(&counted(&unjudged, 1, 1)),
            "{}",
            run.stderr
        );
        let expected = format!(
            "refs/heads/x: remote base {}: incomplete replay: {diagnostic}",
            &unjudged[..12]
        );
        assert_eq!(refused(&run), [expected], "{}", run.stderr);
    }
}

const LEDGER: &str =
    "{\"invariants\": [{\"id\": \"row-a\", \"judge\": \"chaos-judge-invariant row-a\"}]}\n";

const RECEIPT: &str = "{\"key\": {\"row\": \"row-a\", \"outcome\": \"held\", \"system_build\": \
\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\", \"detail\": \"d\"}, \
\"run\": {\"run_id\": \"run\", \"judged\": \"t\", \"interpreter\": \"i\"}}\n";

/// Each path the judges' digest covers, from the repository's top, with the text the build read.
fn judged_sources() -> Vec<(String, String)> {
    let package = Path::new(env!("CARGO_MANIFEST_DIR"));
    judges::files("chaos_judges")
        .expect("the build hashes the judges' directory")
        .iter()
        .map(|file| {
            let text = fs::read_to_string(package.join(file)).expect("a judged source reads");
            (judges::below_top(file), text)
        })
        .collect()
}

/// The tip holds the sources the image was built from and a receipt its judge writes otherwise.
/// The base differs from the tip in `Cargo.lock` and in one file of `chaos/` that the judge leaves
/// unread, and the hook accepts the diagnostic as inherited. A stand-in `bash` answers for the
/// contract check, since `scripts/tool.sh` is a judged source here.
/// At a tip whose judges' library differs from the image's, the judge refuses its start at both
/// arms, and the hook rejects the push.
#[test]
fn a_base_and_tip_that_differ_in_the_lockfile_alone_pass() {
    let fx = Fixture::new();
    executable(&fx.bin.join("bash"), &format!("#!/bin/sh\nshift\n{TOOL}"));
    contract(&fx);
    let sources = judged_sources();
    let text = |path: &str| {
        sources
            .iter()
            .find_map(|(held, text)| (held == path).then_some(text.as_str()))
    };
    let lock = text("Cargo.lock").unwrap_or("# a lock\n");
    let library = text(JUDGES).expect("the judges' digest covers their library's root");
    let mut files: Vec<(&str, &str)> = sources
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    files.push(("chaos/ledger.json", LEDGER));
    files.push(("chaos/receipts/run/row.json", RECEIPT));
    fx.commit(&files);
    let older = fx.commit(&[("Cargo.lock", &format!("{lock}# an older lock\n"))]);
    let tip = fx.commit(&[("Cargo.lock", lock), ("chaos/survey.md", "s\n\n")]);
    let run = fx.push(&[(&tip, &older)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(
        run.stderr.contains(&counted(&older, 1, 1)),
        "{}",
        run.stderr
    );
    let unbuilt = fx.commit(&[
        (JUDGES, &format!("{library}// A later line.\n")),
        ("chaos/survey.md", "s\n\n\n"),
    ]);
    let run = fx.push(&[(&unbuilt, &tip)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(run.stderr.contains(&counted(&tip, 1, 1)), "{}", run.stderr);
    let start = format!(
        "refs/heads/x: remote base {}: incomplete replay: chaos/receipts/run/row.json has no \
         receipt of its judge to compare with on chaos/runs/run: ",
        &tip[..12]
    );
    let [failure] = refused(&run)[..] else {
        panic!("one failure names the replay: {}", run.stderr);
    };
    assert!(
        failure.starts_with(&start)
            && failure.contains("the judge was not built from the sources its tree holds"),
        "{}",
        run.stderr
    );
}

/// The base's receipt differs from the one its judge writes, and each tip changes that receipt and
/// keeps one diagnostic: the first stores another outcome, so the diagnostic names other fields,
/// and the second moves the receipt to another run's directory. The hook rejects both.
#[test]
fn a_changed_or_moved_stale_receipt_refuses_at_an_equal_count() {
    let fx = Fixture::new();
    executable(&fx.bin.join("bash"), &format!("#!/bin/sh\nshift\n{TOOL}"));
    contract(&fx);
    let sources = judged_sources();
    let mut files: Vec<(&str, &str)> = sources
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    files.push(("chaos/ledger.json", LEDGER));
    files.push(("chaos/receipts/run/row.json", RECEIPT));
    let stale = fx.commit(&files);
    let differs = |receipt: &str, outcome: &str| {
        format!(
            "chaos/receipts/{receipt}/row.json differs in key.command, key.defect, key.detail, \
             key.evidence, key.harness, key.judge, key.mode, {outcome}key.rows, key.scenario, \
             key.system_build, run.run_id, run.started from the receipt its judge writes on \
             chaos/runs/run; the judge exits 2 with \"row-a: invalid: chaos/ledger.json is \
             unreadable: KeyError: 'scenarios'\""
        )
    };
    let inherited = fx.commit(&[("chaos/survey.md", "s\n\n")]);
    let run = fx.push(&[(&inherited, &stale)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(
        run.stderr.contains(&counted(&stale, 1, 1)),
        "{}",
        run.stderr
    );
    fx.git(&["checkout", "-q", "--detach", &stale]);
    let changed = fx.commit(&[(
        "chaos/receipts/run/row.json",
        &RECEIPT.replace("held", "invalid"),
    )]);
    fx.git(&["checkout", "-q", "--detach", &stale]);
    fx.git(&["rm", "-q", "--", "chaos/receipts/run/row.json"]);
    let moved = fx.commit(&[("chaos/receipts/other/row.json", RECEIPT)]);
    for (tip, diagnostic) in [
        (changed, differs("run", "")),
        (moved, differs("other", "key.outcome, ")),
    ] {
        let run = fx.push(&[(&tip, &stale)]);
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        assert!(
            run.stderr.contains(&counted(&stale, 1, 1)),
            "{}",
            run.stderr
        );
        let expected = format!(
            "refs/heads/x: remote base {}: new: {diagnostic}",
            &stale[..12]
        );
        assert_eq!(refused(&run), [expected], "{}", run.stderr);
        assert_eq!(
            run.stdout,
            format!("chaos-receipt-replay: {diagnostic}\n{}", completion(1)),
            "{}",
            run.stderr
        );
    }
}

/// The base's replay judges nothing of a receipt, of the tree or of a run, and the tip, which
/// repairs the file, prints no diagnostic. The hook rejects each push: a base the replay did not
/// judge is no evidence about the tip.
#[test]
fn a_diagnostic_of_an_unjudged_base_refuses_a_clean_tip() {
    for (path, text, repaired, diagnostic) in [
        (
            "chaos/receipts/run/row.json",
            "{}\n",
            None,
            "chaos/receipts/run/row.json cannot be replayed: no member 'key'",
        ),
        (
            "chaos/ledger.json",
            "[]\n",
            Some("{}\n"),
            "cannot read chaos/project.yaml, chaos/ledger.json or chaos/: chaos/ledger.json: a \
             list holds no member 'invariants'",
        ),
        (
            "chaos/runs/run/run.json",
            "x\n",
            Some(RUN),
            "chaos/runs/run/run.json cannot be read: expected a value at byte 0",
        ),
    ] {
        let fx = Fixture::new();
        contract(&fx);
        let unjudged = fx.commit(&[(path, text)]);
        let tip = match repaired {
            Some(text) => fx.commit(&[(path, text)]),
            None => {
                fx.git(&["rm", "-q", "--", path]);
                fx.commit(&[("chaos/survey.md", "s\n\n")])
            }
        };
        let run = fx.push(&[(&tip, &unjudged)]);
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        assert!(
            run.stderr.contains(&counted(&unjudged, 0, 1)),
            "{}",
            run.stderr
        );
        let expected = format!(
            "refs/heads/x: remote base {}: incomplete replay at the base: {diagnostic}",
            &unjudged[..12]
        );
        assert_eq!(refused(&run), [expected], "{}", run.stderr);
        assert_eq!(run.stdout, "", "{}", run.stderr);
        assert_eq!(fx.worktrees(), 1);
    }
}
