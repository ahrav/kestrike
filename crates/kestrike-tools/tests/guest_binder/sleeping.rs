//! Sleeping guests keep their group number until the case has sampled their descendants and
//! stopped the group. Only the starting thread waits for the leader.

use std::fs;
use std::io::{self, Read};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::json::Value;

use crate::genmc_declaration::{array, member};
use crate::process_support::Stat;
use crate::restart::waitable;

fn stream() -> (UnixStream, Stdio) {
    let (reader, writer) = UnixStream::pair().unwrap();
    reader.set_nonblocking(true).unwrap();
    (reader, Stdio::from(OwnedFd::from(writer)))
}

fn read(stream: &mut UnixStream, bytes: &mut Vec<u8>) -> io::Result<bool> {
    let mut buf = [0; 8192];
    match stream.read(&mut buf) {
        Ok(0) => return Ok(true),
        Ok(n) => bytes.extend_from_slice(&buf[..n]),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
            ) => {}
        Err(e) => return Err(e),
    }
    Ok(false)
}

fn ignores_term(pid: i32) -> Value {
    let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    let mask = status
        .lines()
        .find_map(|s| s.strip_prefix("SigIgn:"))
        .unwrap();
    Value::Bool(u64::from_str_radix(mask.trim(), 16).unwrap() & (1 << (libc::SIGTERM - 1)) != 0)
}

fn observe(pid: i32, state: &Path, expected: &Value, eof: [bool; 2]) {
    let leader = Stat::read(pid).unwrap().unwrap();
    assert_eq!(leader.group, pid);
    assert_ne!(leader.state, b'Z');
    assert_eq!(ignores_term(pid), *member(expected, "ignores_term"));
    let [out, err] = array(member(expected, "streams")) else {
        panic!("expected two streams")
    };
    for ((fd, open), closed) in [(1, out), (2, err)].into_iter().zip(eof) {
        assert_eq!(*open, Value::Bool(!closed), "live stream {fd}");
        let path = format!("/proc/{pid}/fd/{fd}");
        let open_now = match fs::read_link(path) {
            Ok(_) => true,
            Err(e) if e.kind() == io::ErrorKind::NotFound => false,
            Err(e) => panic!("{fd}: {e}"),
        };
        assert_eq!(Value::Bool(open_now), *open);
    }
    let children = fs::read_to_string(format!("/proc/{pid}/task/{pid}/children")).unwrap();
    let ids: Vec<_> = children.split_whitespace().collect();
    let expected = array(member(expected, "children"));
    assert_eq!(ids.len(), expected.len());
    for (id, disposition) in ids.into_iter().zip(expected) {
        assert_eq!(
            crate::process_support::marker(&state.join("grandchild.pid")).unwrap(),
            id.as_bytes()
        );
        let id = id.parse().unwrap();
        let child = Stat::read(id).unwrap().unwrap();
        assert_ne!(child.state, b'Z');
        assert_eq!((child.parent, child.group), (pid, pid));
        assert_eq!(ignores_term(id), *disposition);
    }
}

pub(super) fn capture(mut command: Command, state: &Path, expected: &Value) -> Output {
    let (mut out, stdout) = stream();
    let (mut err, stderr) = stream();
    waitable().expect("the case retains its child's status");
    let start = Instant::now();
    let mut child = command
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr)
        .spawn()
        .expect("guest starts");
    drop(command);
    let pid = i32::try_from(child.id()).expect("a Linux pid fits");
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    assert!(pid > 1);
    let lost = std::cell::Cell::new(false);
    let signal = |sig| {
        if lost.get() {
            return Err(io::Error::from_raw_os_error(libc::ECHILD));
        }
        let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::uninit();
        loop {
            // SAFETY: `info` is writable storage for the kernel's siginfo_t result.
            if unsafe {
                libc::waitid(
                    libc::P_PID,
                    child.id(),
                    info.as_mut_ptr(),
                    libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                )
            } == 0
            {
                break;
            }
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted && start.elapsed() < Duration::from_secs(15) {
                continue;
            }
            lost.set(true);
            return Err(e);
        }
        // SAFETY: `process_group(0)` makes the child's `pid` its group ID. With `pid > 1`, the
        // send targets only that group. The check and send are separate calls; the starting
        // thread must remain the leader's sole waiter.
        if unsafe { libc::killpg(pid, sig) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    };
    let observed = catch_unwind(AssertUnwindSafe(|| {
        let mut eof = [false; 2];
        while start.elapsed() < Duration::from_secs(2) {
            eof = [
                read(&mut out, &mut stdout).unwrap(),
                read(&mut err, &mut stderr).unwrap(),
            ];
            thread::sleep(Duration::from_millis(5));
        }
        observe(pid, state, expected, eof);
        signal(libc::SIGTERM).unwrap();
        if *member(expected, "ignores_term") == Value::Bool(false) {
            while Stat::read(pid).unwrap().unwrap().state != b'Z'
                && start.elapsed() < Duration::from_secs(10)
            {
                thread::sleep(Duration::from_millis(5));
            }
        }
    }));
    let failure = signal(libc::SIGKILL).err();
    let status = loop {
        if let Some(status) = child.try_wait().expect("the leader is waitable") {
            break status;
        }
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "leader did not exit; group stop: {failure:?}"
        );
        thread::sleep(Duration::from_millis(5));
    };
    assert!(failure.is_none(), "group stop: {failure:?}");
    if let Err(panic) = observed {
        resume_unwind(panic);
    }
    for (stream, bytes) in [(&mut out, &mut stdout), (&mut err, &mut stderr)] {
        while !read(stream, bytes).unwrap() {
            assert!(
                start.elapsed() < Duration::from_secs(15),
                "stream stayed open"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }
    Output {
        status,
        stdout,
        stderr,
    }
}
