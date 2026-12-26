//! The run preserves the checkout's Git state except for the score, which the
//! run writes through a staging file beside it in `target/plants`, a directory the run makes with
//! `target` when both directories are missing. The run removes its worktrees. A signal stops the running child,
//! removes the worktrees and exits 128 plus the signal with no score.

use std::time::Duration;

use super::fixture::{
    APART, Fixture, PLANTS, Runner, extras, mode_bits, names_in, shown, text_of, wait_for, waited,
};
use super::standins::TRACES;
use crate::pre_push_checks::file_size::started;
use crate::restart::shell_word;
use crate::scratch_support::{
    FILE_SIZE, MARK, delegating, executable_on, ignored_masks, ignoring_file_size, mask_record,
};

/// A run of every plant but those that need a signal leaves the checkout's Git state as it was but for
/// the score. The run creates `target/plants` and its parent. Only `target/plants/score.json` remains
/// in `target/plants`.
#[test]
fn the_starting_checkout_stays_unchanged_but_for_the_score() {
    let mut fx = Fixture::new();
    let mut names: Vec<String> = PLANTS.iter().map(|(name, _)| (*name).to_owned()).collect();
    names.extend(
        extras()
            .into_iter()
            .filter(|name| !APART.contains(&name.as_str())),
    );
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    fx.stock(&names);
    let before = fx.state();
    let done = fx.run(&names, &[]);
    assert_eq!(done.code, 1, "{}", done.stderr);
    fx.verdict("p-lock", "missed", "each expected profile reached 300 runs");
    assert_eq!(names_in(fx.score_dir()), ["score.json"]);
    std::fs::remove_file(&fx.score).expect("the score is removed");
    assert_eq!(fx.state(), before);
}

/// A run of the whole store names no plant in its settings.
#[test]
fn a_run_of_the_whole_store_selects_no_plant_in_its_settings() {
    let mut fx = Fixture::new();
    fx.run(&[], &[]);
    let (written, _) = fx.results();
    let Some(kestrike_tools::json::Value::Object(settings)) = written.get("settings") else {
        panic!("the score holds its settings");
    };
    assert_eq!(shown(settings.get("plants")), "null");
}

/// A file `score.json.tmp` and a link `.score.json.link` beside the score stay as they were, and the
/// score has mode `0o640` under umask `0o027`.
#[test]
fn a_staging_file_or_link_beside_the_score_stays_as_it_was() {
    let mut fx = Fixture::new();
    let beside = fx.score_dir().to_path_buf();
    std::fs::create_dir_all(&beside).expect("made");
    let (sentinel, target) = (beside.join("score.json.tmp"), fx.scratch.join("target"));
    std::fs::write(&sentinel, "a sentinel\n").expect("written");
    std::fs::write(&target, "a target\n").expect("written");
    let link = beside.join(".score.json.link");
    std::os::unix::fs::symlink(&target, &link).expect("linked");
    let (code, err) = fx
        .spawn(
            &["p-miss"],
            &["sh", "-c", "umask 027; exec \"$@\"", "sh"],
            false,
        )
        .finish();
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        std::fs::read_to_string(&sentinel).expect("reads"),
        "a sentinel\n"
    );
    assert!(
        link.symlink_metadata()
            .expect("stats")
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        std::fs::read_to_string(&target).expect("reads"),
        "a target\n"
    );
    assert!(
        !fx.score
            .symlink_metadata()
            .expect("stats")
            .file_type()
            .is_symlink()
    );
    assert_eq!(mode_bits(&fx.score), 0o640);
    assert_eq!(
        names_in(&beside),
        [".score.json.link", "score.json", "score.json.tmp"]
    );
}

/// A score that is a link is replaced, and its target stays.
#[test]
fn a_score_that_is_a_link_is_replaced_and_its_target_stays() {
    let mut fx = Fixture::new();
    let target = fx.scratch.join("elsewhere.json");
    std::fs::write(&target, "another file\n").expect("written");
    std::fs::create_dir_all(fx.score_dir()).expect("made");
    std::os::unix::fs::symlink(&target, &fx.score).expect("linked");
    let done = fx.run(&["p-noprofile"], &[]);
    assert_eq!(done.code, 0, "{}", done.stderr);
    assert!(
        !fx.score
            .symlink_metadata()
            .expect("stats")
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        std::fs::read_to_string(&target).expect("reads"),
        "another file\n"
    );
    let (written, _) = fx.results();
    assert_eq!(text_of(written.get("commit").expect("a commit")), fx.head);
}

