use std::os::unix::process::CommandExt;
use std::thread;
use std::time::Duration;

use super::{Judge, Tree, WAIT, Watch, defaulted, finished, started};
use crate::pre_push_checks::push::signal as send;

/// The judge is held by a pidfd from the record it published, so each row reads the fate of that one
/// process. Behind a tool ended by SIGKILL the judge's record still shows it running, and the case ends
/// the judge through the pidfd and sees its end there, whoever reaps it.
#[test]
fn a_sigterm_while_a_judge_runs_exits_143_with_the_judge_reaped_and_the_scratch_tree_removed() {
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP, libc::SIGKILL] {
        let tree = Tree::new(WAIT);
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
            thread::sleep(Duration::from_millis(50));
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
        }
    }
}

/// A watch of the scratch parent records every entry made there, one made and removed again included.
/// With the signal pending it records none; the control, the same start with no signal, records the
/// scratch tree.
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
