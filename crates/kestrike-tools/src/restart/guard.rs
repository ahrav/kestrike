//! In each restarting unit test, a role runs only after its process claims the token for its start.

use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use super::ran::Ran;
use super::token::{expect_child, started_again, unclaimed};
use super::{Start, claimed_line};
use crate::paths::tests::{Scratch, names_in};
use crate::process::{GRACE, GroupStop, POLL, drain, joined, refuse_ignored_sigchld, stop_group};

const LIMIT: Duration = Duration::from_secs(120);

const GIVEN: &str = "the role is given";

fn case_id(module: &str, name: &str) -> String {
    let (_, path) = module
        .split_once("::")
        .expect("a test module lies under the crate");
    format!("{path}::{name}")
}

fn bounded(mut command: Command, limit: Duration) -> Output {
    let shown = format!("{command:?}");
    if let Err(reason) = refuse_ignored_sigchld() {
        panic!("{shown} is not started: {reason}");
    }
    let mut child = command
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the command starts");
    let stop = GroupStop::new(Duration::ZERO, None, Some(GRACE), POLL);
    let readers = drain(child.stdout.take()).and_then(|out| Ok((out, drain(child.stderr.take())?)));
    let (out, err) = match readers {
        Ok(readers) => readers,
        Err(error) => {
            let stopped = stop_group(&mut child, &stop);
            panic!("{shown} has no reader: {error}; its group was stopped: {stopped:?}");
        }
    };
    let begun = Instant::now();
    let status = loop {
        if out.is_finished()
            && err.is_finished()
            && let Some(status) = child.try_wait().expect("the child is waited for")
        {
            break status;
        }
        if begun.elapsed() > limit {
            let stopped = stop_group(&mut child, &stop);
            panic!("{shown} ran past {limit:?}; its group was stopped: {stopped:?}");
        }
        std::thread::sleep(POLL);
    };
    Output {
        status,
        stdout: joined(out).expect("standard output reads"),
        stderr: joined(err).expect("standard error reads"),
    }
}

struct Rooms {
    named: Scratch,
    working: Scratch,
    temporary: Scratch,
}

impl Rooms {
    fn new() -> Self {
        Self {
            named: Scratch::new("named"),
            working: Scratch::new("working"),
            temporary: Scratch::new("temporary"),
        }
    }

    fn ran(&self, id: &str, shows: bool, start: &str, inputs: &[&str], input: &Path) -> Ran {
        let mut command = Command::new(std::env::current_exe().expect("the test executable"));
        command.args(["--exact", id]);
        if shows {
            command.arg("--nocapture");
        }
        command
            .arg("--test-threads=1")
            .env(start, &self.named.0)
            .env("TMPDIR", &self.temporary.0)
            .current_dir(&self.working.0);
        for name in inputs {
            command.env(name, input);
        }
        let output = bounded(command, LIMIT);
        let ran = Ran::of(id, output, names_in(&self.named.0));
        assert_eq!(
            names_in(&self.working.0),
            Vec::<String>::new(),
            "the working directory gained an entry\n{}",
            ran.shown
        );
        ran
    }
}

/// The case must print one [`claimed_line`] for each child its own rows start, `claims` in all.
/// The case's variables point to an empty directory, so each claim counted here must come from a child.
pub(crate) fn runs_its_own_rows(
    module: &str,
    name: &str,
    start: &str,
    inputs: &[&str],
    claims: usize,
) {
    let id = case_id(module, name);
    let rooms = Rooms::new();
    let ran = rooms.ran(&id, true, start, inputs, &rooms.named.0);
    let stdout = ran.passed();
    assert_eq!(
        stdout.matches(&claimed_line(start)).count(),
        claims,
        "{}",
        ran.shown
    );
}

/// With an empty start directory, the case must pass even when its input path is missing.
/// With a start token and the same missing input path, the case must claim the token.
pub(crate) fn role_needs_its_token(module: &str, name: &str, start: &str, inputs: &[&str]) {
    let id = case_id(module, name);
    let rooms = Rooms::new();
    let input = rooms.named.0.join("missing");
    rooms.ran(&id, false, start, inputs, &input).passed();
    let rooms = Rooms::new();
    let input = rooms.named.0.join("missing");
    expect_child(&rooms.named.0);
    let ran = rooms.ran(&id, false, start, inputs, &input);
    assert!(!unclaimed(&rooms.named.0), "{}", ran.shown);
    assert!(!ran.shown.contains(GIVEN), "{}", ran.shown);
}