/// A tracked file of the store staged under the name `score.json` makes the store differ from `HEAD`:
/// the refusal names the rename as `git status` prints it, and the renamed file keeps its bytes.
#[test]
fn a_store_file_staged_as_a_rename_to_score_json_is_rejected() {
    let mut fx = Fixture::new();
    std::fs::write(fx.store.join("notes.txt"), "notes\n").expect("written");
    fx.commit("a note in the store");
    fx.git(&[
        "mv",
        "verification/plants/notes.txt",
        "verification/plants/score.json",
    ]);
    let done = fx.run(&["p-miss"], &[]);
    fx.rejected(
        &done,
        "the plant store differs from HEAD at verification/plants/notes.txt -> \
         verification/plants/score.json; commit the plants first",
    );
    assert_eq!(
        std::fs::read_to_string(fx.store.join("score.json")).expect("reads"),
        "notes\n"
    );
}

/// A run leaves an index whose plant entry is stale as it was.
#[test]
fn a_run_leaves_an_index_whose_plant_entry_is_stale_as_it_was() {
    let mut fx = Fixture::new();
    let index = fx.repo.join(".git/index");
    let before = std::fs::read(&index).expect("reads");
    let record = fx.store.join("p-noprofile/plant.json");
    let later = std::fs::metadata(&record)
        .expect("stats")
        .modified()
        .expect("a time")
        + Duration::from_secs(5);
    std::fs::File::options()
        .write(true)
        .open(&record)
        .expect("opens")
        .set_modified(later)
        .expect("set");
    let done = fx.run(&["p-noprofile"], &[]);
    assert_eq!(done.code, 0, "{}", done.stderr);
    assert_eq!(std::fs::read(&index).expect("reads"), before);
    fx.git(&["status", "--porcelain"]);
    assert_ne!(
        std::fs::read(&index).expect("reads"),
        before,
        "a refreshing status rewrites the stale index"
    );
}

/// A worktree the run cannot remove exits 4, is named, and leaves no score.
#[test]
fn a_worktree_the_run_cannot_remove_exits_4_and_names_it() {
    let mut fx = Fixture::new();
    let (name, path) = fx.git_shim("remove", "echo 'a refused removal' >&2; exit 1");
    let done = fx.run(&["p-miss"], &[(name, &path)]);
    assert_eq!(done.code, 4, "{}", done.stderr);
    let tree = fx.work.join("plants/p-miss/tree");
    assert!(
        done.stderr.contains(&format!(
            "plant-runner left the worktree {}",
            tree.display()
        )),
        "{}",
        done.stderr
    );
    assert!(!fx.score.exists());
}

/// The runner invokes `campaign sim archive` even when every `git worktree list` call fails, then exits
/// 4.
#[test]
fn a_failed_listing_after_the_proof_s_release_lets_the_archive_build() {
    let mut fx = Fixture::new();
    let (name, path) = fx.git_shim("list", "echo 'a refused listing' >&2; exit 1");
    let done = fx.run(&["p-miss"], &[(name, &path)]);
    assert_eq!(done.code, 4, "{}", done.stderr);
    assert_eq!(fx.calls(&["sim", "archive"]).len(), 1, "{}", done.stderr);
}

/// A worktree listing that fails exits 4 and names the worktree.
#[test]
fn a_worktree_listing_that_fails_exits_4_and_names_the_worktree() {
    let mut fx = Fixture::new();
    let (name, path) = fx.git_shim("list", "echo 'a refused listing' >&2; exit 1");
    let done = fx.run(&["p-miss"], &[(name, &path)]);
    assert_eq!(done.code, 4, "{}", done.stderr);
    let tree = fx.work.join("plants/p-miss/tree");
    let named = format!(
        "plant-runner cannot tell whether the worktree {} remains",
        tree.display()
    );
    assert!(done.stderr.contains(&named), "{}", done.stderr);
    assert!(!fx.score.exists());
}

