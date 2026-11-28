//! Each case reserves its own scratch directory. A reservation taken again right after a holder drops
//! can meet a copy of the descriptor that another case's fork holds until its exec, so a case that
//! expects the lock free looks for it over a bounded time, and each attempt expected to be refused runs
//! under [`within`], so a blocking lock fails the case where it would hang the run.

use std::ffi::OsStr;
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::fd::AsRawFd;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::{Reservation, reserve_host};
use crate::hardware_host::within::within;
use crate::hardware_host::{Observer, ObserverError, System};
use crate::host_stop::{Delivered, Record};
use crate::json::{Object, Text};
use crate::paths::tests::Scratch;

/// The reservation of `directory` taken within two seconds, or none.
fn taken_soon(directory: &Path) -> Option<Reservation> {
    let end = Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(reservation) = reserve_host(directory).expect("the lock opens") {
            return Some(reservation);
        }
        if Instant::now() >= end {
            return None;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

/// Whether an attempt at the reservation of `directory`, run under [`within`], is refused.
fn refused(directory: &Path) -> bool {
    let directory = directory.to_owned();
    within("an attempt at the reservation", move || {
        reserve_host(&directory).expect("the lock opens").is_none()
    })
}

/// A child that is killed and reaped when the value drops.
struct Reaped(Child);

impl Drop for Reaped {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn sleeper() -> Command {
    let mut command = Command::new("/usr/bin/sleep");
    command.arg("60");
    command
}

/// The close-on-exec flag of descriptor `fd` of process `pid`, from its `fdinfo` record.
fn cloexec(pid: &str, fd: i32) -> bool {
    let fdinfo = fs::read_to_string(format!("/proc/{pid}/fdinfo/{fd}"))
        .expect("the process holds the descriptor");
    let flags = fdinfo
        .lines()
        .find_map(|line| line.strip_prefix("flags:"))
        .and_then(|flags| u32::from_str_radix(flags.trim(), 8).ok())
        .expect("the record names the flags");
    flags & libc::O_CLOEXEC as u32 != 0
}

/// A second holder of the host gets none while the first holds it, and the reservation is taken again
/// once the first drops.
#[test]
fn a_second_holder_gets_none() {
    let scratch = Scratch::new("reserve-second");
    let first = reserve_host(&scratch.0)
        .expect("the lock opens")
        .expect("the first holder takes it");
    assert!(refused(&scratch.0));
    drop(first);
    assert!(taken_soon(&scratch.0).is_some());
}

/// A child started with the reservation holds the lock after the parent's value drops, until the child
/// ends, while the parent's own descriptor keeps its close-on-exec flag; a child started without it
/// holds nothing once the parent's value drops.
#[test]
fn a_child_started_with_the_reservation_holds_it() {
    let scratch = Scratch::new("reserve-child");
    let reservation = reserve_host(&scratch.0)
        .expect("the lock opens")
        .expect("the reservation is taken");
    let fd = reservation.file.as_raw_fd();
    let child = Reaped(
        reservation
            .spawn_holding(sleeper())
            .expect("the child starts"),
    );
    assert!(!cloexec(&child.0.id().to_string(), fd));
    assert!(cloexec("self", fd));
    drop(reservation);
    assert!(refused(&scratch.0));
    thread::sleep(Duration::from_millis(200));
    assert!(refused(&scratch.0));
    drop(child);
    let reservation = taken_soon(&scratch.0).expect("the reservation frees with the child");

    let _plain = Reaped(sleeper().spawn().expect("the child starts"));
    drop(reservation);
    assert!(taken_soon(&scratch.0).is_some());
}

/// A link at the lock's name and an absent directory refuse the open.
#[test]
fn a_failed_open_passes_out() {
    let scratch = Scratch::new("reserve-open");
    symlink("elsewhere", scratch.0.join("fis.lock")).expect("linked");
    let error = reserve_host(&scratch.0).expect_err("the link is refused");
    assert_eq!(error.raw_os_error(), Some(libc::ELOOP));
    assert!(!scratch.0.join("elsewhere").exists());
    let error = reserve_host(&scratch.0.join("absent")).expect_err("no directory");
    assert_eq!(error.raw_os_error(), Some(libc::ENOENT));
}

/// A child Python that holds `fcntl.flock(LOCK_EX)` of `path` from the line it prints until it is
/// killed and reaped.
fn python_holder(path: &Path) -> Reaped {
    let mut child = Command::new("/usr/bin/python3")
        .args([
            "-c",
            "import fcntl, sys, time\n\
             f = open(sys.argv[1], 'a')\n\
             fcntl.flock(f, fcntl.LOCK_EX)\n\
             print('held', flush=True)\n\
             time.sleep(60)",
        ])
        .arg(path)
        .stdout(Stdio::piped())
        .spawn()
        .expect("python3 starts");
    let stdout = child.stdout.take().expect("a pipe");
    let holder = Reaped(child);
    let mut line = String::new();
    BufReader::new(stdout)
        .read_line(&mut line)
        .expect("the holder's line reads");
    assert_eq!(line, "held\n");
    holder
}

fn observer(directory: &Path, limit: Duration) -> Observer {
    Observer::new(
        directory.as_os_str(),
        OsStr::new("e"),
        Text::from("prof"),
        Text::from("fis"),
        limit,
    )
}

fn append(directory: PathBuf, limit: Duration) -> Result<Option<Object>, ObserverError> {
    within("an append", move || {
        let delivered = Delivered::new();
        let mut record = Record::new(&delivered);
        observer(&directory, limit).append(&mut System, &mut record, "x", Object::new())
    })
}

/// A `flock` that another program takes through `flock(2)`, a Python child here, refuses the
/// reservation and holds off an append until its limit, and each is taken once that holder ends.
#[test]
fn a_lock_another_program_holds_excludes_the_reservation_and_the_append() {
    let scratch = Scratch::new("reserve-python");
    let lock = python_holder(&scratch.0.join("fis.lock"));
    assert!(refused(&scratch.0));
    drop(lock);
    assert!(taken_soon(&scratch.0).is_some());

    let log = python_holder(&scratch.0.join("e.jsonl"));
    assert!(matches!(
        append(scratch.0.clone(), Duration::from_millis(200)),
        Err(ObserverError::Held { .. })
    ));
    assert_eq!(
        fs::read_to_string(scratch.0.join("e.jsonl")).expect("reads"),
        ""
    );
    drop(log);
    append(scratch.0.clone(), Duration::from_secs(5))
        .expect("the append succeeds once the holder ends")
        .expect("a log stands");
}

/// Runs in a child of [`a_reservation_on_a_standard_descriptor_moves_above_it`] alone, and returns at
/// once in any other run: with descriptor 0 closed, a plain open lands on 0, and the reservation that
/// opens next keeps its lock at 3 or above, where a child whose standard input is redirected to a file
/// opened before the close holds it.
#[test]
fn low_descriptor_probe() {
    let Some(directory) = std::env::var_os("KESTRIKE_TOOLS_LOW_FD_PROBE") else {
        return;
    };
    let directory = PathBuf::from(directory);
    let null = fs::File::open("/dev/null").expect("the null device opens");
    // SAFETY: this probe runs in a child test executable of its own, started with `--exact` on one test
    // thread, and nothing in it reads standard input or owns descriptor 0, so closing 0 leaves no value
    // of the process with a closed or reused descriptor.
    assert_eq!(unsafe { libc::close(libc::STDIN_FILENO) }, 0);
    let control = fs::File::open(directory.join("control")).expect("the control opens");
    assert_eq!(control.as_raw_fd(), libc::STDIN_FILENO);
    drop(control);
    let reservation = reserve_host(&directory)
        .expect("the lock opens")
        .expect("the reservation is taken");
    let fd = reservation.file.as_raw_fd();
    assert!(fd > libc::STDERR_FILENO, "the reservation stands at {fd}");
    assert!(cloexec("self", fd));
    let mut command = sleeper();
    command.stdin(Stdio::from(null));
    let child = Reaped(
        reservation
            .spawn_holding(command)
            .expect("the child starts"),
    );
    let pid = child.0.id();
    let target = |n: i32| {
        fs::read_link(format!("/proc/{pid}/fd/{n}"))
            .unwrap_or_else(|error| panic!("the child holds descriptor {n}: {error}"))
    };
    assert_eq!(target(libc::STDIN_FILENO), Path::new("/dev/null"));
    assert_eq!(target(fd), directory.join("fis.lock"));
    drop(reservation);
    assert!(refused(&directory));
    drop(child);
    assert!(taken_soon(&directory).is_some());
    fs::write(directory.join("ran"), "").expect("the probe records its run");
}

/// A reservation whose open lands on a standard descriptor moves to a duplicate above 2, so the child's
/// standard-stream setup leaves it in place and the child holds the host: a child test executable
/// closes descriptor 0, shows a plain open takes it, and reserves and hands the reservation on.
#[test]
fn a_reservation_on_a_standard_descriptor_moves_above_it() {
    let scratch = Scratch::new("reserve-low-fd");
    fs::write(scratch.0.join("control"), "").expect("the control is made");
    let status = Command::new(std::env::current_exe().expect("the test executable"))
        .args([
            "--exact",
            "hardware_host::reservation::tests::low_descriptor_probe",
            "--test-threads=1",
            "-q",
        ])
        .env("KESTRIKE_TOOLS_LOW_FD_PROBE", &scratch.0)
        .stdout(Stdio::null())
        .status()
        .expect("the child starts");
    assert!(status.success());
    assert!(scratch.0.join("ran").exists());
}

/// `fis.lock` opens by its pure spelling: a directory spelled with enough `/.` components that the raw
/// path passes `PATH_MAX` reserves the host, which a second holder through the plain spelling is
/// refused, while the raw spelling itself is too long to open.
#[test]
fn the_lock_opens_by_its_pure_spelling() {
    let scratch = Scratch::new("reserve-pure");
    let mut padded = scratch.0.clone().into_os_string();
    for _ in 0..2100 {
        padded.push("/.");
    }
    let padded = PathBuf::from(padded);
    let raw = fs::File::open(padded.join("fis.lock")).expect_err("the raw path is too long");
    assert_eq!(raw.raw_os_error(), Some(libc::ENAMETOOLONG));
    let reservation = reserve_host(&padded)
        .expect("the lock opens")
        .expect("the reservation is taken");
    assert!(refused(&scratch.0));
    drop(reservation);
    assert!(taken_soon(&scratch.0).is_some());
}
