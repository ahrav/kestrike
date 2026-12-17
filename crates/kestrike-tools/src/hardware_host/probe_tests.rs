//! A case that changes a descriptor, a signal action or a limit of its process runs that part as a
//! probe: one case of this test executable, started alone in a child process. A case that needs a
//! second process, to read a clock or to ask for or hold a lock, starts a role the same way.

use std::fs::{self, File};
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::hardware_host::within::within;
use crate::process::{Interrupt, captured_within};
use crate::restart::{Start, started_again};

/// `Reaped` attempts to kill its child and then waits for it on drop, including during assertion
/// unwinding.
pub(crate) struct Reaped(pub(crate) Child);

impl Drop for Reaped {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub(crate) const DIRECTORY: &str = "KESTRIKE_TOOLS_HARDWARE_HOST_PROBE";
const STARTED: &str = "KESTRIKE_TOOLS_HARDWARE_HOST_PROBE_STARTED";

const LIMIT: Duration = Duration::from_secs(120);

/// [`alone`] and [`chosen`] use the same argument sequence to launch and recognize a probe.
fn arguments(case: &str) -> [&str; 3] {
    ["--exact", case, "--test-threads=1"]
}

/// Whether [`chosen`] admitted this process as a probe.
static ADMITTED: AtomicBool = AtomicBool::new(false);

/// [`chosen`] returns the path `DIRECTORY` names, a probe's directory or a role's path, only when
/// the process arguments exactly match
/// the [`arguments`] that [`alone`] uses to launch `case` and `started_again(STARTED)` returns `Some`.
/// A process that `chosen` admits runs that one case, and the helpers that change a descriptor, a
/// signal action or the descriptor table of the whole process run in such a process alone.
pub(crate) fn chosen(case: &str) -> Option<PathBuf> {
    let directory = std::env::var_os(DIRECTORY)?;
    let named = std::env::args()
        .skip(1)
        .eq(arguments(case).map(str::to_owned));
    let admitted = named && started_again(STARTED).is_some();
    if admitted {
        ADMITTED.store(true, Ordering::SeqCst);
    }
    admitted.then(|| PathBuf::from(directory))
}

/// `named` sets `DIRECTORY` to `directory` and passes `case` in the form [`chosen`] admits. The
/// child gets the null device as its standard input and a pipe as each output. The caller keeps
/// the returned [`Start`] until the child has claimed its token.
///
/// # Panics
///
/// `named` panics before it makes the start where [`crate::process::refuse_ignored_sigchld`]
/// refuses.
fn named(command: &mut Command, case: &str, directory: &Path) -> Start {
    if let Err(reason) = crate::process::refuse_ignored_sigchld() {
        panic!("the probe {case} is not started: {reason}");
    }
    command
        .args(arguments(case))
        .env(DIRECTORY, directory)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    Start::of(command, STARTED)
}

/// `role` returns a command that runs the test executable on `case` alone with `DIRECTORY` set to
/// `path`. A role is a case that returns at once unless [`chosen`] admits its process. An admitted
/// role writes its answer to standard error, and the child's test harness writes its report to
/// standard output. The caller keeps the returned [`Start`] until the role has answered.
fn role(case: &str, path: &Path) -> (Command, Start) {
    let mut command = Command::new(std::env::current_exe().expect("the test executable is named"));
    let start = named(&mut command, case, path);
    (command, start)
}

/// `answer` runs the role `case` on `path` under [`crate::restart::bounded`] with [`LIMIT`] and
/// returns what the role wrote to standard error.
///
/// # Panics
///
/// `answer` panics where `bounded` does, and with both streams where the role's status is not 0.
pub(crate) fn answer(case: &str, path: &Path) -> String {
    let (command, _start) = role(case, path);
    let output = crate::restart::bounded(command, LIMIT);
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let status = output.status;
    assert!(
        status.success(),
        "{case} ended {status}\n{stdout}\n{stderr}"
    );
    stderr
}

/// `holder`'s pre-exec hook returns `UNEXEMPT` if `parent_process_death_signal()` reports an
/// existing signal; the hook propagates read errors.
const UNEXEMPT: libc::c_int = libc::EALREADY;

/// `holder` starts the role `case` on `path` and returns the guard after reading `"held\n"` from
/// the child's standard error under [`within`]. On drop, the guard calls `kill` and then `wait`.
/// Before its `exec`, the child asks the kernel for `SIGKILL` at the end of the thread that called
/// `holder`, so the caller keeps the guard on that thread.
///
/// # Panics
///
/// `holder` includes the child's standard output in the panic message if the stderr read fails
/// or yields a line other than `"held\n"`. It also panics where [`within`] does, where the role's
/// hook returns `UNEXEMPT`, and where the role does not start.
pub(crate) fn holder(case: &str, path: &Path) -> Reaped {
    use std::io::{BufRead, BufReader, Read};
    use std::os::unix::process::CommandExt;

    let (mut command, _start) = role(case, path);
    let parent = libc::pid_t::try_from(std::process::id()).expect("a process id fits");
    // `prctl` reads its four variadic operands as `unsigned long` values.
    let (death, unused) = (libc::SIGKILL as libc::c_ulong, 0 as libc::c_ulong);
    // SAFETY: the hook runs in the forked child before `exec`. Its calls are `prctl`, directly and
    // through rustix, and `getppid`, which are async-signal-safe, and it allocates nothing.
    unsafe {
        command.pre_exec(move || {
            match rustix::process::parent_process_death_signal() {
                Ok(None) => {}
                Ok(Some(_)) => return Err(io::Error::from_raw_os_error(UNEXEMPT)),
                Err(error) => return Err(error.into()),
            }
            if libc::prctl(libc::PR_SET_PDEATHSIG, death, unused, unused, unused) != 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
    let started = crate::restart::exempt(|| command.spawn());
    assert_ne!(
        started.as_ref().err().and_then(io::Error::raw_os_error),
        Some(UNEXEMPT),
        "the role starts under crate::restart::exempt, so no fork handler requests SIGKILL for it \
         ahead of its hook"
    );
    let mut child = started.expect("the role starts");
    let stderr = child.stderr.take().expect("a pipe");
    let mut holder = Reaped(child);
    let line = within("the holder's line", move || {
        let mut line = String::new();
        let read = BufReader::new(stderr).read_line(&mut line);
        read.map(|_| line)
    });
    if !matches!(&line, Ok(line) if line == "held\n") {
        let _ = holder.0.kill();
        let mut report = String::new();
        let stdout = holder.0.stdout.take().expect("a pipe");
        let _ = { stdout }.read_to_string(&mut report);
        panic!("the role {case} gave {line:?} for its line\n{report}");
    }
    holder
}

/// Writes `held` and a line feed to standard error, which holds no buffer, and waits until the
/// process is killed. `pause` returns only behind a signal handler, and the loop calls it again.
pub(crate) fn held() -> ! {
    let mut stream = io::stderr();
    let written = stream.write_all(b"held\n").and_then(|()| stream.flush());
    written.expect("the line is written");
    loop {
        // SAFETY: `pause` takes no argument and touches no memory.
        unsafe { libc::pause() };
    }
}

/// # Panics
///
/// `expect_probe` panics unless [`chosen`] admitted this process: `what` changes state that every
/// thread of the process shares, and the test executable runs its other cases on those threads.
fn expect_probe(what: &str) {
    assert!(
        ADMITTED.load(Ordering::SeqCst),
        "{what} runs only in a probe that `chosen` admitted"
    );
}

/// Whether the standard descriptor `number` is open, by its entry under `/proc/self/fd`.
fn stands(number: i32) -> bool {
    fs::symlink_metadata(format!("/proc/self/fd/{number}")).is_ok()
}

/// Writes `<directory>/ran`, which [`alone`] requires: a filter that matches no case exits 0.
///
/// # Panics
///
/// `finished` panics where descriptor 0, 1 or 2 is closed. A probe calls it as its last step, and
/// the test harness it returns to writes its report to descriptor 1.
pub(crate) fn finished(directory: &Path) {
    for number in 0..=2 {
        assert!(
            stands(number),
            "the probe ends with descriptor {number} closed"
        );
    }
    fs::write(directory.join("ran"), "").expect("the probe records its run");
}

pub(crate) fn alone(case: &str, directory: &Path, setup: Option<&str>) {
    alone_within(LIMIT, case, directory, setup);
}

/// `alone_within` starts the test executable on `case` alone, with `directory` named to it, and
/// fails the calling case unless `captured_within` returns the probe's output under `limit`, the
/// probe's status is 0 and `<directory>/ran` stands. With a `setup`, `/bin/sh` runs the setup's
/// text under `set -e`, exits with the setup's last status where that is other than 0, and else
/// replaces itself with the test executable. A setup command that `set -e` ends the shell for, and
/// a setup whose last status is other than 0, start no probe; a failure that the setup's own text
/// handles, as in `false || :`, lets the shell go on.
///
/// The calling thread alone reaps the probe: `captured_within` polls it and, at `limit`, kills a
/// probe it has not reaped by its process id. That id names the probe while the probe stands
/// unreaped, so `alone_within` refuses the start where `SIGCHLD` is ignored or carries
/// `SA_NOCLDWAIT`, under which the kernel reaps the probe itself. The calling case keeps `SIGCHLD`
/// waitable until `alone_within` returns.
///
/// # Panics
///
/// `alone_within` panics with the refusal's sentence before it starts anything where
/// [`crate::process::refuse_ignored_sigchld`] refuses, and where the probe cannot start, the
/// capture ends at `limit` or fails, the status is other than 0 or no `ran` stands.
fn alone_within(limit: Duration, case: &str, directory: &Path, setup: Option<&str>) {
    launched(limit, case, directory, setup, None);
}

/// [`alone_within`] with a mark of the fork: where `forked` names a path, the child that the
/// launcher forks makes an empty file there before its `exec`, so the file stands at the spawn's
/// return for every child the launcher forked, whatever the child does behind it.
fn launched(
    limit: Duration,
    case: &str,
    directory: &Path,
    setup: Option<&str>,
    forked: Option<&Path>,
) {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::process::CommandExt;

    let executable = std::env::current_exe().expect("the test executable is named");
    let mut command = match setup {
        Some(setup) => {
            let mut shell = Command::new("/bin/sh");
            let text = format!(
                "set -e\n{setup}\nstatus=$?\n[ \"$status\" -eq 0 ] || exit \"$status\"\n\
                 exec \"$0\" \"$@\""
            );
            shell.arg("-c").arg(text).arg(&executable);
            shell
        }
        None => Command::new(&executable),
    };
    if let Some(forked) = forked {
        let mark = std::ffi::CString::new(forked.as_os_str().as_bytes()).expect("no NUL");
        // SAFETY: the hook runs in the forked child before `exec` and calls only `open` and
        // `close`, which are async-signal-safe, on a path built before the fork.
        unsafe {
            command.pre_exec(move || {
                let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_CLOEXEC;
                let made = libc::open(mark.as_ptr(), flags, 0o600);
                if made == -1 {
                    return Err(io::Error::last_os_error());
                }
                libc::close(made);
                Ok(())
            });
        }
    }
    let start = named(&mut command, case, directory);
    let child = command.spawn().expect("the probe starts");
    let output = match captured_within(child, limit, &Interrupt::new()) {
        Ok(Ok(Some(output))) => output,
        Ok(Ok(None)) => panic!("the probe {case} did not end within {limit:?}"),
        other => panic!("the probe {case} was not captured: {other:?}"),
    };
    assert!(
        output.status.success() && directory.join("ran").exists(),
        "the probe {case} ended {}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    start.expect_taken();
}

pub(crate) use crate::stand_in::executable as program;

/// A standard descriptor that a probe closes or replaces, with a duplicate of the file that stood
/// on it, held at 3 or above and close-on-exec. The drop calls `dup2` once to put that file back on
/// the number in place of whatever stands there then. Where that `dup2` fails, the drop panics, or
/// leaves the number as it is while the thread unwinds; [`finished`] then refuses a probe whose
/// descriptor is closed.
#[must_use = "the descriptor stays closed or replaced until the value drops"]
pub(crate) struct Restore {
    number: i32,
    kept: OwnedFd,
}

impl Drop for Restore {
    fn drop(&mut self) {
        // SAFETY: `dup2` takes two descriptor numbers by value and touches no memory. `kept` is
        // open, and the probe that made this value has sole use of `number` until this drop.
        let restored = unsafe { libc::dup2(self.kept.as_raw_fd(), self.number) };
        if restored != self.number && !std::thread::panicking() {
            panic!("dup2: {}", io::Error::last_os_error());
        }
    }
}

/// A duplicate of the standard descriptor `number`, at 3 or above and close-on-exec. The caller
/// calls it while `number` is open.
///
/// # Panics
///
/// `duplicate` panics unless [`chosen`] admitted this process, and for a number above 2.
pub(crate) fn duplicate(number: i32) -> io::Result<OwnedFd> {
    expect_probe("duplicate");
    match number {
        0 => io::stdin().as_fd().try_clone_to_owned(),
        1 => io::stdout().as_fd().try_clone_to_owned(),
        2 => io::stderr().as_fd().try_clone_to_owned(),
        other => panic!("{other} is no standard descriptor"),
    }
}

/// Closes the standard descriptor `number` and returns the value whose drop puts its file back.
/// The duplicate that value keeps takes one free slot of the descriptor table.
///
/// # Safety
///
/// The caller is a probe that [`chosen`] admitted, so the process runs this one case. The standard
/// library's `Stdin`, `Stdout` and `Stderr` keep using the number after the close, so the caller
/// reads and writes through them only once the returned value has dropped.
///
/// # Panics
///
/// `vacate` panics before it closes anything unless [`chosen`] admitted this process, and where
/// the duplicate cannot be made.
pub(crate) unsafe fn vacate(number: i32) -> Restore {
    expect_probe("vacate");
    let kept = duplicate(number).expect("the descriptor is duplicated above 2");
    let restore = Restore { number, kept };
    // SAFETY: the function's contract gives the caller sole use of the process and of `number`.
    let closed = unsafe { libc::close(number) };
    assert_eq!(closed, 0, "close: {}", io::Error::last_os_error());
    restore
}

/// Fills the descriptor table, frees one slot for the duplicate that [`vacate`] keeps and closes
/// descriptor 0, which is then the one free slot. Returns the files that fill the table and the
/// value whose drop restores descriptor 0.
///
/// # Safety
///
/// The contract of [`vacate`] for descriptor 0.
pub(crate) unsafe fn only_zero_free() -> (Vec<File>, Restore) {
    let mut held = fill_table();
    drop(held.pop());
    // SAFETY: the caller upholds the contract of `vacate` for descriptor 0.
    let closed = unsafe { vacate(0) };
    (held, closed)
}

/// Sets the action of `SIGCHLD` for the whole process. `"nocldwait"` pairs `SIG_DFL` with
/// `SA_NOCLDWAIT`, and `"default"` changes nothing.
///
/// # Panics
///
/// `sigchld` panics unless [`chosen`] admitted this process.
pub(crate) fn sigchld(mode: &str) {
    expect_probe("sigchld");
    // SAFETY: all-zero bytes are a valid `sigaction` whose action is `SIG_DFL`, `action` outlives
    // the call, and the check above shows a probe that runs alone in its process.
    let set = unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        match mode {
            "ignored" => action.sa_sigaction = libc::SIG_IGN,
            "nocldwait" => action.sa_flags = libc::SA_NOCLDWAIT,
            "default" => return,
            other => panic!("no SIGCHLD mode {other}"),
        }
        libc::sigaction(libc::SIGCHLD, &action, std::ptr::null_mut())
    };
    assert_eq!(set, 0, "sigaction: {}", io::Error::last_os_error());
}

/// The bound of [`fill_table`] on the descriptors it opens.
const TABLE: usize = 64;

/// Opens the null device until an open fails with `EMFILE` and returns the files.
///
/// # Panics
///
/// `fill_table` panics unless [`chosen`] admitted this process, and where [`filled`] does.
pub(crate) fn fill_table() -> Vec<File> {
    expect_probe("fill_table");
    filled(|| File::open("/dev/null"))
}

/// Calls `open` until it fails with `EMFILE` and returns what it gave.
///
/// # Panics
///
/// `filled` panics where `open` fails other than with `EMFILE`, and on the [`TABLE`]th call that
/// succeeds.
fn filled<T>(mut open: impl FnMut() -> io::Result<T>) -> Vec<T> {
    let mut held = Vec::new();
    let full = loop {
        match open() {
            Ok(file) => held.push(file),
            Err(error) => break error,
        }
        assert!(
            held.len() < TABLE,
            "the descriptor table took {TABLE} more descriptors; the probe's setup limits it to fewer"
        );
    };
    assert_eq!(full.raw_os_error(), Some(libc::EMFILE));
    held
}

/// Sets or clears the close-on-exec flag of descriptor `number` for the whole process.
///
/// # Panics
///
/// `close_on_exec` panics unless [`chosen`] admitted this process.
pub(crate) fn close_on_exec(number: i32, on: bool) {
    expect_probe("close_on_exec");
    let flag = if on { libc::FD_CLOEXEC } else { 0 };
    // SAFETY: `F_SETFD` takes the descriptor number and the flag by value and touches no memory.
    let set = unsafe { libc::fcntl(number, libc::F_SETFD, flag) };
    assert_eq!(set, 0, "fcntl: {}", io::Error::last_os_error());
}

/// Opens the null device on the lowest free descriptor, inheritable. The caller owns the returned
/// descriptor; dropping the `i32` leaves the descriptor open.
///
/// # Panics
///
/// `open_inheritable_null` panics before it opens anything unless [`chosen`] admitted this
/// process.
pub(crate) fn open_inheritable_null() -> i32 {
    expect_probe("open_inheritable_null");
    // SAFETY: The path points to a NUL-terminated literal.
    let number = unsafe { libc::open(c"/dev/null".as_ptr(), libc::O_RDWR) };
    assert!(number >= 0, "open: {}", io::Error::last_os_error());
    number
}

/// Puts the file at `path` on the standard descriptor `number` and acquires a process-associated
/// write lock on the file. The kernel drops that lock when the process closes any descriptor of the
/// file. The value whose drop puts the descriptor's first file back on `number` stands before the
/// replacement, so a panic behind it restores the descriptor as well.
///
/// # Panics
///
/// `lock_as_standard` panics before it opens or replaces anything unless [`chosen`] admitted this
/// process, and where the file cannot be opened, put on `number` or locked.
pub(crate) fn lock_as_standard(number: i32, path: &Path) -> Restore {
    expect_probe("lock_as_standard");
    let kept = duplicate(number).expect("the descriptor is duplicated above 2");
    let restore = Restore { number, kept };
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .expect("the file opens");
    // SAFETY: the check above shows a probe that runs alone in its process, so nothing else uses
    // `number`. `dup2` takes the numbers by value.
    let moved = unsafe { libc::dup2(file.as_raw_fd(), number) };
    assert_eq!(moved, number, "dup2: {}", io::Error::last_os_error());
    drop(file);
    if let Err(error) = write_lock(number, false) {
        panic!("fcntl: {error}");
    }
    restore
}

/// `write_lock` requests a whole-file write lock through `descriptor`: with `F_SETLKW`, which
/// waits for the lock, where `wait` is set, and with `F_SETLK` otherwise.
fn write_lock(descriptor: i32, wait: bool) -> io::Result<()> {
    let command = if wait { libc::F_SETLKW } else { libc::F_SETLK };
    // SAFETY: all-zero bytes are a valid `flock`, a local that outlives the call; under `F_SETLK`
    // and `F_SETLKW`, `fcntl` reads it and touches no other memory.
    let locked = unsafe {
        let mut lock: libc::flock = std::mem::zeroed();
        lock.l_type = libc::F_WRLCK as libc::c_short;
        lock.l_whence = libc::SEEK_SET as libc::c_short;
        libc::fcntl(descriptor, command, &lock)
    };
    match locked {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// `record_lock` returns the [`answer`] of [`record_lock_role`] on `path`: `held` or `free`.
pub(crate) fn record_lock(path: &Path) -> String {
    answer("hardware_host::probe::record_lock_role", path)
}

/// The role of [`record_lock`] opens the named file for reading and writing and asks with
/// `fcntl(F_SETLK)` for a write lock on the whole file. It writes `free` where the kernel grants
/// the lock and `held` where the request fails with `EAGAIN` or `EACCES`.
#[test]
fn record_lock_role() {
    let Some(path) = chosen("hardware_host::probe::record_lock_role") else {
        return;
    };
    let file = File::options().read(true).write(true).open(path);
    let file = file.expect("the file opens");
    let word = match write_lock(file.as_raw_fd(), false) {
        Ok(()) => "free",
        Err(error) if matches!(error.raw_os_error(), Some(libc::EAGAIN | libc::EACCES)) => "held",
        Err(error) => panic!("fcntl: {error}"),
    };
    let written = io::stderr().write_all(word.as_bytes());
    written.expect("the word is written");
}

/// Whether this process has no child, running or ended and unreaped: one `waitid` for any child
/// that returns at once, leaves an ended child unreaped and fails with `ECHILD` where there is
/// none.
///
/// # Panics
///
/// `childless` panics unless [`chosen`] admitted this process, whose children are those the one
/// case started, and where `waitid` fails other than with `ECHILD`.
pub(crate) fn childless() -> bool {
    expect_probe("childless");
    let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    // SAFETY: all-zero bytes are a valid `siginfo_t`, a local that `waitid` fills and nothing
    // reads.
    let waited = unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        libc::waitid(libc::P_ALL, 0, &raw mut info, options)
    };
    if waited == 0 {
        return false;
    }
    let error = io::Error::last_os_error();
    assert_eq!(error.raw_os_error(), Some(libc::ECHILD), "waitid: {error}");
    true
}

/// Whether the probe started the stand-in that writes `record` when it runs: the probe has a
/// child, or the record stands. `started` looks for a child first: a stand-in that runs at that
/// look is a child, and one that ran to its end before the look wrote its record first, whether
/// the probe or, under an ignored `SIGCHLD`, the kernel reaped it. An open of the stand-in's file
/// by another program of the host changes neither.
pub(crate) fn started(record: &Path) -> bool {
    let child = !childless();
    child || fs::symlink_metadata(record).is_ok()
}

/// Runs the mode that `<directory>/mode` names and returns the lines of its outcome. `attempt`
/// makes one start, of the stand-in that writes `record` for `true` and of an absent program for
/// `false`, waits for a child it started and returns the start's result as a line. A line
/// `started: <bool>` is [`started`] of `record` at that point. The modes `close-on-exec` and
/// `record-lock` hold the number of a standard descriptor behind a space, and every other mode
/// holds none.
///
/// `attempt` runs while the mode has descriptors 0 and 1 closed, or one standard descriptor
/// replaced. It reads and writes no standard stream of the process and keeps open no descriptor
/// that it opens.
///
/// # Panics
///
/// `start_modes` panics before it reads the mode unless [`chosen`] admitted this process, and
/// before it changes anything for a mode it does not know, a number that is missing, out of range
/// or given to a mode that takes none.
pub(crate) fn start_modes(
    directory: &Path,
    record: &Path,
    attempt: impl Fn(bool) -> String,
) -> Vec<String> {
    expect_probe("start_modes");
    let mode = fs::read_to_string(directory.join("mode")).expect("a mode");
    let (kind, number) = match mode.split_once(' ') {
        Some((kind, number)) => (kind, Some(number.parse::<i32>().expect("a number"))),
        None => (mode.as_str(), None),
    };
    let numbered = ["close-on-exec", "record-lock"].contains(&kind);
    let known = [
        "closed",
        "full",
        "two-free",
        "ignored",
        "nocldwait",
        "default",
    ]
    .contains(&kind);
    assert!(numbered || known, "no mode {kind}");
    assert_eq!(
        numbered,
        number.is_some_and(|number| (0..=2).contains(&number)),
        "the mode {mode} names a standard descriptor where its kind takes one, and none else"
    );
    let number = number.unwrap_or(0);
    let ran = || format!("started: {}", started(record));
    let mut outcome = Vec::new();
    match kind {
        "closed" => {
            outcome.push(attempt(false));
            // SAFETY: the check above shows an admitted probe, and neither this function nor
            // `attempt`, by its contract, uses a standard stream until `closed` drops.
            let closed = unsafe { (vacate(0), vacate(1)) };
            outcome.push(attempt(false));
            outcome.push(attempt(true));
            outcome.push(ran());
            drop(closed);
        }
        "full" => {
            // SAFETY: the check above shows an admitted probe, and neither this function nor
            // `attempt`, by its contract, uses a standard stream until `closed` drops.
            let (held, closed) = unsafe { only_zero_free() };
            outcome.push(attempt(true));
            drop(held);
            outcome.push(ran());
            drop(closed);
        }
        "two-free" => {
            let mut held = fill_table();
            held.truncate(held.len() - 2);
            outcome.push(attempt(true));
            drop(held);
            outcome.push(ran());
        }
        "close-on-exec" => {
            close_on_exec(number, true);
            outcome.push(attempt(true));
            outcome.push(ran());
            close_on_exec(number, false);
            outcome.push(attempt(true));
            outcome.push(ran());
        }
        "record-lock" => {
            let locked = directory.join("locked");
            let replaced = lock_as_standard(number, &locked);
            outcome.push(format!("before: {}", record_lock(&locked)));
            outcome.push(attempt(true));
            outcome.push(format!("after: {}", record_lock(&locked)));
            drop(duplicate(number).expect("the locked file is duplicated"));
            outcome.push(format!(
                "after a closed duplicate: {}",
                record_lock(&locked)
            ));
            drop(replaced);
        }
        "ignored" | "nocldwait" | "default" => {
            sigchld(kind);
            outcome.push(attempt(true));
            outcome.push(ran());
        }
        other => panic!("no mode {other}"),
    }
    outcome
}

#[test]
fn blocking_probe() {
    if chosen("hardware_host::probe::blocking_probe").is_some() {
        std::thread::sleep(Duration::from_secs(600));
    }
}

#[test]
fn a_probe_that_blocks_fails_at_the_limit() {
    let scratch = crate::paths::tests::Scratch::new("probe-limit");
    let started = std::time::Instant::now();
    let failed = std::panic::catch_unwind(|| {
        alone_within(
            Duration::from_millis(300),
            "hardware_host::probe::blocking_probe",
            &scratch.0,
            None,
        );
    });
    let message = failed.expect_err("the blocked probe fails the case");
    let message = message.downcast_ref::<String>().expect("a message");
    assert!(message.contains("did not end within 300ms"), "{message}");
    assert!(started.elapsed() < Duration::from_secs(60));
}

#[test]
fn claiming_probe() {
    if let Some(directory) = chosen("hardware_host::probe::claiming_probe") {
        finished(&directory);
    }
}

#[test]
fn a_probe_started_alone_claims_its_start() {
    let scratch = crate::paths::tests::Scratch::new("probe-claim");
    alone("hardware_host::probe::claiming_probe", &scratch.0, None);
    assert_eq!(crate::paths::tests::names_in(&scratch.0), ["ran"]);
}

#[test]
fn a_probe_runs_only_with_the_token_of_its_start() {
    crate::restart::role_needs_its_token(
        module_path!(),
        "claiming_probe",
        STARTED,
        &[DIRECTORY],
        &|_| {},
        "the probe records its run",
    );
    crate::restart::runs_its_own_rows(
        module_path!(),
        "a_probe_started_alone_claims_its_start",
        STARTED,
        &[DIRECTORY],
        1,
    );
}

fn refusal(work: impl FnOnce() + std::panic::UnwindSafe) -> String {
    let refused = std::panic::catch_unwind(work).expect_err("the work is refused");
    let message = refused.downcast_ref::<String>().expect("a message");
    message.clone()
}

/// A setup whose command fails under `set -e`, and a setup whose last status is other than 0
/// where `set -e` lets the shell go on, end the launcher's shell before its `exec`: the calling
/// case fails with the shell's status, 1, and the probe's directory stays empty. Behind a setup
/// that succeeds, and behind one that handles its own failure, the same probe runs.
#[test]
fn a_setup_that_fails_starts_no_probe() {
    let probe = "hardware_host::probe::claiming_probe";
    for setup in ["false", "false && true"] {
        let scratch = crate::paths::tests::Scratch::new("probe-setup");
        let message = refusal(|| alone(probe, &scratch.0, Some(setup)));
        let first = message.lines().next().expect("a first line");
        assert_eq!(
            first,
            format!("the probe {probe} ended exit status: 1"),
            "{setup}"
        );
        assert_eq!(
            crate::paths::tests::names_in(&scratch.0),
            [""; 0],
            "{setup}"
        );
    }
    for setup in ["true", "false || :"] {
        let scratch = crate::paths::tests::Scratch::new("probe-setup");
        alone(probe, &scratch.0, Some(setup));
        assert_eq!(
            crate::paths::tests::names_in(&scratch.0),
            ["ran"],
            "{setup}"
        );
    }
}

const LAUNCHER: &str = "KESTRIKE_TOOLS_HARDWARE_HOST_LAUNCHER";

/// The role starts [`claiming_probe`] through the launcher, with the start's directory as the
/// probe's and a mark of the fork beside it: the child that the launcher forks makes `forked`
/// before its `exec`, so the mark stands at the spawn's return. In a process whose `SIGCHLD` the
/// case set to ignored, the launcher panics with the refusal ahead of its spawn: the role exits
/// 101 with that sentence, and neither `forked` nor `ran` stands. In a process whose `SIGCHLD`
/// the case set to its default, the same role forks the probe and the probe runs: both stand. The
/// case's own process waits for its roles through [`crate::restart::bounded`], which refuses to
/// start one where it cannot wait.
#[test]
fn the_launcher_refuses_an_ignored_sigchld_ahead_of_its_spawn() {
    use std::os::unix::process::CommandExt;
    if let Some(place) = started_again(LAUNCHER) {
        let forked = place.join("forked");
        let probe = "hardware_host::probe::claiming_probe";
        launched(LIMIT, probe, &place, None, Some(&forked));
        return;
    }
    let id = "hardware_host::probe::the_launcher_refuses_an_ignored_sigchld_ahead_of_its_spawn";
    for action in [libc::SIG_IGN, libc::SIG_DFL] {
        let mut role = Command::new(std::env::current_exe().expect("the test executable"));
        role.args([id, "--exact", "--nocapture", "--test-threads=1"]);
        let start = Start::of(&mut role, LAUNCHER);
        // SAFETY: the hook runs in the forked child before `exec` and calls only `signal`, which
        // is async-signal-safe and touches no memory of the parent.
        unsafe {
            role.pre_exec(move || {
                libc::signal(libc::SIGCHLD, action);
                Ok(())
            });
        }
        let output = crate::restart::bounded(role, LIMIT);
        start.expect_taken();
        let shown = String::from_utf8_lossy(&output.stderr);
        let forked = start.place().join("forked").exists();
        let ran = start.place().join("ran").exists();
        if action == libc::SIG_IGN {
            let refusal = format!(
                "the probe hardware_host::probe::claiming_probe is not started: {}",
                crate::process::SIGCHLD_IGNORED
            );
            assert_eq!(output.status.code(), Some(101), "{shown}");
            assert!(shown.contains(&refusal), "{shown}");
            assert!(!forked, "the launcher forked a child: {shown}");
            assert!(!ran, "a probe ran: {shown}");
        } else {
            assert!(output.status.success() && forked && ran, "{shown}");
        }
    }
}

#[test]
fn the_launcher_role_runs_only_with_the_token_of_its_start() {
    crate::restart::runs_its_own_rows(
        module_path!(),
        "the_launcher_refuses_an_ignored_sigchld_ahead_of_its_spawn",
        LAUNCHER,
        &[],
        2,
    );
}

/// The probe of [`a_full_descriptor_table_is_admitted`] fills its descriptor table and then calls
/// the pre-spawn check.
#[test]
fn full_table_admission_probe() {
    let Some(directory) = chosen("hardware_host::probe::full_table_admission_probe") else {
        return;
    };
    let held = fill_table();
    let admitted = super::start::admitted().map_err(|error| error.to_string());
    let further = File::open("/dev/null")
        .map(drop)
        .map_err(|error| error.raw_os_error());
    drop(held);
    let outcome = format!("admitted: {admitted:?}; a further open: {further:?}");
    fs::write(directory.join("outcome"), outcome).expect("the outcome is written");
    finished(&directory);
}

/// The pre-spawn check passes with every slot of the descriptor table taken: it reads the flags
/// of descriptors 0, 1 and 2 and needs no slot of its own. The control is the open behind the
/// check, which fails with `EMFILE` in that table.
#[test]
fn a_full_descriptor_table_is_admitted() {
    let scratch = crate::paths::tests::Scratch::new("probe-admitted-full");
    alone(
        "hardware_host::probe::full_table_admission_probe",
        &scratch.0,
        Some("ulimit -n 64"),
    );
    let outcome = fs::read_to_string(scratch.0.join("outcome")).expect("the probe ran");
    assert_eq!(
        outcome,
        format!(
            "admitted: Ok(()); a further open: Err(Some({}))",
            libc::EMFILE
        )
    );
}

/// The loop of `fill_table` stops on the 64th open that succeeds, whatever limit the process
/// runs under: an opener that succeeds 1,000 times before its first `EMFILE` is refused with the
/// bound's sentence behind 64 calls. An opener that fails with `EMFILE` on its third call gives
/// the two values before it.
#[test]
fn the_table_filler_stops_at_its_own_bound() {
    use std::sync::atomic::AtomicUsize;

    let opens = AtomicUsize::new(0);
    let message = refusal(|| {
        drop(filled(|| {
            if opens.fetch_add(1, Ordering::SeqCst) < 1000 {
                Ok(())
            } else {
                Err(io::Error::from_raw_os_error(libc::EMFILE))
            }
        }));
    });
    assert_eq!(
        message,
        "the descriptor table took 64 more descriptors; the probe's setup limits it to fewer"
    );
    assert_eq!(opens.load(Ordering::SeqCst), 64);
    let mut calls = 0;
    let held = filled(|| {
        calls += 1;
        if calls == 3 {
            Err(io::Error::from_raw_os_error(libc::EMFILE))
        } else {
            Ok(calls)
        }
    });
    assert_eq!(held, [1, 2]);
}

/// `record_holder` returns the guard of a child that holds a record lock on the file at `path`,
/// after the child has taken the lock and written `"held\n"` to standard error.
fn record_holder(path: &Path) -> Reaped {
    holder("hardware_host::probe::record_holder_role", path)
}

/// The role opens the named file for reading and writing and takes a write lock on the whole file
/// with `fcntl(F_SETLKW)`. `file` stays open, and the lock with it, while [`held`] waits.
#[test]
fn record_holder_role() {
    let Some(path) = chosen("hardware_host::probe::record_holder_role") else {
        return;
    };
    let file = File::options().read(true).write(true).open(path);
    let file = file.expect("the file opens");
    write_lock(file.as_raw_fd(), true).expect("the lock is taken");
    held();
}

/// The probe of [`a_probe_returns_with_its_standard_descriptors_on_their_first_files`].
#[test]
fn restoring_probe() {
    let Some(directory) = chosen("hardware_host::probe::restoring_probe") else {
        return;
    };
    let on_zero = || fs::read_link("/proc/self/fd/0").expect("descriptor 0 is open");
    let first = on_zero();
    let locked = directory.join("locked");
    fs::write(&locked, "").expect("the file is made");
    let holder = record_holder(&locked);
    let refused = refusal(|| drop(lock_as_standard(0, &locked)));
    let restored = on_zero() == first;
    drop(holder);
    let replaced = lock_as_standard(0, &locked);
    let moved = on_zero() == locked;
    drop(replaced);
    let back = on_zero() == first;
    // SAFETY: `chosen` admitted this probe, and it uses no standard stream until `closed` drops.
    let closed = unsafe { vacate(1) };
    let ended = refusal({
        let directory = directory.clone();
        move || finished(&directory)
    });
    let ran = directory.join("ran").exists();
    drop(closed);
    let outcome = format!(
        "a lock refused behind the replacement: {}; descriptor 0 on its first file: {restored}\n\
         a lock taken: descriptor 0 on the locked file: {moved}; on its first file behind the \
         drop: {back}\n{ended}\nran: {ran}",
        refused.contains("fcntl: ")
    );
    fs::write(directory.join("outcome"), outcome).expect("the outcome is written");
    finished(&directory);
}

/// `lock_as_standard` that cannot take its lock, because another process holds one on the file,
/// panics behind the replacement of descriptor 0, and the unwind puts the descriptor's first file
/// back; the control takes the lock, finds the locked file on descriptor 0 and the first file
/// behind the drop. `finished` refuses a probe whose descriptor 1 is closed and writes no `ran`;
/// once the descriptor is restored the same call writes it, which [`alone`] requires.
#[test]
fn a_probe_returns_with_its_standard_descriptors_on_their_first_files() {
    let scratch = crate::paths::tests::Scratch::new("probe-restoring");
    alone("hardware_host::probe::restoring_probe", &scratch.0, None);
    let outcome = fs::read_to_string(scratch.0.join("outcome")).expect("the probe ran");
    assert_eq!(
        outcome,
        "a lock refused behind the replacement: true; descriptor 0 on its first file: true\n\
         a lock taken: descriptor 0 on the locked file: true; on its first file behind the drop: \
         true\n\
         the probe ends with descriptor 1 closed\n\
         ran: false"
    );
}

/// Outside an admitted probe, a helper that changes a descriptor or the signal action of the
/// whole process panics with its own name before it changes anything: no file is made at the
/// lock's path, and `start_modes` makes no attempt. Each call here is one that changes nothing of
/// the test process where its check is absent, so `vacate` and `fill_table`, which hold the same
/// check, have no row. The probes of the start cases are the arms where the same helpers,
/// admitted, make the file and the attempt.
#[test]
fn a_helper_outside_an_admitted_probe_changes_nothing() {
    use std::sync::atomic::AtomicUsize;

    let scratch = crate::paths::tests::Scratch::new("probe-unadmitted");
    let named = |what: &str| format!("{what} runs only in a probe that `chosen` admitted");
    let locked = scratch.0.join("locked");
    let message = refusal(|| drop(lock_as_standard(0, &locked)));
    assert_eq!(message, named("lock_as_standard"));
    assert!(!locked.exists());
    fs::write(scratch.0.join("mode"), "default").expect("written");
    let attempts = AtomicUsize::new(0);
    let message = refusal(|| {
        start_modes(&scratch.0, &scratch.0.join("record"), |_| {
            attempts.fetch_add(1, Ordering::SeqCst);
            String::new()
        });
    });
    assert_eq!(message, named("start_modes"));
    assert_eq!(attempts.load(Ordering::SeqCst), 0);
    assert_eq!(refusal(|| sigchld("default")), named("sigchld"));
    assert_eq!(refusal(|| close_on_exec(0, false)), named("close_on_exec"));
    let message = refusal(|| {
        let _ = childless();
    });
    assert_eq!(message, named("childless"));
    assert_eq!(refusal(|| drop(duplicate(0))), named("duplicate"));
    let message = refusal(|| {
        let _ = open_inheritable_null();
    });
    assert_eq!(message, named("open_inheritable_null"));
}