/// A signal during the worktree add lands while the cleanup's removal is refused: the cleanup names
/// the worktree before the run exits 128 plus the signal, with no stand-in call and no score. The `git`
/// stand-in pauses in the add, and the case signals the tool it holds.
#[test]
fn a_worktree_the_run_cannot_remove_after_a_signal_is_named_before_the_signal_s_exit() {
    let mut fx = Fixture::new();
    let action = "case \" $* \" in *\" add \"*) pause_for_signal; sleep 0.5;; \
                  *\" remove \"*) echo 'a refused removal' >&2; exit 1;; esac";
    let (name, path) = fx.git_shim("worktree", action);
    let mut runner = fx.spawn_with(&["p-miss"], &[], false, |command| {
        command.env(name, &path);
    });
    runner.signal_paused(libc::SIGTERM);
    let (code, stderr) = runner.finish();
    assert_eq!(code, 128 + libc::SIGTERM, "{stderr}");
    let tree = fx.work.join("plants/p-miss/tree");
    assert!(
        stderr.contains(&format!(
            "plant-runner left the worktree {}",
            tree.display()
        )),
        "{stderr}"
    );
    assert!(fx.calls(&[]).is_empty());
    assert!(!fx.score.exists());
}

/// A signal during the worktree add lets the add finish, then the worktree goes and the run exits 128
/// plus the signal with the checkout as it was. The `git` stand-in pauses ahead of the add, and the case
/// signals the tool it holds.
#[test]
fn a_signal_during_the_worktree_add_lets_the_add_finish_and_removes_the_worktree() {
    let mut fx = Fixture::new();
    let before = fx.state();
    let (started, finished) = (fx.scratch.join("started"), fx.scratch.join("finished"));
    let add = format!(
        "touch {}; pause_for_signal; sleep 0.5; \"$real\" \"$@\"; code=$?; touch {}; exit $code",
        shell_word(&started),
        shell_word(&finished)
    );
    let (name, path) = fx.git_shim("add", &add);
    let mut runner = fx.spawn_with(&["p-miss"], &[], false, |command| {
        command.env(name, &path);
    });
    runner.signal_paused(libc::SIGTERM);
    let (code, stderr) = runner.finish();
    assert_eq!(code, 128 + libc::SIGTERM, "{stderr}");
    assert!(
        started.exists() && finished.exists(),
        "the signal ended the worktree add"
    );
    assert!(fx.calls(&[]).is_empty());
    assert!(!fx.score.exists());
    assert_eq!(fx.state(), before);
}

/// `signal_run` starts the tool on `name` behind `prefix` and calls `at_ready` with `&runner` once the
/// stand-in is ready. It sends `first` and returns the tool's exit code and standard error. When
/// `second` is `None`, `signal_run` writes `release` before sending `first`, so the stand-in can exit as
/// soon as it marks SIGTERM. When `second` is `Some`, `signal_run` sends `second` once the stand-in
/// marks SIGTERM, waits 200 ms, checks that the tool is still running, and writes `release`. If the
/// stand-in marks no SIGTERM within 30 s, `signal_run` writes `abort` to release the stand-in and
/// panics after the tool exits. On success, `terminated` records SIGTERM, the checkout keeps its
/// initial state, and the score file is absent.
fn signal_run(
    fx: &mut Fixture,
    name: &str,
    (first, second): (i32, Option<i32>),
    group: bool,
    prefix: &[&str],
    at_ready: impl FnOnce(&Runner),
) -> (i32, String) {
    fx.stock(&[name]);
    let before = fx.state();
    let release = fx.scratch.join("release");
    if second.is_none() {
        std::fs::write(&release, "").expect("released");
    }
    let mut runner = fx.spawn(&[name], prefix, group);
    wait_for(&fx.scratch.join("ready"), &mut runner.child);
    at_ready(&runner);
    runner.signal(first, group);
    if let Err(missing) = waited(&fx.scratch.join("handling"), &mut runner.child) {
        std::fs::write(fx.scratch.join("abort"), "").expect("the stand-in is let go");
        let ended = runner.finish();
        panic!("{missing}; the tool then ended with {ended:?}");
    }
    if let Some(second) = second {
        runner.signal(second, group);
        std::thread::sleep(Duration::from_millis(200));
        assert!(
            matches!(runner.child.try_wait(), Ok(None)),
            "the tool exited before the stand-in finished"
        );
        std::fs::write(&release, "").expect("released");
    }
    let ended = runner.finish();
    let terminated =
        std::fs::read_to_string(fx.scratch.join("terminated")).expect("the stand-in ended");
    assert_eq!(terminated, libc::SIGTERM.to_string());
    assert!(!fx.score.exists());
    assert!(
        fx.repo.join("target").symlink_metadata().is_err(),
        "a run that a signal ends makes no target"
    );
    assert_eq!(fx.state(), before);
    ended
}

