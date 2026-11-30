//! A SIGINT, SIGTERM or SIGHUP sent to the tool while a judge runs ends the tool with status 128 plus the
//! signal's number and both streams empty; the judge ends and its scratch tree is removed. A SIGTERM
//! pending at the tool's start ends it with 143 ahead of the first judge. A SIGKILL ends the tool alone:
//! the judge and its scratch tree remain, and the case ends that judge itself.

use std::os::unix::process::CommandExt;
use std::thread;
use std::time::Duration;

use super::{Tree, WAIT, defaulted, finished, gone, process_id, start_time, stop, waited};

fn reaped(pid: libc::pid_t, start: u64) -> bool {
    waited(|| {
        if start_time(pid) != Some(start) {
            return true;
        }
        // SAFETY: `waitpid` accepts a null status pointer to discard the status, and `WNOHANG` returns at
        // once.
        unsafe { libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG) };
        false
    })
}

#[test]
fn a_sigterm_while_a_judge_runs_exits_143_with_the_judge_reaped_and_the_scratch_tree_removed() {
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP, libc::SIGKILL] {
        let tree = Tree::new(WAIT);
        let mut command = tree.command();
        defaulted(&mut command, &[libc::SIGINT, libc::SIGTERM, libc::SIGHUP]);
        let child = command.spawn().expect("the tool starts");
        let pid = process_id(&tree.mark);
        let start = start_time(pid).expect("the judge runs");
        assert_eq!(tree.left().len(), 1, "{:?}", tree.left());
        let tool = libc::pid_t::try_from(child.id()).expect("a process id fits pid_t");
        // SAFETY: `kill` takes two integers and touches no memory of the caller; `child` is held unreaped
        // until `finished` waits for it, so `tool` names the tool.
        assert_eq!(unsafe { libc::kill(tool, signal) }, 0, "the signal is sent");
        let run = finished(child);
        if signal != libc::SIGKILL {
            assert_eq!(
                (run.code, run.stdout.as_str(), run.stderr.as_str()),
                (Some(128 + signal), "", ""),
                "signal {signal}"
            );
            assert!(gone(pid, start), "the judge {pid} is gone");
            assert!(tree.left().is_empty(), "{:?}", tree.left());
        } else {
            assert_eq!(run.code, None);
            thread::sleep(Duration::from_millis(50));
            assert_eq!(
                start_time(pid),
                Some(start),
                "the judge outlives a killed tool"
            );
            assert_eq!(tree.left().len(), 1, "{:?}", tree.left());
            stop(pid, start);
            assert!(reaped(pid, start), "the judge {pid} is stopped");
        }
    }
}

#[test]
fn a_sigterm_pending_at_the_start_exits_143_with_no_scratch_tree_and_no_judge() {
    for pending in [false, true] {
        let tree = Tree::new(super::COPY);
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
        let run = finished(command.spawn().expect("the tool starts"));
        if pending {
            assert_eq!(
                (run.code, run.stdout.as_str(), run.stderr.as_str()),
                (Some(143), "", "")
            );
            assert!(!tree.marked(".where").exists(), "no judge starts");
        } else {
            assert_eq!(
                (run.code, run.stdout.as_str(), run.stderr.as_str()),
                (Some(0), "", "")
            );
            assert!(tree.marked(".where").exists(), "the judge starts");
        }
        assert!(tree.left().is_empty(), "{:?}", tree.left());
    }
}
