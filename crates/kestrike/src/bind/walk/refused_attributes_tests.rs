//! The walker must report the target node even when `statx` returns
//! `ENOENT` for a held procfs `fd` directory, where it may search that
//! directory, and must have no answer where it may not.
//!
//! procfs answers `statx` with `ENOENT` for the `fd` directory of a process
//! that exited, on a kernel that reports a table's entry count as that
//! directory's size. A descriptor on the directory stays open after the
//! process exits, so every listing of its holder's table returns its number
//! and every `statx` through that number reports `ENOENT`.
//! `Host::check_unused` refuses a bind when the walk has no answer, so the
//! walk must answer for such a table where it may search that directory,
//! and report the table's other descriptors.
//!
//! The walker shows that a pinned file whose `statx` returns `ENOENT` is a
//! procfs directory by resolving `.` relative to it, which the kernel
//! allows only for a directory the walker may search, and fails the walk
//! where that lookup is refused. procfs gives a task's `fd` directory to
//! the task's user at each lookup of the entry while the task has an
//! address space and is dumpable, and to root at a lookup between the
//! task's exit and its release, whichever process of the same procfs
//! mount makes the lookup. A walker with `CAP_DAC_READ_SEARCH` or
//! `CAP_DAC_OVERRIDE` searches the directory under either owner, and one
//! without them only under its own user. Each case therefore plays on two
//! holders: one whose directories [`Holder::of`] left alone between the
//! exit and the release, and one whose directories it looked up there.
//!
//! A case reads no owner. What its own lookup left, and what a lookup by
//! another process left, it reads as the walker does: the test process
//! keeps each directory open and resolves `.` relative to it ahead of
//! each play and behind it, under the credentials the walker has, and a
//! play counts where those lookups answer alike. That shows what this
//! process was allowed ahead of the play and behind it, where the
//! walker's own lookups of `.` fall. It shows no history of an owner
//! between the two: an access that changed and changed back there would
//! pass unseen, and under one of those capabilities every lookup
//! resolves, whoever owns the directory. The case expects by that answer:
//! the walker's answer where `.` resolved, and its refusal where `.`
//! answered `EACCES`. A play whose lookups differ is made again on a new
//! holder.
//!
//! On a run without those capabilities, a case whose first holder's
//! directories another process looked up between the exit and the
//! release has the refusal to assert on both holders and the walker's
//! answer on neither: the case reports the answer as not run through
//! [`not_run`], behind its assertions on both holders. On a run with one
//! of those capabilities, or on a kernel whose lookup between the exit
//! and the release leaves the directory to the task's user, the test
//! process may search the second holder's directories as it may the
//! first's: a case then has the walker's answer to assert on both holders
//! and the refusal on neither, and [`played`] reports the refusal as not
//! run through [`not_run`]. Where the environment requires the case's
//! body, `not_run` panics, for the refusal ahead of the case's assertion
//! on that second holder; where it does not, the case goes on, and its
//! parent reports it as not run.
//!
//! A case that forks runs its body through [`run_body`], in a fresh child
//! of the test executable, where it is the one test with open descriptors
//! and locks. The parent waits for the child for [`CHILD_DEADLINE`], a
//! budget that starts once the spawn has returned and bounds that wait
//! alone: not the spawn ahead of it, and not the kill, the reap and the
//! drains of the child's streams behind a wait that ran out. On a
//! credited completion, a one-case run that passed, the parent prints
//! that the body ran where the child's body returned with no call of
//! [`not_run`], and reports the case as not run itself where the child
//! called it. A child whose assertion fails, that a signal ends or that
//! still runs when the parent enforces the budget earns no credit: the
//! parent's case fails there, with neither report.

use std::ffi::{CStr, CString};
use std::fs::{self, File};
use std::io::{self, Write};
use std::mem::MaybeUninit;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::time::Duration;

use super::super::fixture::{Fixture, assert_exited_children_wait, not_run, run_body};
use super::super::host::Host;
use super::{
    Directory, Facts, Node, Os, Procfs, Queue, Unanswered, Walker, answer, boot_ticks,
    numbers_tasks_as_kcmp, procfs_directory,
};