fn reset_markers(fx: &Fixture) {
    for marker in ["ready", "handling", "release", "terminated", "abort"] {
        let _ = std::fs::remove_file(fx.scratch.join(marker));
    }
    let _ = std::fs::remove_dir_all(&fx.work);
}

/// The first of two signals stops the sweep, removes the worktrees and gives the exit.
#[test]
fn a_signal_stops_the_sweep_and_removes_the_worktrees() {
    let mut fx = Fixture::new();
    for (first, second) in [
        (libc::SIGTERM, libc::SIGHUP),
        (libc::SIGINT, libc::SIGTERM),
        (libc::SIGTERM, libc::SIGINT),
    ] {
        reset_markers(&fx);
        let (code, err) = signal_run(&mut fx, "p-hang", (first, Some(second)), false, &[], |_| {});
        assert_eq!(code, 128 + first, "{err}");
    }
}

/// A signal during the archive build removes its target and worktree.
#[test]
fn a_signal_during_the_build_removes_its_target_and_worktree() {
    let mut fx = Fixture::new();
    let (code, err) = signal_run(
        &mut fx,
        "p-hangbuild",
        (libc::SIGTERM, Some(libc::SIGHUP)),
        false,
        &[],
        |_| {},
    );
    assert_eq!(code, 128 + libc::SIGTERM, "{err}");
    assert!(!fx.work.join("plants/p-hangbuild/target").exists());
}

/// A signal while `campaign confirm` or a seed check runs stops that child and ends the run with 128
/// plus the signal and no score, though the judgment that asked for the child goes on to its end.
#[test]
fn a_signal_during_confirm_or_a_seed_check_ends_the_run() {
    for name in ["p-hangconfirm", "p-hangseed"] {
        let mut fx = Fixture::new();
        let (code, err) = signal_run(&mut fx, name, (libc::SIGTERM, None), false, &[], |_| {});
        assert_eq!(code, 128 + libc::SIGTERM, "{name}: {err}");
    }
}

/// A signal to the tool's process group reaches the proof rerun, which leads a session of its own,
/// only through the tool; the proof's target and worktree go.
#[test]
fn a_signal_to_the_group_during_a_proof_rerun_reaches_the_proof_only_through_the_runner() {
    let mut fx = Fixture::new();
    let (code, err) = signal_run(
        &mut fx,
        "p-hangproof",
        (libc::SIGHUP, None),
        true,
        &[],
        |_| {},
    );
    assert_eq!(code, 128 + libc::SIGHUP, "{err}");
    assert!(!fx.work.join("proof/target").exists());
    assert!(!fx.work.join("proof/tree").exists());
    let out = std::fs::read_to_string(fx.work.join("proof/plant-p-hangproof.out"))
        .expect("the rerun's log reads");
    assert_eq!(out.trim_end(), "interruption: interrupted by signal 15");
    let sessions: Vec<(String, String)> = fx
        .proof_log()
        .iter()
        .map(|line| (text_of(&line[0]), text_of(&line[5])))
        .collect();
    assert_eq!(
        sessions,
        [("base", "true"), ("hangproof", "true")]
            .map(|(mode, led)| (mode.to_owned(), led.to_owned()))
    );
}

