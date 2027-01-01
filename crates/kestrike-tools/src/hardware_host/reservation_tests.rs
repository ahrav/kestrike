//! Each case reserves its own scratch directory. A reservation taken again right after a holder drops
//! can meet a copy of the descriptor that another case's fork holds until its exec, so a case that
//! expects the lock free looks for it over a bounded time, and each attempt expected to be refused runs
//! under [`within`], so a blocking lock fails the case where it would hang the run.

use std::ffi::OsStr;
use std::fs;
use std::os::fd::AsRawFd;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::{Reservation, reserve_host};
use crate::hardware_host::probe::{
    Reaped, alone, chosen, finished, held, holder, only_zero_free, open_inheritable_null, program,
    start_modes, started, vacate,
};
use crate::hardware_host::within::{BOUND, within};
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

/// A command with an `arg0` of its own, and a command whose clearing differs from the environment
/// its start names, are refused before the spawn; the same commands named as built start.
#[test]
fn a_command_the_start_s_image_cannot_carry_is_refused_before_the_spawn() {
    use crate::process::Environment;
    use std::os::unix::process::CommandExt;
    let scratch = Scratch::new("reserve-refused");
    let reservation = reserve_host(&scratch.0)
        .expect("the lock opens")
        .expect("the reservation is taken");
    let quiet = |cleared: bool| {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "exit 0"]);
        if cleared {
            command.env_clear();
        }
        command
    };
    let mut renamed = quiet(false);
    renamed.arg0("other");
    let renaming = "the command sets an arg0 of its own, which the hook's image leaves out";
    let clearing = "the command's clearing of its environment differs from the one its start names";
    for (command, named, words) in [
        (renamed, Environment::Inherited, renaming),
        (quiet(true), Environment::Inherited, clearing),
        (quiet(false), Environment::Cleared, clearing),
    ] {
        let refused = match reservation.spawn_holding(command, named) {
            Err(refused) => refused,
            Ok(child) => {
                drop(Reaped(child));
                panic!("{named:?}: the start returned a child");
            }
        };
        assert_eq!(
            refused.kind(),
            std::io::ErrorKind::InvalidInput,
            "{named:?}"
        );
        assert_eq!(refused.to_string(), words, "{named:?}");
        assert_eq!(refused.raw_os_error(), None, "{named:?}");
    }
    for (cleared, named) in [
        (false, Environment::Inherited),
        (true, Environment::Cleared),
    ] {
        let mut child = Reaped(
            reservation
                .spawn_holding(quiet(cleared), named)
                .expect("the command starts as it was built"),
        );
        let limit = std::time::Duration::from_secs(60);
        let status = crate::process::exited_within(&mut child.0, limit, None)
            .expect("the child's status reads")
            .expect("the child exits within a minute");
        assert!(status.success(), "{status}");
    }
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
            .spawn_holding(sleeper(), crate::process::Environment::Inherited)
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

/// `flock_holder` returns the guard of a child that holds `flock(LOCK_EX)` on the file at `path`,
/// after the child has taken the lock and written `"held\n"` to standard error.
fn flock_holder(path: &Path) -> Reaped {
    holder("hardware_host::reservation::tests::flock_holder_role", path)
}

