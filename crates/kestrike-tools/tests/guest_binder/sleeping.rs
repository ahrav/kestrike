//! Sleeping guests keep their group number until the case has sampled their descendants and
//! stopped the group. Only the starting thread waits for the leader.

use std::fs;
use std::io;
use std::os::unix::process::CommandExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::json::Value;

use crate::genmc_declaration::{array, member, string};
use crate::pre_push_checks::push::{group_alive, subreaper};
use crate::process_support::{Stat, marker};
use crate::restart::{Start, bounded, own_proc, started_again, waitable};
use std::io::Read;
use std::os::fd::AsRawFd;

fn at_parent_death(cmd: &mut Command) {
    let parent = i32::try_from(std::process::id()).unwrap();
    let unused: libc::c_ulong = 0;
    // SAFETY: the child uses async-signal-safe system calls and stack-local signal records
    // between fork and exec. `prctl` receives four unsigned long operands.
    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(
                libc::PR_SET_PDEATHSIG,
                libc::SIGKILL as libc::c_ulong,
                unused,
                unused,
                unused,
            ) != 0
            {
                return Err(io::Error::last_os_error());
            }
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = libc::SIG_DFL;
            let mut set: libc::sigset_t = std::mem::zeroed();
            if libc::setsid() == -1
                || libc::sigemptyset(&mut action.sa_mask) != 0
                || libc::sigaction(libc::SIGTERM, &action, std::ptr::null_mut()) != 0
                || libc::sigemptyset(&mut set) != 0
                || libc::sigaddset(&mut set, libc::SIGTERM) != 0
                || libc::sigprocmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut()) != 0
            {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
}

