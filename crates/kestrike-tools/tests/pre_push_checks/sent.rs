//! The hook announces each sent commit before scanning it once. A scan that refuses a tree or cannot judge
//! it fails the push with the scan's command, and the checks still run. The scan covers the commits
//! reachable from the pushed tips, minus those reachable from the push's bounds. Like the ref-line tests,
//! the plan rows read the push plan's sent commits in a child process.

use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;

use kestrike_tools::hook::{Check, Failure, Plan};

use super::chaos_checks::contract;
use super::file_size::{ROOM, appending, behind, started};
use super::lines::{fixture, line, planned};
use super::push::{
    BINARY, Fixture, Run, STUB, ZERO, executable, finished, signal_tool, spawn_with_input, which,
};
use super::repository::{child, id};

const SELECTION: [&str; 2] = ["test-select-tests.py", "verify-receipts.py admit"];
const EVERY: [&str; 3] = [
    "test-select-tests.py",
    "verify-receipts.py admit",
    "judge-verus.py reconcile",
];

fn announced(commit: &str) -> String {
    format!(
        "pre-push: {}: tool.sh scan-research-artifacts",
        &commit[..12]
    )
}

fn failed(commit: &str) -> String {
    format!("failed: scripts/tool.sh scan-research-artifacts --head {commit}")
}

/// `pushed_to` starts the tool with the destination `to`, where [`Fixture::push`] names `origin`.
fn pushed_to(fx: &Fixture, to: &str, pairs: &[(&str, &str)]) -> Run {
    let mut command = fx.command(BINARY);
    command.arg(&fx.top).args(["pre-push-checks", to, "url"]);
    finished(spawn_with_input(&mut command, Fixture::input(pairs)))
}

fn swept(run: &Run) -> Vec<String> {
    run.stderr
        .lines()
        .filter_map(|line| line.strip_prefix("pre-push: "))
        .filter_map(|line| line.strip_suffix(": tool.sh scan-research-artifacts"))
        .map(str::to_owned)
        .collect()
}