/// A tool started with SIGTERM blocked still takes it once its handlers stand: the handlers' install
/// unblocks the three handled signals, so the sweep is stopped and the run ends with 128 plus SIGTERM.
#[test]
fn a_sigterm_inherited_as_blocked_is_taken_once_the_handlers_stand() {
    use std::os::unix::process::CommandExt;
    let mut fx = Fixture::new();
    fx.stock(&["p-hang"]);
    let before = fx.state();
    let mut runner = fx.spawn_with(&["p-hang"], &[], false, |command| {
        // SAFETY: the hook runs in the forked child before `exec` and calls only `sigemptyset`,
        // `sigaddset` and `sigprocmask`, which are async-signal-safe, on a set of its own.
        unsafe {
            command.pre_exec(|| {
                let mut blocked: libc::sigset_t = std::mem::zeroed();
                libc::sigemptyset(&mut blocked);
                libc::sigaddset(&mut blocked, libc::SIGTERM);
                if libc::sigprocmask(libc::SIG_BLOCK, &blocked, std::ptr::null_mut()) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    });
    wait_for(&fx.scratch.join("ready"), &mut runner.child);
    runner.signal(libc::SIGTERM, false);
    wait_for(&fx.scratch.join("handling"), &mut runner.child);
    std::fs::write(fx.scratch.join("release"), "").expect("released");
    let (code, err) = runner.finish();
    assert_eq!(code, 128 + libc::SIGTERM, "{err}");
    assert!(!fx.score.exists());
    assert_eq!(fx.state(), before);
}

fn ignored_by(pid: u32) -> u64 {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).expect("the status reads");
    let mask = status
        .lines()
        .find_map(|line| line.strip_prefix("SigIgn:"))
        .expect("the status names the ignored signals");
    u64::from_str_radix(mask.trim(), 16).expect("a SigIgn mask is hexadecimal")
}

fn bit(signal: i32) -> u64 {
    1 << (signal - 1)
}

/// A runner that inherits SIGTERM as ignored keeps that ignore and still stops a proof rerun: the
/// rerun's tool starts with SIGTERM at its default action, so the SIGTERM the runner sends it on a
/// SIGHUP reaches the tool, which stops the held test with SIGTERM.
#[test]
fn a_proof_rerun_takes_the_runner_s_sigterm_where_the_runner_inherited_it_as_ignored() {
    let mut fx = Fixture::new();
    let mut kept = None;
    let (code, err) = signal_run(
        &mut fx,
        "p-hangproof",
        (libc::SIGHUP, None),
        false,
        &["sh", "-c", "trap '' TERM; exec \"$@\"", "sh"],
        |runner| kept = Some(ignored_by(runner.child.id()) & bit(libc::SIGTERM)),
    );
    assert_eq!(code, 128 + libc::SIGHUP, "{err}");
    assert_eq!(
        kept,
        Some(bit(libc::SIGTERM)),
        "the runner keeps its inherited ignore of SIGTERM"
    );
}

/// Where the runner inherits SIGINT, SIGTERM and SIGHUP as ignored, each Cargo of a proof rerun starts
/// with only SIGHUP ignored among the three. Each `campaign` command runs in the runner's session and
/// keeps all three signals ignored.
#[test]
fn the_proof_rerun_alone_starts_with_sigint_and_sigterm_at_their_defaults() {
    let mut fx = Fixture::new();
    fx.stock(&["p-miss"]);
    let (code, err) = fx
        .spawn_with(
            &["p-miss"],
            &["sh", "-c", "trap '' INT TERM HUP; exec \"$@\"", "sh"],
            false,
            |command| {
                command.env(TRACES, "1");
            },
        )
        .finish();
    assert_eq!(code, 0, "{err}");
    let three = bit(libc::SIGINT) | bit(libc::SIGTERM) | bit(libc::SIGHUP);
    let masks = |who: &str| -> Vec<u64> {
        fx.lines("signal-masks")
            .iter()
            .filter_map(|line| line.strip_prefix(who)?.strip_prefix(' '))
            .map(|mask| {
                u64::from_str_radix(mask, 16).expect("a SigIgn mask is hexadecimal") & three
            })
            .collect()
    };
    assert_eq!(masks("cargo"), [bit(libc::SIGHUP); 2]);
    let campaign = masks("campaign");
    assert!(!campaign.is_empty(), "the plant reaches a campaign command");
    assert!(campaign.iter().all(|mask| *mask == three), "{campaign:?}");
}
/// A SIGHUP the tool inherits as ignored stays ignored; a later SIGTERM ends the run.
#[test]
fn a_sighup_inherited_as_ignored_stays_ignored() {
    let mut fx = Fixture::new();
    fx.stock(&["p-hang"]);
    let before = fx.state();
    let mut runner = fx.spawn(
        &["p-hang"],
        &["sh", "-c", "trap '' HUP; exec \"$@\"", "sh"],
        false,
    );
    wait_for(&fx.scratch.join("ready"), &mut runner.child);
    runner.signal(libc::SIGHUP, false);
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        matches!(runner.child.try_wait(), Ok(None)),
        "an ignored SIGHUP stopped the run"
    );
    assert!(!fx.scratch.join("handling").exists());
    runner.signal(libc::SIGTERM, false);
    wait_for(&fx.scratch.join("handling"), &mut runner.child);
    std::fs::write(fx.scratch.join("release"), "").expect("released");
    let (code, err) = runner.finish();
    assert_eq!(code, 128 + libc::SIGTERM, "{err}");
    assert_eq!(fx.state(), before);
}

/// The stand-ins of `campaign` and of each proof rerun's `cargo metadata` log the
/// `GIT_NO_REPLACE_OBJECTS` each call sees, and the case's environment leaves it unset, so a line `1`
/// a call is the run's own setting.
#[test]
fn every_child_is_given_no_replacement_objects() {
    let mut fx = Fixture::new();
    let done = fx.run(&["p-miss"], &[]);
    assert_eq!(done.code, 0, "{}", done.stderr);
    let calls = [
        ("campaign", fx.calls(&[]).len()),
        ("cargo", fx.proof_log().len()),
    ];
    for (role, count) in calls {
        let seen = std::fs::read_to_string(fx.scratch.join(format!("{role}-no-replace")))
            .expect("the stand-in ran");
        assert_eq!(seen, "1\n".repeat(count), "{role}");
    }
}

/// A signal while a Git step runs kills Git with SIGKILL and ends the run within Git's grace, with 128
/// plus the signal, the worktrees removed and no score. Each row's Git step ignores SIGTERM, so only
/// SIGKILL ends it, and the step's process is gone once the tool has exited: the apply check of the
/// plant, the reset of the proof's worktree and the planted commit.
#[test]
fn a_signal_during_a_git_step_kills_git_and_ends_the_run() {
    for word in ["--check", "reset", "commit"] {
        let mut fx = Fixture::new();
        fx.stock(&["p-miss"]);
        let before = fx.state();
        let (ready, pid) = (fx.scratch.join("ready"), fx.scratch.join("git.pid"));
        let (_, path) = fx.git_shim(
            word,
            &format!(
                "trap '' TERM; echo $$ > {}; touch {}; exec sleep 30",
                shell_word(&pid),
                shell_word(&ready)
            ),
        );
        let real = fx.env.clone();
        fx.env.retain(|(name, _)| name != "PATH");
        fx.env.push(("PATH".into(), path.into()));
        let mut runner = fx.spawn(&["p-miss"], &[], false);
        wait_for(&ready, &mut runner.child);
        let start = std::time::Instant::now();
        runner.signal(libc::SIGTERM, false);
        let (code, err) = runner.finish();
        assert_eq!(code, 128 + libc::SIGTERM, "{word}: {err}");
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{word}: the run ended {:?} after the signal",
            start.elapsed()
        );
        let pid: libc::pid_t = std::fs::read_to_string(&pid)
            .expect("the step wrote its process id")
            .trim()
            .parse()
            .expect("a process id");
        // SAFETY: `kill` with signal 0 takes two integers and only checks that the process exists.
        let gone = unsafe { libc::kill(pid, 0) } == -1
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
        assert!(gone, "{word}: the Git step outlived the tool");
        fx.env = real;
        assert!(!fx.score.exists(), "{word}");
        assert_eq!(fx.state(), before, "{word}");
    }
}

