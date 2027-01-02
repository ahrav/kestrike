//! A SIGINT, SIGTERM or SIGHUP sent to the tool while a judge runs ends the tool with status 128 plus the
//! signal's number and both streams empty; the judge ends and its scratch tree is removed. A SIGTERM
//! pending at the tool's start ends it with 143 ahead of the first judge. A SIGKILL ends the tool alone:
//! the judge and its scratch tree remain, and the case ends that judge itself.

use std::os::unix::process::CommandExt;

use super::{
    ANSWER, Gate, Judge, Tree, WAIT, Watch, adopting, defaulted, finished, started, waited,
};
use crate::pre_push_checks::push::signal as send;

#[test]
fn a_sigterm_while_a_judge_runs_exits_143_with_the_judge_reaped_and_the_scratch_tree_removed() {
    adopting();
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP, libc::SIGKILL] {
        // Each arm's judge waits at the gate. The drop of the gate ends a judge that a failing arm
        // has not pinned, where that judge holds the gate open or opens it after the drop.
        let tree = Tree::new(ANSWER);
        let gate = Gate::at(&tree.marked(".gate"));
        let mut command = tree.command();
        defaulted(&mut command, &[libc::SIGINT, libc::SIGTERM, libc::SIGHUP]);
        let judge;
        let tool = started(&mut command);
        judge = Judge::published(&tree.mark);
        assert!(
            judge.child_of(tool.id()),
            "the record at the marker is that of a child of the tool: {}",
            judge.pid
        );
        assert_eq!(tree.left().len(), 1, "{:?}", tree.left());
        send(tool.id(), signal);
        let run = finished(tool);
        if signal != libc::SIGKILL {
            assert_eq!(
                (run.code, run.stdout.as_str(), run.stderr.as_str()),
                (Some(128 + signal), "", ""),
                "signal {signal}"
            );
            assert!(judge.reaped(), "the judge {} is reaped", judge.pid);
            assert!(tree.left().is_empty(), "{:?}", tree.left());
        } else {
            assert_eq!(run.code, None);
            gate.release();
            assert!(
                waited(|| tree.marked(".answer").exists()),
                "the judge {} answers a request made behind the killed tool's reap",
                judge.pid
            );
            assert!(
                judge.running(),
                "the judge {} outlives a killed tool",
                judge.pid
            );
            assert_eq!(tree.left().len(), 1, "{:?}", tree.left());
            assert!(
                judge.kill(),
                "the judge {} ends at the case's SIGKILL",
                judge.pid
            );
            assert!(
                judge.collected(),
                "the case, as the nearest subreaper, reaps the judge {}",
                judge.pid
            );
        }
    }
}

#[test]
fn a_sigterm_pending_at_the_start_exits_143_with_no_scratch_tree_and_no_judge() {
    for pending in [false, true] {
        let tree = Tree::new(super::COPY);
        let watch = Watch::of(&tree.tmp);
        let mut command = tree.command();
        defaulted(&mut command, &[libc::SIGTERM]);
        if pending {
            // SAFETY: Between fork and `execve`, the closure uses the async-signal-safe functions
            // `sigemptyset`, `sigaddset`, `pthread_sigmask`, and `raise`. The signal set lives on the
            // child's stack.
            unsafe {
                command.pre_exec(|| {
                    let mut set: libc::sigset_t = std::mem::zeroed();
                    libc::sigemptyset(&mut set);
                    libc::sigaddset(&mut set, libc::SIGTERM);
                    if libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) != 0
                        || libc::raise(libc::SIGTERM) != 0
                    {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        let run = finished(started(&mut command));
        let made = watch.made();
        if pending {
            assert_eq!(
                (run.code, run.stdout.as_str(), run.stderr.as_str()),
                (Some(143), "", "")
            );
            assert!(!tree.marked(".where").exists(), "a judge reached its place");
            assert_eq!(
                made,
                Vec::<String>::new(),
                "no entry is made under the scratch parent at any time"
            );
        } else {
            assert_eq!(
                (run.code, run.stdout.as_str(), run.stderr.as_str()),
                (Some(0), "", "")
            );
            assert!(tree.marked(".where").exists(), "the judge starts");
            assert!(
                matches!(made.as_slice(), [name] if name.starts_with("chaos-replay-")),
                "the watch records the scratch tree made and removed: {made:?}"
            );
        }
        assert!(tree.left().is_empty(), "{:?}", tree.left());
    }
}

/// `Judge::waited_for_elsewhere` accepts a record when the helper carries the case's `MARK` token.
/// Dropping the judge terminates the helper and leaves its waiter responsible for reaping it. If the
/// helper lacks the token, `Judge::waited_for_elsewhere` panics and the helper keeps running.
#[test]
fn a_record_of_a_process_without_the_case_s_token_names_no_judge_and_its_process_runs_on() {
    for carries in [false, true] {
        let tree = Tree::new(WAIT);
        let mut command = std::process::Command::new("/bin/sleep");
        command
            .arg("600")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        if carries {
            command.env("MARK", &tree.mark);
        }
        let helper = started(&mut command);
        let probe = helper.pinned();
        let stat = std::fs::read(format!("/proc/{}/stat", helper.id()))
            .expect("the helper's record reads");
        std::fs::write(&tree.mark, stat).expect("the record is written");
        let held = std::panic::catch_unwind(|| Judge::waited_for_elsewhere(&tree.mark));
        assert_eq!(
            held.is_ok(),
            carries,
            "a judge is held where the record's process carries the case's token"
        );
        assert!(
            !probe.ended(),
            "the process a refused or held record names gets no signal at the hold"
        );
        drop(held);
        if carries {
            assert!(
                waited(|| probe.ended()),
                "the drop of a held judge ends its process"
            );
            assert!(
                !probe.reaped(),
                "the judge's drop leaves the ended helper to its one waiter"
            );
            assert_eq!(
                finished(helper).code,
                None,
                "the helper's waiter reads an end by the judge's signal"
            );
        } else {
            std::thread::sleep(std::time::Duration::from_millis(200));
            assert!(
                !probe.ended(),
                "a refused record leaves its process running"
            );
        }
    }
}

/// A stand-in that reaches its gate after the gate's drop exits 9 at its failed open. In the control
/// the case releases the gate it holds, and the stand-in reads its line and exits 0. The stand-in
/// waits for the end of its standard input ahead of its open, which the case closes once the gate is
/// dropped or released.
#[test]
fn a_stand_in_that_reaches_its_gate_after_the_gate_s_drop_fails_its_open_and_exits() {
    for dropped in [true, false] {
        let tree = Tree::new(WAIT);
        let gate = Gate::at(&tree.marked(".gate"));
        let mut command = std::process::Command::new("/bin/sh");
        command
            .args([
                "-c",
                "read -r held || :; read -r line < \"$1\" && [ \"$line\" = go ] || exit 9",
            ])
            .arg("sh")
            .arg(tree.marked(".gate"))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        let stand_in = started(&mut command);
        let held = if dropped {
            drop(gate);
            let name = std::fs::symlink_metadata(tree.marked(".gate"));
            let gone = name.map_err(|error| error.kind());
            assert_eq!(
                gone.err(),
                Some(std::io::ErrorKind::NotFound),
                "the gate's name"
            );
            None
        } else {
            gate.release();
            Some(gate)
        };
        let code = finished(stand_in).code;
        assert_eq!(code, Some(if dropped { 9 } else { 0 }), "dropped {dropped}");
        drop(held);
    }
}
