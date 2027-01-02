#![cfg(target_os = "linux")]
//! Cases of the workspace lane's suite: each runs the lane's suite lines in the stand-in checkout
//! of [`Suite`], whose later test binary makes the case's [`Act`]s. The cases that stop a process
//! send the signal themselves, through a pidfd, to the lane's shell or to a copier pinned by the
//! lane's marker.

use std::ffi::OsString;
use std::fs::{self, File};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::fis_support::absent;
use crate::pre_push_checks::push::{top, which};
use crate::process_support::Pinned;
use crate::restart::{executable, shell_word};
use crate::rust_lane::suite::{
    Act, Arranged, PLANTED_ROW, Suite, assert_the_lane_judged_the_runner_s_rows, behind_the_suite,
    behind_the_unheld_step, ends, first, held_domain, held_line, made, rows, text_of,
};
use crate::rust_lane::tool::unread;
use crate::rust_lane_deadline::{await_untracked, tracked};

/// The bound of a case's wait for a file a process of its lane writes, on the monotonic clock
/// from the wait's first look.
const ARRIVAL: Duration = Duration::from_secs(60);

fn ahead(suite: &Suite, directory: &Path) -> OsString {
    let mut path = OsString::from(directory);
    path.push(":");
    path.push(suite.lane().led_by(&suite.lane().bin()));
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

/// `recorded` waits for `path` to hold one whole line and returns the process id it names. It
/// requires the whole file to match `\A([1-9][0-9]*)\n\z` and an id that fits `pid_t`.
fn recorded(path: &Path) -> libc::pid_t {
    let begun = Instant::now();
    loop {
        let text = text_of(path).unwrap_or_default();
        if text.ends_with('\n') {
            let id = first(r"\A([1-9][0-9]*)\n\z", &text)[1].to_owned();
            return id.parse().expect("the copier recorded its id");
        }
        assert!(
            begun.elapsed() < ARRIVAL,
            "{} held a line within {ARRIVAL:?}",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn only_the_sleeper_remains(suite: &Suite) {
    await_untracked(suite.lane(), 1);
    let commands: Vec<String> = tracked(suite.lane())
        .into_iter()
        .map(|(_, command)| command)
        .collect();
    assert_eq!(commands, ["sleep 600"]);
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
    let Some(suite) = Suite::new() else {
        return;
    };
    let acts: Vec<(&str, Act)> = attempts
        .iter()
        .map(|(name, act, _)| (*name, act.clone()))
        .collect();
    let ended = suite.run(&Arranged::new(&acts).bound(128));
    assert_eq!(ended.code, Some(0), "{}{}", ended.stdout, ended.stderr);
    let printed = suite.evidence_text("run.txt");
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
    assert_eq!(suite.evidence_text("exit.txt"), "0\n");
}

/// `watchdog_stopped` runs a suite of two binaries whose later one, `later`, runs past a
/// watchdog of twenty seconds, and holds the stop: the lane's exit 0, the line printed ahead of
/// the stop in `run.txt` where the selection judge reads it, `124` in `exit.txt`, and the later
/// binary's end by signal 15. With `taking`, the checkout's launcher gives the tool that write
/// end of a full pipe as its standard error, as [`unread`] states. It returns the lane's
/// standard error, or `None` where [`Suite::new`] skips.
fn watchdog_stopped(later: impl FnOnce(&Suite) -> Act, taking: Option<&File>) -> Option<String> {
    let suite = Suite::new()?;
    if let Some(taking) = taking {
        suite.stand_in_peak(None);
        let launcher = suite.checkout().join("scripts/tool.sh");
        let text = fs::read_to_string(&launcher).expect("the stand-in launcher reads");
        let (first, rest) = text
            .split_once('\n')
            .expect("the stand-in launcher opens with its interpreter's line");
        fs::write(&launcher, format!("{first}\n{}{rest}", unread(taking)))
            .expect("the launcher is written anew");
    }
    let ordered = suite.base().join("ordered");
    made(&ordered);
    let (sleep, cat) = (shell_word(&which("sleep")), shell_word(&which("cat")));
    executable(
        &ordered.join("cat"),
        &format!(
            "#!/usr/bin/env bash\nuntil [ -e \"$EVIDENCE/exit.txt\" ] && [ \"$(< \"$EVIDENCE/exit.txt\")\" = 124 ]; do {sleep} 0.05; done\n\
             {sleep} 2\nexec {cat} \"$@\"\n"
        ),
    );
    let attempts = [
        ("a line printed ahead of the stop", Act::Pass),
        ("a test that runs past the watchdog", later(&suite)),
    ];
    let arranged = Arranged::new(&attempts)
        .bound(128)
        .watchdog("20s")
        .env("PATH", ahead(&suite, &ordered));
    let ended = suite.run(&arranged);
    assert_eq!(ended.code, Some(0), "{}{}", ended.stdout, ended.stderr);
    let printed = "a line printed ahead of the stop: wrote\n";
    assert_eq!(suite.read("read.txt"), printed);
    assert_eq!(suite.evidence_text("run.txt"), printed);
    assert_eq!(suite.evidence_text("exit.txt"), "124\n");
    assert_eq!(
        ends(&rows(&suite)),
        [
            ["kestrike-0123abcd", "exit 0"],
            ["sim_worker-4567", "signal 15"]
        ]
    );
    Some(ended.stderr)
}

#[test]
fn run_txt_holds_the_tail_of_a_suite_its_watchdog_stopped_where_the_selection_judge_reads_it() {
    let later = |_: &Suite| Act::MarkThenSleep("printed".into());
    let Some(stderr) = watchdog_stopped(later, None) else {
        return;
    };
    // The tool gives the write of its limit line one second and goes on to its stop, so that
    // line ends the lane's standard error or the stream holds no line of the tool's. `exit.txt`
    // and the later binary's `signal 15` hold the stop either way.
    let said = (stderr.lines()).any(|line| line.starts_with("deadline: "));
    assert!(
        stderr.lines().last() == Some("deadline: bash passed 20s; stopping it") || !said,
        "{stderr}"
    );
}

/// Where the write of the tool's limit line can succeed, that line, whole, is the last line of
/// the lane's standard error. The stream is a regular file, and the later binary, a member of
/// the group the tool stops, stays at its `TERM` until that file holds a line of the tool's, as
/// [`Act::MarkThenStay`] states, so the tool lives until its line is written. A tool that
/// writes no limit line fails the case at that last line.
#[test]
fn a_suite_its_watchdog_stopped_ends_the_lane_s_standard_error_with_the_tool_s_limit_line() {
    let later = |suite: &Suite| {
        let said = suite.base().join("lane.err");
        let said = said.to_str().expect("the lane's directory is UTF-8");
        Act::MarkThenStay("printed".into(), said.to_owned())
    };
    let Some(stderr) = watchdog_stopped(later, None) else {
        return;
    };
    assert_eq!(
        stderr.lines().last(),
        Some("deadline: bash passed 20s; stopping it"),
        "{stderr}"
    );
}

/// A suite whose watchdog's tool writes its limit line where nobody reads is still stopped: the
/// launcher gives the tool a full pipe with an idle reader as its standard error, the lane's
/// standard error holds no line of the tool's, and [`watchdog_stopped`] holds the stop as it
/// does where the line is written.
#[test]
fn a_suite_is_stopped_by_a_watchdog_whose_tool_writes_where_nobody_reads() {
    let (_held, taking) = crate::lane_supervise::full();
    let later = |_: &Suite| Act::MarkThenSleep("printed".into());
    let Some(stderr) = watchdog_stopped(later, Some(&taking)) else {
        return;
    };
    assert!(
        !stderr.lines().any(|line| line.starts_with("deadline: ")),
        "{stderr}"
    );
}

/// The later binary waits for the case's go-ahead, which the case writes two seconds behind the
/// binary's mark. The lane reads its whole-second counter ahead of the suite's start and behind
/// its end, so the suite's line holds two seconds or more and at most one second above the whole
/// seconds the case counted around the lines, and it names the watchdog the lines were given.
#[test]
fn the_lane_states_the_seconds_its_suite_took_beside_its_watchdog() {
    let Some(suite) = Suite::new() else {
        return;
    };
    let (waiting, go) = (
        suite.base().join("tmp/waiting"),
        suite.base().join("tmp/go"),
    );
    let attempts = [(
        "a test that waits for its go-ahead",
        Act::MarkThenAwait("waiting".into(), "go".into()),
    )];
    let arranged = Arranged::new(&attempts).bound(128).watchdog("2m");
    let began = Instant::now();
    let started = suite.start(&arranged);
    arrived(&waiting);
    std::thread::sleep(Duration::from_secs(2));
    File::create_new(&go).expect("the go-ahead is written");
    let ended = started.ended();
    let spent = began.elapsed().as_secs();
    assert_eq!(ended.code, Some(0), "{}{}", ended.stdout, ended.stderr);
    let (seconds, watchdog, behind) = behind_the_suite(&ended);
    assert_eq!((watchdog, behind), ("2m", ""), "{}", ended.stdout);
    assert!(
        (2..=spent + 1).contains(&seconds),
        "the suite took {seconds} s inside the case's {spent} s: {}",
        ended.stdout
    );
    assert_eq!(suite.evidence_text("exit.txt"), "0\n");
}

/// The interval runs from the modification time of `exit.txt` to that of `lane.err`, which the
/// lane writes on either side of its 30-second wait for the copier.
#[test]
fn a_process_that_outlives_the_suite_with_its_output_open_holds_the_lane_thirty_seconds() {
    let Some(suite) = Suite::new() else {
        return;
    };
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
    // 29 allows for the rounding of the two files' times; 50 leaves 20 seconds above the wait for
    // a host that holds the lane's shell back.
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
    assert_eq!(suite.evidence_text("run.txt"), printed);
    assert_eq!(suite.evidence_text("exit.txt"), "0\n");
    only_the_sleeper_remains(&suite);
}

/// The case kills the copier, a stand-in `cat` that records its id, through a pidfd that pins it
/// by the lane's marker, and then lets the test process print into the pipe.
#[test]
fn a_copier_that_ended_ahead_of_the_suite_s_output_fails_the_lane() {
    let Some(suite) = Suite::new() else {
        return;
    };
    let named = suite.base().join("named");
    made(&named);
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
        Act::MarkThenAwait("killing".into(), "killed".into()),
    )];
    let arranged = Arranged::new(&attempts)
        .bound(128)
        .env("PATH", ahead(&suite, &named));
    let started = suite.start(&arranged);
    arrived(&killing);
    let id = recorded(&copier);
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
    File::create_new(&killed).expect("the go-ahead is written");
    let ended = started.ended();
    let reason = "the copy of the suite's output ended 137 ahead of the output's end; run.txt may \
                  lack lines the suite printed";
    let shown = (ended.code, behind_the_suite(&ended).2);
    assert_eq!(
        shown,
        (Some(1), format!("::error::{reason}\n").as_str()),
        "{}",
        ended.stderr
    );
    assert_eq!(suite.evidence_text("failure.txt"), format!("{reason}\n"));
    let summary = suite.read("summary.md");
    assert_eq!(
        summary.lines().last(),
        Some(format!("- red: {reason}").as_str())
    );
    assert_eq!(suite.evidence_text("run.txt"), "");
    assert_eq!(suite.evidence_text("exit.txt"), "101\n");
}

/// The case sends `SIGTERM` to the lane's shell, its own child, once the second attempt's mark
/// stands, while the first attempt's `sleep 600` holds the suite's pipe open.
#[test]
fn a_stop_of_the_lane_leaves_no_copier_of_its_suite_s_output() {
    let Some(suite) = Suite::new() else {
        return;
    };
    let stopping = suite.base().join("tmp/stopping");
    let attempts = [
        (
            "a process left behind with the suite's output open",
            Act::LeaveBehind,
        ),
        (
            "the lane stopped while the suite runs",
            Act::MarkThenSleep("stopping".into()),
        ),
    ];
    let started = suite.start(&Arranged::new(&attempts));
    arrived(&stopping);
    started.signal(libc::SIGTERM);
    let ended = started.ended();
    assert_eq!(ended.code, Some(143), "{}{}", ended.stdout, ended.stderr);
    assert_eq!(suite.evidence_text("exit.txt"), "143\n");
    only_the_sleeper_remains(&suite);
}

#[test]
fn the_suite_alone_starts_with_the_build_record_the_lane_took_from_its_build() {
    let Some(suite) = Suite::new() else {
        return;
    };
    let attempts = [(
        "the build record",
        Act::PrintVariable("WEAKEN_BUILD_RECORD".into()),
    )];
    let ended = suite.run(&Arranged::new(&attempts).bound(128));
    assert_eq!(ended.code, Some(0), "{}{}", ended.stdout, ended.stderr);
    let printed = "/deps/kestrike-0123abcd.d\nthe build record: wrote\n";
    assert_eq!(suite.evidence_text("run.txt"), printed);
}

#[test]
fn a_held_test_process_builds_below_the_target_directory_the_lane_made_at_the_checkout_s_top() {
    let launcher = fs::read_to_string(top().join("scripts/tool.sh")).expect("the launcher reads");
    let built = first(r"(?m)^    output=\$top/(target/\S+)$", &launcher)[1].to_owned();
    let Some(suite) = Suite::new() else {
        return;
    };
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
    let Some(suite) = Suite::new() else {
        return;
    };
    let kept = suite.checkout().join("target/tools/kept");
    made(kept.parent().expect("kept has a directory"));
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
        let texts = (text_of(&kept), text_of(made));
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
    let Some(suite) = Suite::new() else {
        return;
    };
    let marked = mkdir_that_fails_on_target(&suite, "\"$mkdir\" target");
    let name = "the launcher's build directory below the directory that stands";
    let attempts = [(name, made_below("target/tools"))];
    if assert_the_lane_judged_the_runner_s_rows(&suite, &attempts, &format!("{name}: wrote\n")) {
        assert_eq!(
            text_of(&marked).as_deref(),
            Some("failed\n"),
            "{}",
            marked.display()
        );
    }
}

fn stops_at_a_failed_mkdir_of_target(suite: &Suite, makes: &str) -> Option<PathBuf> {
    if !held_domain() {
        return None;
    }
    let marked = mkdir_that_fails_on_target(suite, makes);
    let ended = suite.run(&Arranged::new(&[]));
    let shown = (
        ended.code,
        behind_the_unheld_step(&ended),
        ended.stderr.as_str(),
    );
    assert_eq!(shown, (Some(1), "", ""));
    assert_eq!(text_of(&marked).as_deref(), Some("failed\n"));
    assert!(
        !suite
            .read("summary.md")
            .contains(&held_line(&suite.evidence()))
    );
    assert_eq!(
        suite.evidence_text("run.txt"),
        "planted\n",
        "the suite started behind a failed mkdir"
    );
    Some(suite.checkout().join("target"))
}

#[test]
fn a_held_lane_stops_where_its_mkdir_of_target_fails_and_no_entry_stands() {
    let Some(suite) = Suite::new() else {
        return;
    };
    if let Some(target) = stops_at_a_failed_mkdir_of_target(&suite, ":") {
        assert!(absent(&target));
    }
}

#[test]
fn a_held_lane_stops_where_its_mkdir_of_target_fails_and_a_file_stands() {
    let Some(suite) = Suite::new() else {
        return;
    };
    if let Some(target) = stops_at_a_failed_mkdir_of_target(&suite, ": > target") {
        assert!(target.is_file());
    }
}

fn with_a_target_that_is_no_directory(
    suite: &Suite,
    take: impl FnOnce(&Path),
    error: &str,
) -> Option<PathBuf> {
    if !held_domain() {
        return None;
    }
    let taken = suite.checkout().join("target");
    made(&suite.checkout());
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
        suite.evidence_text("run.txt"),
        suite.evidence_text("exit.txt"),
    );
    assert_eq!(texts, (format!("{name}: {error}\n"), "0\n".to_owned()));
    Some(taken)
}

#[test]
fn a_held_lane_leaves_a_target_that_is_a_regular_file_and_runs_the_suite() {
    let Some(suite) = Suite::new() else {
        return;
    };
    let take = |entry: &Path| fs::write(entry, "taken\n").expect("the file is written");
    if let Some(taken) = with_a_target_that_is_no_directory(&suite, take, "ENOTDIR") {
        let linked = fs::symlink_metadata(&taken)
            .expect("the entry stands")
            .is_symlink();
        assert_eq!(
            (linked, text_of(&taken)),
            (false, Some("taken\n".to_owned()))
        );
    }
}

#[test]
fn a_held_lane_leaves_a_target_that_is_a_link_without_an_end_and_runs_the_suite() {
    let Some(suite) = Suite::new() else {
        return;
    };
    let take = |entry: &Path| symlink("no-such-directory", entry).expect("the link is made");
    if let Some(taken) = with_a_target_that_is_no_directory(&suite, take, "ENOENT") {
        assert_eq!(
            fs::read_link(&taken).ok(),
            Some(PathBuf::from("no-such-directory"))
        );
        let end = taken.with_file_name("no-such-directory");
        assert!(absent(&end));
    }
}
