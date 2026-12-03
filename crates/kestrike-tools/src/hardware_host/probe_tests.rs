//! A case that changes a descriptor, a signal action or a limit of its process runs that part as a
//! probe: one case of this test executable, started alone in a child process.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use super::within::Opens;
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

/// [`chosen`] returns the probe directory only when the process arguments exactly match
/// the [`arguments`] that [`alone`] uses to launch `case` and `started_again(STARTED)` returns `Some`.
pub(crate) fn chosen(case: &str) -> Option<PathBuf> {
    let directory = std::env::var_os(DIRECTORY)?;
    let named = std::env::args()
        .skip(1)
        .eq(arguments(case).map(str::to_owned));
    (named && started_again(STARTED).is_some()).then(|| PathBuf::from(directory))
}

/// Writes `<directory>/ran`, which [`alone`] requires: a filter that matches no case exits 0.
pub(crate) fn finished(directory: &Path) {
    fs::write(directory.join("ran"), "").expect("the probe records its run");
}

pub(crate) fn alone(case: &str, directory: &Path, setup: Option<&str>) {
    alone_within(LIMIT, case, directory, setup);
}

fn alone_within(limit: Duration, case: &str, directory: &Path, setup: Option<&str>) {
    let executable = std::env::current_exe().expect("the test executable is named");
    let mut command = match setup {
        Some(setup) => {
            let mut shell = Command::new("/bin/sh");
            shell
                .arg("-c")
                .arg(format!("{setup}\nexec \"$0\" \"$@\""))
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

/// # Safety
///
/// The caller is a probe that [`chosen`] admitted, so the process runs this one case. The standard
/// library's `Stdin`, `Stdout` and `Stderr` keep using the number after the close, so the caller
/// reads and writes through them only once the number is open again.
pub(crate) unsafe fn vacate(number: i32) {
    assert!((0..=2).contains(&number));
    // SAFETY: the function's contract gives the caller sole use of the process and of `number`.
    let closed = unsafe { libc::close(number) };
    assert_eq!(closed, 0, "close: {}", io::Error::last_os_error());
}

/// A probe calls `sigchld` in a dedicated process because a signal action is process-wide.
/// `"nocldwait"` pairs `SIG_DFL` with `SA_NOCLDWAIT`.
pub(crate) fn sigchld(mode: &str) {
    // SAFETY: all-zero bytes are a valid `sigaction` whose action is `SIG_DFL`, `action` outlives
    // the call, and the caller is a probe that runs alone in its process.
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

pub(crate) fn fill_table() -> Vec<File> {
    let mut held = Vec::new();
    let full = loop {
        match File::open("/dev/null") {
            Ok(file) => held.push(file),
            Err(error) => break error,
        }
    };
    assert_eq!(full.raw_os_error(), Some(libc::EMFILE));
    held
}

pub(crate) fn close_on_exec(number: i32, on: bool) {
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

/// Replaces standard input with the file at `path` and acquires a process-associated write lock on
/// the file. The kernel drops that lock when the process closes any descriptor of the file.
pub(crate) fn lock_as_standard_input(path: &Path) {
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .expect("the file opens");
    // SAFETY: The probe has exclusive use of standard input, and `lock` outlives `fcntl`.
    let locked = unsafe {
        assert_eq!(libc::dup2(std::os::fd::AsRawFd::as_raw_fd(&file), 0), 0);
        drop(file);
        let mut lock: libc::flock = std::mem::zeroed();
        lock.l_type = libc::F_WRLCK as libc::c_short;
        lock.l_whence = libc::SEEK_SET as libc::c_short;
        libc::fcntl(0, libc::F_SETLK, &lock)
    };
    assert_eq!(locked, 0, "fcntl: {}", io::Error::last_os_error());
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

pub(crate) fn opened_soon(opens: &mut Opens) -> bool {
    let end = std::time::Instant::now() + Duration::from_millis(500);
    loop {
        if opens.any() {
            return true;
        }
        if std::time::Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub(crate) fn start_modes(
    directory: &Path,
    program: &Path,
    attempt: impl Fn(bool) -> String,
) -> Vec<String> {
    let mode = fs::read_to_string(directory.join("mode")).expect("a mode");
    let mut opens = Opens::of(program);
    let mut outcome = Vec::new();
    match mode.as_str() {
        "closed" => {
            outcome.push(attempt(false));
            // SAFETY: `chosen` admitted this probe, and it uses no standard stream from here on.
            unsafe {
                vacate(0);
                vacate(1);
            }
            outcome.push(attempt(false));
            outcome.push(attempt(true));
            outcome.push(format!("started: {}", opened_soon(&mut opens)));
        }
        "full" => {
            let held = fill_table();
            // SAFETY: `chosen` admitted this probe, and it uses no standard stream from here on.
            unsafe { vacate(0) };
            outcome.push(attempt(true));
            drop(held);
            outcome.push(format!("started: {}", opened_soon(&mut opens)));
        }
        "two-free" => {
            let mut held = fill_table();
            held.truncate(held.len() - 2);
            outcome.push(attempt(true));
            drop(held);
            outcome.push(format!("started: {}", opens.any()));
        }
        "close-on-exec" => {
            close_on_exec(0, true);
            outcome.push(attempt(true));
            outcome.push(format!("started: {}", opens.any()));
            close_on_exec(0, false);
            outcome.push(attempt(true));
            outcome.push(format!("started: {}", opens.any()));
        }
        "record-lock" => {
            let locked = directory.join("locked");
            lock_as_standard_input(&locked);
            outcome.push(format!("before: {}", record_lock(&locked)));
            outcome.push(attempt(true));
            outcome.push(format!("after: {}", record_lock(&locked)));
            drop(std::os::fd::AsFd::as_fd(&io::stdin()).try_clone_to_owned());
            outcome.push(format!(
                "after a closed duplicate: {}",
                record_lock(&locked)
            ));
        }
        action => {
            sigchld(action);
            outcome.push(attempt(true));
            outcome.push(format!("started: {}", opens.any()));
        }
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
