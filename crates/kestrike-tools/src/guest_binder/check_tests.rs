//! Beyond the recorded rows, these cases verify that [`check`] rejects an ignored SIGCHLD before the
//! version probe starts and that [`sha256`] reads from the descriptor `check` opened.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

use super::{Accel, Args, Ended, Outcome, Run, check, remove_tree, sha256};
use crate::fixtures::tests::script;
use crate::json::Integer;
use crate::paths::tests::Scratch;
use crate::process::{self, SIGCHLD_IGNORED};
use crate::python;

pub(super) const VERSION: &str = "echo 'QEMU emulator version 9.2.0 (stand-in)'\n";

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
/// ignored, and `check` stops with reason `SIGCHLD_IGNORED` before the stand-in starts.
#[test]
fn an_ignored_sigchld_is_refused_before_the_version_starts() {
    let expected = std::env::var_os("GUEST_SIGCHLD").is_some_and(|value| value == "ignored");
    let ignored = process::refuse_ignored_sigchld().is_err();
    assert_eq!(ignored, expected);
    let scratch = Scratch::new("guest-sigchld");
    let marker = scratch.0.join("started");
    let body = format!("/usr/bin/touch '{}'\n{VERSION}", marker.display());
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
    match check(&args) {
        Err(Ended::Stopped(stop)) if ignored => {
            assert_eq!(stop.reason().to_str(), Some(SIGCHLD_IGNORED));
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

#[test]
fn the_sigchld_case_refuses_where_its_runner_ignores_sigchld() {
    crate::restart::passes_under(
        module_path!(),
        "an_ignored_sigchld_is_refused_before_the_version_starts",
        &["--ignore-signal=CHLD", "GUEST_SIGCHLD=ignored"],
    );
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

/// A child held unreaped has its `/proc` entry, and `ended` kills and reaps it, so the entry is gone.
#[test]
fn ended_kills_and_reaps_the_child_a_failed_capture_left() {
    let mut child = Command::new("/usr/bin/sleep")
        .arg("30")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the child starts");
    assert!(alive(child.id()));
    let said = super::check::ended(&mut child, &"a poll failed");
    assert_eq!(said, "its capture failed: a poll failed");
    assert!(!alive(child.id()));
}

/// Started with its working directory holding one `qemu-bare` and `PATH` naming another, the case
/// finds the version of the program on `PATH` and the digest and path of the one in the working
/// directory. [`a_bare_qemu_name_is_checked_here_and_started_from_path`] starts it so.
#[test]
fn a_bare_qemu_name_reads_the_version_from_path_and_the_digest_here() {
    if std::env::var_os("GUEST_BARE").is_none() {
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
    crate::restart::passes_under(
        module_path!(),
        "a_bare_qemu_name_reads_the_version_from_path_and_the_digest_here",
        &[chdir.as_str(), path.as_str(), "GUEST_BARE=1"],
    );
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