const REAPED: &str = "KESTRIKE_TOOLS_RESTART_REAPED";
const REAPED_MODE: &str = "KESTRIKE_TOOLS_RESTART_REAPED_MODE";

fn sigchld(mode: &str) {
    // SAFETY: all-zero bytes are a valid `sigaction` whose action is `SIG_DFL`, `action` outlives the
    // call, and the caller runs one case alone in its process.
    let set = unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        match mode {
            "ignored" => action.sa_sigaction = libc::SIG_IGN,
            "nocldwait" => action.sa_flags = libc::SA_NOCLDWAIT,
            "default" => {}
            other => panic!("no SIGCHLD mode {other}"),
        }
        libc::sigaction(libc::SIGCHLD, &action, std::ptr::null_mut())
    };
    assert_eq!(set, 0, "sigaction: {}", std::io::Error::last_os_error());
}

fn reaped_role() {
    use std::io::Read;
    use std::os::fd::AsRawFd;
    let mode = std::env::var(REAPED_MODE).expect("the role is given a mode");
    sigchld(&mode);
    let (mut reader, writer) = std::io::pipe().expect("a pipe is made");
    // SAFETY: `writer` is open, and `F_SETFD` with no flag clears its close-on-exec flag.
    let kept = unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_SETFD, 0) };
    assert_eq!(kept, 0, "fcntl: {}", std::io::Error::last_os_error());
    let mut child = Command::new("/bin/sh");
    child
        .args(["-c", "echo started > \"/proc/self/fd/$1\"", "sh"])
        .arg(writer.as_raw_fd().to_string());
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        bounded(child, Duration::from_secs(60))
    }));
    drop(writer);
    // After `drop(writer)`, any started child keeps the pipe open until exit.
    // `read_to_string` reaches EOF only after the child's write end closes.
    let mut written = String::new();
    reader
        .read_to_string(&mut written)
        .expect("the pipe reads to its end");
    match (mode.as_str(), ended) {
        ("default", Ok(output)) => {
            assert!(output.status.success(), "{output:?}");
            assert_eq!(written, "started\n", "the child wrote to the inherited end");
        }
        ("ignored" | "nocldwait", Err(payload)) => {
            let message = payload
                .downcast_ref::<String>()
                .expect("the panic carries a formatted message");
            assert!(message.contains(" is not started: SIGCHLD "), "{message}");
            assert_eq!(written, "", "no child inherited the write end");
        }
        (mode, ended) => panic!("{mode}: {:?}", ended.map(|output| output.status)),
    }
}

#[test]
fn a_bounded_run_is_refused_where_the_kernel_reaps_the_child() {
    if started_again(REAPED).is_some() {
        reaped_role();
        return;
    }
    let id = case_id(
        module_path!(),
        "a_bounded_run_is_refused_where_the_kernel_reaps_the_child",
    );
    for mode in ["ignored", "nocldwait", "default"] {
        let mut command = Command::new(std::env::current_exe().expect("the test executable"));
        command
            .args(["--exact", &id, "--test-threads=1"])
            .env(REAPED_MODE, mode);
        let start = Start::of(&mut command, REAPED);
        let ran = Ran::of(mode, bounded(command, LIMIT), Vec::new());
        ran.passed();
        start.expect_taken();
    }
}

#[test]
fn a_run_past_its_limit_is_stopped_with_its_group() {
    let tag = format!("600.7{}", std::process::id());
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "/usr/bin/sleep \"$1\" & wait", "sh", &tag]);
    let limit = Duration::from_millis(500);
    let payload =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| bounded(command, limit)))
            .expect_err("the child runs past its limit");
    let message = payload
        .downcast_ref::<String>()
        .expect("the panic carries a formatted message");
    assert!(
        message.contains(" ran past 500ms; its group was stopped: Ok(Reaped("),
        "{message}"
    );
    let needle = format!("sleep\0{tag}\0");
    let runs = || {
        std::fs::read_dir("/proc")
            .expect("procfs is mounted")
            .filter_map(Result::ok)
            .any(|entry| {
                std::fs::read(entry.path().join("cmdline")).is_ok_and(|cmdline| {
                    cmdline
                        .windows(needle.len())
                        .any(|window| window == needle.as_bytes())
                })
            })
    };
    let begun = Instant::now();
    while runs() {
        assert!(
            begun.elapsed() < Duration::from_secs(30),
            "the sleeper of the stopped group ends"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
