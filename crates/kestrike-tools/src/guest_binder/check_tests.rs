//! Beyond the recorded rows, these cases verify that [`check`] rejects an ignored SIGCHLD before the
//! version probe starts and that [`sha256`] reads from the descriptor `check` opened.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use super::{Accel, Args, Ended, check, sha256};
use crate::fixtures::tests::script;
use crate::json::Integer;
use crate::paths::tests::Scratch;
use crate::process::{self, SIGCHLD_IGNORED};
use crate::python;

const VERSION: &str = "echo 'QEMU emulator version 9.2.0 (stand-in)'\n";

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

/// A file renamed over the kernel's path after `check` leaves the kernel's digest as it was, while a
/// fresh open of the path reads the new bytes.
#[test]
fn the_kernel_is_hashed_through_the_file_check_opened() {
    let scratch = Scratch::new("guest-digest");
    inputs_in(&scratch.0, VERSION);
    let args = args_in(&scratch.0);
    let checked = check(&args).expect("the inputs pass");
    fs::write(scratch.0.join("other"), b"another kernel").expect("the other file is written");
    fs::rename(scratch.0.join("other"), &args.kernel).expect("the kernel is replaced");
    let digest = python::hexdigest;
    assert_eq!(sha256(&checked.kernel).expect("read"), digest(b"bzImage"));
    let fresh = fs::File::open(&args.kernel).expect("the path opens");
    assert_eq!(sha256(fresh).expect("read"), digest(b"another kernel"));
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