/// A proof rerun that leaves a dangling link at the proof's target gives the plant no verdict. Cleanup
/// leaves the `proof/target` symlink in place.
#[test]
fn a_dangling_link_at_the_proof_s_target_is_named_by_no_cleanup_line() {
    let mut fx = Fixture::new();
    let done = fx.run(&["p-miss"], &[("STANDIN_LINK_TARGET_IN", "pass")]);
    assert_eq!(done.code, 3, "{}", done.stderr);
    fx.verdict("p-miss", "no verdict", "the proof's proof/target remained");
    assert!(
        !done.stderr.contains("left the proof's target directory"),
        "{}",
        done.stderr
    );
    let target = fx.work.join("proof/target");
    assert!(
        target
            .symlink_metadata()
            .expect("the link stands")
            .file_type()
            .is_symlink()
    );
}

/// A proof rerun that leaves at the proof's target a link into a directory the run cannot search ends
/// the run at the proof's release: the status read through the link fails with `EACCES`, so the run
/// prints no line of the second phase, names the path and the error, writes no score and exits 4. Root
/// searches a directory of mode 0, so the case returns early for root.
#[test]
fn a_link_at_the_proof_s_target_whose_status_cannot_be_read_ends_the_run_at_the_release() {
    if super::repository::is_root() {
        return;
    }
    let mut fx = Fixture::new();
    let locked = fx.scratch.join("locked");
    std::fs::create_dir(&locked).expect("made");
    super::repository::chmod(&locked, 0);
    let inside = locked.join("inside");
    let done = fx.run(
        &["p-miss"],
        &[
            ("STANDIN_LINK_TARGET_IN", "pass"),
            ("STANDIN_LINK_TARGET_TO", &inside.display().to_string()),
        ],
    );
    assert_eq!(done.code, 4, "{}", done.stderr);
    let target = fx.work.join("proof/target");
    assert_eq!(
        done.stderr,
        format!(
            "work: {}\np-miss: proof {{'head': 0, 'plant': 1}}\nplant-runner: {}: Permission denied \
             (os error 13)\n",
            fx.work.display(),
            target.display()
        )
    );
    assert!(!fx.score.exists());
    assert!(fx.calls(&[]).is_empty(), "no archive is built");
    let listed = fx.git(&["worktree", "list", "--porcelain"]);
    for tree in ["plants/p-miss/tree", "proof/tree"] {
        assert!(!fx.work.join(tree).exists(), "{tree} is removed");
        assert!(!listed.contains(tree), "{tree} is unlisted: {listed}");
    }
}