/// The role opens the named file for appending, creates it if missing, and takes
/// `flock(LOCK_EX)` on it. `file` stays open, and the lock with it, while [`held`] waits.
#[test]
fn flock_holder_role() {
    let Some(path) = chosen("hardware_host::reservation::tests::flock_holder_role") else {
        return;
    };
    let file = fs::File::options().append(true).create(true).open(path);
    let file = file.expect("the file opens");
    // SAFETY: `flock` takes the descriptor and the operation by value and touches no memory.
    let locked = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
    assert_eq!(locked, 0, "flock: {}", std::io::Error::last_os_error());
    held();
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

/// One child of the test executable takes `flock(LOCK_EX)` on `fis.lock`; after it ends, another
/// takes `flock(LOCK_EX)` on `e.jsonl`. The lock on `fis.lock` refuses the reservation, and the
/// lock on `e.jsonl` makes `append` return `ObserverError::Held`. Each operation succeeds once
/// its holder has ended.
#[test]
fn a_lock_another_program_holds_excludes_the_reservation_and_the_append() {
    let scratch = Scratch::new("reserve-flock");
    let lock = flock_holder(&scratch.0.join("fis.lock"));
    assert!(refused(&scratch.0));
    drop(lock);
    assert!(taken_soon(&scratch.0).is_some());

    let log = flock_holder(&scratch.0.join("e.jsonl"));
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

/// The holder blocks the reservation while the thread that started it lives. Once that thread has
/// ended, with the holder's guard still standing, the holder ends by `SIGKILL` within [`BOUND`].
#[test]
fn a_holder_ends_with_the_thread_that_started_it() {
    use std::os::unix::process::ExitStatusExt;

    let scratch = Scratch::new("reserve-thread-end");
    let directory = scratch.0.clone();
    let started = thread::spawn(move || {
        let holder = flock_holder(&directory.join("fis.lock"));
        (holder, refused(&directory))
    });
    let (mut holder, refused) = started.join().expect("the holder starts");
    assert!(refused);
    let status = crate::process::exited_within(&mut holder.0, BOUND, None);
    let status = status.expect("the status reads").expect("the holder ends");
    assert_eq!(status.signal(), Some(libc::SIGKILL));
}

/// The probe of [`a_reservation_on_a_standard_descriptor_moves_above_it`] closes the standard
/// descriptor named in `<directory>/number` and writes each step's result to `<directory>/outcome`.
/// Whether the stand-in started is [`started`] of the file the stand-in makes when it runs. The two
/// lines on a path that no program writes are that answer's other arm: true while the sleeping
/// child stands and false once it is reaped.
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
    let record = directory.join("started");
    // SAFETY: `chosen` admitted this probe, which writes its results to a file and uses no
    // standard stream until `closed` drops.
    let closed = unsafe { vacate(number) };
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
    match reservation.spawn_holding(stand_in(), crate::process::Environment::Inherited) {
        Ok(child) => {
            drop(Reaped(child));
            outcome.push("a child started".to_owned());
        }
        Err(error) => outcome.push(format!("refused: {error}")),
    }
    outcome.push(format!("started at the refusal: {}", started(&record)));
    let filler = open_inheritable_null();
    outcome.push(format!("the null device fills {filler}"));
    let status = reservation
        .spawn_holding(stand_in(), crate::process::Environment::Inherited)
        .and_then(|mut child| child.wait());
    outcome.push(format!(
        "started once filled: {}, exit {:?}",
        started(&record),
        status.ok().and_then(|status| status.code())
    ));
    let child = Reaped(
        reservation
            .spawn_holding(sleeper(), crate::process::Environment::Inherited)
            .expect("the child starts"),
    );
    let never = directory.join("never");
    outcome.push(format!(
        "started, by the child that runs alone: {}",
        started(&never)
    ));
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
        "started, once that child is reaped: {}",
        started(&never)
    ));
    outcome.push(format!(
        "taken after the child: {}",
        taken_soon(&directory).is_some()
    ));
    drop(closed);
    fs::write(directory.join("outcome"), outcome.join("\n")).expect("the outcome is written");
    finished(&directory);
}