fn nonblocking(stream: &impl AsRawFd) -> io::Result<()> {
    let fd = stream.as_raw_fd();
    // SAFETY: the stream borrow keeps `fd` valid across both `fcntl` calls, which take only integers.
    let set = unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        flags >= 0 && libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) == 0
    };
    if set {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn read_once(stream: &mut Option<impl Read>, bytes: &mut Vec<u8>) -> io::Result<()> {
    if let Some(open) = stream {
        let mut buf = [0; 8192];
        match open.read(&mut buf) {
            Ok(0) => *stream = None,
            Ok(n) => bytes.extend_from_slice(&buf[..n]),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                ) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

const LIMIT: Duration = Duration::from_secs(15);
const TICK: Duration = Duration::from_millis(5);

fn children(pid: i32) -> Vec<i32> {
    fs::read_to_string(format!("/proc/{pid}/task/{pid}/children"))
        .unwrap()
        .split_whitespace()
        .map(|s| s.parse().unwrap())
        .collect()
}

pub(super) fn alone(case: &str) -> bool {
    const ROLE: &str = "GUEST_BINDER_SLEEP_ROLE";
    if started_again(ROLE).is_some() {
        return true;
    }
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", case, "--test-threads", "1"]);
    let start = Start::of(&mut cmd, ROLE);
    let out = bounded(cmd, Duration::from_secs(120));
    assert!(
        out.status.success() && start.taken(),
        "{case}: {} {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    false
}

fn signal_group(pid: i32, lost: &std::cell::Cell<bool>, sig: i32) -> io::Result<()> {
    assert!(pid > 1);
    if lost.get() {
        return Err(io::Error::from_raw_os_error(libc::ECHILD));
    }
    let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::uninit();
    // SAFETY: waitid writes to valid storage; WNOWAIT leaves the child's status for its sole waiter.
    if unsafe {
        libc::waitid(
            libc::P_PID,
            pid as u32,
            info.as_mut_ptr(),
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    } != 0
    {
        lost.set(true);
        return Err(io::Error::last_os_error());
    }
    // SAFETY: setsid makes the child its group leader. The one-case process holds that leader
    // unreaped across the check and the send, and the positive group number exceeds one.
    if unsafe { libc::killpg(pid, sig) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn in_timer(pid: i32, fd: i32) -> bool {
    let line = fs::read_to_string(format!("/proc/{pid}/syscall")).unwrap();
    let mut words = line.split_whitespace();
    let call = words.next().and_then(|s| s.parse::<libc::c_long>().ok());
    let arg = words
        .next()
        .and_then(|s| i32::from_str_radix(s.strip_prefix("0x")?, 16).ok());
    (call == Some(libc::SYS_pselect6) && fd.checked_add(1) == arg)
        || (call == Some(libc::SYS_read) && arg == Some(fd))
}

fn ignores_term(pid: i32) -> Value {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    let mask = status
        .lines()
        .find_map(|s| s.strip_prefix("SigIgn:"))
        .unwrap();
    Value::Bool(u64::from_str_radix(mask.trim(), 16).unwrap() & (1 << (libc::SIGTERM - 1)) != 0)
}

fn observe(pid: i32, expected: &Value) -> Option<i32> {
    let leader = Stat::read(pid).unwrap().unwrap();
    assert_eq!(leader.group, pid);
    assert_ne!(leader.state, b'Z');
    assert_eq!(ignores_term(pid), *member(expected, "ignores_term"));
    let [out, err] = array(member(expected, "streams")) else {
        panic!("expected two streams")
    };
    for (fd, open) in [(1, out), (2, err)] {
        let path = format!("/proc/{pid}/fd/{fd}");
        let open_now = match fs::read_link(path) {
            Ok(_) => true,
            Err(e) if e.kind() == io::ErrorKind::NotFound => false,
            Err(e) => panic!("{fd}: {e}"),
        };
        assert_eq!(Value::Bool(open_now), *open);
    }
    let ids = children(pid);
    let expected = array(member(expected, "children"));
    assert_eq!(ids.len(), expected.len());
    for (&id, disposition) in ids.iter().zip(expected) {
        assert_eq!(
            fs::read(format!("/proc/{id}/cmdline")).unwrap(),
            b"/usr/bin/sleep\x00600\x00"
        );
        let child = Stat::read(id).unwrap().unwrap();
        assert_ne!(child.state, b'Z');
        assert_eq!((child.parent, child.group), (pid, pid));
        assert_eq!(ignores_term(id), *disposition);
    }
    ids.first().copied()
}

pub(super) fn capture(mut command: Command, state: &Path, row: &Value, console: &str) -> Output {
    let expected = member(row, "sleep");
    let name = string(member(row, "name"));
    let scratch = state.parent().unwrap();
    let hook = scratch.join("pause.bash");
    let args = scratch.join("pause-args");
    fs::write(
        &hook,
        "read() { printf '%s\\n' \"$@\" END > \"$PAUSE_ARGS\"; builtin read \"$@\"; }",
    )
    .unwrap();
    command
        .env("BASH_ENV", "${PAUSE_HOOK}")
        .env("PAUSE_HOOK", hook)
        .env("PAUSE_ARGS", &args);
    own_proc();
    subreaper();
    at_parent_death(&mut command);
    waitable().expect("the case retains its child's status");
    let start = Instant::now();
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("guest starts");
    let pid = i32::try_from(child.id()).expect("a Linux pid fits");
    let mut out = child.stdout.take();
    let mut err = child.stderr.take();
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    assert!(pid > 1);
    let lost = std::cell::Cell::new(false);
    let signal = |sig| signal_group(pid, &lost, sig);
    let mut observed_child = None;
    let observed = catch_unwind(AssertUnwindSafe(|| {
        nonblocking(out.as_ref().unwrap()).unwrap();
        nonblocking(err.as_ref().unwrap()).unwrap();
        loop {
            let before = (stdout.len(), stderr.len());
            read_once(&mut out, &mut stdout).unwrap();
            read_once(&mut err, &mut stderr).unwrap();
            let operands = match marker(&args) {
                Ok(s) => String::from_utf8(s).unwrap(),
                Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
                Err(e) => panic!("pause arguments: {e}"),
            };
            let fds = [Value::Bool(out.is_some()), Value::Bool(err.is_some())];
            let ids = children(pid);
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "{name}: pause not observed: {operands:?}, {ids:?}, {fds:?}"
            );
            if before == (stdout.len(), stderr.len())
                && operands.ends_with("\nEND\n")
                && array(member(expected, "streams")) == fds
                && stdout.len() >= console.len()
                && ids.len() == array(member(expected, "children")).len()
                && ids.iter().all(|id| {
                    fs::read(format!("/proc/{id}/cmdline"))
                        .is_ok_and(|cmd| cmd.starts_with(b"/usr/bin/sleep\0"))
                })
            {
                let words: Vec<_> = operands.lines().collect();
                assert!(
                    matches!(words.as_slice(), ["-r", "-t", "600", "-u", fd, "END"] if fd.parse::<i32>().is_ok())
                );
                if in_timer(pid, words[4].parse().unwrap()) {
                    break;
                }
            }
            assert_ne!(
                Stat::read(pid).unwrap().unwrap().state,
                b'Z',
                "guest ended before its pause"
            );
            thread::sleep(TICK);
        }
        observed_child = observe(pid, expected);
        super::recorded::check_state(state, row, observed_child);
        assert_eq!(stdout, console.as_bytes());
        assert!(stderr.is_empty());
        signal(libc::SIGTERM).unwrap();
        if *member(expected, "ignores_term") == Value::Bool(false) {
            while Stat::read(pid).unwrap().unwrap().state != b'Z'
                && start.elapsed() < Duration::from_secs(13)
            {
                thread::sleep(TICK);
            }
        }
    }));
    let failure = signal(libc::SIGKILL).err();
    assert!(!lost.get(), "{name}: lost guest ownership: {failure:?}");
    let status = loop {
        if let Some(status) = child.try_wait().expect("wait for owned leader") {
            break status;
        }
        assert!(
            start.elapsed() < LIMIT,
            "{name}: leader did not exit: {failure:?}"
        );
        thread::sleep(TICK);
    };
    while group_alive(pid) {
        assert!(start.elapsed() < LIMIT, "{name}: adopted members remained");
        thread::sleep(TICK);
    }
    assert!(failure.is_none(), "group stop: {failure:?}");
    if let Err(panic) = observed {
        let why = panic
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| panic.downcast_ref::<&str>().copied());
        panic!(
            "{name}: {why:?}; stdout: {}; stderr: {}",
            String::from_utf8_lossy(&stdout),
            String::from_utf8_lossy(&stderr)
        );
    }
    while out.is_some() || err.is_some() {
        read_once(&mut out, &mut stdout).unwrap();
        read_once(&mut err, &mut stderr).unwrap();
        assert!(start.elapsed() < LIMIT, "{name}: stream stayed open");
        thread::sleep(TICK);
    }
    super::recorded::check_state(state, row, observed_child);
    Output {
        status,
        stdout,
        stderr,
    }
}

#[test]
fn the_final_group_stop_collects_a_term_ignoring_pipe_writer_after_the_leader_exits() {
    use crate::genmc_declaration::Scratch;
    use std::os::unix::fs::DirBuilderExt;
    if !alone(
        "guest_binder::sleeping::the_final_group_stop_collects_a_term_ignoring_pipe_writer_after_the_leader_exits",
    ) {
        return;
    }
    let scratch = Scratch::new("guest-writer");
    let state = scratch.path().join("state");
    fs::DirBuilder::new().mode(0o700).create(&state).unwrap();
    let row = kestrike_tools::json::parse(r#"{"name":"surviving writer","state":{"grandchild.pid":"<child>"},"sleep":{"ignores_term":false,"children":[true],"streams":[true,true]}}"#).unwrap();
    let mut cmd = Command::new("/bin/bash");
    cmd.current_dir(&state).env_clear().args([
        "-c",
        r#"
        set -eu
        trap 'exit 0' TERM
        (trap '' TERM; builtin read -r stat < "/proc/$BASHPID/stat"; printf '%s' "$stat" > ../writer.stat; exec /usr/bin/sleep 600) &
        printf %s "$!" > grandchild.pid
        exec {seed}<<<''
        exec {timer}<>"/proc/self/fd/$seed"
        builtin read -r -u "$seed"
        exec {seed}<&-
        read -r -t 600 -u "$timer"
    "#,
    ]);
    let output = capture(cmd, &state, &row, "");
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stdout.is_empty() && output.stderr.is_empty());
    let writer = Stat::parsed(&marker(&scratch.path().join("writer.stat")).unwrap()).unwrap();
    assert!(
        Stat::read(writer.pid)
            .unwrap()
            .is_none_or(|s| (s.group, s.start) != (writer.group, writer.start)),
        "writer remains after cleanup: {writer:?}"
    );
}