const CHILD_DEADLINE: Duration = Duration::from_secs(60);

/// What a case reports through [`not_run`] where this process may search
/// the held directories of neither holder: no play of it then asserts the
/// walker's answer.
const UNANSWERED: &str = "the walker's answer on a holder whose held directories this process may \
                          search: it may search those of neither holder";

/// A directory [`Procfs`] opened.
type Table = <Procfs<'static> as Os>::Table;

/// A forked copy of this process. It holds every descriptor this process
/// held at the fork and waits for a signal. Dropping it kills and reaps it.
struct Copy(libc::pid_t);

impl Copy {
    fn fork() -> Self {
        crate::exact_child::child_only();
        // `exit` and `drop` wait for the copy, so an ended copy must stay until this process's wait.
        assert_exited_children_wait();
        let parent = libc::pid_t::try_from(std::process::id()).unwrap();
        // SAFETY: Between `fork` and termination, the child calls
        // `libc::prctl` to set its parent-death signal and otherwise calls
        // only the async-signal-safe `getppid`, `_exit`, and `pause`.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0, "fork failed");
        if pid == 0 {
            // `PR_SET_PDEATHSIG` makes the kernel kill the copy when the
            // thread that forked it exits. A copy that cannot set it exits
            // at once: a copy that paused without it would outlive this
            // process with every descriptor it holds. The `getppid` check
            // makes the copy exit if its parent died before
            // `PR_SET_PDEATHSIG` took effect.
            // SAFETY: `prctl` reads the `PR_SET_PDEATHSIG` signal as an
            // `unsigned long`, which the cast supplies; `getppid`,
            // `_exit(0)`, and `pause` have no pointer preconditions.
            unsafe {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong) != 0
                    || libc::getppid() != parent
                {
                    libc::_exit(0);
                }
                loop {
                    libc::pause();
                }
            }
        }
        Self(pid)
    }

    fn id(&self) -> u32 {
        u32::try_from(self.0).unwrap()
    }

    /// Kills the copy and returns once it has exited. The copy then awaits
    /// this process's wait, which `drop` makes. A signal's handler can
    /// interrupt the wait, which is then made again.
    ///
    /// # Panics
    ///
    /// Where the kill is refused, ahead of the wait, which would not
    /// return for a copy that lives; and where the wait fails for another
    /// cause than a signal.
    fn exit(&self) {
        let mut exited = MaybeUninit::<libc::siginfo_t>::uninit();
        // SAFETY: `self.0` is this process's child, and `kill` takes its
        // arguments by value.
        let killed = unsafe { libc::kill(self.0, libc::SIGKILL) };
        assert_eq!(killed, 0, "kill: {}", io::Error::last_os_error());
        loop {
            // SAFETY: `exited` is writable for one record, and `WNOWAIT`
            // leaves the child for the wait of `drop`.
            let waited = unsafe {
                libc::waitid(
                    libc::P_PID,
                    self.id(),
                    exited.as_mut_ptr(),
                    libc::WEXITED | libc::WNOWAIT,
                )
            };
            if waited == 0 {
                return;
            }
            let error = io::Error::last_os_error();
            assert_eq!(error.kind(), io::ErrorKind::Interrupted, "waitid: {error}");
        }
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        // The drop can run while a case unwinds, so it must not panic: it
        // reports a failure with `writeln!` and drops that write's result,
        // where `eprintln!` panics on a standard error that refuses the
        // write.
        // SAFETY: `self.0` is this process's child, and `kill` takes its
        // arguments by value.
        if unsafe { libc::kill(self.0, libc::SIGKILL) } != 0 {
            // A copy that was not killed may live, and a wait for it would
            // not return: the drop makes none.
            let refused = io::Error::last_os_error();
            let _ = writeln!(
                io::stderr(),
                "the copy {} was not killed: {refused}",
                self.0
            );
            return;
        }
        // A wait that a signal's handler interrupts leaves the copy
        // unreaped, so the wait is made again. Any other failure is
        // reported and ends the drop.
        loop {
            // SAFETY: `self.0` is this process's child, and this wait alone
            // reaps it; `waitpid` accepts a null status pointer.
            let reaped = unsafe { libc::waitpid(self.0, std::ptr::null_mut(), 0) };
            if reaped >= 0 {
                return;
            }
            let failed = io::Error::last_os_error();
            if failed.kind() != io::ErrorKind::Interrupted {
                let _ = writeln!(io::stderr(), "the copy {} was not reaped: {failed}", self.0);
                return;
            }
        }
    }
}

