use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};

use super::check::{capture_failed, settled_after};
use super::{
    Accel, Args, Ended, Outcome, Run, RunFault, Stop, check, guest_argv, remove_tree, sha256,
};
use crate::fixtures::tests::script;
use crate::json::{self, Integer, Value};
use crate::paths::tests::Scratch;
use crate::process::tests::{Held, pin_of};
use crate::process::{self, SIGCHLD_IGNORED};
use crate::process_support::Pinned;
use crate::python;
use crate::restart::{Start, started_again};
use crate::text::Text;

pub(super) const VERSION: &str = "[ \"$#\" = 1 ] && [ \"$1\" = --version ] || exit 64\necho 'QEMU emulator version 9.2.0 (stand-in)'\n";

/// `dir` holds `qemu`, `bzImage` and `initrd.img`; the bounds are the command line's defaults.
pub(super) fn args_in(dir: &Path) -> Args {
    let bound = |value: u64| Integer::from(value);
    Args {
        qemu: dir.join("qemu"),
        kernel: dir.join("bzImage"),
        initrd: dir.join("initrd.img"),
        artifacts: dir.join("artifacts"),
        accel: Accel::Tcg,
        memory_mib: bound(2048),
        cpus: bound(2),
        backing_mib: bound(16),
        handshake_seconds: bound(120),
        deadline_seconds: bound(600),
    }
}

pub(super) fn inputs_in(dir: &Path, body: &str) {
    fs::write(dir.join("bzImage"), b"bzImage").expect("the kernel is written");
    fs::write(dir.join("initrd.img"), b"initrd.img").expect("the initrd is written");
    script(&dir.join("qemu"), &format!("#!/bin/sh\n{body}"));
}

/// A default run is the control arm: the stand-in starts and leaves its marker. Under
/// [`the_sigchld_case_refuses_where_its_runner_ignores_sigchld`] the same case runs with SIGCHLD
/// ignored, and `check` stops with reason `SIGCHLD_IGNORED` before the stand-in starts. In both arms a
/// `--qemu` the caller may not execute draws its own refusal ahead of the SIGCHLD refusal. The
/// stand-in derives the marker path from `$0`, so the apostrophe of the scratch name stays in shell
/// data.
#[test]
fn an_ignored_sigchld_is_refused_before_the_version_starts() {
    let expected = started_again(SIGCHLD_ROLE).is_some();
    let ignored = process::refuse_ignored_sigchld().is_err();
    assert_eq!(ignored, expected);
    let scratch = Scratch::new("guest-sig'chld");
    let marker = scratch.0.join("started");
    let body = format!("/usr/bin/touch \"${{0%/*}}/started\"\n{VERSION}");
    // The writer child that `script` starts cannot be reaped while SIGCHLD is ignored, so the
    // ignored arm writes the same files with the same modes from this process.
    if ignored {
        fs::write(scratch.0.join("bzImage"), b"bzImage").expect("the kernel is written");
        fs::write(scratch.0.join("initrd.img"), b"initrd.img").expect("the initrd is written");
        fs::write(scratch.0.join("qemu"), format!("#!/bin/sh\n{body}")).expect("qemu");
        fs::set_permissions(scratch.0.join("qemu"), fs::Permissions::from_mode(0o755))
            .expect("chmod");
    } else {
        inputs_in(&scratch.0, &body);
    }
    let args = args_in(&scratch.0);
    let not_executable = scratch.0.join("not-executable");
    fs::write(&not_executable, format!("#!/bin/sh\n{body}")).expect("the file is written");
    fs::set_permissions(&not_executable, fs::Permissions::from_mode(0o644)).expect("chmod");
    let Err(Ended::Stopped(stop)) = check(&Args {
        qemu: not_executable.clone(),
        ..args_in(&scratch.0)
    }) else {
        panic!("a qemu the caller may not execute is refused");
    };
    let sentence = format!(
        "--qemu {} is not an executable file",
        not_executable.display()
    );
    assert_eq!(stop, Stop::rejected(sentence.as_str()));
    match check(&args) {
        Err(Ended::Stopped(stop)) if ignored => {
            assert_eq!(stop, Stop::rejected(SIGCHLD_IGNORED));
        }
        Ok(checked) if !ignored => {
            assert_eq!(checked.version(), "QEMU emulator version 9.2.0 (stand-in)");
        }
        other => panic!("ignored {ignored}: {other:?}"),
    }
    assert_eq!(marker.exists(), !ignored);
    let missing = Args {
        kernel: scratch.0.join("missing"),
        ..args
    };
    let Err(Ended::Stopped(stop)) = check(&missing) else {
        panic!("a missing kernel is refused");
    };
    let sentence = format!(
        "--kernel {} is not a readable file",
        missing.kernel.display()
    );
    assert_eq!(stop.reason().to_str(), Some(sentence.as_str()));
}

