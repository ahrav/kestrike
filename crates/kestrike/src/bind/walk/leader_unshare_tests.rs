//! A leader's `unshare(CLONE_FILES)` under a walk of the host's own process
//! table: what the host's `unshare` and `kcmp` do, which the recheck's
//! rule for the table under a process's ID rests on.
//!
//! `unshare` with `CLONE_FILES` gives its caller a descriptor table of its
//! own, a copy, and every other task of the table keeps the table the
//! caller left. `kcmp` with `KCMP_FILES` answers zero only for two tasks
//! on one table. So behind a leader's `unshare` the process's ID names a
//! table no earlier thread is on, a thread the leader then starts shares
//! it, and a thread that started before the walk still shows that no exec
//! replaced the leader.
//!
//! The case forks a copy of the test process, whose leader starts a
//! thread, waits for a cue, unshares its table, opens the target in the
//! table it then holds and starts a second thread. The walk reads that one
//! process through the host's procfs, to its end: the rounds and a closing
//! pass, under a standing count and without the wait. [`Cued`] gives the
//! cue as the walk first opens the process's `task` directory: behind the
//! walk's reading of the table under the process's ID, and before it
//! compares the threads.
//! The kernel copies and installs the table inside one call, so the copy
//! holds nothing the walk has not read, and the case opens the target in
//! the installed table instead: the walk reports it only by reading the
//! table under the process's ID again.
//!
//! The case forks, so it runs in a fresh child of the test executable.

use std::collections::BTreeSet;
use std::ffi::{CStr, CString};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::FromRawFd;
use std::os::unix::ffi::OsStrExt;
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::sync::{Mutex, mpsc};
use std::thread;
use std::time::Duration;

use super::super::fixture::Fixture;
use super::super::host::Host;
use super::super::joined_threads::joined;
use super::{
    Directory, Facts, Listed, Node, Os, Procfs, ProcfsTable, Queue, Status, Unanswered, Walker,
    answer, boot_ticks, decimal, ended, numbers_tasks_as_kcmp, shares_leader_table,
};
use crate::exact_child;

/// Bounds the fresh child, which forks one copy and walks it once.
const CHILD_DEADLINE: Duration = Duration::from_secs(60);

/// A pipe's read end and write end, each closed on exec.
fn pipe() -> (File, File) {
    let mut ends = [0; 2];
    // SAFETY: `ends` is writable for the two descriptors `pipe2` returns.
    let made = unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) };
    assert_eq!(made, 0, "pipe2 failed");
    // SAFETY: both are descriptors this process now owns.
    unsafe { (File::from_raw_fd(ends[0]), File::from_raw_fd(ends[1])) }
}

/// Runs as the leader of a forked copy and returns its exit code. The
/// leader starts a thread and reports its ID on `ack`. At the first byte of
/// `cue` it unshares its descriptor table, opens `target` in the table it
/// then holds, starts a second thread, and reports the descriptor's number
/// and that thread's ID. Both threads stay until `cue` closes or carries a
/// second byte.
fn lead(mut cue: File, mut ack: File, target: &CStr) -> i32 {
    crate::exact_child::child_only();
    let (reported, tids) = mpsc::channel::<u32>();
    let stay = |released: mpsc::Receiver<()>| {
        let reported = reported.clone();
        move || {
            // SAFETY: `gettid` takes no arguments.
            let tid = unsafe { libc::gettid() };
            let _ = reported.send(u32::try_from(tid).unwrap());
            // The thread keeps its table until its release drops.
            let _ = released.recv();
        }
    };
    thread::scope(|scope| {
        let (release_earlier, released) = mpsc::channel::<()>();
        let earlier = scope.spawn(stay(released));
        joined(&mut [Some(earlier)], || {
            let _release_earlier = release_earlier;
            let Ok(earlier) = tids.recv() else { return 20 };
            if ack.write_all(&earlier.to_ne_bytes()).is_err() {
                return 21;
            }
            let mut byte = [0u8; 1];
            if cue.read_exact(&mut byte).is_err() {
                return 22;
            }
            // SAFETY: `unshare` takes no memory arguments.
            if unsafe { libc::unshare(libc::CLONE_FILES) } != 0 {
                return 23;
            }
            // SAFETY: `target` is NUL-terminated.
            let held = unsafe { libc::open(target.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC) };
            let Ok(held) = u32::try_from(held) else {
                return 24;
            };
            let (release_later, released) = mpsc::channel::<()>();
            let later = scope.spawn(stay(released));
            joined(&mut [Some(later)], || {
                let _release_later = release_later;
                let Ok(later) = tids.recv() else { return 25 };
                let sent = ack
                    .write_all(&held.to_ne_bytes())
                    .and_then(|()| ack.write_all(&later.to_ne_bytes()));
                if sent.is_err() {
                    return 26;
                }
                let _ = cue.read(&mut byte);
                0
            })
        })
    })
}