/// What [`Holder::of`] does with an `fd` directory it holds between the
/// exit of the directory's process and that process's release. The case
/// reads what either left by [`Holder::searchable`], and reads no owner.
#[derive(Debug, Clone, Copy)]
enum Exited {
    /// No lookup of the case's own. Another process can still look the
    /// directory up there.
    Untouched,
    /// One lookup of the directory by path, made by the case. Where procfs
    /// gives the directory to root at such a lookup, a process without
    /// `CAP_DAC_READ_SEARCH` and `CAP_DAC_OVERRIDE` may no longer search
    /// it.
    LookedUp,
}

/// A process whose table holds the target file and the `fd` directories of
/// two processes that exited, with the number each has in that table.
struct Holder {
    process: Copy,
    refused: CString,
    /// The second held directory, which a case reads behind the first.
    second: CString,
    held: CString,
    /// This process's own descriptors on the two held directories, which
    /// stay open for the lookups of [`Holder::searchable`].
    directories: [File; 2],
}

impl Holder {
    /// The open directories survive their processes, so the holder
    /// inherits a descriptor for the `fd` directory of each of two exited
    /// processes.
    fn of(target: &Path, exited: Exited) -> Self {
        crate::exact_child::child_only();
        let directories = [(); 2].map(|()| Self::left(exited));
        let target = File::open(target).unwrap();
        let number = |file: &File| CString::new(file.as_raw_fd().to_string()).unwrap();
        Self {
            process: Copy::fork(),
            refused: number(&directories[0]),
            second: number(&directories[1]),
            held: number(&target),
            directories,
        }
    }

    /// This process's descriptor on the `fd` directory of a copy that has
    /// exited and been reaped, with what `exited` does between the two.
    fn left(exited: Exited) -> File {
        crate::exact_child::child_only();
        let process = Copy::fork();
        let path = format!("/proc/{}/fd", process.id());
        let directory = File::open(&path).unwrap();
        if matches!(exited, Exited::LookedUp) {
            process.exit();
            // The case asks for the lookup of the entry and drops its
            // answer: what the lookup left shows in the lookups of
            // `searchable`.
            let _ = fs::metadata(&path);
        }
        drop(process);
        directory
    }

    fn table(&self, os: &Procfs<'_>) -> Table {
        os.open(&CString::new(format!("{}/fd", self.process.id())).unwrap())
            .unwrap()
    }

    /// Whether `.` resolves relative to each of the two held directories,
    /// which the kernel allows only for a directory this process may
    /// search: `false` where both lookups answer `EACCES`, and `None`
    /// where the two answer differently. The walker of [`walked`] makes
    /// the same lookup on the calling thread, under the same credentials.
    ///
    /// # Panics
    ///
    /// With the error of a lookup that fails in any other way.
    fn searchable(&self) -> Option<bool> {
        let [first, second] = self.directories.each_ref().map(Self::searched);
        (first == second).then_some(first)
    }