/// A reservation whose open lands on a standard descriptor moves to a duplicate above 2, for each of
/// descriptors 0, 1 and 2. For a closed standard descriptor, `spawn_holding` reports its number
/// and starts nothing: the probe has no child and the stand-in's `started` is absent. Once
/// `/dev/null` fills the descriptor, the stand-in runs and creates `started`, and a child holds the
/// host through the reservation's descriptor.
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
             started, by the child that runs alone: true\n\
             the child holds the lock file: true, and at {number}: Some(\"/dev/null\")\n\
             refused beside the child: true\n\
             started, once that child is reaped: false\n\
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

/// The result of one `reserve_host` as a word: `held` for none, `taken` for a reservation, which
/// is dropped here, and the error's number.
fn said(reserved: std::io::Result<Option<Reservation>>) -> String {
    match reserved {
        Ok(None) => "held".to_owned(),
        Ok(Some(_)) => "taken".to_owned(),
        Err(error) => format!("error {:?}", error.raw_os_error()),
    }
}

/// The probe of [`a_held_host_reads_as_held_on_a_low_descriptor`] leaves descriptor 0 as the only
/// slot available to `reserve_host`.
#[test]
fn full_table_probe() {
    let Some(directory) = chosen("hardware_host::reservation::tests::full_table_probe") else {
        return;
    };
    // SAFETY: `chosen` admitted this probe, which writes its results to a file and uses no
    // standard stream until `closed` drops.
    let (held, closed) = unsafe { only_zero_free() };
    let first = said(reserve_host(&directory));
    let lowest = fs::File::open("/dev/null").map(|file| file.as_raw_fd());
    drop(held);
    let second = said(reserve_host(&directory));
    let outcome = format!("{first}\na plain open lands on {lowest:?}\n{second}");
    drop(closed);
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
        // SAFETY: `chosen` admitted this probe, which writes its results to a file and uses no
        // standard stream until `closed` drops.
        let closed = unsafe { (vacate(0), vacate(1)) };
        let reservation = reserve_host(&directory)
            .expect("the lock opens")
            .expect("the reservation is taken");
        let above = reservation.file.as_raw_fd() > libc::STDERR_FILENO;
        let lowest = fs::File::open(directory.join("mode")).map(|file| file.as_raw_fd());
        let outcome =
            format!("the reservation stands above 2: {above}; a plain open lands on {lowest:?}");
        drop((reservation, closed));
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
        match reservation.spawn_holding(command, crate::process::Environment::Inherited) {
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
    let outcome = start_modes(&directory, &directory.join("started"), attempt);
    fs::write(directory.join("outcome"), outcome.join("\n")).expect("the outcome is written");
    finished(&directory);
}

/// With descriptors 0 and 1 closed, `spawn_holding` reports both closed descriptors even when the
/// executable is missing, where the same call with the three descriptors open returns `ENOENT`.
/// For each of descriptors 0, 1 and 2, `spawn_holding` refuses the descriptor while it is
/// close-on-exec and starts the stand-in once the flag is clear, and a start leaves a record lock
/// held through the descriptor in place, where closing a duplicate of it frees the lock.
/// `spawn_holding` rejects an ignored `SIGCHLD` or `SA_NOCLDWAIT` before launch. With the default
/// `SIGCHLD` action, the stand-in runs and creates `started`. Each `started: false` is a probe
/// with no child and no `started` file.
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
    for number in 0..=2 {
        assert_eq!(
            run(&format!("close-on-exec {number}")),
            format!(
                "{}\nstarted: false\nstarted, exit Some(0)\nstarted: true",
                refusal(&format!("close-on-exec: {number}"))
            ),
            "descriptor {number}"
        );
        assert_eq!(
            run(&format!("record-lock {number}")),
            "before: held\nstarted, exit Some(0)\nafter: held\nafter a closed duplicate: free",
            "descriptor {number}"
        );
    }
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
        run("two-low"),
        "the reservation stands above 2: true; a plain open lands on Ok(0)"
    );
}

/// A `pre_exec` closure registered before `spawn_holding` closes the child's copy of the
/// reservation's descriptor, so the flag change in the child fails with `EBADF`.
/// `spawn_holding` returns `EBADF` before the stand-in's `exec`: the failed child is reaped inside
/// the call, and the stand-in's `started` is absent behind it. With the child's descriptor open,
/// the stand-in starts, makes `started` before the wait for it returns, and the parent retains the
/// reservation.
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
    let record = scratch.0.join("started");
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
        .spawn_holding(command, crate::process::Environment::Inherited)
        .expect_err("the flag change fails in the child");
    assert_eq!(error.raw_os_error(), Some(libc::EBADF));
    assert!(!record.exists(), "the stand-in ran");
    let status = reservation
        .spawn_holding(quiet(), crate::process::Environment::Inherited)
        .and_then(|mut child| child.wait())
        .expect("the control starts");
    assert!(status.success());
    assert!(record.exists(), "the control's stand-in ran");
    assert!(refused(&scratch.0));
}

/// A forked child that stopped itself and so keeps a copy of each descriptor its parent held at
/// the fork. The drop kills the child and reaps it. The child asked the kernel for `SIGKILL` at
/// the end of the thread that forked it, so a probe that is killed leaves no stopped child.
struct Stopped(libc::pid_t);

impl Drop for Stopped {
    fn drop(&mut self) {
        // SAFETY: `kill` and `waitpid` take the id by value, and the status is a local. The id
        // names the child, which stands stopped and unreaped until this drop.
        unsafe {
            let mut status = 0;
            libc::kill(self.0, libc::SIGKILL);
            libc::waitpid(self.0, &raw mut status, 0);
        }
    }
}

