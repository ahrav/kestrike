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
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::{Reservation, reserve_host};
use crate::hardware_host::probe::{
    Reaped, alone, chosen, fill_table, finished, open_inheritable_null, opened_soon, program,
    start_modes, vacate,
};
use crate::hardware_host::within::{BOUND, Opens, within};
use crate::hardware_host::{Observer, ObserverError, System};
use crate::host_stop::{Delivered, Record};
use crate::json::{Object, Text};
use crate::paths::tests::Scratch;

/// `taken_soon` retries the reservation of `directory` for [`BOUND`] before it returns `None`.
fn taken_soon(directory: &Path) -> Option<Reservation> {
    let end = Instant::now() + BOUND;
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

fn sleeper() -> Command {
    let mut command = Command::new("/usr/bin/sleep");
    command
        .arg("60")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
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
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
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

/// The probe of [`a_reservation_on_a_standard_descriptor_moves_above_it`] closes the standard
/// descriptor named in `<directory>/number` and writes each step's result to `<directory>/outcome`.
#[test]
fn low_descriptor_probe() {
    let Some(directory) = chosen("hardware_host::reservation::tests::low_descriptor_probe") else {
        return;
    };
    let number: i32 = fs::read_to_string(directory.join("number"))
        .expect("a descriptor number")
        .parse()
        .expect("a number");
    let stand_in = || {
        let mut command = Command::new(directory.join("program"));
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    };
    let mut outcome = Vec::new();
    let mut opens = Opens::of(&directory.join("program"));
    // SAFETY: `chosen` admitted this probe, which writes its results to a file.
    unsafe { vacate(number) };
    let control = fs::File::open(directory.join("control")).expect("the control opens");
    outcome.push(format!("a plain open lands on {}", control.as_raw_fd()));
    drop(control);
    let reservation = reserve_host(&directory)
        .expect("the lock opens")
        .expect("the reservation is taken");
    let fd = reservation.file.as_raw_fd();
    outcome.push(format!(
        "the reservation stands above 2: {}, close-on-exec: {}",
        fd > libc::STDERR_FILENO,
        cloexec("self", fd)
    ));
    match reservation.spawn_holding(stand_in()) {
        Ok(child) => {
            drop(Reaped(child));
            outcome.push("a child started".to_owned());
        }
        Err(error) => outcome.push(format!("refused: {error}")),
    }
    outcome.push(format!(
        "started at the refusal: {}",
        opened_soon(&mut opens)
    ));
    let filler = open_inheritable_null();
    outcome.push(format!("the null device fills {filler}"));
    let status = reservation
        .spawn_holding(stand_in())
        .and_then(|mut child| child.wait());
    outcome.push(format!(
        "started once filled: {}, exit {:?}",
        opens.any(),
        status.ok().and_then(|status| status.code())
    ));
    let child = Reaped(
        reservation
            .spawn_holding(sleeper())
            .expect("the child starts"),
    );
    let pid = child.0.id();
    let target = |n: i32| fs::read_link(format!("/proc/{pid}/fd/{n}")).ok();
    outcome.push(format!(
        "the child holds the lock file: {}, and at {number}: {:?}",
        target(fd) == Some(directory.join("fis.lock")),
        target(number)
    ));
    drop(reservation);
    outcome.push(format!("refused beside the child: {}", refused(&directory)));
    drop(child);
    outcome.push(format!(
        "taken after the child: {}",
        taken_soon(&directory).is_some()
    ));
    fs::write(directory.join("outcome"), outcome.join("\n")).expect("the outcome is written");
    finished(&directory);
}

/// A reservation whose open lands on a standard descriptor moves to a duplicate above 2, for each of
/// descriptors 0, 1 and 2. For a closed standard descriptor, `spawn_holding` reports its number
/// before the stand-in runs. Once `/dev/null` fills the descriptor, the stand-in runs and creates
/// `started`, and a child holds the host through the reservation's descriptor.
#[test]
fn a_reservation_on_a_standard_descriptor_moves_above_it() {
    for number in 0..=2 {
        let scratch = Scratch::new("reserve-low-fd");
        fs::write(scratch.0.join("control"), "").expect("the control is made");
        fs::write(scratch.0.join("number"), number.to_string()).expect("written");
        program(
            &scratch.0.join("program"),
            "#!/bin/sh\n: > \"${0%/*}/started\"\n",
        );
        alone(
            "hardware_host::reservation::tests::low_descriptor_probe",
            &scratch.0,
            None,
        );
        let outcome = fs::read_to_string(scratch.0.join("outcome")).expect("the probe ran");
        let expected = format!(
            "a plain open lands on {number}\n\
             the reservation stands above 2: true, close-on-exec: true\n\
             refused: the standard descriptors are not all open and inheritable (closed: \
             {number}), so no child is started\n\
             started at the refusal: false\n\
             the null device fills {number}\n\
             started once filled: true, exit Some(0)\n\
             the child holds the lock file: true, and at {number}: Some(\"/dev/null\")\n\
             refused beside the child: true\n\
             taken after the child: true"
        );
        assert_eq!(outcome, expected, "descriptor {number}");
    }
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

/// The probe of [`a_held_host_reads_as_held_on_a_low_descriptor`] leaves descriptor 0 as the only
/// slot available to `reserve_host`.
#[test]
fn full_table_probe() {
    let Some(directory) = chosen("hardware_host::reservation::tests::full_table_probe") else {
        return;
    };
    let held = fill_table();
    // SAFETY: `chosen` admitted this probe, which writes its results to a file.
    unsafe { vacate(0) };
    let said = |reserved: std::io::Result<Option<Reservation>>| match reserved {
        Ok(None) => "held".to_owned(),
        Ok(Some(_)) => "taken".to_owned(),
        Err(error) => format!("error {:?}", error.raw_os_error()),
    };
    let first = said(reserve_host(&directory));
    let lowest = fs::File::open("/dev/null").map(|file| file.as_raw_fd());
    drop(held);
    let second = said(reserve_host(&directory));
    let outcome = format!("{first}\na plain open lands on {lowest:?}\n{second}");
    fs::write(directory.join("outcome"), outcome).expect("written");
    finished(&directory);
}

/// When the lock file occupies the last slot at descriptor 0, `reserve_host` reports `Ok(None)` if
/// another process holds the lock. With the host free, `reserve_host` returns `EMFILE`. The probe
/// acquires the lock once its table has room.
#[test]
fn a_held_host_reads_as_held_on_a_low_descriptor() {
    let run = |hold: bool| {
        let scratch = Scratch::new("reserve-full");
        let holder = hold.then(|| {
            reserve_host(&scratch.0)
                .expect("the lock opens")
                .expect("the reservation is taken")
        });
        alone(
            "hardware_host::reservation::tests::full_table_probe",
            &scratch.0,
            Some("ulimit -n 64"),
        );
        drop(holder);
        fs::read_to_string(scratch.0.join("outcome")).expect("the probe ran")
    };
    assert_eq!(run(true), "held\na plain open lands on Ok(0)\nheld");
    assert_eq!(
        run(false),
        format!(
            "error Some({})\na plain open lands on Ok(0)\ntaken",
            libc::EMFILE
        )
    );
}

/// [`a_start_needs_the_standard_descriptors_and_a_sigchld_that_waits`] runs this probe in a separate
/// process to isolate changes to standard descriptors and SIGCHLD handling.
#[test]
fn start_probe() {
    let Some(directory) = chosen("hardware_host::reservation::tests::start_probe") else {
        return;
    };
    let mode = fs::read_to_string(directory.join("mode")).expect("a mode");
    if mode == "two-low" {
        // SAFETY: `chosen` admitted this probe, which writes its results to a file.
        unsafe {
            vacate(0);
            vacate(1);
        }
        let reservation = reserve_host(&directory)
            .expect("the lock opens")
            .expect("the reservation is taken");
        let above = reservation.file.as_raw_fd() > libc::STDERR_FILENO;
        let lowest = fs::File::open(directory.join("mode")).map(|file| file.as_raw_fd());
        let outcome =
            format!("the reservation stands above 2: {above}; a plain open lands on {lowest:?}");
        fs::write(directory.join("outcome"), outcome).expect("the outcome is written");
        finished(&directory);
        return;
    }
    let reservation = reserve_host(&directory)
        .expect("the lock opens")
        .expect("the reservation is taken");
    let attempt = |present: bool| {
        let name = if present { "program" } else { "absent" };
        let mut command = Command::new(directory.join(name));
        if mode != "two-free" {
            command
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
        }
        match reservation.spawn_holding(command) {
            Ok(mut child) => {
                let code = child.wait().ok().and_then(|status| status.code());
                format!("started, exit {code:?}")
            }
            Err(error) => match error.raw_os_error() {
                Some(code) => format!("os error {code}"),
                None => format!("refused: {error}"),
            },
        }
    };
    let outcome = start_modes(&directory, &directory.join("program"), attempt);
    fs::write(directory.join("outcome"), outcome.join("\n")).expect("the outcome is written");
    finished(&directory);
}

/// With descriptors 0 and 1 closed, `spawn_holding` reports both closed descriptors even when the
/// executable is missing, where the same call with the three descriptors open returns `ENOENT`.
/// `spawn_holding` rejects an ignored `SIGCHLD` or `SA_NOCLDWAIT` before launch. With the default
/// `SIGCHLD` action, the stand-in runs and creates `started`.
#[test]
fn a_start_needs_the_standard_descriptors_and_a_sigchld_that_waits() {
    let run = |mode: &str| {
        let scratch = Scratch::new("reserve-start");
        fs::write(scratch.0.join("mode"), mode).expect("written");
        program(
            &scratch.0.join("program"),
            "#!/bin/sh\n: > \"${0%/*}/started\"\n",
        );
        let limited = ["full", "two-free"].contains(&mode);
        alone(
            "hardware_host::reservation::tests::start_probe",
            &scratch.0,
            limited.then_some("ulimit -n 64"),
        );
        fs::read_to_string(scratch.0.join("outcome")).expect("the probe ran")
    };
    let refusal = |found: &str| {
        format!(
            "refused: the standard descriptors are not all open and inheritable ({found}), so no \
             child is started"
        )
    };
    let closed = refusal("closed: 0, 1");
    assert_eq!(
        run("closed"),
        format!(
            "os error {}\n{closed}\n{closed}\nstarted: false",
            libc::ENOENT
        )
    );
    assert_eq!(
        run("full"),
        format!("{}\nstarted: false", refusal("closed: 0"))
    );
    assert_eq!(
        run("close-on-exec"),
        format!(
            "{}\nstarted: false\nstarted, exit Some(0)\nstarted: true",
            refusal("close-on-exec: 0")
        )
    );
    for (mode, reason) in [
        ("ignored", crate::process::SIGCHLD_IGNORED),
        ("nocldwait", crate::process::SIGCHLD_NOCLDWAIT),
    ] {
        assert_eq!(run(mode), format!("refused: {reason}\nstarted: false"));
    }
    let started = "started, exit Some(0)\nstarted: true";
    assert_eq!(run("default"), started);
    assert_eq!(run("two-free"), started);
    assert_eq!(
        run("record-lock"),
        "before: held\nstarted, exit Some(0)\nafter: held\nafter a closed duplicate: free"
    );
    assert_eq!(
        run("two-low"),
        "the reservation stands above 2: true; a plain open lands on Ok(0)"
    );
}

/// A `pre_exec` closure registered before `spawn_holding` closes the child's copy of the
/// reservation's descriptor, so the flag change in the child fails with `EBADF`.
/// `spawn_holding` returns `EBADF` before the stand-in's `exec`. With the child's descriptor open,
/// the stand-in starts and the parent retains the reservation.
#[test]
fn a_reservation_closed_in_the_child_fails_the_start() {
    use std::os::unix::process::CommandExt;

    let scratch = Scratch::new("reserve-pre-exec");
    let stand_in = scratch.0.join("program");
    program(&stand_in, "#!/bin/sh\n: > \"${0%/*}/started\"\n");
    let reservation = reserve_host(&scratch.0)
        .expect("the lock opens")
        .expect("the reservation is taken");
    let fd = reservation.file.as_raw_fd();
    let quiet = || {
        let mut command = Command::new(&stand_in);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    };
    let mut opens = Opens::of(&stand_in);
    let mut command = quiet();
    // SAFETY: `close` is async-signal-safe. The closure closes the forked child's copy of `fd`;
    // the parent's copy stays open.
    unsafe {
        command.pre_exec(move || match libc::close(fd) {
            0 => Ok(()),
            _ => Err(std::io::Error::from_raw_os_error(libc::EIO)),
        });
    }
    let error = reservation
        .spawn_holding(command)
        .expect_err("the flag change fails in the child");
    assert_eq!(error.raw_os_error(), Some(libc::EBADF));
    assert!(!opens.any(), "the stand-in was executed");
    let status = reservation
        .spawn_holding(quiet())
        .and_then(|mut child| child.wait())
        .expect("the control starts");
    assert!(status.success());
    assert!(opens.any(), "the control's exec is seen");
    assert!(refused(&scratch.0));
}