/// When the HEAD commit subject contains invalid UTF-8, the runner reports `no verdict` for `p-miss`
/// with the reason `the run failed: `.
#[test]
fn a_head_subject_that_is_no_utf_8_gives_every_plant_no_verdict() {
    let mut fx = Fixture::new();
    fx.stock(&["p-miss"]);
    let tree = fx.git(&["rev-parse", "HEAD^{tree}"]).trim().to_owned();
    let mut raw = format!(
        "tree {tree}\nparent {}\nauthor fixture <fixture@invalid> 1700000000 +0000\ncommitter fixture \
         <fixture@invalid> 1700000000 +0000\n\nplant ",
        fx.head
    )
    .into_bytes();
    raw.extend_from_slice(b"\xe9\n");
    let mut writer = std::process::Command::new("git")
        .arg("-C")
        .arg(&fx.repo)
        .args(["hash-object", "-t", "commit", "-w", "--stdin"])
        .env_clear()
        .envs(fx.env.iter().cloned())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("git starts");
    std::io::Write::write_all(&mut writer.stdin.take().expect("piped"), &raw).expect("written");
    let output = writer.wait_with_output().expect("git ends");
    assert!(output.status.success());
    let commit = String::from_utf8(output.stdout)
        .expect("an id")
        .trim()
        .to_owned();
    fx.git(&["reset", "--quiet", "--soft", &commit]);
    fx.head = commit;
    let done = fx.run(&["p-miss"], &[]);
    assert_eq!(done.code, 3, "{}", done.stderr);
    fx.verdict("p-miss", "no verdict", "the run failed: ");
    assert!(fx.proof_log().is_empty());
    assert!(fx.calls(&[]).is_empty());
}

/// Bash measures `ulimit -f` in 1024-byte blocks. The second run starts under a soft `RLIMIT_FSIZE` at
/// least 1 KiB below the first score's length, with the stand-ins' logs emptied, so every other file the
/// run and its children write stays below it: the run judges each plant as the first run did and stops
/// at the score's write.
#[test]
fn a_score_past_the_file_size_limit_exits_4_and_keeps_the_earlier_score() {
    const NAMES: [&str; 9] = [
        "p-catch",
        "p-miss",
        "p-nocause",
        "p-noprofile",
        "p-stale",
        "p-nobuild",
        "p-alarm",
        "p-other",
        "p-short",
    ];
    let mut fx = Fixture::new();
    let first = fx.run(&NAMES, &[]);
    assert_eq!(first.code, 1, "a miss without its cause: {}", first.stderr);
    let size = std::fs::metadata(&fx.score)
        .expect("the score stands")
        .len();
    let blocks = size / 1024 - 2;
    assert!(
        blocks >= 6,
        "a score of {size} bytes stands 1 KiB or more past the limit and leaves the run's other files room"
    );
    for log in [&fx.log, &fx.proofs] {
        std::fs::write(log, "").expect("the stand-ins' logs start empty, below the limit");
    }
    std::fs::write(&fx.score, "earlier\n").expect("written");
    fx.work = fx.scratch.join("again");
    let limit = format!("ulimit -S -f {blocks}; exec \"$@\"");
    let (code, err) = fx
        .spawn(&NAMES, &["bash", "-c", &limit, "bash"], false)
        .finish();
    assert_eq!(code, 4, "{err}");
    let results = |text: &str| -> Vec<String> {
        text.lines()
            .filter(|line| {
                NAMES
                    .iter()
                    .any(|name| line.starts_with(&format!("{name}: ")))
            })
            .map(str::to_owned)
            .collect()
    };
    let judged = results(&first.stderr);
    let again = results(&err);
    assert_eq!(
        again[..judged.len()],
        judged[..],
        "the run under the limit judges as the first did and reaches the score: {err}"
    );
    assert!(err.contains("plant-runner wrote no score: "), "{err}");
    assert_eq!(
        std::fs::read_to_string(&fx.score).expect("reads"),
        "earlier\n"
    );
    assert_eq!(names_in(fx.score_dir()), ["score.json"]);
}