/// Forks a child and returns it where it holds the file `expected` on the descriptor that `link`,
/// a path under `/proc/self/fd`, names: the child reads that link and stops itself on a match, and
/// exits at once otherwise, which returns `None` with the child reaped. The fork is the `clone`
/// system call itself, which copies the descriptor table as it stands at that instant, wherever
/// the process's other threads are; the C library's `fork` takes the allocator's locks first,
/// which makes a copy while another thread is between two system calls less likely.
fn stopped_with(link: &std::ffi::CStr, expected: &[u8]) -> Option<Stopped> {
    let mut found = [0_u8; 4096];
    let (signal, unused) = (libc::SIGCHLD as libc::c_ulong, 0 as libc::c_ulong);
    let death = libc::SIGKILL as libc::c_ulong;
    let parent = libc::pid_t::try_from(std::process::id()).expect("a process id fits");
    // SAFETY: `clone` with no flag but the exit signal copies the process as `fork` does and
    // shares no memory. The child calls `prctl`, `getppid`, `readlink`, `getpid`, `kill` and
    // `_exit` alone, each a system call wrapper that reads no state of the C library, on a path
    // and a buffer that stood before the fork, and compares bytes without allocating. It never
    // returns from this block.
    let child = unsafe {
        let child = libc::syscall(libc::SYS_clone, signal, unused, unused, unused, unused);
        if child == 0 {
            let asked = libc::prctl(libc::PR_SET_PDEATHSIG, death, unused, unused, unused);
            if asked != 0 || libc::getppid() != parent {
                libc::_exit(1);
            }
            let read = libc::readlink(link.as_ptr(), found.as_mut_ptr().cast(), found.len());
            if usize::try_from(read).is_ok_and(|read| found[..read] == *expected) {
                libc::kill(libc::getpid(), libc::SIGSTOP);
            }
            libc::_exit(0);
        }
        child
    };
    assert!(child > 0, "clone: {}", std::io::Error::last_os_error());
    let child = libc::pid_t::try_from(child).expect("a process id fits");
    let mut status = 0;
    // SAFETY: `waitpid` writes the status into a local, and `child` is this thread's own child,
    // which stands unreaped until this call. `WUNTRACED` returns for a child that stopped.
    let waited = unsafe { libc::waitpid(child, &raw mut status, libc::WUNTRACED) };
    assert_eq!(
        waited,
        child,
        "waitpid: {}",
        std::io::Error::last_os_error()
    );
    libc::WIFSTOPPED(status).then(|| Stopped(child))
}

/// The probe of [`a_failed_move_frees_the_lock_beside_a_copy_of_its_descriptor`]. Its first lines
/// are the control: a reservation dropped while a stopped child holds a copy of its descriptor
/// stays held until that child ends, so a lock that reads free beside such a copy was unlocked.
/// Then descriptor 0 is the one free slot, and a second thread calls `reserve_host` again and
/// again: each call takes the lock on descriptor 0 and fails to move it. The probe's own thread
/// forks until one child stops with the lock file on its descriptor 0, a copy made between the
/// open and the close of one failed move.
#[test]
fn failed_move_probe() {
    use std::os::unix::ffi::OsStringExt;
    use std::sync::atomic::{AtomicBool, Ordering};

    let Some(directory) = chosen("hardware_host::reservation::tests::failed_move_probe") else {
        return;
    };
    let mut outcome = Vec::new();
    let reservation = reserve_host(&directory)
        .expect("the lock opens")
        .expect("the reservation is taken");
    let expected = fs::canonicalize(directory.join("fis.lock"))
        .expect("the lock file resolves")
        .into_os_string()
        .into_vec();
    let link = format!("/proc/self/fd/{}\0", reservation.file.as_raw_fd());
    let link = std::ffi::CStr::from_bytes_with_nul(link.as_bytes()).expect("one NUL");
    let copy = stopped_with(link, &expected).expect("the child holds the reservation's file");
    drop(reservation);
    outcome.push(format!(
        "a dropped reservation beside a copy: {}",
        said(reserve_host(&directory))
    ));
    drop(copy);
    outcome.push(format!(
        "once the copy's holder ended: {}",
        said(reserve_host(&directory))
    ));

    // SAFETY: `chosen` admitted this probe, which writes its results to a file and uses no
    // standard stream until `closed` drops.
    let (held, closed) = unsafe { only_zero_free() };
    let full = format!("error {:?}", Some(libc::EMFILE));
    let stop = AtomicBool::new(false);
    let (copy, other) = thread::scope(|scope| {
        let moves = scope.spawn(|| {
            let mut other = None;
            while other.is_none() && !stop.load(Ordering::SeqCst) {
                other = Some(said(reserve_host(&directory))).filter(|result| *result != full);
            }
            other
        });
        let end = Instant::now() + BOUND;
        let mut copy = None;
        while copy.is_none() && !moves.is_finished() && Instant::now() < end {
            copy = stopped_with(c"/proc/self/fd/0", &expected);
        }
        stop.store(true, Ordering::SeqCst);
        (copy, moves.join().expect("the moves end"))
    });
    outcome.push(format!("a failed move that gave no EMFILE: {other:?}"));
    outcome.push(format!(
        "a copy of a failed move's descriptor: {}",
        copy.is_some()
    ));
    outcome.push(format!(
        "a failed move beside the copy: {}",
        said(reserve_host(&directory))
    ));
    drop(held);
    outcome.push(format!(
        "with room for the move, beside the copy: {}",
        said(reserve_host(&directory))
    ));
    drop((copy, closed));
    fs::write(directory.join("outcome"), outcome.join("\n")).expect("the outcome is written");
    finished(&directory);
}