    /// Whether `.` resolves relative to `directory`, for
    /// [`searchable`](Self::searchable).
    fn searched(directory: &File) -> bool {
        // SAFETY: the path is NUL-terminated and `directory` is open.
        let found = unsafe {
            libc::openat(
                directory.as_raw_fd(),
                c".".as_ptr(),
                libc::O_PATH | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        };
        if found >= 0 {
            // SAFETY: a nonnegative result is a descriptor this process now owns.
            drop(unsafe { OwnedFd::from_raw_fd(found) });
            return true;
        }
        let error = io::Error::last_os_error();
        assert_eq!(
            error.raw_os_error(),
            Some(libc::EACCES),
            "the lookup of `.` relative to a held directory: {error}"
        );
        false
    }
}

/// Makes `play` on a holder of directories `exited`, and again on a new
/// holder for as long as this process's lookups of `.` relative to the
/// two held directories, made ahead of the play and behind it, answer
/// differently, for one directory and the other or ahead and behind: what
/// this process may search then changed under the play, or differs
/// between the two directories.
/// Returns the answer of lookups that agree, as
/// [`Holder::searchable`] gives it, with what that play returned. Lookups
/// that agree show what this process was allowed ahead of the play and
/// behind it, where the walker's lookups of `.` fall; an access that
/// changed and changed back between them would pass unseen. The loop has
/// no bound of its own: the parent's wait of [`CHILD_DEADLINE`] for the
/// case's child ends a case whose lookups keep differing. Returns `None`
/// where [`refuses`] reported the case as not run.
///
/// Where the lookups agree that this process may search directories
/// [`Exited::LookedUp`], the case asserts the walker's answer on that
/// holder, and the walker's refusal on it goes unasserted. `played`
/// reports that refusal as not run through [`not_run`].
///
/// # Panics
///
/// Through [`not_run`], where the environment requires the case's body
/// and either [`refuses`] finds its premise absent or this process may
/// search directories [`Exited::LookedUp`]; the second panic stands ahead
/// of the caller's assertions on that play.
fn played<T>(
    target: &Path,
    exited: Exited,
    play: impl Fn(&Procfs<'_>, &Holder) -> T,
) -> Option<(bool, T)> {
    loop {
        let holder = Holder::of(target, exited);
        let os = procfs();
        if !refuses(&holder.table(&os), &holder.refused) {
            return None;
        }
        let ahead = holder.searchable();
        let played = play(&os, &holder);
        if let Some(ahead) = ahead
            && holder.searchable() == Some(ahead)
        {
            if ahead && matches!(exited, Exited::LookedUp) {
                not_run(
                    "the walker's refusal on a holder of a directory that was looked up between \
                     its process's exit and release: this process may search that directory",
                );
            }
            return Some((ahead, played));
        }
    }
}

/// The process table at `/proc`, as `Host::opened` reads it.
fn procfs() -> Procfs<'static> {
    let proc = Path::new("/proc");
    Procfs {
        root: Directory::open(libc::AT_FDCWD, c"/proc").unwrap(),
        proc,
        own: numbers_tasks_as_kcmp(proc),
    }
}

fn target(fixture: &Fixture) -> (PathBuf, Node) {
    fixture.file("dev/held", "");
    let target = fixture.root.join("dev/held");
    let node = Host::node(&target).unwrap();
    (target, node)
}

/// Whether `statx` through `table` reports `ENOENT` for descriptor `name`.
/// Each case requires `statx` to return `ENOENT` for the open `fd`
/// directory after its process exits. Where `statx` answers with a record
/// for it, `refuses` reports the case as not run through [`not_run`], with
/// what the read gave, and returns `false`.
///
/// # Panics
///
/// With the error, where the kernel fails the `statx` with any other
/// error than `ENOENT`: such a read shows neither the premise nor a
/// kernel that answers. Through [`not_run`], where the environment
/// requires the case's body and `statx` answers with a record.
fn refuses(table: &Table, name: &CStr) -> bool {
    let read = Node::at(table.as_raw_fd(), name);
    match &read {
        Err(error) if error.raw_os_error() == Some(libc::ENOENT) => return true,
        // The walker's own refusal of a record carries no error number.
        Err(error) if error.raw_os_error().is_some() => {
            panic!("`statx` for an exited process's `fd` directory: {error}")
        }
        _ => {}
    }
    not_run(&format!(
        "this kernel answers `statx` for an exited process's `fd` directory, which read {read:?}"
    ));
    false
}

/// One walker's walk of process `pid` alone, with no listing of the process
/// table and no closing pass: the nodes equal to `target` that it found, or
/// the cause of a walk that has no answer.
pub(super) fn walked(os: &Procfs<'_>, pid: u32, target: Node) -> Result<Vec<Node>, Unanswered> {
    let queue = Queue::<Table>::default();
    queue.push(&queue.processes, &mut vec![pid], true);
    queue.listed.store(true, Ordering::Release);
    let facts = Facts {
        reports_count: false,
        kcmp: os.own,
        begun: boot_ticks(os.proc),
        walkers: 1,
    };
    let found = Mutex::new(Ok(Vec::new()));
    Walker::new(os, &queue, &|found| found == target, facts).walk(&found);
    answer(found, Ok(()))
}

/// `statx` through a table returns `ENOENT` both for a vacant number and
/// for a descriptor on an exited process's `fd` directory. A number that
/// was vacant at the `statx` can hold that directory at the open that
/// follows. So where this process may search the directory, the first
/// read of it, whose `statx` answers `ENOENT`, reports the descriptor
/// vanished, and the proof that its pin is a procfs directory marks the
/// table. Each later read through that table opens the number first and
/// returns `Ok(None)` for the directory, `ENOENT` for a vacant number, and
/// the target's node for a descriptor on the target. The mark is the
/// table's and not the number's: the first read of the second held
/// directory, behind the proof on the first, returns `Ok(None)` as well,
/// where a walker that opens first only the number it proved reports that
/// descriptor vanished. Where this process
/// may not search the directories, no read can show that a pinned file is
/// a directory, so every read of their numbers fails as `Unsupported`, and
/// the other numbers read as before.
///
/// A walker that never takes a pinned file for a procfs directory fails
/// the reads on a holder whose directories this process may search, and
/// passes them on one whose directories it may not. Where it may search
/// those of neither holder, the case reports [`UNANSWERED`] through
/// [`not_run`].
#[test]
fn a_descriptor_whose_file_refuses_its_attributes_reads_as_vanished_once_then_as_a_present_non_device()
 {
    run_body(
        "bind::walk::refused_attributes_tests::a_descriptor_whose_file_refuses_its_attributes_reads_as_vanished_once_then_as_a_present_non_device",
        CHILD_DEADLINE,
        || {
            let fixture = Fixture::new(4096);
            let (target, node) = target(&fixture);
            // A descriptor number fits a C `int`, so this number is empty in
            // every table.
            let vacant = c"4294967295";
            let mut answered = false;
            for exited in [Exited::Untouched, Exited::LookedUp] {
                // Through one table, in order: the vacant number and the
                // target, the first held directory twice, the second held
                // directory once, then the vacant number and the target
                // again.
                let reads = |os: &Procfs<'_>, holder: &Holder| {
                    let table = holder.table(os);
                    // The walker's own refusal carries its kind and no
                    // number, and an error of the kernel carries its
                    // number. Each read is compared by both, so a read
                    // that the kernel turned down with `ENOSYS`, which
                    // has the kind of the walker's refusal, compares
                    // unequal to it.
                    let read = |name: &CStr| {
                        os.node(&table, name)
                            .map_err(|error| (error.kind(), error.raw_os_error()))
                    };
                    [
                        read(vacant),
                        read(&holder.held),
                        read(&holder.refused),
                        read(&holder.refused),
                        read(&holder.second),
                        read(vacant),
                        read(&holder.held),
                    ]
                };
                let Some((searchable, read)) = played(&target, exited, reads) else {
                    return;
                };
                answered |= searchable;
                let absent = Err((io::ErrorKind::NotFound, Some(libc::ENOENT)));
                let held = Ok(Some(node));
                let expected = if searchable {
                    // The first `statx` of the first held directory answers
                    // `ENOENT`, the proof that its pin is a procfs
                    // directory marks the table, and the reads behind it
                    // open their number first, the first read of the
                    // second held directory among them.
                    [absent, held, absent, Ok(None), Ok(None), absent, held]
                } else {
                    let unshown = Err((io::ErrorKind::Unsupported, None));
                    [absent, held, unshown, unshown, unshown, absent, held]
                };
                let holder = format!(
                    "through the table of a holder of directories {exited:?} between their \
                     processes' exit and release, which this process {} search",
                    if searchable { "may" } else { "may not" }
                );
                assert_eq!(
                    read[0], expected[0],
                    "a number that holds no descriptor, read by `statx` first, {holder}"
                );
                assert_eq!(
                    read[1], expected[1],
                    "a descriptor on the target, read by `statx` first, {holder}"
                );
                assert_eq!(
                    read[2], expected[2],
                    "the first read of the descriptor on the first held directory, {holder}"
                );
                assert_eq!(
                    read[3], expected[3],
                    "a later read of that descriptor, {holder}"
                );
                assert_eq!(
                    read[4], expected[4],
                    "the first read of the descriptor on the second held directory, behind the \
                     reads of the first, {holder}"
                );
                assert_eq!(
                    read[5], expected[5],
                    "a number that holds no descriptor, behind the reads of the directories, {holder}"
                );
                assert_eq!(
                    read[6], expected[6],
                    "a descriptor on the target, behind the reads of the directories, {holder}"
                );
            }
            if !answered {
                not_run(UNANSWERED);
            }
        },
    );
}

