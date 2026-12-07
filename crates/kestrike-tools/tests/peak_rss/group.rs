//! The case owns the group's leader through the signal and waits for the runner separately.

use super::*;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::{
    process::{Child, ExitStatus, Stdio},
    thread,
    time::Instant,
};

struct Owned(Child, Option<bool>);

fn group_signal(leader: &Owned, sig: i32) -> std::io::Result<()> {
    let id = i32::try_from(leader.0.id()).unwrap();
    assert!(leader.1 == Some(true) && id > 1);
    // SAFETY: this thread alone waits for the leader. Its PID reserves the group number until reap.
    if unsafe { libc::kill(-id, sig) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

impl Drop for Owned {
    fn drop(&mut self) {
        let Some(group) = self.1 else { return };
        if group {
            let result = group_signal(self, libc::SIGKILL);
            assert!(result.is_ok() || result.unwrap_err().raw_os_error() == Some(libc::ESRCH));
        }
        self.0.kill().unwrap();
        ended(self, Instant::now() + Duration::from_secs(10));
    }
}

fn start(cmd: &mut Command, owns_group: bool) -> Owned {
    Owned(
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
        Some(owns_group),
    )
}

fn ended(child: &mut Owned, deadline: Instant) -> ExitStatus {
    loop {
        match child.0.try_wait() {
            Ok(Some(status)) => {
                child.1 = None;
                return status;
            }
            Err(e) => {
                child.1 = None;
                panic!("child wait: {e}")
            }
            Ok(None) => (),
        }
        assert!(Instant::now() < deadline, "child did not exit");
        thread::sleep(Duration::from_millis(5));
    }
}

pub(super) fn session(dir: &Path, cmd: &mut Command) -> Output {
    crate::restart::waitable().unwrap();
    let out = dir.join("stdout");
    let err = dir.join("stderr");
    cmd.stdin(Stdio::null())
        .stdout(fs::File::create_new(&out).unwrap())
        .stderr(fs::File::create_new(&err).unwrap());
    let deadline = Instant::now() + LIMIT;
    let mut runner = Owned(cmd.spawn().unwrap(), Some(true));
    Output {
        status: ended(&mut runner, deadline),
        stdout: fs::read(out).unwrap(),
        stderr: fs::read(err).unwrap(),
    }
}

#[test]
fn the_peak_runner_records_a_binary_that_a_stop_of_cargo_s_group_ends() {
    let dir = files();
    let mut cmd = Command::new("/usr/bin/setsid");
    cmd.arg(env::current_exe().unwrap())
        .args(["--exact", "peak_rss::group::group_role"])
        .env("PEAK_GROUP_CASE", &dir.0);
    crate::restart::expect_child(&dir.0);
    let output = session(&dir.0, &mut cmd);
    assert!(output.status.success(), "{output:?}");
    let rows = record(&dir.0);
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (&*rows[0].0, &*rows[0].1),
        ("kestrike-0123abcd", "signal 15")
    );
    assert!(rows[0].2 >= 64 << 10);
}

#[test]
fn group_role() {
    let Some(dir) = crate::restart::started_again("PEAK_GROUP_CASE") else {
        return;
    };
    // SAFETY: getsid(0) queries this process's session ID.
    assert_eq!(
        unsafe { libc::getsid(0) },
        i32::try_from(std::process::id()).unwrap()
    );
    crate::restart::waitable().unwrap();
    let deadline = Instant::now() + LIMIT;
    let mut leader = start(Command::new("/bin/cat").process_group(0), true);
    let group = i32::try_from(leader.0.id()).unwrap();
    assert!(group > 1);
    let mut cmd = command(&dir, &["run", "kestrike-0123abcd", "wait"]);
    let mut runner = start(cmd.process_group(group), false);
    let pid = i32::try_from(runner.0.id()).unwrap();
    loop {
        // SAFETY: the runner's PID remains reserved while its child handle is unreaped.
        if dir.join("ready").exists() && unsafe { libc::getpgid(pid) } == pid {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "runner did not leave the binary's group"
        );
        thread::sleep(Duration::from_millis(5));
    }
    let mut peer_cmd = Command::new("/usr/bin/env");
    peer_cmd
        .current_dir(&dir)
        .args([
            "--default-signal=TERM",
            "/bin/sh",
            "-c",
            "printf ready > peer-ready; read msg && printf '%s' \"$msg\" > peer-reply",
        ])
        .process_group(pid);
    let mut peer = start(&mut peer_cmd, false);
    while !dir.join("peer-ready").exists() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(5));
    }
    group_signal(&leader, libc::SIGTERM).unwrap();
    assert_eq!(ended(&mut runner, deadline).signal(), Some(libc::SIGTERM));
    assert_eq!(ended(&mut leader, deadline).signal(), Some(libc::SIGTERM));
    use std::io::Write;
    peer.0
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"after\n")
        .unwrap();
    assert!(ended(&mut peer, deadline).success());
    assert_eq!(fs::read(dir.join("peer-reply")).unwrap(), b"after");
    for same_group in [true, false] {
        cleanup_probe(&dir, same_group);
    }
}

fn cleanup_probe(dir: &Path, same_group: bool) {
    use std::{io::Read, os::fd::AsRawFd};
    let (input, _gate) = std::io::pipe().unwrap();
    let (mut output, writer) = std::io::pipe().unwrap();
    let leader = (!same_group).then(|| start(Command::new("/bin/cat").process_group(0), true));
    let mut cmd = if let Some(held) = &leader {
        let mut cmd = command(dir, &[]);
        cmd.process_group(i32::try_from(held.0.id()).unwrap());
        cmd
    } else {
        let mut cmd = Command::new("/usr/bin/setsid");
        cmd.current_dir(dir).env_clear().arg("./runner");
        cmd
    };
    cmd.args(["run", "/bin/sh", "-c", "printf R; read value"])
        .stdin(input)
        .stdout(writer)
        .stderr(Stdio::null());
    let runner = Owned(cmd.spawn().unwrap(), Some(same_group));
    drop(cmd);
    let next = |output: &mut std::io::PipeReader| {
        let mut poll = libc::pollfd {
            fd: output.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: poll receives one writable entry for the pipe held across the call.
        assert_eq!(unsafe { libc::poll(&mut poll, 1, 10_000) }, 1);
        let mut byte = [0];
        let count = output.read(&mut byte).unwrap();
        (count, byte[0])
    };
    assert_eq!(next(&mut output), (1, b'R'));
    drop(runner);
    drop(leader);
    assert_eq!(next(&mut output), (0, 0));
}