const SIGCHLD_ROLE: &str = "GUEST_SIGCHLD_STARTED";

/// `restarted` runs `case` of `module` alone under `/usr/bin/env` with `options` and the start
/// variable `role`, and fails where the case did not claim its start.
pub(super) fn restarted(module: &str, case: &str, role: &str, options: &[&str]) {
    let start = Start::new(role);
    let named = format!("{role}={}", start.place().display());
    let mut words = options.to_vec();
    words.push(named.as_str());
    crate::restart::passes_under(module, case, &words);
    assert!(start.taken(), "the role claimed its start");
}

#[test]
fn the_sigchld_case_refuses_where_its_runner_ignores_sigchld() {
    restarted(
        module_path!(),
        "an_ignored_sigchld_is_refused_before_the_version_starts",
        SIGCHLD_ROLE,
        &["--ignore-signal=CHLD"],
    );
}

#[test]
fn check_refuses_by_the_earlier_of_two_failing_conditions() {
    let scratch = Scratch::new("guest-order");
    inputs_in(&scratch.0, VERSION);
    let missing = scratch.0.join("missing");
    let named = |flag: &str, tail: &str| format!("{flag} {} {tail}", missing.display());
    let pairs = [
        (
            Args {
                handshake_seconds: Integer::from(700u64),
                kernel: missing.clone(),
                ..args_in(&scratch.0)
            },
            "the handshake deadline exceeds the run deadline".to_owned(),
        ),
        (
            Args {
                kernel: missing.clone(),
                initrd: missing.clone(),
                ..args_in(&scratch.0)
            },
            named("--kernel", "is not a readable file"),
        ),
        (
            Args {
                initrd: missing.clone(),
                qemu: missing.clone(),
                ..args_in(&scratch.0)
            },
            named("--initrd", "is not a readable file"),
        ),
        (
            Args {
                qemu: missing.clone(),
                accel: Accel::Kvm,
                ..args_in(&scratch.0)
            },
            named("--qemu", "is not an executable file"),
        ),
    ];
    for (args, sentence) in pairs {
        let Err(Ended::Stopped(stop)) = check(&args) else {
            panic!("{sentence}: the arrangement is refused");
        };
        assert_eq!(stop, Stop::rejected(sentence.as_str()));
    }
}

#[test]
fn the_version_s_streams_are_judged_standard_output_first_and_whole() {
    let scratch = Scratch::new("guest-streams");
    inputs_in(&scratch.0, VERSION);
    for (body, stream) in [
        ("printf '\\377'\nprintf '\\377' >&2\n", "standard output"),
        (
            "echo 'QEMU 1'\nprintf '\\377' >&2\nexit 1\n",
            "standard error",
        ),
        ("printf 'QEMU 1\\n\\377'\n", "standard output"),
    ] {
        let guard = "[ \"$#\" = 1 ] && [ \"$1\" = --version ] || exit 64\n";
        script(
            &scratch.0.join("qemu"),
            &format!("#!/bin/sh\n{guard}{body}"),
        );
        match check(&args_in(&scratch.0)) {
            Err(Ended::Fault(fault)) => {
                assert!(
                    matches!(fault, RunFault::VersionText(got) if got == stream),
                    "{body}"
                );
                assert_eq!(fault.to_string(), RunFault::VersionText(stream).to_string());
            }
            other => panic!("{body}: {other:?}"),
        }
    }
}