#[test]
fn a_pushed_tip_that_holds_a_bench_target_fails_the_push_and_the_checks_still_run() {
    let fx = Fixture::new();
    let manifest = "[package]\nname = \"demo\"\n\n[[bench]]\nname = \"paths\"\npath = \"src/bench.rs\"\nharness = false\n";
    let head = fx.commit(&[
        ("crates/demo/Cargo.toml", manifest),
        ("scripts/test-inventory.json", r#"{"rows": []}"#),
    ]);
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(
        run.stderr
            .contains("refuses bench-target:crates/demo/Cargo.toml paths\n"),
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains(&failed(&head)), "{}", run.stderr);
    assert!(
        !run.stderr
            .contains("failed: scripts/tool.sh scan-weakened-tests"),
        "{}",
        run.stderr
    );
    assert_eq!(fx.ran(), SELECTION);
    let scanned = run
        .stderr
        .find(&announced(&head))
        .expect("the scan is announced");
    let refused = run
        .stderr
        .find("refuses bench-target:")
        .expect("the scan refuses the tree");
    let checked = run
        .stderr
        .find(&format!(
            "pre-push: {}: python3 scripts/test-select-tests.py",
            &head[..12]
        ))
        .expect("the selection check is announced");
    assert!(scanned < refused && refused < checked, "{}", run.stderr);
}

#[test]
fn a_tip_the_artifact_rule_allows_passes_the_push() {
    let fx = Fixture::new();
    let manifest = "[package]\nname = \"demo\"\n\n[lib]\nbench = false\n\n[[test]]\nname = \"worker\"\npath = \"src/worker.rs\"\nharness = false\n";
    let head = fx.commit(&[
        ("crates/demo/Cargo.toml", manifest),
        ("crates/demo/src/workbench.rs", "\n"),
        ("crates/demo/src/benches.rs", "\n"),
        ("docs/profile.data", "\n"),
    ]);
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(run.stderr.contains(&announced(&head)), "{}", run.stderr);
    assert!(!run.stderr.contains("refuses"), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
}

#[test]
fn a_tip_without_a_comparison_base_is_scanned_for_research_artifacts() {
    let fx = Fixture::new();
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    let head = fx.commit(&[("crates/demo/benches/hot.rs", "fn main() {}\n")]);
    let run = fx.push(&[(&head, ZERO)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(
        run.stderr.contains(
            "refuses benches-path:crates/demo/benches/hot.rs lies under a benches directory\n"
        ),
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains(&failed(&head)), "{}", run.stderr);
    assert_eq!(fx.ran(), EVERY);
}

#[test]
fn a_profiler_s_output_the_push_did_not_add_is_refused_in_the_pushed_tip_s_tree() {
    let fx = Fixture::new();
    let held = fx.commit(&[("perf.data", "\n")]);
    let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(
        run.stderr
            .contains("refuses profile-output:perf.data is named as perf data\n"),
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains(&failed(&head)), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
}

#[test]
fn each_pushed_tip_is_scanned_for_research_artifacts_and_the_checkout_is_not() {
    let fx = Fixture::new();
    let planted = fx.commit(&[("a.folded", "\n")]);
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    let clean = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let run = fx.push(&[(&clean, &fx.base), (&planted, &fx.base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(
        run.stderr
            .contains("refuses profile-output:a.folded is named as folded stacks\n"),
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains(&failed(&planted)), "{}", run.stderr);
    assert!(!run.stderr.contains(&failed(&clean)), "{}", run.stderr);
    let run = fx.push(&[(&clean, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    fx.git(&["checkout", "-q", "--detach", &planted]);
    let run = fx.push(&[(&clean, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
}

#[test]
fn a_pushed_commit_with_a_research_artifact_fails_a_push_whose_tip_removed_it() {
    let fx = Fixture::new();
    let planted = fx.commit(&[
        ("perf.data", "\n"),
        ("crates/demo/benches/hot.rs", "fn main() {}\n"),
    ]);
    fx.git(&["rm", "-q", "--", "perf.data", "crates/demo/benches/hot.rs"]);
    let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    for refused in [
        "refuses profile-output:perf.data is named as perf data\n",
        "refuses benches-path:crates/demo/benches/hot.rs lies under a benches directory\n",
    ] {
        assert!(run.stderr.contains(refused), "{refused}: {}", run.stderr);
    }
    assert!(run.stderr.contains(&failed(&planted)), "{}", run.stderr);
    assert!(!run.stderr.contains(&failed(&head)), "{}", run.stderr);
    assert_eq!(fx.ran(), Vec::<String>::new());
}

#[test]
fn a_commit_the_destination_or_main_holds_is_not_scanned_again() {
    let fx = Fixture::new();
    let planted = fx.commit(&[("perf.data", "\n")]);
    fx.git(&["rm", "-q", "--", "perf.data"]);
    let removed = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let head = fx.commit(&[("crates/plain.rs", "edited twice\n")]);
    for held in ["the pushed ref", "a remote-tracking ref", "origin/main"] {
        if held == "a remote-tracking ref" {
            fx.git(&["update-ref", "refs/remotes/origin/other", &removed]);
        }
        if held == "origin/main" {
            fx.git(&["update-ref", "-d", "refs/remotes/origin/other"]);
            fx.git(&["update-ref", "refs/remotes/origin/main", &removed]);
            fx.git(&["update-ref", "refs/remotes/fork/old", &fx.base]);
        }
        let remote = if held == "the pushed ref" {
            removed.as_str()
        } else {
            ZERO
        };
        let to = if held == "origin/main" {
            "fork"
        } else {
            "origin"
        };
        let run = pushed_to(&fx, to, &[(&head, remote)]);
        assert_eq!(run.code, Some(0), "{held}: {}", run.stderr);
        assert!(
            run.stderr.contains(&announced(&head)),
            "{held}: {}",
            run.stderr
        );
        assert!(
            !run.stderr.contains(&planted[..12]),
            "{held}: {}",
            run.stderr
        );
        let unbased = run
            .stderr
            .replace(&format!("--base {}", &removed[..12]), "");
        assert!(!unbased.contains(&removed[..12]), "{held}: {}", run.stderr);
    }
}

#[test]
fn a_push_to_a_destination_whose_name_selects_no_ref_scans_the_tip_alone_without_main() {
    let fx = Fixture::new();
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    fx.git(&["config", "remote.team.url", "elsewhere"]);
    fx.git(&["config", "remote.team/fork.url", "elsewhere"]);
    let planted = fx.commit(&[("perf.data", "\n")]);
    fx.git(&["rm", "-q", "--", "perf.data"]);
    let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
    for to in ["team/fork", "https://[2001:db8::1]/blotter.git"] {
        let run = pushed_to(&fx, to, &[(&head, ZERO)]);
        assert_eq!(run.code, Some(0), "{to}: {}", run.stderr);
        assert_eq!(
            run.stderr
                .matches("tool.sh scan-research-artifacts")
                .count(),
            1,
            "{to}: {}",
            run.stderr
        );
        assert!(
            run.stderr.contains(&announced(&head)),
            "{to}: {}",
            run.stderr
        );
        assert!(!run.stderr.contains(&planted[..12]), "{to}: {}", run.stderr);
        fx.clear();
    }
}

#[test]
fn a_ref_at_a_commit_main_or_the_destination_holds_is_pushed_unscanned() {
    let fx = Fixture::new();
    let old = fx.commit(&[
        ("perf.data", "\n"),
        ("crates/demo/benches/hot.rs", "fn main() {}\n"),
    ]);
    fx.git(&["rm", "-q", "--", "perf.data", "crates/demo/benches/hot.rs"]);
    let main = fx.commit(&[("crates/plain.rs", "edited\n")]);
    fx.git(&["update-ref", "refs/remotes/origin/main", &main]);
    for held in ["origin/main", "a remote-tracking ref"] {
        if held == "a remote-tracking ref" {
            fx.git(&["update-ref", "refs/remotes/origin/main", &fx.base]);
            fx.git(&["update-ref", "refs/remotes/origin/release", &main]);
        }
        let run = fx.push(&[(&old, ZERO)]);
        assert_eq!(run.code, Some(0), "{held}: {}", run.stderr);
        assert!(
            !run.stderr.contains("scan-research-artifacts"),
            "{held}: {}",
            run.stderr
        );
    }
    fx.git(&["update-ref", "refs/remotes/origin/main", &fx.base]);
    fx.git(&["update-ref", "refs/remotes/origin/release", &fx.base]);
    let control = fx.push(&[(&old, ZERO)]);
    assert_eq!(control.code, Some(1), "{}", control.stderr);
    assert!(control.stderr.contains(&failed(&old)), "{}", control.stderr);
}

#[test]
fn a_merged_side_branch_with_a_research_artifact_fails_the_push() {
    let fx = Fixture::new();
    let planted = fx.commit(&[("crates/demo/benches/hot.rs", "fn main() {}\n")]);
    fx.git(&["rm", "-q", "--", "crates/demo/benches/hot.rs"]);
    let side = fx.commit(&[("crates/v.rs", "edited\n")]);
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    fx.commit(&[("crates/plain.rs", "edited\n")]);
    fx.git(&["merge", "-q", "--no-ff", "-m", "merge", &side]);
    let head = fx.git(&["rev-parse", "HEAD"]);
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(
        run.stderr
            .matches("failed: scripts/tool.sh scan-research-artifacts")
            .count(),
        1,
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains(&failed(&planted)), "{}", run.stderr);
}

#[test]
fn a_clone_that_knows_no_commit_of_the_destination_or_of_main_scans_the_tip_alone() {
    let fx = Fixture::new();
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    let planted = fx.commit(&[("perf.data", "\n")]);
    fx.git(&["rm", "-q", "--", "perf.data"]);
    let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let run = fx.push(&[(&head, ZERO)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(
        run.stderr
            .matches("tool.sh scan-research-artifacts")
            .count(),
        1,
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains(&announced(&head)), "{}", run.stderr);
    assert!(!run.stderr.contains(&planted[..12]), "{}", run.stderr);
}

#[test]
fn a_tip_the_artifact_scan_cannot_judge_fails_the_push() {
    let fx = Fixture::new();
    let head = fx.commit(&[("crates/demo/Cargo.toml", "[package\n")]);
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(
        run.stderr
            .contains("scan-research-artifacts: crates/demo/Cargo.toml is not TOML"),
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains(&failed(&head)), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
}

#[test]
fn a_failed_scan_leaves_the_later_scans_and_the_checks_to_run() {
    let fx = Fixture::new();
    let older = fx.commit(&[("a.folded", "\n")]);
    fx.git(&["rm", "-q", "--", "a.folded"]);
    let head = fx.commit(&[
        ("perf.data", "\n"),
        ("scripts/test-inventory.json", r#"{"rows": []}"#),
    ]);
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(
        swept(&run),
        [head[..12].to_owned(), older[..12].to_owned()],
        "{}",
        run.stderr
    );
    for refused in [
        "refuses profile-output:perf.data is named as perf data\n",
        "refuses profile-output:a.folded is named as folded stacks\n",
    ] {
        assert!(run.stderr.contains(refused), "{refused}: {}", run.stderr);
    }
    let failures: Vec<&str> = run
        .stderr
        .lines()
        .filter(|line| line.starts_with("pre-push: failed: "))
        .collect();
    assert_eq!(
        failures,
        [
            format!("pre-push: {}", failed(&head)),
            format!("pre-push: {}", failed(&older)),
        ],
        "{}",
        run.stderr
    );
    assert_eq!(fx.ran(), SELECTION);
}

/// The two announcements fill `errors` to the soft file size limit, so the scan's write of its refusal
/// of `perf.data` fails and the scan returns 120. The `git` wrapper copies `errors` to `errors.kept`, then
/// empties `errors`, at `git diff-tree`, which the guard runs after the scans.
#[test]
fn a_scan_that_cannot_write_its_refusal_is_a_failed_check_and_the_checks_still_run() {
    let mut fx = Fixture::new();
    let base = fx.base.clone();
    let head = fx.commit(&[
        ("perf.data", "\n"),
        ("chaos/receipts/run/row.json", "{}"),
        ("chaos/tools/validate_contract.py", STUB),
        ("chaos/tests/test_judges.py", STUB),
    ]);
    let errors = fx.temp.join("errors");
    fx.set("STUB_ERRORS", &errors);
    fx.wrap_git_around(
        r#"for word; do if [ "$word" = diff-tree ]; then cp "$STUB_ERRORS" "$STUB_ERRORS.kept"; : > "$STUB_ERRORS"; fi; done"#,
    );
    let rows = [Check::Contract, Check::Judges].map(|check| check.row().argv);
    let checks: Vec<String> = rows
        .iter()
        .map(|argv| {
            let script = Path::new(argv[2])
                .file_name()
                .and_then(|name| name.to_str())
                .expect("the script has a name");
            [&[script], &argv[3..]].concat().join(" ")
        })
        .collect();
    let announcements: String = rows
        .iter()
        .map(|argv| format!("pre-push: {}: {}\n", &head[..12], argv.join(" ")))
        .collect();
    let opened = format!(
        "pre-push: {}: tool.sh scan-weakened-tests --base {}\n{}\n",
        &head[..12],
        &base[..12],
        announced(&head)
    );
    let room = usize::try_from(ROOM).expect("the limit fits usize");
    fs::write(&errors, "x".repeat(room - opened.len())).expect("the file is written");
    let mut command = fx.tool();
    started(&mut command, libc::SIG_DFL, Some(ROOM));
    let run = appending(command, &Fixture::input(&[(&head, &base)]), &errors);
    let kept = fx.temp.join("errors.kept");
    assert_eq!(behind(&kept, room - opened.len()), opened);
    assert_eq!(
        behind(&errors, 0),
        format!("{announcements}pre-push: {}\n", failed(&head))
    );
    assert_eq!(run.code, Some(1));
    assert!(run.stdout.is_empty(), "{}", run.stdout);
    assert_eq!(fx.ran(), checks);
    assert_eq!(fx.worktrees(), 1);
}

/// The ref line names `head` and `fx.base`; the reads of the sent commits alone name `main`'s id,
/// through `refs/remotes/origin/main`.
#[test]
fn an_entry_named_for_a_bound_s_id_at_the_work_tree_s_top_ends_the_push_with_exit_2() {
    let fx = Fixture::new();
    let main = fx.commit(&[("crates/v.rs", "edited\n")]);
    fx.git(&["checkout", "-q", "--detach", &fx.base]);
    let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
    fx.git(&["update-ref", "refs/remotes/origin/main", &main]);
    let control = fx.push(&[(&head, &fx.base)]);
    assert_eq!(control.code, Some(0), "{}", control.stderr);
    fs::write(fx.repo.join(&main), "").expect("the entry is written");
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(2), "{}", run.stderr);
    let last = run
        .stderr
        .lines()
        .rfind(|line| line.starts_with("pre-push: "))
        .unwrap_or_default();
    assert!(
        last.starts_with("pre-push: git rev-list --max-count=1 ") && last.contains("ambiguous"),
        "{}",
        run.stderr
    );
    assert!(!run.stderr.contains("tool.sh scan-"), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
}

/// The range from `fx.base` to `second` includes `first`, so both ref lines send `first` in either order.
#[test]
fn a_commit_two_lines_send_is_scanned_once_in_first_seen_order() {
    let fx = Fixture::new();
    let first = fx.commit(&[("crates/plain.rs", "edited\n")]);
    let second = fx.commit(&[("crates/plain.rs", "edited twice\n")]);
    let short = |commit: &str| commit[..12].to_owned();
    for (pairs, order) in [
        ([(&first, &fx.base), (&second, &fx.base)], [&first, &second]),
        ([(&second, &fx.base), (&first, &fx.base)], [&second, &first]),
    ] {
        let pairs = pairs.map(|(local, remote)| (local.as_str(), remote.as_str()));
        let run = fx.push(&pairs);
        assert_eq!(run.code, Some(0), "{}", run.stderr);
        assert_eq!(
            swept(&run),
            order.map(|commit| short(commit)),
            "{}",
            run.stderr
        );
    }
}

#[test]
fn an_origin_main_at_a_missing_object_ends_a_push_that_holds_its_remote_commit_with_exit_2() {
    let fx = Fixture::new();
    let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    let reference = fx.repo.join(".git/refs/remotes/origin/main");
    super::push::directory(reference.parent().expect("the ref has a parent"), 0o755);
    fs::write(&reference, format!("{}\n", "1".repeat(40))).expect("the ref is written");
    for (to, read) in [
        ("fork", "pre-push: git rev-list --max-count=1 "),
        ("origin", "pre-push: git rev-list --full-history "),
    ] {
        let run = pushed_to(&fx, to, &[(&head, &fx.base)]);
        assert_eq!(run.code, Some(2), "{to}: {}", run.stderr);
        let last = run.stderr.lines().last().unwrap_or_default();
        assert!(last.starts_with(read), "{to}: {}", run.stderr);
        assert!(
            !run.stderr.contains("tool.sh scan-"),
            "{to}: {}",
            run.stderr
        );
        assert!(fx.ran().is_empty(), "{to}: {:?}", fx.ran());
    }
    fx.git(&["update-ref", "refs/remotes/origin/main", &fx.base]);
    let control = pushed_to(&fx, "fork", &[(&head, &fx.base)]);
    assert_eq!(control.code, Some(0), "{}", control.stderr);
    assert_eq!(
        swept(&control),
        [head[..12].to_owned()],
        "{}",
        control.stderr
    );
}

/// With `errors` full behind the weakened-test scan's line, the research-artifact scan's announcement
/// is the first write that fails. The control arm leaves room for that announcement and differs in the
/// padding alone.
#[test]
fn a_failed_announcement_of_the_scan_ends_the_push_with_120_before_the_scan_starts() {
    let fx = Fixture::new();
    let head = fx.commit(&[("crates/plain.rs", "edited\n")]);
    fx.wrap_git_around(r#"printf '%s\n' "$*" >> "$STUB_LOG.git""#);
    let weakened = format!(
        "pre-push: {}: tool.sh scan-weakened-tests --base {}\n",
        &head[..12],
        &fx.base[..12]
    );
    let announcement = format!("{}\n", announced(&head));
    let room = usize::try_from(ROOM).expect("the limit fits usize");
    let errors = fx.temp.join("errors");
    for (pad, code, scanned) in [
        (room - weakened.len(), 120, false),
        (room - weakened.len() - announcement.len(), 0, true),
    ] {
        fx.clear();
        fs::write(&errors, "x".repeat(pad)).expect("the file is written");
        let mut command = fx.tool();
        started(&mut command, libc::SIG_DFL, Some(ROOM));
        let run = appending(command, &Fixture::input(&[(&head, &fx.base)]), &errors);
        assert_eq!(run.code, Some(code), "{pad}");
        let written = if scanned {
            format!("{weakened}{announcement}")
        } else {
            weakened.clone()
        };
        assert_eq!(behind(&errors, pad), written, "{pad}");
        let started_scan = fx
            .lines(".git")
            .iter()
            .any(|command| command.starts_with("--no-replace-objects "));
        assert_eq!(started_scan, scanned, "{pad}: {:?}", fx.lines(".git"));
        assert!(fx.ran().is_empty(), "{pad}: {:?}", fx.ran());
    }
}

/// The control arm writes the stand-in's `.signalled` mark ahead of the push and sends no signal, so the
/// guard's reads follow the scan's in the log; the signalled arm differs only by the signal. Its log from
/// the scan's `--no-replace-objects ls-tree` command onward equals the control arm's scan reads, and its
/// standard error ends with the control arm's verdict on `crates/demo/src/hot.rs`.
#[test]
fn a_signal_during_a_scan_ends_the_push_once_the_scan_returns_and_starts_no_guard_read() {
    let fx = Fixture::new();
    let base = contract(&fx);
    let head = fx.commit(&[
        ("chaos/receipts/run/row.json", r#"{"a": 1}"#),
        ("crates/demo/src/hot.rs", "#[bench]\nfn hot() {}\n"),
    ]);
    fx.wrap_git_around(&format!(
        "printf '%s\\n' \"$*\" >> \"$STUB_LOG.git\"\nif [ \"$1 $2\" = '--no-replace-objects ls-tree' ]; then {}; fi",
        signal_tool()
    ));
    let behind_scan = |fx: &Fixture| -> Vec<String> {
        let log = fx.lines(".git");
        let at = log
            .iter()
            .position(|command| command.starts_with("--no-replace-objects ls-tree "))
            .expect("the scan lists the tree");
        log[at..].to_vec()
    };
    let guard_read = |command: &String| {
        command.starts_with("ls-tree -r -t -z --full-tree ") || command.starts_with("diff-tree ")
    };
    fs::write(fx.logged(".signalled"), "").expect("the stand-in is told to go on");
    let control = fx.push(&[(&head, &base)]);
    let after = behind_scan(&fx);
    assert!(
        after.iter().any(guard_read),
        "{after:?}: {}",
        control.stderr
    );
    let reads: Vec<String> = after
        .iter()
        .take_while(|command| command.starts_with("--no-replace-objects "))
        .cloned()
        .collect();
    assert!(reads.len() > 1, "{reads:?}");
    let opened = format!("{}\n", announced(&head));
    let start = control.stderr.find(&opened).expect("the scan is announced") + opened.len();
    let lines = &control.stderr[start..];
    let verdict = &lines[..lines.find("pre-push: ").unwrap_or(lines.len())];
    assert!(
        verdict.contains("refuses bench-line:crates/demo/src/hot.rs "),
        "{}",
        control.stderr
    );
    fx.clear();
    let run = fx.push_signalled(&[(&head, &base)]);
    assert_eq!(run.code, Some(128 + libc::SIGTERM), "{}", run.stderr);
    assert_eq!(
        run.stderr,
        format!(
            "pre-push: {}: tool.sh scan-weakened-tests --base {}\n{opened}{verdict}",
            &head[..12],
            &base[..12],
        )
    );
    assert_eq!(behind_scan(&fx), reads);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert_eq!(fx.worktrees(), 1);
}

/// Each refused prefix fails one read of the sent commits with every earlier read passing: the listing
/// of `refs/remotes/origin/main`, the test that a bound names a commit, and the list itself. The
/// stand-in rejects commands that begin with `ROW_REFUSED` while `ROW_FLAG` exists and runs `REAL_GIT`
/// for every other command. The commit below `head` holds a malformed JSON receipt that `head` removes.
#[test]
fn a_failed_read_of_the_sent_commits_leaves_the_plan_as_it_was() {
    if let Some(row) = child() {
        let (base, head) = (row.get("BASE"), row.get("HEAD"));
        let flag = std::path::PathBuf::from(row.get("FLAG"));
        let pushed = line(&head, &base);
        let mut plan = Plan::new("origin".as_ref(), || Ok(())).expect("the plan starts");
        let before = format!("{plan:?}");
        fs::File::create_new(&flag).expect("the flag is made");
        let error = plan
            .line(&pushed, |_| panic!("a based line has no note"))
            .expect_err("the stand-in refuses the read");
        fs::remove_file(&flag).expect("the flag is removed");
        assert_eq!(format!("{plan:?}"), before);
        assert!(plan.sent().is_empty());
        let expected = format!("git {}", row.get("REFUSED"));
        assert!(
            matches!(&error, Failure::Git(_)) && error.to_string().starts_with(&expected),
            "{error}"
        );
        plan.line(&pushed, |_| panic!("a based line has no note"))
            .expect("the line reads once the flag is gone");
        let control = planned(std::slice::from_ref(&pushed));
        assert_eq!(format!("{plan:?}"), format!("{control:?}"));
        assert_eq!(plan.sent().len(), 2, "{plan:?}");
        let guarded = control.guard().expect("the guard reads");
        assert!(!guarded.is_empty(), "{control:?}");
        assert_eq!(plan.guard().expect("the guard reads"), guarded);
        return;
    }
    let (repository, base) = fixture("sent-read");
    repository.commit(&[("chaos/receipts/run/bad.json", "{")]);
    repository.git(&["rm", "-q", "--", "chaos/receipts/run/bad.json"]);
    let head = repository.commit(&[("crates/plain.rs", "edited\n")]);
    let bin = repository.top.join(".git/stand-in");
    DirBuilder::new()
        .mode(0o700)
        .create(&bin)
        .expect("the stand-in's directory is made");
    let git = which("git");
    executable(
        &bin.join("git"),
        &crate::scratch_support::delegating(
            true,
            "case \"$*\" in \"$ROW_REFUSED\"*) if [ -e \"$ROW_FLAG\" ]; then echo 'fatal: refused by the stand-in' >&2; exit 128; fi;; esac",
            "REAL_GIT",
        ),
    );
    let flag = bin.join("refuse");
    let mut path = bin.clone().into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    for refused in [
        "for-each-ref --format=%(objectname) refs/remotes/origin/main".to_owned(),
        "rev-list --max-count=1 ".to_owned(),
        format!("rev-list {head} --not "),
    ] {
        repository.in_child_with(
            &repository.top,
            &id(
                module_path!(),
                "a_failed_read_of_the_sent_commits_leaves_the_plan_as_it_was",
            ),
            &[
                ("BASE", &base),
                ("HEAD", &head),
                ("REFUSED", &refused),
                ("FLAG", &flag.to_string_lossy()),
            ],
            &[("PATH", path.as_os_str()), ("REAL_GIT", git.as_os_str())],
        );
    }
}

#[test]
fn a_plan_keeps_a_commit_two_lines_send_once_in_first_seen_order() {
    if let Some(row) = child() {
        let (base, first, second) = (row.get("BASE"), row.get("FIRST"), row.get("SECOND"));
        for (lines, order) in [
            ([(&first, &base), (&second, &base)], [&first, &second]),
            ([(&second, &base), (&first, &base)], [&second, &first]),
        ] {
            let plan = planned(&lines.map(|(local, remote)| line(local, remote)));
            let sent: Vec<String> = plan.sent().iter().map(ToString::to_string).collect();
            assert_eq!(sent, order.map(|commit| commit.clone()));
        }
        return;
    }
    let (repository, base) = fixture("sent-once");
    let first = repository.commit(&[("crates/plain.rs", "edited\n")]);
    let second = repository.commit(&[("crates/plain.rs", "edited twice\n")]);
    repository.in_child(
        &id(
            module_path!(),
            "a_plan_keeps_a_commit_two_lines_send_once_in_first_seen_order",
        ),
        &[("BASE", &base), ("FIRST", &first), ("SECOND", &second)],
    );
}
