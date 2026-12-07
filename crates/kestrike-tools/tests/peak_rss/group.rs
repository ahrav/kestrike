//! The case owns the group's leader through the signal and waits for the runner separately.

use super::*;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, ExitStatus, Stdio};
use std::thread;
use std::time::Instant;

struct Owned(Child);

impl Drop for Owned {
    fn drop(&mut self) {
        if self.0.try_wait().unwrap().is_none() {
            self.0.kill().unwrap();
            self.0.wait().unwrap();
        }
    }
}

fn start(cmd: &mut Command) -> Owned {
    Owned(
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    )
}

fn ended(child: &mut Owned, deadline: Instant) -> ExitStatus {
    loop {
        if let Some(status) = child.0.try_wait().unwrap() {
            return status;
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
    let mut runner = Owned(cmd.spawn().unwrap());
    Output {
        status: ended(&mut runner, deadline),
        stdout: fs::read(out).unwrap(),
        stderr: fs::read(err).unwrap(),
    }
}

#[test]
fn the_peak_runner_records_a_binary_that_a_stop_of_cargo_s_group_ends() {
    crate::restart::waitable().unwrap();
    let dir = files();
    let deadline = Instant::now() + LIMIT;
    let mut leader = start(Command::new("/bin/sleep").arg("55").process_group(0));
    let group = i32::try_from(leader.0.id()).unwrap();
    assert!(group > 1);
    let mut cmd = command(&dir.0, &["run", "kestrike-0123abcd", "wait"]);
    let mut runner = start(cmd.process_group(group));
    let pid = i32::try_from(runner.0.id()).unwrap();
    loop {
        // SAFETY: the runner's PID remains reserved while its child handle is unreaped.
        if dir.0.join("ready").exists() && unsafe { libc::getpgid(pid) } == pid {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "runner did not leave the binary's group"
        );
        thread::sleep(Duration::from_millis(5));
    }
    // SAFETY: the unreaped leader reserves `group`, which is greater than one. The negative ID
    // selects the group created for that child; this thread is its sole waiter.
    assert_eq!(unsafe { libc::kill(-group, libc::SIGTERM) }, 0);
    assert_eq!(ended(&mut leader, deadline).signal(), Some(libc::SIGTERM));
    assert_eq!(ended(&mut runner, deadline).signal(), Some(libc::SIGTERM));
    let rows = record(&dir.0);
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (&*rows[0].0, &*rows[0].1),
        ("kestrike-0123abcd", "signal 15")
    );
    assert!(rows[0].2 >= 64 << 10);
}
