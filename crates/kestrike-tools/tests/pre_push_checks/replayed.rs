//! Receipt replay compares tip diagnostics with those of each ref line's base.

use std::fs;
use std::path::Path;

use kestrike_tools::judges;
use kestrike_tools::tools::chaos_receipt_replay::completion;

use super::chaos_checks::{JUDGES, RUN, TOOL, contract};
use super::push::{BINARY, Fixture, Run, ZERO, executable, finished};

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
/// replay resolves a relative `TMPDIR` in the directory it runs in, its arm's copy: `chaos` lies
/// inside the replayed tree, and `chaos/scratch/../..` names the copy's own directory where the
/// copy holds `chaos/scratch`, as the tip's alone does.
#[test]
fn an_incomplete_or_erroring_replay_refuses() {
    let mut fx = Fixture::new();
    contract(&fx);
    let stale = fx.commit(&[("chaos/runs/run/run.json", "{}\n")]);
    let tip = fx.commit(&[("chaos/survey.md", "s\n\n"), ("chaos/scratch/keep", "k\n")]);
    for (parent, expected) in [
        (
            "chaos",
            format!(
                "tip {}: incomplete replay output or unexpected exit Some(1)",
                &tip[..12]
            ),
        ),
        (
            "chaos/scratch/../..",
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

/// A commit holds a link below `chaos/receipts` to a directory outside the repository that holds
/// one receipt, which the replay would list as a run's directory. The row refuses at a tip that
/// holds the link before the replay starts, and refuses the comparison with a base that holds
/// it: the replay reads no receipt through a link.
#[test]
fn a_link_below_chaos_refuses_the_replay_at_either_arm() {
    let fx = Fixture::new();
    let clean = contract(&fx);
    let target = fx.temp.join("outside");
    fs::create_dir(&target).expect("the directory is made");
    fs::write(target.join("row.json"), "{}\n").expect("the receipt is written");
    let linked = fx.link(
        "chaos/receipts/linked",
        target.to_str().expect("the fixture's path is UTF-8"),
    );
    fx.git(&["rm", "-q", "--", "chaos/receipts/linked"]);
    let unlinked = fx.commit(&[("chaos/survey.md", "s\n\n")]);
    let reason = format!(
        "{DIFFERS}chaos/receipts/linked is a symbolic link, and the replay reads its inputs \
         through none; "
    );
    let arms = [
        (&linked, &clean, format!("tip {}: {reason}", &linked[..12])),
        (
            &unlinked,
            &linked,
            format!("refs/heads/x: remote base {}: {reason}", &linked[..12]),
        ),
    ];
    for (tip, base, start) in arms {
        let run = fx.push(&[(tip, base)]);
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        let [failure] = refused(&run)[..] else {
            panic!("one failure names the replay: {}", run.stderr);
        };
        assert!(failure.starts_with(&start), "{}", run.stderr);
        assert!(!run.stderr.contains("diagnostics: "), "{}", run.stderr);
        assert_eq!(fx.worktrees(), 1);
    }
}

/// The hook replays a base that the tip's history does not hold, as a forced update names one,
/// and compares the tip with that replay: it counts the base's diagnostic, takes the tip's equal
/// one as inherited and refuses a diagnostic that base lacks.
#[test]
fn a_base_outside_the_tips_history_is_replayed_and_compared() {
    let fx = Fixture::new();
    let clean = contract(&fx);
    let stale = fx.commit(&[("chaos/runs/run/run.json", "{}\n")]);
    fx.git(&["reset", "-q", "--hard", &clean]);
    let apart = fx.commit(&[("chaos/survey.md", "s\n\n")]);
    let equal = fx.commit(&[("chaos/runs/run/run.json", "{}\n")]);
    let other = fx.commit(&[
        ("chaos/runs/run/run.json", RUN),
        ("chaos/runs/other/run.json", "{}\n"),
    ]);
    for (tip, count, expected) in [
        (&apart, 0, None),
        (&equal, 1, None),
        (&other, 1, Some(UNBUILT.replace("runs/run/", "runs/other/"))),
    ] {
        let ancestor = fx
            .command("git")
            .args(["merge-base", "--is-ancestor", &stale, tip])
            .status()
            .expect("git runs");
        assert_eq!(
            ancestor.code(),
            Some(1),
            "the base lies outside the history"
        );
        let run = fx.push(&[(tip, &stale)]);
        assert!(
            run.stderr.contains(&counted(&stale, count, 1)),
            "{}",
            run.stderr
        );
        let expected: Vec<String> = expected
            .iter()
            .map(|line| format!("refs/heads/x: remote base {}: new: {line}", &stale[..12]))
            .collect();
        assert_eq!(refused(&run), expected, "{}", run.stderr);
        assert_eq!(
            run.code,
            Some(i32::from(!expected.is_empty())),
            "{}",
            run.stderr
        );
        assert_eq!(fx.worktrees(), 1);
    }
}

/// A base whose tree lacks the ledger holds no receipt replay to compare with, and the hook
/// refuses the row for a tip that prints no diagnostic.
#[test]
fn a_base_without_the_ledger_refuses_the_row_of_a_clean_tip() {
    let fx = Fixture::new();
    let clean = contract(&fx);
    let run = fx.push(&[(&clean, &fx.base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(
        refused(&run),
        [format!(
            "refs/heads/x: remote base {}: the tip adds chaos/ledger.json to this commit's tree, \
             so the base has no receipt replay to compare the tip's with",
            &fx.base[..12]
        )],
        "{}",
        run.stderr
    );
    assert_eq!(run.stdout, "", "{}", run.stderr);
    assert_eq!(fx.worktrees(), 1);
}

const SOURCES: &str = "crates/kestrike-tools/src/chaos_judges";

/// The judges' digest covers [`JUDGES`] and the other files of its directory, which one tree
/// holds as a link to a directory outside the repository. The hook refuses the row where the
/// link stands in the base's worktree, ahead of the copy of the tip's sources, and where it
/// stands in the tip's, before the tip's replay starts. The file behind the link keeps its
/// bytes: the hook neither removes it nor writes the other tree's copy over it.
#[test]
fn a_linked_directory_above_a_judged_source_refuses_the_row_and_keeps_the_file_behind_it() {
    let fx = Fixture::new();
    contract(&fx);
    let outside = fx.temp.join("outside");
    fs::create_dir(&outside).expect("the directory is made");
    fs::write(outside.join("mod.rs"), "kept\n").expect("the file is written");
    let linked = fx.link(
        SOURCES,
        outside.to_str().expect("the fixture's path is UTF-8"),
    );
    fx.git(&["rm", "-q", "--", SOURCES]);
    let plain = fx.commit(&[(JUDGES, "j\n\n"), ("chaos/survey.md", "s\n\n")]);
    fx.link(
        SOURCES,
        outside.to_str().expect("the fixture's path is UTF-8"),
    );
    let again = fx.commit(&[("chaos/survey.md", "s\n\n\n")]);
    let at_base = format!("refs/heads/x: remote base {}: {SOURCES}/", &linked[..12]);
    let at_tip = format!("tip {}: {DIFFERS}{SOURCES}/", &again[..12]);
    for (tip, base, start) in [(&plain, &linked, at_base), (&again, &plain, at_tip)] {
        let run = fx.push(&[(tip, base)]);
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        let link = format!(
            ": {SOURCES} is a symbolic link, and the hook reads, removes and writes a judged \
             source only below directories of the worktree's own"
        );
        let [failure] = refused(&run)[..] else {
            panic!("one failure names the replay: {}", run.stderr);
        };
        assert!(
            failure.starts_with(&start) && failure.contains(&link),
            "{}",
            run.stderr
        );
        assert!(!run.stderr.contains("diagnostics: "), "{}", run.stderr);
        assert_eq!(
            fs::read_to_string(outside.join("mod.rs")).ok().as_deref(),
            Some("kept\n"),
            "{}",
            run.stderr
        );
        assert_eq!(fx.worktrees(), 1);
    }
}

/// `origin` makes a bare repository beside the fixture's, names it as the remote `origin` and
/// sets its `main` to `commit`, which also records `refs/remotes/origin/main` there.
pub fn origin(fx: &Fixture, commit: &str) -> String {
    let bare = fx.temp.join("origin.git");
    let path = bare
        .to_str()
        .expect("the fixture's path is UTF-8")
        .to_owned();
    fx.git(&["init", "-q", "--bare", "--template=", &path]);
    fx.git(&["remote", "add", "origin", &path]);
    fx.git(&["push", "-q", "origin", &format!("{commit}:refs/heads/main")]);
    path
}

fn new_ref(base: &str) -> String {
    format!(
        "refs/heads/x: new ref, origin/main merge base {}",
        &base[..12]
    )
}

/// A new ref's base is the merge base with this clone's record of `origin/main`. The replay's row
/// compares with it only where the remote `origin` holds `main` at a commit whose merge base with
/// the tip is that base: a record that stands behind the remote's `main`, a remote commit this
/// clone lacks and a remote that gives no listing each refuse the row.
#[test]
fn a_new_ref_is_replayed_only_against_the_merge_base_of_the_remote_s_main() {
    let fx = Fixture::new();
    let clean = contract(&fx);
    let stale = fx.commit(&[("chaos/runs/run/run.json", "{}\n")]);
    let tip = fx.commit(&[("chaos/survey.md", "s\n\n")]);
    let bare = origin(&fx, &clean);
    let counts = |base: &str, held: usize| {
        format!(
            "pre-push: {REPLAY}: {}: diagnostics: tip 1, base {held}\n",
            new_ref(base)
        )
    };
    // The record and the remote agree: the base is fresh, and the tip's diagnostic is new.
    let run = fx.push(&[(&tip, ZERO)]);
    assert!(run.stderr.contains(&counts(&clean, 0)), "{}", run.stderr);
    assert_eq!(
        refused(&run),
        [format!("{}: new: {UNBUILT}", new_ref(&clean))],
        "{}",
        run.stderr
    );
    // The remote's main moves to a commit the tip's history holds, and the record stays behind:
    // the recorded base would hide the diagnostic's base, and the row refuses.
    fx.git(&["push", "-q", "origin", &format!("{stale}:refs/heads/main")]);
    fx.git(&["update-ref", "refs/remotes/origin/main", &clean]);
    let run = fx.push(&[(&tip, ZERO)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(
        refused(&run),
        [format!(
            "{}: origin's main stands at {stale}, whose merge base with the tip is {stale:?} \
             and not this commit, which this clone's record of origin/main gave; fetch origin's \
             main and push again",
            new_ref(&clean)
        )],
        "{}",
        run.stderr
    );
    // With the record at the remote's commit the diagnostic is inherited.
    fx.git(&["update-ref", "refs/remotes/origin/main", &stale]);
    let run = fx.push(&[(&tip, ZERO)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(run.stderr.contains(&counts(&stale, 1)), "{}", run.stderr);
    // The remote's main moves to a commit this clone lacks.
    let tree = fx.git(&["rev-parse", &format!("{stale}^{{tree}}")]);
    let away = fx.git(&[
        "-C",
        &bare,
        "commit-tree",
        &tree,
        "-p",
        &stale,
        "-m",
        "away",
    ]);
    fx.git(&["-C", &bare, "update-ref", "refs/heads/main", &away]);
    let run = fx.push(&[(&tip, ZERO)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    let [failure] = refused(&run)[..] else {
        panic!("one failure names the replay: {}", run.stderr);
    };
    let start = format!(
        "{}: origin's main stands at {away}, which this clone lacks or which shares no history \
         with the tip: git merge-base {away} {tip} ended with ",
        new_ref(&stale)
    );
    assert!(
        failure.starts_with(&start) && failure.ends_with("; fetch origin's main and push again"),
        "{}",
        run.stderr
    );
    // The remote gives no listing of its main.
    fx.git(&["remote", "remove", "origin"]);
    fx.git(&["update-ref", "refs/remotes/origin/main", &stale]);
    let run = fx.push(&[(&tip, ZERO)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    let [failure] = refused(&run)[..] else {
        panic!("one failure names the replay: {}", run.stderr);
    };
    let start = format!(
        "{}: the base's freshness is unread: git ls-remote --refs -- origin refs/heads/main \
         ended with ",
        new_ref(&stale)
    );
    assert!(failure.starts_with(&start), "{}", run.stderr);
    assert_eq!(fx.worktrees(), 1);
}

/// An updated ref whose old tip this clone lacks has no base to replay, and the hook refuses the
/// row of a tip that prints no diagnostic: the history read ends with Git's error, and the hook
/// compares with neither `origin/main` nor an empty report in the old tip's place.
#[test]
fn an_old_tip_this_clone_lacks_refuses_the_row_of_a_clean_tip() {
    let fx = Fixture::new();
    let clean = contract(&fx);
    fx.git(&["update-ref", "refs/remotes/origin/main", &clean]);
    let tip = fx.commit(&[("chaos/survey.md", "s\n\n")]);
    let lacked = "1".repeat(40);
    let run = fx.push(&[(&tip, &lacked)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    let [failure] = refused(&run)[..] else {
        panic!("one failure names the replay: {}", run.stderr);
    };
    let start = format!(
        "refs/heads/x: remote base {}: git merge-base --is-ancestor {lacked} {tip} ended with ",
        &lacked[..12]
    );
    assert!(failure.starts_with(&start), "{}", run.stderr);
    assert!(
        !run.stderr.contains(&format!(
            "{REPLAY}: refs/heads/x: remote base {}: diagnostics: ",
            &lacked[..12]
        )),
        "{}",
        run.stderr
    );
    assert_eq!(fx.worktrees(), 1);
}

/// A missing old tip selects the replay even when the pushed tip and its merge base with
/// `origin/main` have identical `chaos` trees. The replay check refuses the push when
/// `git merge-base --is-ancestor` fails on the missing old tip. The merge base with
/// `origin/main` is an ancestor of the tip in one pass and the tip itself in the other. With
/// `clean` as the old tip, the hook skips replay and accepts the same pushed tip.
#[test]
fn an_old_tip_this_clone_lacks_selects_the_row_at_an_equal_chaos_tree() {
    let fx = Fixture::new();
    let clean = contract(&fx);
    let tip = fx.commit(&[("unrelated", "u\n")]);
    let entry = |commit: &str| fx.git(&["rev-parse", &format!("{commit}:chaos")]);
    assert_eq!(entry(&clean), entry(&tip));
    fx.git(&["update-ref", "refs/remotes/origin/main", &clean]);
    let run = fx.push(&[(&tip, &clean)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(!run.stderr.contains(REPLAY), "{}", run.stderr);
    let lacked = "1".repeat(40);
    for main in [&clean, &tip] {
        fx.git(&["update-ref", "refs/remotes/origin/main", main]);
        let run = fx.push(&[(&tip, &lacked)]);
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        let [failure] = refused(&run)[..] else {
            panic!("one failure names the replay: {}", run.stderr);
        };
        let start = format!(
            "refs/heads/x: remote base {}: git merge-base --is-ancestor {lacked} {tip} ended \
             with ",
            &lacked[..12]
        );
        assert!(failure.starts_with(&start), "{}", run.stderr);
        let compared = format!(
            "{REPLAY}: refs/heads/x: remote base {}: diagnostics: ",
            &lacked[..12]
        );
        assert!(!run.stderr.contains(&compared), "{}", run.stderr);
        assert_eq!(fx.worktrees(), 1);
    }
}

const DIFFERS: &str = "the checkout differs from its commit: ";

/// The hook's worktrees take the sparse patterns of the clone's own. Patterns that leave out a
/// run's record or the project file give both arms a tree without it: the row refuses at the tip
/// before the replay starts, and compares nothing.
#[test]
fn a_sparse_omission_refuses_the_replay_before_it_starts() {
    let fx = Fixture::new();
    let clean = contract(&fx);
    fx.commit(&[("chaos/receipts/fences/row.json", "{\"stale\": 1}\n")]);
    let tip = fx.commit(&[("chaos/survey.md", "s\n\n")]);
    let run = fx.push(&[(&tip, &clean)]);
    assert!(run.stderr.contains("diagnostics: tip "), "{}", run.stderr);
    for lacked in ["chaos/runs/run/run.json", "chaos/project.yaml"] {
        let pattern = format!("!/{lacked}");
        fx.git(&["sparse-checkout", "set", "--no-cone", "/*", &pattern]);
        assert!(!fx.repo.join(lacked).exists(), "{pattern}");
        let blob = fx.git(&["rev-parse", &format!("{tip}:{lacked}")]);
        let run = fx.push(&[(&tip, &clean)]);
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        let [failure] = refused(&run)[..] else {
            panic!("one failure names the replay: {}", run.stderr);
        };
        let start = format!(
            "tip {}: {DIFFERS}the checkout lacks {lacked}, and the commit {} holds blob {blob} \
             there; ",
            &tip[..12],
            &tip[..12]
        );
        assert!(failure.starts_with(&start), "{}", run.stderr);
        assert!(!run.stderr.contains("diagnostics: "), "{}", run.stderr);
        assert_eq!(fx.worktrees(), 1);
        fx.git(&["sparse-checkout", "disable"]);
    }
}

/// The replay lists a tree without `chaos/receipts` as a tree without receipts and exits 0. The
/// row refuses such a tree before the replay starts: a worktree whose sparse patterns leave the
/// directory out, a tip whose commit holds no receipt, and a base whose commit holds none.
#[test]
fn an_absent_receipt_directory_refuses_the_replay_at_either_arm() {
    let fx = Fixture::new();
    let clean = contract(&fx);
    let tip = fx.commit(&[("chaos/survey.md", "s\n\n")]);
    fx.git(&["rm", "-rq", "--", "chaos/receipts"]);
    let bare = fx.commit(&[("chaos/survey.md", "s\n\n\n")]);
    let restored = fx.commit(&[("chaos/receipts/fences/row.json", "{}\n")]);
    let reason = format!(
        "{DIFFERS}the checkout holds no entry at chaos/receipts, and the replay reads a tree \
         without that directory as a tree without receipts; "
    );
    let at_tip = |tip: &str| format!("tip {}: {reason}", &tip[..12]);
    fx.git(&[
        "sparse-checkout",
        "set",
        "--no-cone",
        "/*",
        "!/chaos/receipts/",
    ]);
    assert!(!fx.repo.join("chaos/receipts").exists());
    let sparse = fx.push(&[(&tip, &clean)]);
    fx.git(&["sparse-checkout", "disable"]);
    let arms = [
        (sparse, at_tip(&tip)),
        (fx.push(&[(&bare, &clean)]), at_tip(&bare)),
        (
            fx.push(&[(&restored, &bare)]),
            format!("refs/heads/x: remote base {}: {reason}", &bare[..12]),
        ),
    ];
    for (run, start) in arms {
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        let [failure] = refused(&run)[..] else {
            panic!("one failure names the replay: {}", run.stderr);
        };
        assert!(failure.starts_with(&start), "{}", run.stderr);
        assert!(!run.stderr.contains("diagnostics: "), "{}", run.stderr);
    }
    assert_eq!(fx.worktrees(), 1);
}

/// A checkout filter of the clone rewrites a run's record as the hook's worktrees are made, so
/// the replay would judge other bytes than the commit holds. With the filter on both arms the
/// tip's new diagnostic would vanish: the row refuses at the tip before the replay starts. With
/// the filter on the base's tree alone the tip is replayed and the base refuses, uncompared.
#[test]
fn a_filtered_checkout_refuses_the_replay_at_either_arm() {
    let fx = Fixture::new();
    contract(&fx);
    let clean = fx.commit(&[(".gitattributes", "chaos/runs/*/run.json filter=built\n")]);
    let stale = fx.commit(&[("chaos/runs/run/run.json", "{}\n")]);
    let plain = fx.commit(&[(".gitattributes", "\n"), ("chaos/survey.md", "s\n\n")]);
    let run = fx.push(&[(&stale, &clean)]);
    assert_eq!(
        refused(&run),
        [format!(
            "refs/heads/x: remote base {}: new: {UNBUILT}",
            &clean[..12]
        )],
        "{}",
        run.stderr
    );
    let smudge = fx.temp.join("smudge");
    executable(
        &smudge,
        &format!("#!/bin/sh\ncat >/dev/null\nprintf '%s' '{RUN}'\n"),
    );
    let smudge = smudge.to_str().expect("the fixture's path is UTF-8");
    fx.git(&["config", "filter.built.smudge", smudge]);
    let held = fx.git(&["rev-parse", &format!("{stale}:chaos/runs/run/run.json")]);
    let read = fx.git(&["rev-parse", &format!("{clean}:chaos/runs/run/run.json")]);
    let differs = |commit: &str| {
        format!(
            "{DIFFERS}the checkout's chaos/runs/run/run.json hashes to blob {read}, and the \
             commit {} holds blob {held} there; ",
            &commit[..12]
        )
    };
    let run = fx.push(&[(&stale, &clean)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    let [failure] = refused(&run)[..] else {
        panic!("one failure names the replay: {}", run.stderr);
    };
    let start = format!("tip {}: {}", &stale[..12], differs(&stale));
    assert!(failure.starts_with(&start), "{}", run.stderr);
    assert!(!run.stderr.contains("diagnostics: "), "{}", run.stderr);
    assert_eq!(fx.worktrees(), 1);

    let run = fx.push(&[(&plain, &stale)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    let [failure] = refused(&run)[..] else {
        panic!("one failure names the replay: {}", run.stderr);
    };
    let start = format!(
        "refs/heads/x: remote base {}: {}",
        &stale[..12],
        differs(&stale)
    );
    assert!(failure.starts_with(&start), "{}", run.stderr);
    assert!(!run.stderr.contains("diagnostics: "), "{}", run.stderr);
    assert_eq!(fx.worktrees(), 1);
}

/// A new ref's row is selected against the remote's `main` and not against this clone's record
/// of it alone. The record stands behind the remote's `main`, whose commit changed a run's
/// record, and the tip restores the recorded commit's bytes: the paths that differ from the
/// recorded base hold no chaos change and select no replay, and those that differ from the merge
/// base with the remote's `main` do. The row runs at the tip and refuses the recorded base. With
/// the record at the remote's commit the same tip is replayed and compared.
#[test]
fn a_stale_record_of_main_cannot_drop_the_replay_from_a_new_ref() {
    let fx = Fixture::new();
    let clean = contract(&fx);
    let stale = fx.commit(&[("chaos/runs/run/run.json", "{}\n")]);
    let tip = fx.commit(&[("chaos/runs/run/run.json", RUN), ("crates/plain.rs", "q\n")]);
    origin(&fx, &stale);
    fx.git(&["update-ref", "refs/remotes/origin/main", &clean]);
    let announced = format!("pre-push: {}: {REPLAY}\n", &tip[..12]);
    let run = fx.push(&[(&tip, ZERO)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(run.stderr.contains(&announced), "{}", run.stderr);
    assert_eq!(
        refused(&run),
        [format!(
            "{}: origin's main stands at {stale}, whose merge base with the tip is {stale:?} \
             and not this commit, which this clone's record of origin/main gave; fetch origin's \
             main and push again",
            new_ref(&clean)
        )],
        "{}",
        run.stderr
    );
    // A remote that gives no listing leaves the fresh base unknown, and the row is selected.
    fx.git(&["remote", "rename", "origin", "elsewhere"]);
    fx.git(&["update-ref", "refs/remotes/origin/main", &clean]);
    let run = fx.push(&[(&tip, ZERO)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(run.stderr.contains(&announced), "{}", run.stderr);
    let [failure] = refused(&run)[..] else {
        panic!("one failure names the replay: {}", run.stderr);
    };
    let unread = format!("{}: the base's freshness is unread: ", new_ref(&clean));
    assert!(failure.starts_with(&unread), "{}", run.stderr);
    // The record agrees with the remote: the row runs and compares with the fresh base.
    fx.git(&["remote", "rename", "elsewhere", "origin"]);
    fx.git(&["update-ref", "refs/remotes/origin/main", &stale]);
    let run = fx.push(&[(&tip, ZERO)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let counts = format!(
        "pre-push: {REPLAY}: {}: diagnostics: tip 0, base 1\n",
        new_ref(&stale)
    );
    assert!(run.stderr.contains(&counts), "{}", run.stderr);
    assert_eq!(fx.worktrees(), 1);
}

/// The inventory of `chaos/` in each arm's worktree is that of its commit, directories included,
/// and a judged receipt names its run's evidence below `chaos/`. A checkout filter of the clone
/// makes a directory as the hook's worktrees are made: an empty directory below
/// `chaos/receipts`, and the receipt directory itself at a tip whose commit holds none, which the
/// replay would list as a tree with no receipt to judge. A receipt whose run id is an absolute
/// path would hand its judge evidence that no commit holds. The row refuses each at the tip
/// before the replay starts, and refuses the comparison with a base that holds such a receipt.
#[test]
fn a_directory_or_evidence_outside_the_commit_s_chaos_refuses_the_replay() {
    let fx = Fixture::new();
    contract(&fx);
    let clean = fx.commit(&[(".gitattributes", "chaos/survey.md filter=made\n")]);
    let tip = fx.commit(&[("chaos/survey.md", "s\n\n")]);
    let run = fx.push(&[(&tip, &clean)]);
    assert!(run.stderr.contains("diagnostics: tip "), "{}", run.stderr);
    fx.git(&["rm", "-rq", "--", "chaos/receipts"]);
    let bare = fx.commit(&[("chaos/survey.md", "s\n\n\n")]);
    let outside = fx.commit(&[(
        "chaos/receipts/run/row.json",
        "{\"run\": {\"run_id\": \"/etc\"}}\n",
    )]);
    let inside = fx.commit(&[(
        "chaos/receipts/run/row.json",
        "{\"run\": {\"run_id\": \"run\"}}\n",
    )]);
    let smudge = fx.temp.join("smudge");
    let path = smudge.to_str().expect("the fixture's path is UTF-8");
    fx.git(&["config", "filter.made.smudge", path]);
    let named = "chaos/receipts/run/row.json names the run '/etc', whose evidence lies outside \
                 chaos/, and the replay judges evidence only of the tree it compares; ";
    let arms = [
        (
            Some("chaos/receipts/empty"),
            &tip,
            &clean,
            format!(
                "tip {}: {DIFFERS}the checkout holds the directory chaos/receipts/empty, and \
                 the commit {} holds none there; ",
                &tip[..12],
                &tip[..12]
            ),
        ),
        (
            Some("chaos/receipts"),
            &bare,
            &clean,
            format!(
                "tip {}: {DIFFERS}the commit {} holds no entry at chaos/receipts, and the \
                 checkout a directory; the replay reads receipts only from a directory its \
                 commit holds; ",
                &bare[..12],
                &bare[..12]
            ),
        ),
        (
            None,
            &outside,
            &clean,
            format!("tip {}: {DIFFERS}{named}", &outside[..12]),
        ),
        (
            None,
            &inside,
            &outside,
            format!(
                "refs/heads/x: remote base {}: {DIFFERS}{named}",
                &outside[..12]
            ),
        ),
    ];
    let mut wrong = Vec::new();
    for (made, tip, base, start) in arms {
        let made = made.map_or(String::new(), |made| format!("mkdir -p {made}\n"));
        executable(&smudge, &format!("#!/bin/sh\n{made}exec cat\n"));
        let run = fx.push(&[(tip, base)]);
        let failures = refused(&run);
        if run.code != Some(1) || failures.len() != 1 || !failures[0].starts_with(&start) {
            wrong.push(format!("no refusal as {start}\n{}", run.stderr));
        }
        assert_eq!(fx.worktrees(), 1);
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

const LINKED: &str = "chaos/receipts: chaos is a symbolic link, and the hook reads, removes and \
                      writes a judged source only below directories of the worktree's own; ";

/// A checkout filter of the clone replaces a worktree's `chaos` with a link to a directory
/// outside the repository once the checkout has written the files below it, so the commit holds
/// the ledger and the worktree's `chaos/ledger.json` resolves through the link. The row decides
/// the ledger's presence from the commits and refuses each arm in the check of the checkout: at
/// the tip before the replay starts, and at a base whichever entries the directory outside
/// holds, a directory without a ledger included.
#[test]
fn a_checkout_whose_chaos_is_a_link_refuses_the_replay_at_either_arm_unfollowed() {
    let fx = Fixture::new();
    contract(&fx);
    let filtered = fx.commit(&[(".gitattributes", "scripts/tool.sh filter=linked\n")]);
    let plain = fx.commit(&[(".gitattributes", "\n"), ("chaos/survey.md", "s\n\n")]);
    let again = fx.commit(&[
        (".gitattributes", "scripts/tool.sh filter=linked\n"),
        ("chaos/survey.md", "s\n\n\n"),
    ]);
    let (with, without) = (fx.temp.join("with"), fx.temp.join("without"));
    for outside in [&with, &without] {
        fs::create_dir(outside).expect("the directory is made");
    }
    fs::write(with.join("ledger.json"), "{}\n").expect("the ledger is written");
    let smudge = fx.temp.join("smudge");
    let path = smudge.to_str().expect("the fixture's path is UTF-8");
    fx.git(&["config", "filter.linked.smudge", path]);
    let at_base = format!(
        "refs/heads/x: remote base {}: {DIFFERS}{LINKED}",
        &filtered[..12]
    );
    let arms = [
        (
            &with,
            &again,
            &plain,
            format!("tip {}: {DIFFERS}{LINKED}", &again[..12]),
        ),
        (&with, &plain, &filtered, at_base.clone()),
        (&without, &plain, &filtered, at_base),
    ];
    let mut wrong = Vec::new();
    for (outside, tip, base, start) in arms {
        let outside = outside.to_str().expect("the fixture's path is UTF-8");
        let linked = format!("#!/bin/sh\nrm -rf chaos && ln -s '{outside}' chaos\nexec cat\n");
        executable(&smudge, &linked);
        let run = fx.push(&[(tip, base)]);
        let failures = refused(&run);
        if run.code != Some(1) || failures.len() != 1 || !failures[0].starts_with(&start) {
            wrong.push(format!("no refusal as {start}\n{}", run.stderr));
        }
        if run.stderr.contains("diagnostics: tip ") && start.starts_with("tip ") {
            wrong.push(format!("the tip was replayed\n{}", run.stderr));
        }
        assert_eq!(fx.worktrees(), 1);
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(!without.join("ledger.json").exists());
}

/// A base's commit holds `chaos` as a link to a directory outside the repository. Git lists no
/// entry below a link, so the base's tree holds no ledger, and the row refuses the base with
/// that sentence whether or not the directory outside holds a ledger: the worktree's link is
/// followed by no lookup.
#[test]
fn a_base_whose_commit_holds_chaos_as_a_link_is_a_base_without_the_ledger() {
    let fx = Fixture::new();
    contract(&fx);
    let (with, without) = (fx.temp.join("with"), fx.temp.join("without"));
    for outside in [&with, &without] {
        fs::create_dir(outside).expect("the directory is made");
    }
    fs::write(with.join("ledger.json"), "{}\n").expect("the ledger is written");
    let linked = [&with, &without].map(|outside| {
        fx.link(
            "chaos",
            outside.to_str().expect("the fixture's path is UTF-8"),
        )
    });
    fx.git(&["rm", "-q", "--", "chaos"]);
    let tip = contract(&fx);
    for base in &linked {
        let run = fx.push(&[(&tip, base)]);
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        assert_eq!(
            refused(&run),
            [format!(
                "refs/heads/x: remote base {}: the tip adds chaos/ledger.json to this commit's \
                 tree, so the base has no receipt replay to compare the tip's with",
                &base[..12]
            )],
            "{}",
            run.stderr
        );
        assert_eq!(fx.worktrees(), 1);
    }
}

/// A ledger whose row's judge reaches the evidence, and a receipt that names a run with no
/// record.
const SECTIONS: &str = "{\"fences\": [], \"invariants\": [{\"id\": \"row-a\", \"judge\": \
                        \"chaos-judge-invariant row-a\"}], \"scenarios\": []}\n";

/// The judge of the stored receipt finds no record of the run, writes a receipt with the outcome
/// `incomplete` and exits 3, so the replay names the fields in which the stored receipt differs
/// from that receipt, at the tip and at the base alike. A judge that ends without a verdict
/// decided nothing, and the hook rejects the push although the base prints an equal diagnostic.
#[test]
fn a_judge_that_writes_a_receipt_and_gives_no_verdict_refuses_beside_an_equal_base_diagnostic() {
    let fx = Fixture::new();
    executable(&fx.bin.join("bash"), &format!("#!/bin/sh\nshift\n{TOOL}"));
    contract(&fx);
    let sources = judged_sources();
    let mut files: Vec<(&str, &str)> = sources
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let receipt = RECEIPT.replace("\"run_id\": \"run\"", "\"run_id\": \"gone\"");
    files.push(("chaos/ledger.json", SECTIONS));
    files.push(("chaos/receipts/run/row.json", &receipt));
    let stored = fx.commit(&files);
    let tip = fx.commit(&[("chaos/survey.md", "s\n\n")]);
    let run = fx.push(&[(&tip, &stored)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(
        run.stderr.contains(&counted(&stored, 2, 2)),
        "{}",
        run.stderr
    );
    let differs = format!(
        "refs/heads/x: remote base {}: incomplete replay: chaos/receipts/run/row.json differs \
         in key.command, key.defect, key.detail, key.evidence, key.harness, key.judge, \
         key.mode, key.outcome, key.rows, key.scenario, key.system_build, run.run_id, \
         run.started from the receipt its judge writes on chaos/runs/gone; the judge exits 3 \
         with 'row-a: incomplete: the run wrote no run.json, so it stopped before campaign \
         started'",
        &stored[..12]
    );
    let exits = format!(
        "refs/heads/x: remote base {}: incomplete replay: chaos/receipts/run/row.json: its \
         judge exits 3 and gives no verdict on chaos/runs/gone",
        &stored[..12]
    );
    assert_eq!(refused(&run), [differs, exits], "{}", run.stderr);
    assert_eq!(fx.worktrees(), 1);
}

const SCENARIO: &str = "{\"fences\": [], \"invariants\": [{\"id\": \"row-a\", \"judge\": \
                        \"chaos-judge-invariant row-a\"}], \"scenarios\": [{\"id\": \"s\", \
                        \"judge\": \"chaos-judge-validity s\", \"invariants\": [\"row-a\"]}]}\n";
const UNFINISHED: &str = "{\"schema\": 1, \"run_id\": \"run\", \"scenario\": \"s\", \
\"system_build\": \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\", \
\"campaign\": \"run\", \"mode\": \"live\", \"defect\": \"\", \"harness\": {\"h\": \"1\"}, \
\"started\": \"2026-11-24T10:27:34Z\", \"counts\": {}, \"profiles\": [\"p\"], \"complete\": false}\n";

/// Replay rejects a matching `incomplete` receipt when the judge exits 3. The hook rejects the
/// push if either the tip or the base contains the receipt.
#[test]
fn a_stored_incomplete_receipt_that_its_judge_writes_again_refuses_at_either_arm() {
    const STORED: &str = "chaos/receipts/run/row.json";
    let fx = Fixture::new();
    executable(&fx.bin.join("bash"), &format!("#!/bin/sh\nshift\n{TOOL}"));
    contract(&fx);
    let sources = judged_sources();
    let mut files: Vec<(&str, &str)> = sources
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    files.push(("chaos/ledger.json", SCENARIO));
    files.push(("chaos/runs/run/run.json", UNFINISHED));
    let unjudged = fx.commit(&files);
    fs::create_dir(fx.repo.join("chaos/receipts/run")).expect("the run's directory is made");
    let judged = fx
        .command(BINARY)
        .args([".", "chaos-judge-invariant", "row-a"])
        .args(["--evidence", "chaos/runs/run", "--receipt", STORED])
        .output()
        .expect("the judge runs");
    assert_eq!(
        (
            judged.status.code(),
            String::from_utf8_lossy(&judged.stdout).as_ref()
        ),
        (
            Some(3),
            "row-a: incomplete: run.json does not mark the run complete: campaign sweep did not \
             return by itself or the evidence was not written\n"
        )
    );
    let receipt = fs::read_to_string(fx.repo.join(STORED)).expect("the judge wrote a receipt");
    assert!(receipt.contains("\"outcome\": \"incomplete\""), "{receipt}");
    let stored = fx.commit(&[(STORED, &receipt)]);
    let inherited = fx.commit(&[("chaos/survey.md", "s\n\n")]);
    fx.git(&["rm", "-q", "--", STORED]);
    let removed = fx.commit(&[("chaos/survey.md", "s\n\n\n")]);
    let line = format!("{STORED}: its judge exits 3 and gives no verdict on chaos/runs/run");
    let printed = format!("chaos-receipt-replay: {line}\n{}", completion(1));
    let arms = [
        (&stored, &unjudged, (1, 0), "incomplete replay", &printed),
        (&inherited, &stored, (1, 1), "incomplete replay", &printed),
        (
            &removed,
            &stored,
            (0, 1),
            "incomplete replay at the base",
            &String::new(),
        ),
    ];
    for (tip, base, (at_tip, at_base), reason, stdout) in arms {
        let run = fx.push(&[(tip, base)]);
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        assert!(
            run.stderr.contains(&counted(base, at_tip, at_base)),
            "{}",
            run.stderr
        );
        let expected = format!(
            "refs/heads/x: remote base {}: {reason}: {line}",
            &base[..12]
        );
        assert_eq!(refused(&run), [expected], "{}", run.stderr);
        assert_eq!(&run.stdout, stdout, "{}", run.stderr);
        assert_eq!(fx.worktrees(), 1);
    }
}

/// `git mktree` reads `listing`, one tree's records, and returns the tree it writes.
fn tree_of(fx: &Fixture, listing: &str) -> String {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = fx
        .command("git")
        .arg("mktree")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("git starts");
    let mut input = child.stdin.take().expect("the input is piped");
    input
        .write_all(listing.as_bytes())
        .expect("the listing is written");
    drop(input);
    let made = child.wait_with_output().expect("git ends");
    assert!(made.status.success(), "git mktree");
    String::from_utf8(made.stdout)
        .expect("git writes UTF-8")
        .trim()
        .to_owned()
}

/// The tip's tree differs from the base's in one directory alone: `chaos/empty`, a tree with no
/// entry, which no file's path names, so the paths that differ between the two commits are none.
/// The plan reads the entry at `chaos` of both trees and selects the replay's row, which refuses
/// the tip: a checkout holds no directory for a tree without files, and the row replays only a
/// checkout that holds its commit's inventory. With the directory at the base and gone at the
/// tip the row is selected as well, and refuses the base.
#[test]
fn a_directory_alone_that_differs_between_the_trees_selects_the_replay() {
    let fx = Fixture::new();
    let clean = contract(&fx);
    let differing = fx.git(&["diff", "--name-only", &clean]);
    assert_eq!(differing, "");
    let empty = tree_of(&fx, "");
    let chaos = fx.git(&["ls-tree", &format!("{clean}:chaos")]);
    let chaos = tree_of(&fx, &format!("{chaos}\n040000 tree {empty}\tempty\n"));
    let top: Vec<String> = fx
        .git(&["ls-tree", &clean])
        .lines()
        .filter(|record| !record.ends_with("\tchaos"))
        .map(str::to_owned)
        .collect();
    let top = tree_of(
        &fx,
        &format!("{}\n040000 tree {chaos}\tchaos\n", top.join("\n")),
    );
    let deeper = fx.git(&["commit-tree", "-p", &clean, "-m", "a directory", &top]);
    let files = fx.git(&["diff", "--name-only", &clean, &deeper]);
    assert_eq!(files, "", "no file's path differs");
    let kept = fx.git(&["rev-parse", &format!("{deeper}:chaos/empty")]);
    assert_eq!(kept, empty, "the tip's tree holds the directory");
    let lacks = |commit: &str| {
        format!(
            "{DIFFERS}the checkout holds no directory at chaos/empty, and the commit {} holds \
             one there; ",
            &commit[..12]
        )
    };
    let arms = [
        (
            &deeper,
            &clean,
            format!("tip {}: {}", &deeper[..12], lacks(&deeper)),
        ),
        (
            &clean,
            &deeper,
            format!(
                "refs/heads/x: remote base {}: {}",
                &deeper[..12],
                lacks(&deeper)
            ),
        ),
    ];
    for (tip, base, start) in arms {
        let run = fx.push(&[(tip, base)]);
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        let announced = format!("pre-push: {}: {REPLAY}\n", &tip[..12]);
        assert!(run.stderr.contains(&announced), "{}", run.stderr);
        let [failure] = refused(&run)[..] else {
            panic!("one failure names the replay: {}", run.stderr);
        };
        assert!(failure.starts_with(&start), "{}", run.stderr);
        assert_eq!(fx.worktrees(), 1);
    }
}

/// `with_directory` returns a commit behind `parent` whose tree is that of `commit` with one
/// more entry: a tree without entries at `path`, a name of the top or of `chaos/`.
fn with_directory(fx: &Fixture, commit: &str, parent: &str, path: &str) -> String {
    let empty = tree_of(fx, "");
    let records = |tree: &str, without: &str| -> String {
        fx.git(&["ls-tree", tree])
            .lines()
            .filter(|record| !record.ends_with(&format!("\t{without}")))
            .map(|record| format!("{record}\n"))
            .collect()
    };
    let top = match path.strip_prefix("chaos/") {
        Some(name) => {
            let chaos = records(&format!("{commit}:chaos"), name);
            let chaos = tree_of(fx, &format!("{chaos}040000 tree {empty}\t{name}\n"));
            format!("{}040000 tree {chaos}\tchaos\n", records(commit, "chaos"))
        }
        None => format!("{}040000 tree {empty}\t{path}\n", records(commit, path)),
    };
    let top = tree_of(fx, &top);
    fx.git(&["commit-tree", "-p", parent, "-m", "a directory", &top])
}

/// The tip's commit holds a tree without entries at `Cargo.lock`, a path of the judges' digest.
/// A checkout holds no entry for such a tree, as it holds none where the commit holds no entry,
/// and the row reads the commit's entry by its type: it refuses the tip before the replay
/// starts. The same tree with no entry at the path is replayed.
#[test]
fn a_directory_the_commit_holds_at_a_judged_source_s_path_refuses_the_replay() {
    let fx = Fixture::new();
    let clean = contract(&fx);
    let changed = fx.commit(&[("chaos/survey.md", "s\n\n")]);
    let run = fx.push(&[(&changed, &clean)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(
        run.stderr.contains(&counted(&clean, 0, 0)),
        "{}",
        run.stderr
    );
    let tip = with_directory(&fx, &changed, &clean, "Cargo.lock");
    let kind = fx.git(&["cat-file", "-t", &format!("{tip}:Cargo.lock")]);
    assert_eq!(kind, "tree", "the tip's commit holds the directory");
    let run = fx.push(&[(&tip, &clean)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    let [failure] = refused(&run)[..] else {
        panic!("one failure names the replay: {}", run.stderr);
    };
    let start = format!(
        "tip {}: {DIFFERS}the commit {} holds a directory at Cargo.lock, a path the replay \
         reads as a file; ",
        &tip[..12],
        &tip[..12]
    );
    assert!(failure.starts_with(&start), "{}", run.stderr);
    assert!(!run.stderr.contains("diagnostics: "), "{}", run.stderr);
    assert_eq!(fx.worktrees(), 1);
}

/// The tip's checkout is that of its commit and its replay would print one diagnostic, which the
/// hook writes to standard output where the row refuses behind the tip's replay. The base's
/// commit holds a directory its checkout lacks, so the base's check refuses: the row reads both
/// checkouts ahead of either replay, starts none and prints no diagnostic of the tip.
#[test]
fn a_base_whose_checkout_refuses_leaves_the_tip_unreplayed() {
    let fx = Fixture::new();
    let clean = contract(&fx);
    let stale = fx.commit(&[("chaos/runs/run/run.json", "{}\n")]);
    let printed = format!("chaos-receipt-replay: {UNBUILT}\n{}", completion(1));
    let run = fx.push(&[(&stale, &clean)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(
        refused(&run),
        [format!(
            "refs/heads/x: remote base {}: new: {UNBUILT}",
            &clean[..12]
        )],
        "{}",
        run.stderr
    );
    assert_eq!(run.stdout, printed, "the tip's replay ran: {}", run.stderr);

    let deeper = with_directory(&fx, &clean, &clean, "chaos/empty");
    let run = fx.push(&[(&stale, &deeper)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    let [failure] = refused(&run)[..] else {
        panic!("one failure names the replay: {}", run.stderr);
    };
    let start = format!(
        "refs/heads/x: remote base {}: {DIFFERS}the checkout holds no directory at \
         chaos/empty, and the commit {} holds one there; ",
        &deeper[..12],
        &deeper[..12]
    );
    assert!(failure.starts_with(&start), "{}", run.stderr);
    assert_eq!(run.stdout, "", "no replay ran: {}", run.stderr);
    assert!(!run.stderr.contains("diagnostics: "), "{}", run.stderr);
    assert_eq!(fx.worktrees(), 1);
}

/// `hooked` gives the fixture's clone a `post-checkout` hook that appends the checked-out commit
/// and the worktree's directory to the returned log, one line for each `git worktree add`, and
/// then runs `then`, a shell text that reads `$log` and the hook's arguments.
fn hooked(fx: &Fixture, then: &str) -> std::path::PathBuf {
    let (hooks, log) = (fx.temp.join("hooks"), fx.temp.join("checkouts.log"));
    fs::create_dir(&hooks).expect("the hooks' directory is made");
    let script = format!(
        "#!/bin/sh\nlog='{}'\nprintf '%s %s\\n' \"$2\" \"$PWD\" >> \"$log\"\n{then}",
        log.display()
    );
    executable(&hooks.join("post-checkout"), &script);
    let hooks = hooks.to_str().expect("the fixture's path is UTF-8");
    fx.git(&["config", "core.hooksPath", hooks]);
    log
}

/// `checkouts` lists the worktree directory of each checkout of `commit` that `log` holds.
fn checkouts(log: &Path, commit: &str) -> Vec<String> {
    let text = fs::read_to_string(log).expect("the hook wrote its log");
    text.lines()
        .filter_map(|line| line.strip_prefix(commit)?.strip_prefix(' '))
        .map(str::to_owned)
        .collect()
}

const WORKFLOW: &str = ".github/workflows/agent-checks.yml";

/// When sparse checkout excludes `.github/`, the pre-push hook rejects the tip checkout before
/// replaying either commit.
#[test]
fn a_checkout_that_omits_a_directory_above_a_judged_source_refuses_the_replay() {
    let fx = Fixture::new();
    let clean = contract(&fx);
    let tip = fx.commit(&[
        (".github/workflows/other.yml", "o\n"),
        ("chaos/survey.md", "s\n\n"),
    ]);
    assert!(
        judges::files("chaos_judges")
            .is_some_and(|files| { files.iter().any(|file| judges::below_top(file) == WORKFLOW) })
    );
    let run = fx.push(&[(&tip, &clean)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(
        run.stderr.contains(&counted(&clean, 0, 0)),
        "{}",
        run.stderr
    );
    fx.git(&["sparse-checkout", "set", "--no-cone", "/*", "!/.github/"]);
    assert!(!fx.repo.join(".github").exists());
    let run = fx.push(&[(&tip, &clean)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    let [failure] = refused(&run)[..] else {
        panic!("one failure names the replay: {}", run.stderr);
    };
    let start = format!(
        "tip {}: {DIFFERS}the checkout holds no directory at .github, above {WORKFLOW}, and \
         the commit {} holds one there; ",
        &tip[..12],
        &tip[..12]
    );
    assert!(failure.starts_with(&start), "{}", run.stderr);
    assert_eq!(run.stdout, "", "{}", run.stderr);
    assert!(!run.stderr.contains("diagnostics: "), "{}", run.stderr);
    assert_eq!(fx.worktrees(), 1);
}

/// The pre-push hook checks out each replayed base once, so the worktree it checks is the
/// worktree whose copy it replays.
#[test]
fn each_base_is_checked_out_once_for_its_check_and_its_replay() {
    let fx = Fixture::new();
    contract(&fx);
    let stale = fx.commit(&[("chaos/runs/run/run.json", "{}\n")]);
    let inherited = fx.commit(&[("chaos/survey.md", "s\n\n")]);
    let log = hooked(&fx, "");
    let run = fx.push(&[(&inherited, &stale)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(
        run.stderr.contains(&counted(&stale, 1, 1)),
        "{}",
        run.stderr
    );
    assert_eq!(checkouts(&log, &inherited).len(), 1, "{}", run.stderr);
    // The contract check's row accounts for one checkout of the base, and the replay's row
    // for the other.
    assert!(run.stderr.contains("findings: tip 0, base 0"));
    assert_eq!(checkouts(&log, &stale).len(), 2, "{}", run.stderr);
    assert_eq!(fx.worktrees(), 1);
}

/// A `post-checkout` hook rewrites the tip worktree's run record during the replay's checkout
/// of the base. The pre-push hook then rejects the tip checkout before replaying either commit.
#[test]
fn a_base_checkout_that_rewrites_the_tip_s_inputs_refuses_before_either_replay() {
    let fx = Fixture::new();
    let clean = contract(&fx);
    let stale = fx.commit(&[("chaos/runs/run/run.json", "{}\n")]);
    let then = format!(
        "[ \"$2\" = {clean} ] || exit 0\n\
         [ \"$(grep -c '^{clean} ' \"$log\")\" -gt 1 ] || exit 0\n\
         tip=$(sed -n 's/^{stale} //p' \"$log\" | head -n 1)\n\
         printf '%s' '{RUN}' > \"$tip/chaos/runs/run/run.json\"\n"
    );
    let log = hooked(&fx, &then);
    let run = fx.push(&[(&stale, &clean)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    let [failure] = refused(&run)[..] else {
        panic!("one failure names the replay: {}", run.stderr);
    };
    let held = fx.git(&["rev-parse", &format!("{stale}:chaos/runs/run/run.json")]);
    let read = fx.git(&["rev-parse", &format!("{clean}:chaos/runs/run/run.json")]);
    let start = format!(
        "tip {}: {DIFFERS}the checkout's chaos/runs/run/run.json hashes to blob {read}, and \
         the commit {} holds blob {held} there; ",
        &stale[..12],
        &stale[..12]
    );
    assert!(failure.starts_with(&start), "{}", run.stderr);
    assert_eq!(run.stdout, "", "{}", run.stderr);
    assert!(!run.stderr.contains("diagnostics: "), "{}", run.stderr);
    assert!(checkouts(&log, &clean).len() > 1, "{}", run.stderr);
    assert_eq!(fx.worktrees(), 1);
}

/// `outliving` gives the fixture's clone a `post-checkout` hook that starts a writer at the
/// replay row's checkout of `base`, the second checkout of that commit, since the contract
/// check's row makes the first. The writer closes the hook's streams, so the checkout returns
/// without it, and waits for a gate file. It then runs `write`, a shell text that reads `$log`
/// and `$base_tree`, the worktree of that checkout, and makes the returned file once `write`
/// has succeeded. A `git` first on `PATH` makes the gate file where the tool lists the tree of
/// `gate` at `chaos` with its trees, the first read of the check of that commit's worktree, and
/// holds that read until the returned file stands, for ten seconds at most. The check of each
/// arm ahead of `gate` in the row has passed by then, and no replay has started.
fn outliving(fx: &Fixture, base: &str, gate: &str, write: &str) -> std::path::PathBuf {
    let (opened, written) = (fx.temp.join("gate"), fx.temp.join("written"));
    let then = format!(
        "[ \"$2\" = {base} ] || exit 0\n\
         [ \"$(grep -c '^{base} ' \"$log\")\" -eq 2 ] || exit 0\n\
         base_tree=$PWD\n\
         (\n\
         n=0\n\
         until [ -e '{opened}' ]; do\n\
         n=$((n + 1))\n\
         [ \"$n\" -le 3000 ] || exit 0\n\
         sleep 0.01\n\
         done\n\
         {write} && : > '{written}'\n\
         ) < /dev/null > /dev/null 2>&1 &\n",
        opened = opened.display(),
        written = written.display(),
    );
    hooked(fx, &then);
    fx.wrap_git_around(&format!(
        "case \" $* \" in\n\
         *\" ls-tree \"*\" -r -t {gate} -- chaos \"*)\n\
         : > '{opened}'\n\
         n=0\n\
         until [ -e '{written}' ] || [ \"$n\" -ge 1000 ]; do n=$((n + 1)); sleep 0.01; done\n\
         ;;\n\
         esac",
        opened = opened.display(),
        written = written.display(),
    ));
    written
}

/// `emptied` holds where the directory of the row's worktrees and copies holds no entry.
fn emptied(fx: &Fixture) -> bool {
    let mut entries = fs::read_dir(fx.top.join("target/pre-push.d")).expect("the directory lists");
    entries.next().is_none()
}

/// The refusal of the tip's diagnostic as new at `reference` against `base`.
fn new_at(reference: &str, base: &str) -> String {
    format!(
        "refs/heads/{reference}: remote base {}: new: {UNBUILT}",
        &base[..12]
    )
}

/// The line that counts one diagnostic at the tip and none at `base` for `reference`.
fn one_new(reference: &str, base: &str) -> String {
    format!(
        "pre-push: {REPLAY}: refs/heads/{reference}: remote base {}: diagnostics: tip 1, base 0\n",
        &base[..12]
    )
}

/// A `post-checkout` hook starts a writer that outlives the row's checkout of the base. Once
/// the tip's worktree has passed its check, the writer gives it the base's run record, with
/// which a replay of that worktree prints no diagnostic. The tip is replayed from the copy its
/// check wrote, so its replay prints the diagnostic of the tip's commit and the push is refused
/// for it.
#[test]
fn a_writer_that_outlives_a_checkout_changes_no_input_of_the_tip_s_replay() {
    let fx = Fixture::new();
    let clean = contract(&fx);
    let stale = fx.commit(&[("chaos/runs/run/run.json", "{}\n")]);
    let write = format!(
        "tip=$(sed -n 's/^{stale} //p' \"$log\" | head -n 1) && \
         printf '%s' '{RUN}' > \"$tip/chaos/runs/run/run.json\""
    );
    let written = outliving(&fx, &clean, &clean, &write);
    let run = fx.push(&[(&stale, &clean)]);
    assert!(written.exists(), "the writer wrote: {}", run.stderr);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(refused(&run), [new_at("x", &clean)], "{}", run.stderr);
    assert!(run.stderr.contains(&one_new("x", &clean)), "{}", run.stderr);
    assert_eq!(
        run.stdout,
        format!("chaos-receipt-replay: {UNBUILT}\n{}", completion(1)),
        "{}",
        run.stderr
    );
    assert_eq!(fx.worktrees(), 1);
    assert!(emptied(&fx), "the copies and the worktrees are removed");
}

/// A `post-checkout` hook starts a writer that outlives the row's checkout of one ref's base.
/// Once that base's worktree has passed its check, the writer gives it the tip's run record,
/// with which a replay of that worktree prints the tip's diagnostic as a line the base holds.
/// The base is replayed from the copy its check wrote, so its replay prints no diagnostic and
/// both refs refuse the tip's as new.
#[test]
fn a_writer_that_outlives_a_checkout_changes_no_input_of_a_base_s_replay() {
    let fx = Fixture::new();
    let clean = contract(&fx);
    let other = fx.commit(&[("chaos/survey.md", "s\n\n")]);
    let stale = fx.commit(&[("chaos/runs/run/run.json", "{}\n")]);
    let write = "printf '%s' '{}' > \"$base_tree/chaos/runs/run/run.json\"";
    let written = outliving(&fx, &clean, &other, write);
    let input =
        format!("HEAD {stale} refs/heads/one {clean}\nHEAD {stale} refs/heads/two {other}\n");
    let run = finished(fx.start(&input));
    assert!(written.exists(), "the writer wrote: {}", run.stderr);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(
        refused(&run),
        [new_at("one", &clean), new_at("two", &other)],
        "{}",
        run.stderr
    );
    for (reference, base) in [("one", &clean), ("two", &other)] {
        assert!(
            run.stderr.contains(&one_new(reference, base)),
            "{}",
            run.stderr
        );
    }
    assert_eq!(fx.worktrees(), 1);
    assert!(emptied(&fx), "the copies and the worktrees are removed");
}

/// An updated ref whose old tip this clone lacks, at a tip whose tree keeps its receipts and
/// holds neither the ledger nor the judges' library, selects no row that compares with the old
/// tip. The plan refuses the push before any scan or check, whichever commit the merge base
/// with `origin/main` is, and names the fetch. The same tip over an old tip the clone holds,
/// whose tree holds no ledger either, is planned and runs no replay.
#[test]
fn an_old_tip_this_clone_lacks_refuses_a_tip_that_keeps_receipts_without_the_ledger() {
    let fx = Fixture::new();
    contract(&fx);
    fx.git(&["rm", "-q", "--", "chaos/ledger.json", JUDGES]);
    let bare = fx.commit(&[]);
    let tip = fx.commit(&[("unrelated", "u\n")]);
    let held = |path: &str| !fx.git(&["ls-tree", &tip, "--", path]).is_empty();
    assert!(held("chaos/receipts/fences/row.json") && !held("chaos/ledger.json"));
    fx.git(&["update-ref", "refs/remotes/origin/main", &bare]);
    let run = fx.push(&[(&tip, &bare)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(!run.stderr.contains(REPLAY), "{}", run.stderr);
    let lacked = "1".repeat(40);
    for main in [&bare, &tip] {
        fx.git(&["update-ref", "refs/remotes/origin/main", main]);
        fx.clear();
        let run = fx.push(&[(&tip, &lacked)]);
        assert_eq!(run.code, Some(2), "{}", run.stderr);
        assert_eq!(
            run.stderr,
            format!(
                "pre-push: {tip}: the commit it replaces at refs/heads/x was not read: this \
                 clone lacks {lacked}, which the destination holds there; fetch refs/heads/x \
                 from the destination and push again\n"
            )
        );
        assert!(fx.ran().is_empty(), "{:?}", fx.ran());
        assert_eq!(fx.worktrees(), 1);
    }
}