/// A forked copy of this process that runs [`lead`] as its leader, with
/// this process's ends of its two pipes. Dropping it kills and reaps it.
struct Copy {
    pid: libc::pid_t,
    cue: File,
    ack: File,
}

impl Copy {
    fn fork(target: &CStr) -> Self {
        crate::exact_child::child_only();
        let (cue_read, cue) = pipe();
        let (ack, ack_write) = pipe();
        let parent = libc::pid_t::try_from(std::process::id()).unwrap();
        // SAFETY: the copy runs only `lead` and leaves through `_exit`, so
        // it never returns into this process's test harness.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0, "fork failed");
        if pid == 0 {
            // SAFETY: `prctl` reads the `PR_SET_PDEATHSIG` signal as an
            // `unsigned long`, which the cast supplies; `getppid` and
            // `_exit` have no pointer preconditions. The kernel kills the
            // copy when the thread that forked it exits, and the copy
            // leaves at once when that thread exited before the call.
            unsafe {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong);
                if libc::getppid() != parent {
                    libc::_exit(0);
                }
            }
            // The copy's leader waits on `cue` for this process alone, and
            // this process reads `ack` to its end when the copy dies.
            drop((cue, ack));
            let code = panic::catch_unwind(AssertUnwindSafe(|| lead(cue_read, ack_write, target)));
            // SAFETY: `_exit` ends the copy without running the harness's
            // exit handlers.
            unsafe { libc::_exit(code.unwrap_or(101)) };
        }
        drop((cue_read, ack_write));
        Self { pid, cue, ack }
    }

    fn id(&self) -> u32 {
        u32::try_from(self.pid).unwrap()
    }

    /// The next number the copy's leader reports.
    fn reported(&self) -> io::Result<u32> {
        let mut number = [0u8; 4];
        (&self.ack).read_exact(&mut number)?;
        Ok(u32::from_ne_bytes(number))
    }

    /// Cues the copy's leader, and returns the number of the descriptor it
    /// then opened and the ID of the thread it then started.
    fn installed(&self) -> io::Result<(u32, u32)> {
        (&self.cue).write_all(&[0])?;
        Ok((self.reported()?, self.reported()?))
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        // SAFETY: `self.pid` is this process's child, and this is its one
        // wait; `waitpid` accepts a null status pointer.
        unsafe {
            libc::kill(self.pid, libc::SIGKILL);
            libc::waitpid(self.pid, std::ptr::null_mut(), 0);
        }
    }
}

/// The host's process table, cut down to the process `pid`, with one step
/// of the history at one of the walk's reads: the first open of the
/// directory `at` runs `cue` first. An open table comes with whether it is
/// the process table.
struct Cued<'c> {
    procfs: Procfs<'static>,
    pid: u32,
    at: CString,
    cue: Mutex<Option<Box<dyn FnOnce() + Send + 'c>>>,
}

impl Os for Cued<'_> {
    type Table = (ProcfsTable, bool);

    fn status(&self, path: &CStr) -> io::Result<Status> {
        self.procfs.status(path)
    }

    fn open(&self, path: &CStr) -> io::Result<Self::Table> {
        if path == self.at.as_c_str()
            && let Some(cue) = self.cue.lock().unwrap().take()
        {
            cue();
        }
        Ok((self.procfs.open(path)?, path == c"."))
    }

    fn entries(
        &self,
        (table, root): &Self::Table,
        records: &mut [u8],
        mut visit: impl FnMut(&CStr),
    ) -> io::Result<()> {
        self.procfs.entries(table, records, |name| {
            if !root || decimal(name) == Some(self.pid) {
                visit(name);
            }
        })
    }

    fn node(&self, (table, _): &Self::Table, name: &CStr) -> io::Result<Option<Node>> {
        self.procfs.node(table, name)
    }

    fn shares_leader_table(&self, pid: u32, tid: u32) -> bool {
        self.procfs.shares_leader_table(pid, tid)
    }

    fn started(&self, pid: u32, tid: u32) -> Option<u64> {
        self.procfs.started(pid, tid)
    }

    fn leader_started(&self, pid: u32) -> Option<u64> {
        self.procfs.leader_started(pid)
    }

    fn last_task(&self) -> Option<u32> {
        self.procfs.last_task()
    }

    fn own_process(&self) -> Option<u32> {
        self.procfs.own_process()
    }
}