pub(super) fn alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

fn sleeper() -> Held {
    Held::new(sleeping())
}

/// [`sleeping`] panics with this message when the process's SIGCHLD action makes the kernel reap
/// its children or when [`sleeping`] cannot read the action.
const UNWAITABLE: &str = "a sleeper starts only where its end stays for the case's wait";

/// `sleeping` checks the SIGCHLD action once before spawning. Under an ignored SIGCHLD or
/// `SA_NOCLDWAIT` the kernel reaps a child as it ends, and its id can then name another process
/// while a test case still holds the original child's PID.
///
/// # Panics
///
/// `sleeping` panics with [`UNWAITABLE`] if the SIGCHLD check returns an error. It also panics if
/// the spawn fails.
fn sleeping() -> Child {
    assert!(process::refuse_ignored_sigchld().is_ok(), "{UNWAITABLE}");
    Command::new("/usr/bin/sleep")
        .arg("30")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the child starts")
}

/// Whether this process has a child, running or ended and unreaped. The `waitid` returns at once
/// and leaves an ended child's status for its waiter; `ECHILD` alone reads as no child.
///
/// # Panics
///
/// `waitid` fails other than with `ECHILD` or `EINTR`.
fn has_a_child() -> bool {
    let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    loop {
        // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` fills through a pointer to
        // a local that outlives the call.
        let waited = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            libc::waitid(libc::P_ALL, 0, &raw mut info, options)
        };
        if waited == 0 {
            return true;
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::ECHILD) => return false,
            Some(libc::EINTR) => {}
            _ => panic!("waitid: {error}"),
        }
    }
}

const UNWAITABLE_ROLE: &str = "GUEST_SLEEPER_UNWAITABLE_STARTED";

/// In its role the test executable ignores SIGCHLD and runs this case alone. `sleeping` panics with
/// [`UNWAITABLE`]. The child check verifies that `sleeping` panicked before spawning. The cases
/// that hold a sleeper are the control: under the default action `sleeping` returns a running
/// child.
#[test]
fn a_sleeper_is_refused_ahead_of_its_spawn_in_its_role() {
    if started_again(UNWAITABLE_ROLE).is_none() {
        return;
    }
    assert_eq!(
        process::refuse_ignored_sigchld(),
        Err(SIGCHLD_IGNORED.to_owned())
    );
    let refused = match std::panic::catch_unwind(sleeping) {
        Ok(mut child) => {
            let _ = child.kill();
            panic!("a sleeper started under an ignored SIGCHLD");
        }
        Err(refused) => refused,
    };
    let said = refused
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| refused.downcast_ref::<&str>().copied());
    assert_eq!(said, Some(UNWAITABLE));
    assert!(!has_a_child(), "the refusal stands ahead of the spawn");
}

#[test]
fn a_sleeper_is_refused_ahead_of_its_spawn_where_sigchld_is_ignored() {
    restarted(
        module_path!(),
        "a_sleeper_is_refused_ahead_of_its_spawn_in_its_role",
        UNWAITABLE_ROLE,
        &["--ignore-signal=CHLD"],
    );
}

/// The pin of a child whose handle a function under test consumes. `Ends::drop` calls [`Ends::end`]
/// and drops its result, since a drop can run while a failed case unwinds.
struct Ends(Pinned);

