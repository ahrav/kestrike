//! A SIGINT, SIGTERM or SIGHUP sent to the tool while a judge runs ends the tool with status 128 plus the
//! signal's number and both streams empty; the judge ends and its scratch tree is removed. A SIGTERM
//! pending at the tool's start ends it with 143 ahead of the first judge. A SIGKILL ends the tool alone:
//! the judge and its scratch tree remain, and the case ends that judge itself.

use std::os::unix::process::CommandExt;

use super::{ANSWER, Judge, Tree, WAIT, Watch, adopting, defaulted, finished, started, waited};
use crate::pre_push_checks::push::signal as send;

#[test]
fn a_sigterm_while_a_judge_runs_exits_143_with_the_judge_reaped_and_the_scratch_tree_removed() {
    adopting();
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP, libc::SIGKILL] {
        let tree = Tree::new(if signal == libc::SIGKILL {
            ANSWER
        } else {
            WAIT
        });
        let mut command = tree.command();
        defaulted(&mut command, &[libc::SIGINT, libc::SIGTERM, libc::SIGHUP]);
        let tool = started(&mut command);
        let judge = Judge::published(&tree.mark);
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
            std::fs::write(tree.marked(".ask"), "").expect("the judge is asked");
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
            assert!(!tree.marked(".where").exists(), "no judge starts");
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

#[test]
fn a_record_with_another_start_time_names_no_judge_and_its_process_runs_on() {
    for published in [false, true] {
        let tree = Tree::new(WAIT);
        let mut command = std::process::Command::new("/bin/sleep");
        command
            .arg("600")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        let helper = started(&mut command);
        let path = format!("/proc/{}/stat", helper.id());
        let stat = std::fs::read(&path).expect("the helper's record reads");
        let (pid, _, start) = super::recorded(&stat).expect("a stat record");
        let start = if published { start } else { start + 1 };
        let fields = "0 ".repeat(18);
        std::fs::write(&tree.mark, format!("{pid} (sleep) S {fields}{start} 0\n"))
            .expect("the record is written");
        let held = std::panic::catch_unwind(|| Judge::waited_for_elsewhere(&tree.mark));
        assert_eq!(
            held.is_ok(),
            published,
            "a judge is held where the record's start time is the process's"
        );
        let running = || {
            std::fs::read(&path)
                .ok()
                .and_then(|stat| super::recorded(&stat))
                .is_some_and(|(_, state, _)| state != b'Z' && state != b'X')
        };
        assert!(
            running(),
            "the process a refused or held record names gets no signal at the hold"
        );
        drop(held);
        assert!(
            waited(|| running() != published),
            "the drop of a held judge ends its process, and a refused record leaves its process running"
        );
        if published {
            let state = std::fs::read(&path)
                .ok()
                .and_then(|stat| super::recorded(&stat))
                .map(|(_, state, _)| state);
            assert_eq!(
                state,
                Some(b'Z'),
                "the judge's drop leaves the ended helper to its one waiter"
            );
            assert_eq!(
                finished(helper).code,
                None,
                "the helper's waiter reads an end by the judge's signal"
            );
        }
    }
}