/// Where the walker may search the held procfs directories, it must
/// report the target node even though `statx` returns `ENOENT` for those
/// directories. A walk that reads that `ENOENT` as a vanished descriptor
/// reads the table at every listing up to its bound and has no answer, as
/// [`Unanswered::Descriptors`]. Where the walker may not search the
/// directories, it cannot show that a pinned file is a directory and no
/// device, and the walk has no answer, as [`Unanswered::Unread`].
///
/// A walker that never takes a pinned file for a procfs directory has no
/// answer on either holder, which the case rejects on a holder whose
/// directories this process may search. Where it may search those of
/// neither holder, the case reports [`UNANSWERED`] through [`not_run`].
#[test]
fn a_table_that_holds_a_descriptor_whose_file_refuses_its_attributes_is_walked() {
    run_body(
        "bind::walk::refused_attributes_tests::a_table_that_holds_a_descriptor_whose_file_refuses_its_attributes_is_walked",
        CHILD_DEADLINE,
        || {
            let fixture = Fixture::new(4096);
            let (target, node) = target(&fixture);
            let mut answered = false;
            for exited in [Exited::Untouched, Exited::LookedUp] {
                let walk = |os: &Procfs<'_>, holder: &Holder| walked(os, holder.process.id(), node);
                let Some((searchable, answered_as)) = played(&target, exited, walk) else {
                    return;
                };
                answered |= searchable;
                let expected = if searchable {
                    Ok(vec![node])
                } else {
                    Err(Unanswered::Unread)
                };
                assert_eq!(
                    answered_as,
                    expected,
                    "the walk of a holder of directories {exited:?} between their processes' \
                     exit and release, which this process {} search",
                    if searchable { "may" } else { "may not" }
                );
            }
            if !answered {
                not_run(UNANSWERED);
            }
        },
    );
}

/// `fstatfs` reports the same filesystem type for procfs directories and
/// regular files. Resolving `.` relative to the open descriptor verifies
/// that the descriptor names a directory.
#[test]
fn only_a_directory_on_procfs_passes_as_a_non_device() {
    let open = |path: &Path| OwnedFd::from(File::open(path).unwrap());
    let executable = std::env::current_exe().unwrap();
    assert!(
        procfs_directory(&open(Path::new("/proc/self/fd"))),
        "a directory on procfs"
    );
    assert!(
        !procfs_directory(&open(Path::new("/proc/self/stat"))),
        "a regular file that reports the procfs type"
    );
    assert!(
        !procfs_directory(&open(executable.parent().unwrap())),
        "a directory on another filesystem"
    );
    assert!(
        !procfs_directory(&open(&executable)),
        "a regular file on another filesystem"
    );
    assert!(
        !procfs_directory(&open(Path::new("/dev/null"))),
        "a device node on another filesystem"
    );
}
