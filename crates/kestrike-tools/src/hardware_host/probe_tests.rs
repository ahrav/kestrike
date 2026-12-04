//! A case that changes a descriptor, a signal action or a limit of its process runs that part as a
//! probe: one case of this test executable, started alone in a child process.

use std::fs::{self, File};
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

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

/// [`chosen`] returns the probe directory only when the process arguments exactly match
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
/// fails the calling case unless the probe exits 0 within `limit` and leaves `<directory>/ran`.
/// With a `setup`, `/bin/sh` runs the setup's text under `set -e` and then replaces itself with the
/// test executable, so a setup command that fails ends the shell with that command's status and no
/// probe starts.
///
/// The calling thread alone reaps the probe: `captured_within` polls it and, at `limit`, kills it by
/// its process id. That id names the probe while the probe stands unreaped, so `alone_within`
/// refuses the start where `SIGCHLD` is ignored or carries `SA_NOCLDWAIT`, under which the kernel
/// reaps the probe itself. The calling case keeps `SIGCHLD` waitable until `alone_within` returns.
///
/// # Panics
///
/// `alone_within` panics with the refusal's sentence before it starts anything where
/// [`crate::process::refuse_ignored_sigchld`] refuses, and where the probe cannot start, runs past
/// `limit`, is not captured, exits other than 0 or leaves no `ran`.
fn alone_within(limit: Duration, case: &str, directory: &Path, setup: Option<&str>) {
    let executable = std::env::current_exe().expect("the test executable is named");
    let mut command = match setup {
        Some(setup) => {
            let mut shell = Command::new("/bin/sh");
            shell
                .arg("-c")
                .arg(format!("set -e\n{setup}\nexec \"$0\" \"$@\""))
                .arg(&executable);
            shell
        }
        None => Command::new(&executable),
    };
    command
        .args(arguments(case))
        .env(DIRECTORY, directory)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let start = Start::of(&mut command, STARTED);
    if let Err(reason) = crate::process::refuse_ignored_sigchld() {
        panic!("the probe {case} is not started: {reason}");
    }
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

/// [`program`] confines writable descriptors for `path` to the writer subprocesses to prevent
/// `ETXTBSY` from descriptor inheritance across parallel cases.
pub(crate) fn program(path: &Path, text: &str) {
    let mut writer = Command::new("/bin/sh")
        .args(["-c", r#"cat > "$1" && chmod 755 "$1""#, "sh"])
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the writer starts");
    let mut input = writer.stdin.take().expect("a pipe");
    input
        .write_all(text.as_bytes())
        .expect("the text reaches the writer");
    drop(input);
    let output = writer.wait_with_output().expect("the writer is reaped");
    assert!(
        output.status.success(),
        "the program is written: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A standard descriptor that a probe closed or replaced, with a duplicate of the file that stood
/// on it, held at 3 or above and close-on-exec. The drop puts that file back on the number in place
/// of whatever stands there then, so the probe returns to the test harness with the descriptor
/// open on its first file.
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

/// A duplicate of the standard descriptor `number`, at 3 or above and close-on-exec.
pub(crate) fn duplicate(number: i32) -> io::Result<OwnedFd> {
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
    // SAFETY: the function's contract gives the caller sole use of the process and of `number`.
    let closed = unsafe { libc::close(number) };
    assert_eq!(closed, 0, "close: {}", io::Error::last_os_error());
    Restore { number, kept }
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
/// `fill_table` panics unless [`chosen`] admitted this process, where an open fails other than
/// with `EMFILE`, and on the [`TABLE`]th open that succeeds.
pub(crate) fn fill_table() -> Vec<File> {
    expect_probe("fill_table");
    let mut held = Vec::new();
    let full = loop {
        match File::open("/dev/null") {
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

/// The caller owns the returned descriptor; dropping the `i32` leaves the descriptor open.
pub(crate) fn open_inheritable_null() -> i32 {
    // SAFETY: The path points to a NUL-terminated literal.
    let number = unsafe { libc::open(c"/dev/null".as_ptr(), libc::O_RDWR) };
    assert!(number >= 0, "open: {}", io::Error::last_os_error());
    number
}

/// Puts the file at `path` on the standard descriptor `number` and acquires a process-associated
/// write lock on the file. The kernel drops that lock when the process closes any descriptor of the
/// file. The returned value's drop puts the descriptor's first file back on `number`.
///
/// # Panics
///
/// `lock_as_standard` panics before it opens or replaces anything unless [`chosen`] admitted this
/// process.
pub(crate) fn lock_as_standard(number: i32, path: &Path) -> Restore {
    expect_probe("lock_as_standard");
    let kept = duplicate(number).expect("the descriptor is duplicated above 2");
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .expect("the file opens");
    // SAFETY: the check above shows a probe that runs alone in its process, so nothing else uses
    // `number`. `dup2` and `fcntl` take the numbers by value, and `lock` outlives `fcntl`.
    let locked = unsafe {
        assert_eq!(libc::dup2(file.as_raw_fd(), number), number);
        drop(file);
        let mut lock: libc::flock = std::mem::zeroed();
        lock.l_type = libc::F_WRLCK as libc::c_short;
        lock.l_whence = libc::SEEK_SET as libc::c_short;
        libc::fcntl(number, libc::F_SETLK, &lock)
    };
    assert_eq!(locked, 0, "fcntl: {}", io::Error::last_os_error());
    Restore { number, kept }
}

pub(crate) fn record_lock(path: &Path) -> String {
    let output = Command::new("/usr/bin/python3")
        .args([
            "-c",
            "import fcntl, sys\n\
             f = open(sys.argv[1], 'r+')\n\
             try:\n    fcntl.lockf(f, fcntl.LOCK_EX | fcntl.LOCK_NB)\n    print('free', end='')\n\
             except OSError:\n    print('held', end='')",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .expect("python3 starts");
    String::from_utf8_lossy(&output.stdout).into_owned()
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
/// `started: <bool>` is [`started`] of `record` at that point. A mode that names a descriptor
/// holds its number behind a space.
///
/// # Panics
///
/// `start_modes` panics before it reads the mode unless [`chosen`] admitted this process.
pub(crate) fn start_modes(
    directory: &Path,
    record: &Path,
    attempt: impl Fn(bool) -> String,
) -> Vec<String> {
    expect_probe("start_modes");
    let mode = fs::read_to_string(directory.join("mode")).expect("a mode");
    let (kind, number) = match mode.split_once(' ') {
        Some((kind, number)) => (kind, number.parse().expect("a descriptor number")),
        None => (mode.as_str(), 0),
    };
    let ran = || format!("started: {}", started(record));
    let mut outcome = Vec::new();
    match kind {
        "closed" => {
            outcome.push(attempt(false));
            // SAFETY: the check above shows an admitted probe, and it uses no standard stream
            // until `closed` drops.
            let closed = unsafe { (vacate(0), vacate(1)) };
            outcome.push(attempt(false));
            outcome.push(attempt(true));
            outcome.push(ran());
            drop(closed);
        }
        "full" => {
            let mut held = fill_table();
            // The duplicate that `vacate` keeps takes the slot this drop frees, so descriptor 0
            // is the one free slot behind the close.
            drop(held.pop());
            // SAFETY: the check above shows an admitted probe, and it uses no standard stream
            // until `closed` drops.
            let closed = unsafe { vacate(0) };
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

/// A setup whose command fails ends the launcher's shell before its `exec`: the calling case
/// fails with the shell's status and the probe leaves no `ran`. Behind a setup that succeeds the
/// same probe runs.
#[test]
fn a_setup_that_fails_starts_no_probe() {
    let scratch = crate::paths::tests::Scratch::new("probe-setup");
    let directory = scratch.0.clone();
    let failed = std::panic::catch_unwind(move || {
        alone(
            "hardware_host::probe::claiming_probe",
            &directory,
            Some("false"),
        );
    });
    let message = failed.expect_err("the failed setup fails the case");
    let message = message.downcast_ref::<String>().expect("a message");
    assert!(message.contains("ended exit status: 1"), "{message}");
    assert_eq!(crate::paths::tests::names_in(&scratch.0), [""; 0]);
    alone(
        "hardware_host::probe::claiming_probe",
        &scratch.0,
        Some("true"),
    );
    assert_eq!(crate::paths::tests::names_in(&scratch.0), ["ran"]);
}

const LAUNCHER: &str = "KESTRIKE_TOOLS_HARDWARE_HOST_LAUNCHER";

/// The role starts [`claiming_probe`] through [`alone`], with the start's directory as the
/// probe's. In a process whose `SIGCHLD` the case set to ignored, the launcher panics with the
/// refusal ahead of its spawn: the role exits 101 with that sentence and no `ran` stands, so no
/// probe ran. In a process whose `SIGCHLD` the case set to its default, the same role starts the
/// probe and `ran` stands. The case's own process waits for its roles through
/// [`crate::restart::bounded`], which refuses to start one where it cannot wait.
#[test]
fn the_launcher_refuses_an_ignored_sigchld_ahead_of_its_spawn() {
    use std::os::unix::process::CommandExt;
    if let Some(place) = started_again(LAUNCHER) {
        alone("hardware_host::probe::claiming_probe", &place, None);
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
        let ran = start.place().join("ran").exists();
        if action == libc::SIG_IGN {
            let refusal = format!(
                "the probe hardware_host::probe::claiming_probe is not started: {}",
                crate::process::SIGCHLD_IGNORED
            );
            assert_eq!(output.status.code(), Some(101), "{shown}");
            assert!(shown.contains(&refusal), "{shown}");
            assert!(!ran, "a probe ran: {shown}");
        } else {
            assert!(output.status.success() && ran, "{shown}");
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

fn refusal(work: impl FnOnce() + std::panic::UnwindSafe) -> String {
    let refused = std::panic::catch_unwind(work).expect_err("the work is refused");
    let message = refused.downcast_ref::<String>().expect("a message");
    message.clone()
}

/// The probe of [`a_probe_s_helpers_bound_the_table_and_require_open_descriptors`] runs under a
/// limit of 256 descriptors.
#[test]
fn bounds_probe() {
    let Some(directory) = chosen("hardware_host::probe::bounds_probe") else {
        return;
    };
    let filled = refusal(|| drop(fill_table()));
    let reopened = File::open("/dev/null").is_ok();
    // SAFETY: `chosen` admitted this probe, and it uses no standard stream until `closed` drops.
    let closed = unsafe { vacate(1) };
    let ended = refusal({
        let directory = directory.clone();
        move || finished(&directory)
    });
    let ran = directory.join("ran").exists();
    drop(closed);
    let outcome = format!("{filled}\nan open behind the bound: {reopened}\n{ended}\nran: {ran}");
    fs::write(directory.join("outcome"), outcome).expect("the outcome is written");
    finished(&directory);
}

/// Under a limit of 256 descriptors `fill_table` stops at its own bound of 64 and frees what it
/// opened, so a further open succeeds. `finished` refuses a probe whose descriptor 1 is closed
/// and writes no `ran`; once the descriptor is restored the same call writes it, which [`alone`]
/// requires.
#[test]
fn a_probe_s_helpers_bound_the_table_and_require_open_descriptors() {
    let scratch = crate::paths::tests::Scratch::new("probe-bounds");
    alone(
        "hardware_host::probe::bounds_probe",
        &scratch.0,
        Some("ulimit -n 256"),
    );
    let outcome = fs::read_to_string(scratch.0.join("outcome")).expect("the probe ran");
    assert_eq!(
        outcome,
        "the descriptor table took 64 more descriptors; the probe's setup limits it to fewer\n\
         an open behind the bound: true\n\
         the probe ends with descriptor 1 closed\n\
         ran: false"
    );
}

/// Outside an admitted probe, each helper that changes a descriptor or the signal action of the
/// whole process panics before it changes anything: no file is made at the lock's path, and
/// `start_modes` makes no attempt. The probes of the start cases are the arms where the same
/// helpers, admitted, make the file and the attempt.
#[test]
fn a_helper_outside_an_admitted_probe_changes_nothing() {
    use std::sync::atomic::AtomicUsize;

    let scratch = crate::paths::tests::Scratch::new("probe-unadmitted");
    let locked = scratch.0.join("locked");
    let message = refusal(|| drop(lock_as_standard(0, &locked)));
    assert_eq!(
        message,
        "lock_as_standard runs only in a probe that `chosen` admitted"
    );
    assert!(!locked.exists());
    fs::write(scratch.0.join("mode"), "default").expect("written");
    let attempts = AtomicUsize::new(0);
    let message = refusal(|| {
        start_modes(&scratch.0, &scratch.0.join("record"), |_| {
            attempts.fetch_add(1, Ordering::SeqCst);
            String::new()
        });
    });
    assert_eq!(
        message,
        "start_modes runs only in a probe that `chosen` admitted"
    );
    assert_eq!(attempts.load(Ordering::SeqCst), 0);
}
