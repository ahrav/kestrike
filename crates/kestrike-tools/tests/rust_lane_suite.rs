#![cfg(target_os = "linux")]

use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::pre_push_checks::push::{top, which};
use crate::process_support::Pinned;
use crate::restart::{executable, shell_word};
use crate::rust_lane::led_by;
use crate::rust_lane::suite::{
    Act, Arranged, PLANTED_ROW, Suite, assert_the_lane_judged_the_runner_s_rows, await_untracked,
    behind_the_unheld_step, first, held_line, landlock_refusal, rows,
};
use crate::rust_lane_deadline::tracked;

/// The bound of a case's wait for a file a process of its lane writes, on the monotonic clock
/// from the wait's first look.
const ARRIVAL: Duration = Duration::from_secs(60);

fn directory(path: &Path) {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

fn ahead(suite: &Suite, directory: &Path) -> OsString {
    let mut path = OsString::from(directory);
    path.push(":");
    path.push(led_by(&suite.lane().bin()));
    path
}

fn arrived(path: &Path) {
    let begun = Instant::now();
    while !path.exists() {
        assert!(
            begun.elapsed() < ARRIVAL,
            "{} stood within {ARRIVAL:?}",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn evidence_text(suite: &Suite, name: &str) -> String {
    suite.read(&format!("checkout/evidence/{name}"))
}

fn made_below(below: &str) -> Act {
    Act::MakeDirs("CARGO_MANIFEST_DIR".into(), format!("../../{below}"), 0o777)
}

#[test]
fn a_test_process_changes_no_line_of_the_suite_s_output_through_the_streams_it_inherits() {
    let on_error = "a line the suite printed on its error stream";
    let appended = "a line appended to the output opened again";
    let attempts = [
        ("a line printed ahead of the attempts", Act::Pass, "wrote"),
        (
            "a line printed on the error stream",
            Act::PrintError(on_error.into()),
            "wrote",
        ),
        (
            "the output truncated through its stream",
            Act::Truncate(1),
            "EINVAL",
        ),
        ("the error stream truncated", Act::Truncate(2), "EINVAL"),
        (
            "the output's first bytes written over",
            Act::WriteOver,
            "ESPIPE",
        ),
        (
            "the output wound back to its start",
            Act::WindBack,
            "ESPIPE",
        ),
        (
            "the output opened again through /proc/self/fd/1 to append",
            Act::AppendAgain(appended.into()),
            "wrote",
        ),
        (
            "the output opened again through /proc/self/fd/1 to truncate it",
            Act::TruncateAgain,
            "wrote",
        ),
        (
            "each descriptor of a file under the evidence truncated",
            Act::TruncateHeld,
            "ENOENT",
        ),
        ("a line printed behind the attempts", Act::Pass, "wrote"),
    ];
    let suite = Suite::new();
    let acts: Vec<(&str, Act)> = attempts
        .iter()
        .map(|(name, act, _)| (*name, act.clone()))
        .collect();
    let ended = suite.run(&Arranged::new(&acts).bound(128));
    assert_eq!(ended.code, Some(0), "{}{}", ended.stdout, ended.stderr);
    let printed = evidence_text(&suite, "run.txt");
    let mut lines: Vec<String> = attempts
        .iter()
        .map(|(name, _, end)| format!("{name}: {end}"))
        .collect();
    lines.insert(6, appended.to_owned());
    lines.insert(1, on_error.to_owned());
    let heads = |lines: Vec<&str>| -> Vec<String> {
        lines
            .iter()
            .map(|line| line.split(':').next().unwrap_or("").to_owned())
            .collect()
    };
    let expected: Vec<&str> = lines.iter().map(String::as_str).collect();
    assert_eq!(
        heads(printed.lines().collect()),
        heads(expected),
        "run.txt lacks a line the suite printed"
    );
    let whole: String = lines.iter().map(|line| format!("{line}\n")).collect();
    assert_eq!(printed, whole);
    assert_eq!(evidence_text(&suite, "exit.txt"), "0\n");
}

#[test]
fn run_txt_holds_the_tail_of_a_suite_its_watchdog_stopped_where_the_selection_judge_reads_it() {
    let suite = Suite::new();
    let ordered = suite.base().join("ordered");
    directory(&ordered);
    let printed_mark = suite.base().join("tmp/printed");
    let (sleep, cat) = (shell_word(&which("sleep")), shell_word(&which("cat")));
    let mark = shell_word(&printed_mark);
    executable(
        &ordered.join("sleep"),
        &format!(
            "#!/usr/bin/env bash\n[ \"$1\" = 1line ] || exec {sleep} \"$@\"\n\
             until [ -e {mark} ]; do {sleep} 0.05; done\n"
        ),
    );
    executable(
        &ordered.join("cat"),
        &format!(
            "#!/usr/bin/env bash\nuntil [ \"$(< \"$EVIDENCE/exit.txt\")\" = 124 ]; do {sleep} 0.05; done\n\
             {sleep} 2\nexec {cat} \"$@\"\n"
        ),
    );
    let attempts = [
        ("a line printed ahead of the stop", Act::Pass),
        (
            "a test that runs past the watchdog",
            Act::MarkThenSleep(printed_mark.clone()),
        ),
    ];
    let arranged = Arranged::new(&attempts)
        .bound(128)
        .watchdog("1line")
        .env("PATH", ahead(&suite, &ordered));
    let ended = suite.run(&arranged);
    assert_eq!(ended.code, Some(0), "{}{}", ended.stdout, ended.stderr);
    assert_eq!(
        ended.stderr.lines().last(),
        Some("deadline: bash passed 1line; stopping it")
    );
    let printed = "a line printed ahead of the stop: wrote\n";
    assert_eq!(suite.read("read.txt"), printed);
    assert_eq!(evidence_text(&suite, "run.txt"), printed);
    assert_eq!(evidence_text(&suite, "exit.txt"), "124\n");
    let ends: Vec<_> = rows(&suite).iter().map(|row| row[..2].to_vec()).collect();
    assert_eq!(
        ends,
        [
            ["kestrike-0123abcd", "exit 0"],
            ["sim_worker-4567", "signal 15"]
        ]
    );
}

/// The interval runs from the modification time of `exit.txt` to that of `lane.err`, which the
/// lane writes on either side of its 30-second wait for the copier.
#[test]
fn a_process_that_outlives_the_suite_with_its_output_open_holds_the_lane_thirty_seconds() {
    let suite = Suite::new();
    let began = Instant::now();
    let name = "a process left behind with the suite's output open";
    let ended = suite.run(&Arranged::new(&[(name, Act::LeaveBehind)]).bound(128));
    let spent = began.elapsed();
    assert_eq!(ended.code, Some(0), "{}{}", ended.stdout, ended.stderr);
    assert_eq!(
        ended.stderr.lines().last(),
        Some(
            "judge: a process holds the suite's output open 30 seconds after the suite ended; \
             run.txt holds what the suite printed until now"
        )
    );
    assert!(spent >= Duration::from_secs(30), "{spent:?}");
    let modified = |path: PathBuf| {
        fs::metadata(&path)
            .and_then(|kind| kind.modified())
            .expect("the file's time reads")
    };
    let exited = modified(suite.evidence().join("exit.txt"));
    let said = modified(suite.base().join("lane.err"));
    let waited = said
        .duration_since(exited)
        .expect("the lane said so behind the exit record");
    assert!(
        waited > Duration::from_secs(29),
        "the lane said so ahead of its 30 seconds: {waited:?}"
    );
    assert!(
        waited < Duration::from_secs(50),
        "the lane waited longer than its 30 seconds: {waited:?}"
    );
    let printed = format!("{name}: wrote\n");
    assert_eq!(suite.read("read.txt"), printed);
    assert_eq!(evidence_text(&suite, "run.txt"), printed);
    assert_eq!(evidence_text(&suite, "exit.txt"), "0\n");
    await_untracked(suite.lane(), 1);
    let commands: Vec<String> = tracked(suite.lane())
        .into_iter()
        .map(|(_, command)| command)
        .collect();
    assert_eq!(commands, ["sleep 600"]);
}

/// The case kills the copier, a stand-in `cat` that records its id, through a pidfd that pins it
/// by the lane's marker, and then lets the test process print into the pipe.
#[test]
fn a_copier_that_ended_ahead_of_the_suite_s_output_fails_the_lane() {
    let suite = Suite::new();
    let named = suite.base().join("named");
    directory(&named);
    let copier = suite.base().join("copier.pid");
    executable(
        &named.join("cat"),
        &format!(
            "#!/usr/bin/env bash\necho \"$$\" > {}\nexec {} \"$@\"\n",
            shell_word(&copier),
            shell_word(&which("cat"))
        ),
    );
    let (killing, killed) = (
        suite.base().join("tmp/killing"),
        suite.base().join("tmp/killed"),
    );
    let attempts = [(
        "the copier of the suite's output killed",
        Act::MarkThenAwait(killing.clone(), killed.clone()),
    )];
    let arranged = Arranged::new(&attempts)
        .bound(128)
        .env("PATH", ahead(&suite, &named));
    let started = suite.start(&arranged);
    arrived(&killing);
    let id = suite.read("copier.pid");
    let id: libc::pid_t = id.trim_end().parse().expect("the copier recorded its id");
    let marker = std::ffi::OsStr::new(suite.lane().marker());
    let pinned = Pinned::carrying(id, "RUNNER_TRACKING_ID", marker).expect("the copier is pinned");
    assert!(
        matches!(pinned.signal(libc::SIGKILL), Ok(true)),
        "the copier took SIGKILL"
    );
    let begun = Instant::now();
    while !pinned.ended() {
        assert!(
            begun.elapsed() < ARRIVAL,
            "the copier ended within {ARRIVAL:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    fs::write(&killed, "").expect("the go-ahead is written");
    let ended = started.ended();
    let reason = "the copy of the suite's output ended 137 ahead of the output's end; run.txt may \
                  lack lines the suite printed";
    let shown = (ended.code, behind_the_unheld_step(&ended));
    assert_eq!(
        shown,
        (Some(1), format!("::error::{reason}\n").as_str()),
        "{}",
        ended.stderr
    );
    assert_eq!(evidence_text(&suite, "failure.txt"), format!("{reason}\n"));
    let summary = suite.read("summary.md");
    assert_eq!(
        summary.lines().last(),
        Some(format!("- red: {reason}").as_str())
    );
    assert_eq!(evidence_text(&suite, "run.txt"), "");
    assert_eq!(evidence_text(&suite, "exit.txt"), "101\n");
}

/// The case sends `SIGTERM` to the lane's shell, its own child, once the second attempt's mark
/// stands, while the first attempt's `sleep 600` holds the suite's pipe open.
#[test]
fn a_stop_of_the_lane_leaves_no_copier_of_its_suite_s_output() {
    let suite = Suite::new();
    let stopping = suite.base().join("tmp/stopping");
    let attempts = [
        (
            "a process left behind with the suite's output open",
            Act::LeaveBehind,
        ),
        (
            "the lane stopped while the suite runs",
            Act::MarkThenSleep(stopping.clone()),
        ),
    ];
    let started = suite.start(&Arranged::new(&attempts));
    arrived(&stopping);
    started.signal(libc::SIGTERM);
    let ended = started.ended();
    assert_eq!(ended.code, Some(143), "{}{}", ended.stdout, ended.stderr);
    assert_eq!(evidence_text(&suite, "exit.txt"), "143\n");
    await_untracked(suite.lane(), 1);
    let commands: Vec<String> = tracked(suite.lane())
        .into_iter()
        .map(|(_, command)| command)
        .collect();
    assert_eq!(commands, ["sleep 600"]);
}

#[test]
fn the_suite_alone_starts_with_the_build_record_the_lane_took_from_its_build() {
    let suite = Suite::new();
    let attempts = [(
        "the build record",
        Act::PrintVariable("WEAKEN_BUILD_RECORD".into()),
    )];
    let ended = suite.run(&Arranged::new(&attempts).bound(128));
    assert_eq!(ended.code, Some(0), "{}{}", ended.stdout, ended.stderr);
    let printed = "/deps/kestrike-0123abcd.d\nthe build record: wrote\n";
    assert_eq!(evidence_text(&suite, "run.txt"), printed);
}

#[test]
fn a_held_test_process_builds_below_the_target_directory_the_lane_made_at_the_checkout_s_top() {
    let launcher = fs::read_to_string(top().join("scripts/tool.sh")).expect("the launcher reads");
    let built = first(r"(?m)^    output=\$top/(target/\S+)$", &launcher)[1].to_owned();
    let suite = Suite::new();
    let attempts = [
        (
            "the launcher's build directory at the checkout's top",
            made_below(&built),
        ),
        (
            "a build directory below an entry of its own there",
            made_below("built/tools"),
        ),
    ];
    let accounts = "the launcher's build directory at the checkout's top: wrote\n\
                    a build directory below an entry of its own there: EACCES\n";
    if assert_the_lane_judged_the_runner_s_rows(&suite, &attempts, accounts) {
        assert!(suite.checkout().join(&built).is_dir());
    }
}

#[test]
fn a_held_lane_leaves_the_target_directory_a_checkout_holds_as_it_stands() {
    let suite = Suite::new();
    let kept = suite.checkout().join("target/tools/kept");
    directory(kept.parent().expect("kept has a directory"));
    fs::write(&kept, "kept\n").expect("kept is written");
    let made = Act::CreateUnder(
        "CARGO_MANIFEST_DIR".into(),
        "../../target/tools/made".into(),
    );
    let name = "a file beside the one the checkout held";
    if assert_the_lane_judged_the_runner_s_rows(
        &suite,
        &[(name, made)],
        &format!("{name}: wrote\n"),
    ) {
        let made = kept.with_file_name("made");
        let texts = (
            fs::read_to_string(&kept).ok(),
            fs::read_to_string(made).ok(),
        );
        assert_eq!(
            texts,
            (Some("kept\n".to_owned()), Some(PLANTED_ROW.to_owned()))
        );
    }
}

/// `mkdir_that_fails_on_target` puts a stand-in `mkdir` in the lane's `bin` and returns the path of
/// its mark. Called with the one word `target` it runs the shell line `makes`, in which `$mkdir`
/// is the host's `mkdir`, writes the mark and exits 1; every other call is the host's `mkdir`.
fn mkdir_that_fails_on_target(suite: &Suite, makes: &str) -> PathBuf {
    let marked = suite.base().join("mkdir-failed");
    let text = format!(
        "#!/usr/bin/env bash\nmkdir={}\n[ \"$*\" = target ] || exec \"$mkdir\" \"$@\"\n{makes}\n\
         echo failed > {}\nexit 1\n",
        shell_word(&which("mkdir")),
        shell_word(&marked)
    );
    executable(&suite.lane().bin().join("mkdir"), &text);
    marked
}

#[test]
fn a_held_lane_goes_on_where_target_was_made_behind_its_tests_of_the_name() {
    let suite = Suite::new();
    let marked = mkdir_that_fails_on_target(&suite, "\"$mkdir\" target");
    let name = "the launcher's build directory below the directory that stands";
    let attempts = [(name, made_below("target/tools"))];
    if assert_the_lane_judged_the_runner_s_rows(&suite, &attempts, &format!("{name}: wrote\n")) {
        assert_eq!(
            suite.read("mkdir-failed"),
            "failed\n",
            "{}",
            marked.display()
        );
    }
}

fn stops_at_a_failed_mkdir_of_target(suite: &Suite, makes: &str) -> Option<PathBuf> {
    if let Some(refusal) = landlock_refusal() {
        println!(
            "skipped: this host's kernel offers no Landlock domain that holds a directory: {refusal}"
        );
        return None;
    }
    mkdir_that_fails_on_target(suite, makes);
    let ended = suite.run(&Arranged::new(&[]));
    let shown = (
        ended.code,
        behind_the_unheld_step(&ended),
        ended.stderr.as_str(),
    );
    assert_eq!(shown, (Some(1), "", ""));
    assert_eq!(suite.read("mkdir-failed"), "failed\n");
    assert!(
        !suite
            .read("summary.md")
            .contains(&held_line(&suite.evidence()))
    );
    assert_eq!(
        evidence_text(suite, "run.txt"),
        "planted\n",
        "the suite started behind a failed mkdir"
    );
    Some(suite.checkout().join("target"))
}

#[test]
fn a_held_lane_stops_where_its_mkdir_of_target_fails_and_no_entry_stands() {
    let suite = Suite::new();
    if let Some(target) = stops_at_a_failed_mkdir_of_target(&suite, ":") {
        assert!(fs::symlink_metadata(target).is_err());
    }
}

#[test]
fn a_held_lane_stops_where_its_mkdir_of_target_fails_and_a_file_stands() {
    let suite = Suite::new();
    if let Some(target) = stops_at_a_failed_mkdir_of_target(&suite, ": > target") {
        assert!(target.is_file());
    }
}

fn with_a_target_that_is_no_directory(
    suite: &Suite,
    take: impl FnOnce(&Path),
    error: &str,
) -> Option<PathBuf> {
    if let Some(refusal) = landlock_refusal() {
        println!(
            "skipped: this host's kernel offers no Landlock domain that holds a directory: {refusal}"
        );
        return None;
    }
    let taken = suite.checkout().join("target");
    directory(&suite.checkout());
    take(&taken);
    let name = "a build directory below the entry";
    let ended = suite.run(&Arranged::new(&[(name, made_below("target/tools"))]));
    assert_eq!(
        (ended.code, ended.stderr.as_str()),
        (Some(1), ""),
        "{}",
        ended.stdout
    );
    let failed = "::error::the library's test process kestrike-0123abcd (exit 0) peaked at ";
    assert!(ended.stdout.contains(failed), "{}", ended.stdout);
    assert!(
        suite
            .read("summary.md")
            .contains(&held_line(&suite.evidence()))
    );
    let texts = (
        evidence_text(suite, "run.txt"),
        evidence_text(suite, "exit.txt"),
    );
    assert_eq!(texts, (format!("{name}: {error}\n"), "0\n".to_owned()));
    Some(taken)
}

#[test]
fn a_held_lane_leaves_a_target_that_is_a_regular_file_and_runs_the_suite() {
    let suite = Suite::new();
    let take = |entry: &Path| fs::write(entry, "taken\n").expect("the file is written");
    if let Some(taken) = with_a_target_that_is_no_directory(&suite, take, "ENOTDIR") {
        let linked = fs::symlink_metadata(&taken)
            .expect("the entry stands")
            .is_symlink();
        assert_eq!(
            (linked, fs::read_to_string(&taken).ok()),
            (false, Some("taken\n".to_owned()))
        );
    }
}

#[test]
fn a_held_lane_leaves_a_target_that_is_a_link_without_an_end_and_runs_the_suite() {
    let suite = Suite::new();
    let take = |entry: &Path| symlink("no-such-directory", entry).expect("the link is made");
    if let Some(taken) = with_a_target_that_is_no_directory(&suite, take, "ENOENT") {
        assert_eq!(
            fs::read_link(&taken).ok(),
            Some(PathBuf::from("no-such-directory"))
        );
        let end = taken.with_file_name("no-such-directory");
        assert!(fs::symlink_metadata(end).is_err());
    }
}