/// `reserve_host` that takes the lock on a standard descriptor and fails to duplicate it above 2
/// unlocks before it closes: the lock reads free while a stopped child still holds a copy of that
/// descriptor, where the control's lock, dropped with no unlock, stays held beside its copy. The
/// unlock behind a failed close of the low descriptor has no case: the close of a regular file
/// that `reserve_host` just duplicated gives no error to plant.
#[test]
fn a_failed_move_frees_the_lock_beside_a_copy_of_its_descriptor() {
    let scratch = Scratch::new("reserve-failed-move");
    alone(
        "hardware_host::reservation::tests::failed_move_probe",
        &scratch.0,
        Some("ulimit -n 64"),
    );
    let outcome = fs::read_to_string(scratch.0.join("outcome")).expect("the probe ran");
    assert_eq!(
        outcome,
        format!(
            "a dropped reservation beside a copy: held\n\
             once the copy's holder ended: taken\n\
             a failed move that gave no EMFILE: None\n\
             a copy of a failed move's descriptor: true\n\
             a failed move beside the copy: error Some({})\n\
             with room for the move, beside the copy: taken",
            libc::EMFILE
        )
    );
}

/// The open of the lock file, which keeps `O_NOFOLLOW`, its mode and the open's own error, holds
/// the rule of an open that does not wait. A FIFO at the lock's name, which an open for reading
/// and writing takes with no other end, is refused by what its descriptor is.
#[test]
fn the_lock_s_open_waits_for_no_end_and_gives_a_regular_file_alone() {
    crate::hardware_host::within::waits_for_no_end("the open of the lock file", |path| {
        super::lock_file(path).is_ok()
    });
}

/// A FIFO at the lock's name reserves no host: the reservation fails with the words of an entry
/// that is no regular file, where an open that asks no descriptor takes the lock on the FIFO.
#[test]
fn a_fifo_at_the_lock_s_name_fails_the_reservation() {
    let scratch = Scratch::new("reserve-fifo");
    crate::hardware_host::within::fifo(&scratch.0.join("fis.lock"));
    let directory = scratch.0.clone();
    let reserved = within(
        "the reservation beside a FIFO at the lock's name",
        move || {
            reserve_host(&directory)
                .map(drop)
                .map_err(|error| error.to_string())
        },
    );
    assert_eq!(
        reserved,
        Err("the entry is no regular file".to_owned()),
        "a FIFO at the lock's name"
    );
}

/// A lease that another open file description holds on the lock file fails the reservation at
/// once with the open's error, `EWOULDBLOCK`. An open that waits for the lease's holder takes
/// the lock once the holder has let the lease go, and the case reads `taken` there.
#[cfg(target_os = "linux")]
#[test]
fn a_lease_on_the_lock_file_fails_the_reservation_at_once_with_the_open_s_error() {
    use crate::red_green::evidence::tests::Lease;

    let scratch = Scratch::new("reserve-lease");
    let lock = scratch.0.join("fis.lock");
    fs::write(&lock, "").expect("the lock file is made");
    let Some(lease) = Lease::take(&lock) else {
        eprintln!("the filesystem refuses a write lease, so the property is not exercised");
        return;
    };
    let directory = scratch.0.clone();
    let reserved = within("the reservation under a lease", move || {
        said(reserve_host(&directory))
    });
    assert_eq!(
        reserved,
        format!("error {:?}", Some(libc::EWOULDBLOCK)),
        "the reservation under a lease"
    );
    assert!(lease.broken(), "the open reached the leased lock file");
}
