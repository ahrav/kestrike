//! A case that changes a descriptor, a signal action or a limit of its process runs that part as a
//! probe: one case of this test executable, started alone in a child process.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};

/// `Reaped` attempts to kill its child and then waits for it on drop, including during assertion
/// unwinding.
pub(crate) struct Reaped(pub(crate) Child);

impl Drop for Reaped {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// [`alone`] and [`chosen`] use the same argument sequence to launch and recognize a probe.
fn arguments(case: &str) -> [&str; 3] {
    ["--exact", case, "--test-threads=1"]
}

/// Returns the directory in `variable` when this process runs `case` alone with the arguments of
/// [`alone`]. A run of several cases returns `None` even with `variable` set.
pub(crate) fn chosen(variable: &str, case: &str) -> Option<PathBuf> {
    let directory = std::env::var_os(variable)?;
    std::env::args()
        .skip(1)
        .eq(arguments(case).map(str::to_owned))
        .then(|| PathBuf::from(directory))
}

/// Writes `<directory>/ran`, which [`alone`] requires: a filter that matches no case exits 0.
pub(crate) fn finished(directory: &Path) {
    fs::write(directory.join("ran"), "").expect("the probe records its run");
}

/// Starts this test executable on the probe `case` with `variable` set to `directory`, the null
/// device as standard input and a pipe for each output stream, and panics with both streams unless
/// the probe exits 0 and `<directory>/ran` exists. `setup`, when given, is shell text that runs in
/// the child before the test executable replaces the shell.
pub(crate) fn alone(case: &str, variable: &str, directory: &Path, setup: Option<&str>) -> Output {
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
    let output = command
        .args(arguments(case))
        .env(variable, directory)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("the probe starts");
    assert!(
        output.status.success() && directory.join("ran").exists(),
        "the probe {case} ended {}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    output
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

/// A probe calls `vacate` in a dedicated process because closing `number` affects every thread in
/// that process.
pub(crate) fn vacate(number: i32) {
    assert!((0..=2).contains(&number));
    // SAFETY: the caller is a probe that runs alone in its process, and no value of that process
    // owns descriptor `number`, so the close invalidates no handle.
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
