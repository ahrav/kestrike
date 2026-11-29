use std::thread;
use std::time::Duration;

use super::{Tree, WAIT, finished, gone, process_id, start_time, stop, waited};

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
    for signal in [libc::SIGTERM, libc::SIGKILL] {
        let tree = Tree::new(WAIT);
        let child = tree.command().spawn().expect("the tool starts");
        let pid = process_id(&tree.mark);
        let start = start_time(pid).expect("the judge runs");
        assert_eq!(tree.left().len(), 1, "{:?}", tree.left());
        let tool = libc::pid_t::try_from(child.id()).expect("a process id fits pid_t");
        // SAFETY: `kill` takes two integers and touches no memory of the caller; `child` is held unreaped
        // until `finished` waits for it, so `tool` names the tool.
        assert_eq!(unsafe { libc::kill(tool, signal) }, 0, "the signal is sent");
        let run = finished(child);
        if signal == libc::SIGTERM {
            assert_eq!(
                (run.code, run.stdout.as_str(), run.stderr.as_str()),
                (Some(143), "", "")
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