/// A leader and a thread that started before the walk share a table. Behind
/// the walk's reading of the table under the process's ID, the leader
/// unshares its table, opens the target in the table it then holds and
/// starts a thread there. `kcmp` then places the earlier thread apart from
/// the leader and the later thread with it, and the target is open under
/// the process's ID and the later thread's, and under the earlier thread's
/// no longer. The earlier thread is listed first and shows no exec, so the
/// walk reports the target only when its closing pass reads the table
/// under the process's ID again.
#[test]
fn a_table_a_leader_unshares_behind_the_reading_of_its_table_is_read_again() {
    exact_child::run(
        "bind::walk::leader_unshare_tests::a_table_a_leader_unshares_behind_the_reading_of_its_table_is_read_again",
        CHILD_DEADLINE,
        || {
            let proc = Path::new("/proc");
            if !numbers_tasks_as_kcmp(proc) {
                eprintln!("not run: `/proc` numbers tasks as another PID namespace does");
                return;
            }
            let fixture = Fixture::new(4096);
            fixture.file("dev/held", "");
            let target = fixture.root.join("dev/held");
            let node = Host::node(&target).unwrap();
            let copy = Copy::fork(&CString::new(target.as_os_str().as_bytes()).unwrap());
            let pid = copy.id();
            let earlier = copy
                .reported()
                .expect("premise: the leader started a thread");
            if !shares_leader_table(pid, earlier) {
                eprintln!("not run: this kernel compares no descriptor tables");
                return;
            }
            // The walk begins in a later clock tick than the thread started in.
            thread::sleep(Duration::from_millis(50));
            let installed = Mutex::new(None);
            let os = Cued {
                procfs: Procfs {
                    root: Directory::open(libc::AT_FDCWD, c"/proc").unwrap(),
                    proc,
                    own: true,
                },
                pid,
                at: CString::new(format!("{pid}/task")).unwrap(),
                cue: Mutex::new(Some(Box::new(|| {
                    *installed.lock().unwrap() = copy.installed().ok();
                }))),
            };
            let facts = Facts {
                reports_count: fs::metadata("/proc/self/fd").is_ok_and(|meta| meta.len() > 0),
                kcmp: true,
                begun: boot_ticks(proc),
                walkers: 1,
            };
            assert!(facts.begun.is_some(), "premise: the boot clock is readable");
            let found = Mutex::new(Ok(Vec::new()));
            let matches = |found: Node| found == node;
            let round = |seen: &mut BTreeSet<Listed>| {
                let Ok(root) = os.open(c".") else {
                    return Err(Unanswered::Unread);
                };
                let queue = Queue::<<Cued as Os>::Table>::default();
                let listed = queue.list(&os, &root, seen);
                Walker::new(&os, &queue, &matches, facts).walk(&found);
                listed
            };
            let walked = ended(
                &os,
                &matches,
                facts,
                &found,
                round,
                Some((|| Some(0), || Ok(()))),
            );
            let answer = answer(found, walked).ok();
            let (held, later) = installed.lock().unwrap().expect(
                "premise: the walk opened the process's `task` directory, and the leader then \
                 unshared its table, opened the target and started a thread",
            );
            assert!(
                !shares_leader_table(pid, earlier),
                "`kcmp` places the earlier thread on the table of a leader that unshared its own"
            );
            assert!(
                shares_leader_table(pid, later),
                "`kcmp` places a thread the leader started behind its unshare apart from it"
            );
            let under = |task: &str| Host::node(&proc.join(format!("{pid}/{task}fd/{held}")));
            assert_eq!(
                under(""),
                Some(node),
                "the process's ID names the table the leader took"
            );
            assert_eq!(under(&format!("task/{later}/")), Some(node));
            assert_eq!(
                under(&format!("task/{earlier}/")),
                None,
                "the earlier thread left the table it shared with the leader"
            );
            assert_eq!(
                answer,
                Some(vec![node]),
                "the walk answered without the target, open in the table the process's ID names"
            );
        },
    );
}
