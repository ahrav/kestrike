//! A window is this test executable started again for one case alone, with [`ROLE`] naming the part
//! of the case to run.

use std::process::{Command, Output, Stdio};

pub(crate) const ROLE: &str = "KESTRIKE_FIS_WINDOW";

pub(crate) const PATH: &str = "/usr/bin:/bin";

pub(crate) fn role() -> Option<String> {
    std::env::var(ROLE).ok()
}

/// `window` starts the case `name` under `/usr/bin/env` with `options`. Its environment holds
/// [`ROLE`], [`PATH`], `TMPDIR` and `env` alone, its standard input is the null device, and its output
/// is captured.
pub(crate) fn window(name: &str, role: &str, options: &[&str], env: &[(&str, &str)]) -> Output {
    window_with_input(name, role, options, env, Stdio::null())
}

/// `window_with_input` starts the case as [`window`] does, with `stdin` as its standard input.
pub(crate) fn window_with_input(
    name: &str,
    role: &str,
    options: &[&str],
    env: &[(&str, &str)],
    stdin: Stdio,
) -> Output {
    Command::new("/usr/bin/env")
        .args(options)
        .arg(std::env::current_exe().expect("the test executable is known"))
        .args(["--exact", name, "--nocapture", "--test-threads", "1"])
        .env_clear()
        .env(ROLE, role)
        .env("PATH", PATH)
        .env("TMPDIR", std::env::temp_dir())
        .envs(env.iter().copied())
        .stdin(stdin)
        .output()
        .expect("the window starts")
}

/// `passed` fails the case unless the window's run passed its one test.
pub(crate) fn passed(role: &str, output: &Output) {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let shown = format!(
        "{role}: {}\n{stdout}{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{shown}");
    assert!(stdout.contains("1 passed"), "{shown}");
}

/// Whether this process ignores `signal`, read from `/proc/self/status`.
pub(crate) fn ignores(signal: i32) -> bool {
    let status = std::fs::read_to_string("/proc/self/status").expect("the status reads");
    let mask = status
        .lines()
        .find_map(|line| line.strip_prefix("SigIgn:"))
        .expect("the status names the ignored signals");
    let mask = u64::from_str_radix(mask.trim(), 16).expect("the mask is hexadecimal");
    mask & (1 << (signal - 1)) != 0
}

/// `nocldwait` gives SIGCHLD of this process its default action with `SA_NOCLDWAIT`, under which the
/// kernel reaps each child as it ends and a wait for one fails with `ECHILD`. The action is the whole
/// process's, so a case calls `nocldwait` inside a window, behind every child the window itself waits
/// for.
pub(crate) fn nocldwait() {
    // SAFETY: all-zero bytes are a valid `sigaction`, and `sigemptyset` initializes its mask. The new
    // action outlives the call, and the null old action makes `sigaction` write nothing back.
    let status = unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = libc::SIG_DFL;
        action.sa_flags = libc::SA_NOCLDWAIT;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaction(libc::SIGCHLD, &action, std::ptr::null_mut())
    };
    assert_eq!(
        status,
        0,
        "SIGCHLD's action is set: {}",
        std::io::Error::last_os_error()
    );
    assert!(!ignores(libc::SIGCHLD), "SIGCHLD keeps its default action");
}