impl Ends {
    /// `end` uses the same pin to send SIGKILL and to wait for the child. If the child has already
    /// been reaped, `signal` returns `Ok(false)` and `end` returns `Ok(true)` at once. After an
    /// accepted send, `end` waits for the child's end. After a refused send, the wait returns at
    /// once: it collects a child that has ended and leaves a running child alone. `end` retries
    /// `waitid` on `EINTR` and treats `ECHILD` as the result of a prior reap. `end` returns
    /// `Ok(true)` if `signal(0)` reports `Ok(false)`, and `Ok(false)` if it reports `Ok(true)`.
    ///
    /// # Errors
    ///
    /// `end` returns an error if the pidfd conversion fails, `waitid` fails with an error other
    /// than `EINTR` or `ECHILD`, or `signal(0)` fails.
    fn end(&self) -> io::Result<bool> {
        use std::os::fd::{AsFd, AsRawFd};
        let wait = match self.0.signal(libc::SIGKILL) {
            Ok(false) => return Ok(true),
            Ok(true) => 0,
            Err(_) => libc::WNOHANG,
        };
        let pin = libc::id_t::try_from(self.0.as_fd().as_raw_fd()).map_err(io::Error::other)?;
        loop {
            // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` fills through a pointer to
            // a local that outlives the call. `pin` is the pidfd that `self.0` owns and keeps open
            // across the call, so the wait names the child the pin was opened on.
            let waited = unsafe {
                let mut info: libc::siginfo_t = std::mem::zeroed();
                libc::waitid(libc::P_PIDFD, pin, &raw mut info, libc::WEXITED | wait)
            };
            if waited == 0 {
                break;
            }
            let error = io::Error::last_os_error();
            match error.raw_os_error() {
                Some(libc::EINTR) => {}
                Some(libc::ECHILD) => break,
                _ => return Err(error),
            }
        }
        self.0.signal(0).map(|took| !took)
    }
}

impl Drop for Ends {
    fn drop(&mut self) {
        let _ = self.end();
    }
}

fn pinned_sleeper() -> (Child, Ends) {
    let mut child = sleeping();
    let pin = Ends(pin_of(&mut child));
    (child, pin)
}