/// `git_first` writes `text` to `fx.bin/git` and returns two variables for the run: `PATH` with
/// `fx.bin` ahead of the fixture's entries, and `REAL_GIT` with the executable Git those entries name.
fn git_first(fx: &Fixture, text: &str) -> [(&'static str, String); 2] {
    let path = fx
        .env
        .iter()
        .find(|(name, _)| name == "PATH")
        .map(|(_, value)| value.clone())
        .expect("the fixture's environment holds PATH");
    let real = executable_on("git", &path);
    std::fs::create_dir_all(&fx.bin).expect("the directory is made");
    super::repository::executable(&fx.bin.join("git"), text);
    [
        (
            "PATH",
            format!("{}:{}", fx.bin.display(), path.to_string_lossy()),
        ),
        ("REAL_GIT", real.to_string_lossy().into_owned()),
    ]
}

/// When the first `git` on `PATH` is a script without an interpreter line, the kernel returns `ENOEXEC`:
/// the run exits 4 at its first Git call, before the script executes, and writes no score. The same
/// script with `#!/bin/sh` writes the marker, and the run judges the plant.
#[test]
fn a_git_without_an_interpreter_line_fails_its_start_and_no_shell_runs_it() {
    for interpreter in [false, true] {
        let mut fx = Fixture::new();
        let [path, real] = git_first(&fx, &delegating(interpreter, MARK, "REAL_GIT"));
        let done = fx.run(&["p-catch"], &[(path.0, &path.1), (real.0, &real.1)]);
        let ran = fx
            .bin
            .join("ran")
            .try_exists()
            .expect("the marker's entry reads");
        assert_eq!(ran, interpreter, "{}", done.stderr);
        if interpreter {
            assert_eq!(done.code, 0, "{}", done.stderr);
        } else {
            assert_eq!(done.code, 4, "{}", done.stderr);
            assert!(
                done.stderr
                    .contains("git cannot be started: Exec format error (os error 8)"),
                "{}",
                done.stderr
            );
            assert!(!fx.score.exists());
        }
    }
}

/// Each Git child starts with SIGXFSZ outside its ignored set, whether the tool itself starts with
/// the signal at its default or ignored. The Git wrapper started under a shell that ignores SIGXFSZ
/// records the signal in its set.
#[test]
fn every_git_child_starts_with_sigxfsz_at_its_default() {
    for disposition in [libc::SIG_DFL, libc::SIG_IGN] {
        let mut fx = Fixture::new();
        let [path, real] = git_first(&fx, &delegating(true, &mask_record("git"), "REAL_GIT"));
        let (code, err) = fx
            .spawn_with(&["p-catch"], &[], false, |command| {
                command.env(path.0, &path.1).env(real.0, &real.1);
                started(command, disposition, None);
            })
            .finish();
        assert_eq!(code, 0, "{disposition:?}: {err}");
        let found = ignored_masks(&fx.bin, "git");
        assert!(found.len() >= 4, "{disposition:?}: {found:x?}");
        for mask in &found {
            assert_eq!(mask & FILE_SIZE, 0, "{disposition:?}: {found:x?}");
        }
        assert_eq!(
            ignoring_file_size(&fx.bin.join("git"), real.0, std::path::Path::new(&real.1)),
            [FILE_SIZE]
        );
    }
}
