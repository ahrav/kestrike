//! The cases start the built binary as `kestrike-tools <top> judge-rc11 ...` and read its exit status,
//! standard output and standard error. Only the child runs in the case's working directory.

use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use crate::restart::executable;
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn judge(cwd: &Path, args: &[&str]) -> Output {
    Command::new(BINARY)
        .arg(top())
        .arg("judge-rc11")
        .args(args)
        .current_dir(cwd)
        .env_remove("HERDLIB")
        .stdin(Stdio::null())
        .output()
        .expect("the binary starts")
}

fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).expect("UTF-8")
}

fn scratch(label: &str) -> PathBuf {
    let mut at = 0;
    loop {
        let path = scratch_root().join(format!("judge-rc11-{label}-{}-{at}", std::process::id()));
        match DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => return path,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => at += 1,
            Err(error) => panic!("{}: {error}", path.display()),
        }
    }
}

#[test]
fn options_prints_the_checkout_s_declared_options_and_another_word_is_refused() {
    let ran = judge(&top(), &["options"]);
    assert_eq!(ran.status.code(), Some(0), "{}", text(&ran.stderr));
    assert_eq!(text(&ran.stdout), "-model\nrc11.cat\n-speedcheck\nfalse\n");
    assert!(ran.stderr.is_empty());
    let ran = judge(&top(), &["derive"]);
    assert_eq!(ran.status.code(), Some(2));
    assert!(ran.stdout.is_empty());
    assert!(text(&ran.stderr).ends_with(
        "judge-rc11: error: argument command: invalid choice: 'derive' (choose from 'options', 'identity', 'judge')\n"
    ));
}

#[test]
fn identity_refuses_a_closure_file_in_its_working_directory() {
    let root = scratch("identity");
    let libdir = root.join("lib");
    let work = root.join("work");
    fs::create_dir(&libdir).expect("makes");
    fs::create_dir(&work).expect("makes");
    for name in ["rc11.cat", "stdlib.cat"] {
        fs::write(libdir.join(name), "let x = 0\n").expect("writes");
    }
    let herd = root.join("herd7");
    executable(&herd, "#!/bin/sh\necho '7.58, Rev: exported'\n");
    let (herd, libdir) = (herd.display().to_string(), libdir.display().to_string());
    let evidence = root.join("evidence").display().to_string();
    let args = [
        "identity",
        "--herd7",
        &herd,
        "--libdir",
        &libdir,
        "--evidence",
        &evidence,
    ];
    let ran = judge(&work, &args);
    assert_eq!(ran.status.code(), Some(0), "{}", text(&ran.stderr));
    fs::write(work.join("rc11.cat"), "let x = 1\n").expect("writes");
    let fresh = root.join("fresh").display().to_string();
    let args = [
        "identity",
        "--herd7",
        &herd,
        "--libdir",
        &libdir,
        "--evidence",
        &fresh,
    ];
    let ran = judge(&work, &args);
    assert_eq!(ran.status.code(), Some(2));
    assert_eq!(
        text(&ran.stderr),
        "judge-rc11: the working directory holds closure files ['rc11.cat'], which herd7 would load first\n"
    );
    assert!(!root.join("fresh").exists());
    fs::remove_dir_all(&root).expect("the scratch directory is removed");
}
