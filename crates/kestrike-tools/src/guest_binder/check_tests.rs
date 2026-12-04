//! Beyond the recorded rows, these cases verify that [`check`] rejects an ignored SIGCHLD before the
//! version probe starts and that [`sha256`] reads from the descriptor `check` opened.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};

use super::{Accel, Args, Ended, Outcome, Run, Stop, check, guest_argv, remove_tree, sha256};
use crate::fixtures::tests::script;
use crate::json::{self, Integer, Value};
use crate::paths::tests::Scratch;
use crate::process::{self, SIGCHLD_IGNORED};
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
            assert_eq!(stop.outcome(), Outcome::Rejected);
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

#[test]
fn the_sigchld_case_refuses_where_its_runner_ignores_sigchld() {
    let start = Start::new(SIGCHLD_ROLE);
    let named = format!("{SIGCHLD_ROLE}={}", start.place().display());
    crate::restart::passes_under(
        module_path!(),
        "an_ignored_sigchld_is_refused_before_the_version_starts",
        &["--ignore-signal=CHLD", named.as_str()],
    );
    assert!(start.taken(), "the role claimed its start");
}

/// Files renamed over the kernel's and the initrd's paths after `check` leave both digests of
/// [`Run::inputs`] as they were, while a fresh open of each path reads the new bytes.
#[test]
fn the_kernel_and_the_initrd_are_hashed_through_the_files_check_opened() {
    let scratch = Scratch::new("guest-digest");
    inputs_in(&scratch.0, VERSION);
    let args = args_in(&scratch.0);
    let checked = check(&args).expect("the inputs pass");
    for (path, bytes) in [
        (&args.kernel, "another kernel"),
        (&args.initrd, "another initrd"),
    ] {
        fs::write(scratch.0.join("other"), bytes).expect("the other file is written");
        fs::rename(scratch.0.join("other"), path).expect("the input is replaced");
        let fresh = fs::File::open(path).expect("the path opens");
        assert_eq!(
            sha256(fresh).expect("read"),
            python::hexdigest(bytes.as_bytes())
        );
    }
    let run = Run::new(args);
    let inputs = run
        .inputs(checked.kernel, checked.initrd)
        .expect("the inputs hash");
    let digests: Vec<(&str, &str)> = inputs
        .iter()
        .map(|input| (input.name, input.sha256.as_str()))
        .collect();
    let (kernel, initrd) = (
        python::hexdigest(b"bzImage"),
        python::hexdigest(b"initrd.img"),
    );
    assert_eq!(
        digests[1..],
        [("kernel", kernel.as_str()), ("initrd", initrd.as_str())]
    );
}

pub(super) fn alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

/// When `try_wait` returns `Ok(None)` during drop, `Held` calls `kill` and then `wait`, also while a
/// failed assertion unwinds.
struct Held(Child);

impl Drop for Held {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn sleeper() -> Held {
    Held(
        Command::new("/usr/bin/sleep")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("the child starts"),
    )
}

/// A child held unreaped has its `/proc` entry, and `ended` kills and reaps it: the entry is gone
/// before any further poll, and the status `ended` collected is SIGKILL.
#[test]
fn ended_kills_and_reaps_the_child_a_failed_capture_left() {
    let mut held = sleeper();
    let pid = held.0.id();
    let running = alive(pid);
    let said = super::check::ended(&mut held.0, &"a poll failed");
    let gone = !alive(pid);
    let status = held.0.try_wait();
    assert!(running);
    assert_eq!(said, "its capture failed: a poll failed");
    assert!(gone);
    let signal = status.ok().flatten().and_then(|status| status.signal());
    assert_eq!(signal, Some(libc::SIGKILL));
}

#[test]
fn ended_sends_no_signal_once_its_poll_fails() {
    let mut held = sleeper();
    let pid = libc::pid_t::try_from(held.0.id()).expect("a pid fits");
    // SAFETY: `kill` takes the id of this case's own unreaped child and a signal number.
    assert_eq!(unsafe { libc::kill(pid, libc::SIGKILL) }, 0);
    let mut status = 0;
    // SAFETY: `waitpid` reaps this case's own child and writes one `c_int` into `status`, a live local.
    assert_eq!(unsafe { libc::waitpid(pid, &raw mut status, 0) }, pid);
    let said = super::check::ended(&mut held.0, &"lost");
    let lost = io::Error::from_raw_os_error(libc::ECHILD);
    assert_eq!(
        said,
        format!("its capture failed: lost, and its end failed: {lost}")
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

const BARE_ROLE: &str = "GUEST_BARE_STARTED";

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
    let tmp = here.join("tmp");
    let environment = super::Environment {
        run_id: Some("7".into()),
        run_attempt: None,
        tmpdir: Some(tmp.into_os_string()),
        pid: 4242,
        wall: || 0,
    };
    let ended = run.guest(&environment, |_, _| Ok(Outcome::Failed), remove_tree);
    assert!(matches!(ended, Ok(Outcome::Failed)), "{ended:?}");
    let record = run.record();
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
    script(
        &here.join("qemu-bare"),
        "#!/bin/sh\necho 'QEMU from the working directory'\n",
    );
    script(&bin.join("qemu-bare"), "#!/bin/sh\necho 'QEMU from PATH'\n");
    let chdir = format!("--chdir={}", here.display());
    let path = format!("PATH={}:/usr/bin:/bin", bin.display());
    let start = Start::new(BARE_ROLE);
    let named = format!("{BARE_ROLE}={}", start.place().display());
    crate::restart::passes_under(
        module_path!(),
        "a_bare_qemu_name_reads_the_version_from_path_and_the_digest_here",
        &[chdir.as_str(), path.as_str(), named.as_str()],
    );
    assert!(start.taken(), "the role claimed its start");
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