/// A second pin of each sleeper reads what `Ends::drop` does: it reaps a running sleeper, and a
/// sleeper that took SIGKILL, has ended and is held unreaped. Each row first reads its sleeper as
/// unreaped through the second pin, so the test can attribute the reap to `Ends::drop`.
#[test]
fn the_guard_of_a_consumed_handle_reaps_a_running_and_an_ended_child() {
    for ended in [false, true] {
        let (mut child, guard) = pinned_sleeper();
        let seen = pin_of(&mut child);
        if ended {
            let sent = seen.signal(libc::SIGKILL);
            assert!(
                matches!(sent, Ok(true)),
                "the sleeper takes SIGKILL: {sent:?}"
            );
            let limit = std::time::Instant::now() + std::time::Duration::from_secs(15);
            while !seen.ended() && std::time::Instant::now() < limit {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
        assert_eq!(seen.ended(), ended, "ended {ended}");
        assert!(!seen.reaped(), "ended {ended}: the sleeper is unreaped");
        drop(guard);
        assert!(seen.reaped(), "ended {ended}: the drop reaps the sleeper");
    }
}

/// `ended` kills and reaps a running child and returns in less than 15 seconds, which separates
/// its kill from the end of the sleeper's own 30-second run. An exited child retains its `/proc`
/// entry until reaped, so `!pin.0.ended()` establishes that the sleeper runs before `ended` takes
/// its handle. The [`alive`] read of the unreaped sleeper is the positive control of
/// `every_recorded_check_gives_the_recorded_refusal_or_version_and_words`, which asserts its
/// negation. `pin.0.reaped()` holds only after a wait has taken the child's status.
#[test]
fn ended_kills_and_reaps_the_child_a_failed_capture_left() {
    let (child, pin) = pinned_sleeper();
    let running = alive(child.id()) && !pin.0.ended();
    let began = std::time::Instant::now();
    let said = super::check::ended(child, &"a poll failed");
    let took = began.elapsed();
    assert!(running);
    assert_eq!(said, "its capture failed: a poll failed");
    assert!(pin.0.reaped(), "ended reaps the child");
    assert!(
        took < std::time::Duration::from_secs(15),
        "ended waited {took:?}"
    );
}

/// The running sleeper stands for a process that took the id of a child another waiter reaped.
/// `capture_failed` reports `ECHILD`, and `settled_after` returns the poll's `ECHILD`; both leave
/// the sleeper running, as its pin confirms.
#[test]
fn a_lost_child_s_id_gets_no_poll_and_no_signal() {
    let (child, pin) = pinned_sleeper();
    let id = child.id();
    let lost = io::Error::from_raw_os_error(libc::ECHILD);
    let said = capture_failed(child, &io::Error::from_raw_os_error(libc::ECHILD));
    assert_eq!(said, format!("its capture failed: {lost}"));
    let polled = Err(io::Error::from_raw_os_error(libc::ECHILD));
    let ended = settled_after(polled, id, || panic!("a failed poll ends nothing"));
    assert_eq!(
        ended.map_err(|error| error.raw_os_error()),
        Err(Some(libc::ECHILD))
    );
    assert!(!pin.0.ended(), "the child still runs");
    let reaped = pin.end();
    assert!(
        matches!(reaped, Ok(true)),
        "the sleeper is reaped: {reaped:?}"
    );
}

/// A stop report leaves its child unreaped, so `settled_after` sends SIGKILL by the id and reaps
/// it; the control arm, an exit report, leaves the same running child as it is. The case reads the
/// run and the reap through its own pin of the child.
#[test]
fn a_stopped_status_has_its_child_killed_and_reaped_by_its_id() {
    let mut held = sleeper();
    let pin = pin_of(&mut held);
    let id = held.id();
    let exited = ExitStatus::from_raw(0);
    settled_after(Ok(Some(exited)), id, || panic!("an exit ends nothing")).expect("settled");
    assert!(!pin.ended(), "the control arm leaves the child running");
    let stopped = ExitStatus::from_raw(libc::SIGSTOP << 8 | 0x7f);
    assert_eq!(stopped.stopped_signal(), Some(libc::SIGSTOP));
    settled_after(Ok(Some(stopped)), id, || {
        panic!("a stop is ended by its id")
    })
    .expect("ended");
    assert!(pin.reaped(), "the child is reaped");
}

const ZERO_ROLE: &str = "GUEST_ZERO_ID_STARTED";

/// The test executable leads its own process group in this role, so `kill(0, SIGKILL)` would signal
/// the whole group and fail the run. A stop report with the id 0 draws `InvalidInput`; the control
/// arm, a stop report with a running sleeper's id, has that sleeper killed and reaped, which the
/// case reads through its own pin of the sleeper.
#[test]
fn an_id_of_zero_draws_no_signal_in_its_role() {
    if started_again(ZERO_ROLE).is_none() {
        return;
    }
    let stopped = || ExitStatus::from_raw(libc::SIGSTOP << 8 | 0x7f);
    let zero = settled_after(Ok(Some(stopped())), 0, || {
        panic!("a stop is ended by its id")
    });
    assert_eq!(
        zero.map_err(|error| error.kind()),
        Err(io::ErrorKind::InvalidInput)
    );
    let mut held = sleeper();
    let pin = pin_of(&mut held);
    let id = held.id();
    let running = !pin.ended();
    settled_after(Ok(Some(stopped())), id, || {
        panic!("a stop is ended by its id")
    })
    .expect("ended");
    assert!(running, "the control arm's child runs ahead of the report");
    assert!(pin.reaped(), "the control arm's child is reaped");
}

#[test]
fn an_id_of_zero_draws_no_signal() {
    restarted(
        module_path!(),
        "an_id_of_zero_draws_no_signal_in_its_role",
        ZERO_ROLE,
        &[],
    );
}

/// A regular file the caller may execute whose interpreter does not exist passes the path checks and
/// fails at the version's start.
#[test]
fn a_version_that_cannot_start_is_refused_with_the_start_s_error() {
    let scratch = Scratch::new("guest-no-start");
    inputs_in(&scratch.0, VERSION);
    script(&scratch.0.join("qemu"), "#!/nowhere/interpreter\n");
    let Err(Ended::Stopped(stop)) = check(&args_in(&scratch.0)) else {
        panic!("a version that cannot start is refused");
    };
    let prefix = format!(
        "--qemu {} --version failed: it did not start: ",
        scratch.0.join("qemu").display()
    );
    let reason = stop.reason().to_str().expect("a UTF-8 reason").to_owned();
    assert_eq!(stop.outcome(), Outcome::Rejected);
    assert!(
        reason.starts_with(&prefix) && reason.len() > prefix.len(),
        "{reason}"
    );
}

/// The path byte `0xff` reaches the reason as U+DCFF, and the JSON encoder writes that surrogate as
/// one `\udcff` escape.
#[test]
fn a_path_that_is_no_utf8_keeps_its_byte_in_the_reason() {
    let scratch = Scratch::new("guest-bytes");
    inputs_in(&scratch.0, VERSION);
    let kernel = scratch.0.join(OsStr::from_bytes(b"missing\xff"));
    let Err(Ended::Stopped(stop)) = check(&Args {
        kernel: kernel.clone(),
        ..args_in(&scratch.0)
    }) else {
        panic!("a missing kernel is refused");
    };
    let mut sentence = b"--kernel ".to_vec();
    sentence.extend_from_slice(kernel.as_os_str().as_bytes());
    sentence.extend_from_slice(b" is not a readable file");
    assert_eq!(*stop.reason(), Text::from_os(OsStr::from_bytes(&sentence)));
    let line = json::line(&Value::String(stop.reason().clone()));
    assert_eq!(line.matches("\\udcff").count(), 1, "{line}");
    assert!(!line.contains("\\\\"), "{line}");
}

#[test]
fn access_answers_false_for_a_path_that_holds_a_nul_byte() {
    assert!(super::check::access(Path::new("/"), libc::F_OK));
    let named = Path::new(OsStr::from_bytes(b"/\0"));
    assert!(!super::check::access(named, libc::F_OK));
}

#[test]
fn a_comma_in_the_backing_path_stands_unescaped_in_the_drive_word() {
    let args = args_in(Path::new("/scratch"));
    let argv = guest_argv(&args, Path::new("/tmp/a,b/volume.raw"));
    assert_eq!(argv[25].to_str(), Some("-drive"));
    assert_eq!(
        argv[26].to_str(),
        Some("file=/tmp/a,b/volume.raw,if=none,id=volume,format=raw")
    );
}

pub(super) const BARE_ROLE: &str = "GUEST_BARE_STARTED";

/// Started with its working directory holding one `qemu-bare` and `PATH` naming another, the case
/// finds the version of the program on `PATH` and the digest and path of the one in the working
/// directory. [`a_bare_qemu_name_is_checked_here_and_started_from_path`] starts it so.
#[test]
fn a_bare_qemu_name_reads_the_version_from_path_and_the_digest_here() {
    if started_again(BARE_ROLE).is_none() {
        return;
    }
    let here = std::env::current_dir().expect("the working directory");
    let args = super::Args {
        qemu: "qemu-bare".into(),
        ..args_in(&here)
    };
    let mut run = Run::new(args);
    let environment = super::Environment {
        run_id: Some("7".into()),
        run_attempt: None,
        tmpdir: Some("./tmp".into()),
        pid: 4242,
        wall: || 0,
    };
    let handed = std::cell::RefCell::new(Vec::new());
    let ended = run.guest(
        &environment,
        |_, argv| {
            *handed.borrow_mut() = argv.to_vec();
            Ok(Outcome::Failed)
        },
        remove_tree,
    );
    assert!(matches!(ended, Ok(Outcome::Failed)), "{ended:?}");
    let record = run.record();
    let (backing, _) = record.backing.clone().expect("the backing is named");
    let backing = Path::new(backing.to_str().expect("UTF-8"));
    let parent = backing.parent().and_then(Path::parent);
    assert_eq!(parent, Some(here.join("tmp").as_path()));
    let drive = format!("file={},if=none,id=volume,format=raw", backing.display());
    assert_eq!(handed.borrow()[26].to_str(), Some(drive.as_str()));
    assert_eq!(record.qemu_version.as_deref(), Some("QEMU from PATH"));
    let qemu = &record.inputs.as_ref().expect("the inputs are recorded")[0];
    let local = fs::read(here.join("qemu-bare")).expect("the local stand-in reads");
    assert_eq!(qemu.sha256, python::hexdigest(&local));
    let path = here.join("qemu-bare");
    assert_eq!(qemu.path.to_str(), path.to_str());
}

#[test]
fn a_bare_qemu_name_is_checked_here_and_started_from_path() {
    let scratch = Scratch::new("guest-bare");
    let here = scratch.0.join("here");
    let bin = scratch.0.join("bin");
    for dir in [&here, &bin, &here.join("tmp")] {
        fs::create_dir(dir).expect("a directory is made");
    }
    fs::set_permissions(here.join("tmp"), fs::Permissions::from_mode(0o700)).expect("chmod");
    inputs_in(&here, VERSION);
    let guard = "[ \"$#\" = 1 ] && [ \"$1\" = --version ] || exit 64\n";
    script(
        &here.join("qemu-bare"),
        &format!("#!/bin/sh\n{guard}echo 'QEMU from the working directory'\n"),
    );
    script(
        &bin.join("qemu-bare"),
        &format!("#!/bin/sh\n{guard}echo 'QEMU from PATH'\n"),
    );
    let chdir = format!("--chdir={}", here.display());
    let path = format!("PATH={}:/usr/bin:/bin", bin.display());
    restarted(
        module_path!(),
        "a_bare_qemu_name_reads_the_version_from_path_and_the_digest_here",
        BARE_ROLE,
        &[chdir.as_str(), path.as_str()],
    );
    assert!(here.join("artifacts/7-1-guest").is_dir());
}

#[test]
fn sha256_reads_every_block_of_its_reader() {
    let bytes: Vec<u8> = (0..(1 << 20) + 3).map(|at: u32| (at % 251) as u8).collect();
    let digest = python::hexdigest;
    assert_eq!(sha256(bytes.as_slice()).expect("read"), digest(&bytes));
    assert_eq!(
        sha256(&b""[..]).expect("read"),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
}

pub(super) const STOPPED_ROLE: &str = "GUEST_STOPPED_VERSION_STARTED";
pub(super) const TRACE_CASE_ROLE: &str = "GUEST_TRACE_CASE_STARTED";
const STOPPED_OPEN: &str = "GUEST_STOPPED_VERSION_OPEN";

/// In its role the test executable makes its parent the tracer of its thread and replaces itself
/// with `/usr/bin/sleep`, whose `execve` stops it with SIGTRAP. Both outputs of the sleep are
/// `/dev/null` unless the file `STOPPED_OPEN` names exists; then the sleep keeps the outputs the
/// role inherited.
#[test]
fn role_of_a_stopped_version() {
    if started_again(STOPPED_ROLE).is_none() {
        return;
    }
    let open = PathBuf::from(std::env::var_os(STOPPED_OPEN).expect("the role is given its file"));
    let null = || {
        fs::OpenOptions::new()
            .write(true)
            .open("/dev/null")
            .expect("/dev/null opens")
    };
    let mut sleep = Command::new("/usr/bin/sleep");
    sleep.arg("30");
    if !open.exists() {
        sleep.stdout(null()).stderr(null());
    }
    crate::restart::trace_me();
    panic!("the role is replaced: {}", sleep.exec());
}

/// The version's child stops for its tracer, the process that runs `check`, at its `execve`. With
/// its outputs on `/dev/null`, `check` reads the stop as exit -5; with the capture's pipes kept
/// open, `check` reports `it ran past 10 seconds`. In both cases `check` kills and reaps the child.
/// The role runs this case alone, so the version's child is the only child its process starts in a
/// row: [`has_a_child`] reads no child before `check` and none once `check` returns. A sleeper the
/// case holds first is the control, where the same read finds a child. The stand-in reads the
/// `STOPPED_ROLE` value from the sibling file `start` and the test executable's path from `exe`.
#[test]
fn a_version_child_stopped_by_its_trace_is_killed_and_reaped_in_its_role() {
    if started_again(TRACE_CASE_ROLE).is_none() {
        return;
    }
    let held = sleeper();
    assert!(has_a_child(), "a held sleeper reads as a child");
    drop(held);
    let exe = std::env::current_exe().expect("the test executable");
    let (_, module) = module_path!()
        .split_once("::")
        .expect("a module of the crate");
    for (open, tail) in [(false, "it exited -5"), (true, "it ran past 10 seconds")] {
        let scratch = Scratch::new("guest-stopped");
        let start = Start::new(STOPPED_ROLE);
        fs::write(
            scratch.0.join("start"),
            start.place().as_os_str().as_bytes(),
        )
        .expect("the start is written");
        fs::write(scratch.0.join("exe"), exe.as_os_str().as_bytes()).expect("the exe is written");
        if open {
            fs::write(scratch.0.join("open"), "").expect("the mode is written");
        }
        let redirect = if open { "" } else { " >/dev/null 2>&1" };
        let body = format!(
            "[ \"$#\" = 1 ] && [ \"$1\" = --version ] || exit 64\nd=\"${{0%/*}}\"\n\
             exec /usr/bin/env LLVM_PROFILE_FILE=/dev/null \
             \"{STOPPED_ROLE}=$(/usr/bin/cat \"$d/start\")\" \"{STOPPED_OPEN}=$d/open\" \
             \"$(/usr/bin/cat \"$d/exe\")\" --exact {module}::role_of_a_stopped_version \
             --test-threads=1{redirect}\n"
        );
        inputs_in(&scratch.0, &body);
        assert!(!has_a_child(), "open {open}: the setup left no child");
        let checked = check(&args_in(&scratch.0));
        assert!(start.taken(), "open {open}: the role claimed its start");
        let Err(Ended::Stopped(stop)) = checked else {
            panic!("open {open}: a stopped version is refused: {checked:?}");
        };
        let reason = stop.reason().to_str().expect("a UTF-8 reason").to_owned();
        assert!(
            reason.ends_with(&format!(" --version failed: {tail}")),
            "{reason}"
        );
        assert!(!has_a_child(), "open {open}: the child is reaped");
    }
}

pub(super) const ENOEXEC_ROLE: &str = "GUEST_ENOEXEC_STARTED";

#[test]
fn a_bare_qemu_name_stops_at_a_path_candidate_the_kernel_refuses() {
    if started_again(ENOEXEC_ROLE).is_none() {
        return;
    }
    let here = std::env::current_dir().expect("the working directory");
    let checked = check(&Args {
        qemu: "qemu-bare".into(),
        ..args_in(&here)
    });
    let Err(Ended::Stopped(stop)) = checked else {
        panic!("the start is refused: {checked:?}");
    };
    let reason = stop.reason().to_str().expect("a UTF-8 reason").to_owned();
    let prefix = "--qemu qemu-bare --version failed: it did not start: ";
    assert!(reason.starts_with(prefix), "{reason}");
}

#[test]
fn a_bare_qemu_name_is_refused_at_a_first_candidate_with_no_interpreter_line() {
    let scratch = Scratch::new("guest-enoexec");
    let here = scratch.0.join("here");
    let first = scratch.0.join("first");
    let bin = scratch.0.join("bin");
    for dir in [&here, &first, &bin] {
        fs::create_dir(dir).expect("a directory is made");
    }
    inputs_in(&here, VERSION);
    script(&here.join("qemu-bare"), &format!("#!/bin/sh\n{VERSION}"));
    script(&first.join("qemu-bare"), "echo 'no interpreter line'\n");
    script(&bin.join("qemu-bare"), &format!("#!/bin/sh\n{VERSION}"));
    let chdir = format!("--chdir={}", here.display());
    let path = format!("PATH={}:{}:/usr/bin:/bin", first.display(), bin.display());
    restarted(
        module_path!(),
        "a_bare_qemu_name_stops_at_a_path_candidate_the_kernel_refuses",
        ENOEXEC_ROLE,
        &[chdir.as_str(), path.as_str()],
    );
}

#[test]
fn a_version_child_stopped_by_its_trace_is_killed_and_reaped() {
    restarted(
        module_path!(),
        "a_version_child_stopped_by_its_trace_is_killed_and_reaped_in_its_role",
        TRACE_CASE_ROLE,
        &[],
    );
}
