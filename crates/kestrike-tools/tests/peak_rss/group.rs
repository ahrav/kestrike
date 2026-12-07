//! The case owns the group's leader through the signal and waits for the runner separately.

use super::*;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::{
    process::{Child, ExitStatus, Stdio},
    thread,
    time::Instant,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Reaped,
    Child,
    Group,
}

struct Owned(Child, Target);

fn group_signal(leader: &Owned, sig: i32) -> std::io::Result<()> {
    let id = i32::try_from(leader.0.id()).unwrap();
    if leader.1 != Target::Group || id <= 1 {
        return Err(std::io::Error::other("expected an unreaped group leader"));
    }
    // SAFETY: the leader's unreaped PID reserves the group number in the case's private session.
    if unsafe { libc::kill(-id, sig) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

impl Drop for Owned {
    fn drop(&mut self) {
        if self.1 == Target::Reaped {
            return;
        }
        let group = (self.1 == Target::Group).then(|| group_signal(self, libc::SIGKILL));
        let direct = self.0.kill();
        let status = ended(self, Instant::now() + Duration::from_secs(5));
        if !thread::panicking() {
            if let Some(Err(e)) = group {
                assert_eq!(e.raw_os_error(), Some(libc::ESRCH));
            }
            direct.unwrap();
            status.unwrap();
        }
    }
}

fn stop_with_parent(cmd: &mut Command) {
    let parent = i32::try_from(std::process::id()).unwrap();
    // SAFETY: PR_SET_PDEATHSIG receives SIGKILL and three zeros as c_ulong operands.
    // The parent check detects death before the signal was armed.
    unsafe {
        cmd.pre_exec(move || {
            let zero = 0 as libc::c_ulong;
            if libc::prctl(
                libc::PR_SET_PDEATHSIG,
                libc::SIGKILL as libc::c_ulong,
                zero,
                zero,
                zero,
            ) < 0
            {
                return Err(std::io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(std::io::ErrorKind::NotConnected.into());
            }
            Ok(())
        });
    }
}

fn start(cmd: &mut Command, target: Target) -> Owned {
    stop_with_parent(cmd);
    Owned(
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
        target,
    )
}

fn ended(child: &mut Owned, deadline: Instant) -> std::io::Result<ExitStatus> {
    loop {
        match child.0.try_wait() {
            Ok(Some(status)) => {
                child.1 = Target::Reaped;
                return Ok(status);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => (),
            Err(e) => {
                child.1 = Target::Reaped;
                return Err(e);
            }
            Ok(None) => (),
        }
        if Instant::now() >= deadline {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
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
    let mut runner = Owned(cmd.spawn().unwrap(), Target::Group);
    Output {
        status: ended(&mut runner, deadline).unwrap(),
        stdout: fs::read(out).unwrap(),
        stderr: fs::read(err).unwrap(),
    }
}

#[test]
fn the_peak_runner_records_a_binary_that_a_stop_of_cargo_s_group_ends() {
    let dir = files();
    let mut cmd = Command::new("/usr/bin/env");
    cmd.args(["--default-signal=TERM", "/usr/bin/setsid"])
        .arg(env::current_exe().unwrap())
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
    let deadline = Instant::now() + LIMIT / 3;
    let mut leader = start(Command::new("/bin/cat").process_group(0), Target::Group);
    let group = i32::try_from(leader.0.id()).unwrap();
    assert!(group > 1);
    let mut cmd = command(&dir, &["run", "kestrike-0123abcd", "wait"]);
    let mut runner = start(cmd.process_group(group), Target::Child);
    let pid = i32::try_from(runner.0.id()).unwrap();
    until(deadline, || {
        // SAFETY: the runner's PID remains reserved while its child handle is unreaped.
        dir.join("ready").exists() && unsafe { libc::getpgid(pid) } == pid
    });
    let mut peer_cmd = Command::new("/bin/sh");
    peer_cmd
        .current_dir(&dir)
        .args([
            "-c",
            "printf ready > peer-ready; read msg && printf '%s' \"$msg\" > peer-reply",
        ])
        .process_group(pid);
    let mut peer = start(&mut peer_cmd, Target::Child);
    until(deadline, || dir.join("peer-ready").exists());
    group_signal(&leader, libc::SIGTERM).unwrap();
    for child in [&mut runner, &mut leader] {
        assert_eq!(
            ended(child, deadline).unwrap().signal(),
            Some(libc::SIGTERM)
        );
    }
    use std::io::Write;
    let mut input = peer.0.stdin.take().unwrap();
    input.write_all(b"after\n").unwrap();
    assert!(ended(&mut peer, deadline).unwrap().success());
    assert_eq!(fs::read(dir.join("peer-reply")).unwrap(), b"after");
    for same_group in [true, false] {
        cleanup_probe(&dir, same_group);
    }
    for ignored in [false, true] {
        runner_signal(ignored);
    }
}

fn until(deadline: Instant, mut ready: impl FnMut() -> bool) {
    while !ready() {
        assert!(Instant::now() < deadline, "fixture did not become ready");
        thread::sleep(Duration::from_millis(5));
    }
}

fn runner_signal(ignored: bool) {
    use std::io::Write;
    let deadline = Instant::now() + LIMIT / 3;
    let dir = files();
    let mut cmd = launcher(&dir.0, "/usr/bin/env");
    let term = if ignored {
        "--ignore-signal=TERM"
    } else {
        "--default-signal=TERM"
    };
    cmd.args([
        term,
        "./runner",
        "run",
        "/bin/sh",
        "-c",
        "printf 1 >ready; read msg && printf '%s' \"$msg\" >reply",
    ]);
    let mut child = start(&mut cmd, Target::Child);
    let mut input = child.0.stdin.take().unwrap();
    until(deadline, || dir.0.join("ready").exists());
    let pid = i32::try_from(child.0.id()).unwrap();
    assert!(pid > 1);
    // SAFETY: child remains unreaped, and this case is its sole waiter.
    assert_eq!(unsafe { libc::kill(pid, libc::SIGTERM) }, 0);
    if !ignored {
        assert_eq!(
            ended(&mut child, deadline).unwrap().signal(),
            Some(libc::SIGTERM)
        );
    }
    input.write_all(b"alive\n").unwrap();
    drop(input);
    until(deadline, || {
        fs::read(dir.0.join("reply")).is_ok_and(|s| s == b"alive")
    });
    if ignored {
        assert!(ended(&mut child, deadline).unwrap().success());
        assert_eq!(record(&dir.0)[0].1, "exit 0");
    } else {
        assert!(!dir.0.join("peak-rss.txt").exists());
    }
}

fn cleanup_probe(dir: &Path, same_group: bool) {
    use std::{io::Read, os::fd::AsRawFd};
    let (input, _gate) = std::io::pipe().unwrap();
    let (mut output, writer) = std::io::pipe().unwrap();
    let leader =
        (!same_group).then(|| start(Command::new("/bin/cat").process_group(0), Target::Group));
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
    let target = if same_group {
        Target::Group
    } else {
        Target::Child
    };
    stop_with_parent(&mut cmd);
    let runner = Owned(cmd.spawn().unwrap(), target);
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
