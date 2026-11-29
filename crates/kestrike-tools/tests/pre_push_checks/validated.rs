//! [`validating`] returns the tool stopped at the first system call it enters after a read of standard
//! input returns 0. [`released`] sends the requested signal, if any, before detaching to resume the tool.

use std::fs::{self, File};
use std::os::unix::process::CommandExt;
use std::process::Stdio;

use super::push::{BINARY, Fixture, Run, Tool, ZERO, finished};

const SYSCALL_STOP: libc::c_int = libc::SIGTRAP | 0x80;

fn validating(fx: &Fixture, input: &str) -> (Tool, u64) {
    let lines = fx.temp.join("lines");
    fs::write(&lines, input).expect("the ref lines are written");
    let mut command = fx.command(BINARY);
    command
        .arg(&fx.top)
        .args(["pre-push-checks", "origin", "url"])
        .stdin(File::open(&lines).expect("the ref lines open"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // SAFETY: the hook makes one `ptrace` request with integer operands and reads `errno`, both
    // async-signal-safe.
    unsafe {
        command.pre_exec(|| {
            let none = std::ptr::null_mut::<libc::c_void>();
            if libc::ptrace(libc::PTRACE_TRACEME, 0, none, none) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let tool = Tool::from(command.spawn().expect("the tool starts"));
    let pid = libc::pid_t::try_from(tool.id()).expect("a process id fits pid_t");
    assert_eq!(stop(pid), libc::SIGTRAP, "the tool stops at its exec");
    let options = libc::PTRACE_O_TRACESYSGOOD | libc::PTRACE_O_EXITKILL;
    trace(libc::PTRACE_SETOPTIONS, pid, libc::c_long::from(options));
    let (mut deliver, mut reading, mut ended) = (0, false, false);
    loop {
        trace(libc::PTRACE_SYSCALL, pid, libc::c_long::from(deliver));
        let signal = stop(pid);
        if signal != SYSCALL_STOP {
            deliver = if signal == libc::SIGTRAP { 0 } else { signal };
            continue;
        }
        deliver = 0;
        let info = system_call(pid);
        // SAFETY: `op` names the member of the union that the kernel filled.
        unsafe {
            if info.op == libc::PTRACE_SYSCALL_INFO_ENTRY {
                let entry = info.u.entry;
                if ended {
                    return (tool, entry.nr);
                }
                reading = entry.nr == libc::SYS_read as u64 && entry.args[0] == 0;
            } else if info.op == libc::PTRACE_SYSCALL_INFO_EXIT {
                ended = reading && info.u.exit.sval == 0;
                reading = false;
            }
        }
    }
}

fn released(fx: &Fixture, input: &str, signal: Option<libc::c_int>) -> Run {
    let (tool, entered) = validating(fx, input);
    let memory = [
        libc::SYS_brk,
        libc::SYS_mmap,
        libc::SYS_mremap,
        libc::SYS_munmap,
    ];
    assert!(
        memory.iter().any(|call| *call as u64 == entered),
        "the tool's first system call behind its input's end is {entered}, where its allocation of \
         the lines was expected"
    );
    let pid = libc::pid_t::try_from(tool.id()).expect("a process id fits pid_t");
    if let Some(signal) = signal {
        super::push::signal(tool.id(), signal);
    }
    trace(libc::PTRACE_DETACH, pid, 0);
    finished(tool)
}

fn trace(request: libc::c_uint, pid: libc::pid_t, data: libc::c_long) {
    // SAFETY: the request takes the tracee's id, a null address and an integer by value.
    let done = unsafe { libc::ptrace(request, pid, std::ptr::null_mut::<libc::c_void>(), data) };
    assert_eq!(
        done,
        0,
        "ptrace {request}: {}",
        std::io::Error::last_os_error()
    );
}

fn stop(pid: libc::pid_t) -> libc::c_int {
    let mut status = 0;
    // SAFETY: `waitpid` writes the status of this process's own child into `status`, which outlives
    // the call.
    let waited = unsafe { libc::waitpid(pid, &mut status, 0) };
    assert_eq!(waited, pid, "{}", std::io::Error::last_os_error());
    assert!(
        libc::WIFSTOPPED(status),
        "the tool ended while its system calls were followed: status {status:#x}"
    );
    libc::WSTOPSIG(status)
}

fn system_call(pid: libc::pid_t) -> libc::ptrace_syscall_info {
    // SAFETY: all-zero bytes are a valid `ptrace_syscall_info`, and the request writes at most the
    // size it is given into `info`, which outlives the call.
    unsafe {
        let mut info: libc::ptrace_syscall_info = std::mem::zeroed();
        let written = libc::ptrace(
            libc::PTRACE_GET_SYSCALL_INFO,
            pid,
            std::mem::size_of::<libc::ptrace_syscall_info>(),
            &mut info as *mut libc::ptrace_syscall_info,
        );
        assert!(written > 0, "{}", std::io::Error::last_os_error());
        info
    }
}

#[test]
fn a_signal_while_the_ref_lines_are_checked_ends_the_push_before_git_starts_or_a_line_is_refused() {
    let fx = Fixture::new();
    fx.wrap_git_around(r#"printf '%s\n' "$1" >> "$STUB_LOG.git""#);
    let deletion = format!("refs/heads/x {ZERO} refs/heads/x {}\n", "1".repeat(40));
    let formed = deletion.repeat(8192);
    let malformed = format!("{formed}ref-update\n");
    let started = || fs::read_to_string(fx.logged(".git")).unwrap_or_default();

    let run = released(&fx, &formed, Some(libc::SIGTERM));
    assert_eq!((run.code, run.stderr.as_str()), (Some(143), ""));
    assert_eq!(started(), "");
    let run = released(&fx, &formed, None);
    assert_eq!((run.code, run.stderr.as_str()), (Some(0), ""));
    assert_eq!(started(), "remote\n");
    fx.clear();

    let run = released(&fx, &malformed, Some(libc::SIGTERM));
    assert_eq!((run.code, run.stderr.as_str()), (Some(143), ""));
    let run = released(&fx, &malformed, None);
    assert_eq!(
        (run.code, run.stderr.as_str()),
        (Some(2), "pre-push: malformed ref line: 'ref-update'\n")
    );
    assert_eq!(started(), "");
}
