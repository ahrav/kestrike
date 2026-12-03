use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::sync::mpsc;
use std::time::Duration;

#[cfg(target_os = "linux")]
use super::execute_access;
use super::{Opened, open_regular_with, opened};
use crate::paths::tests::Scratch;

/// The kernel grants no process, user 0 included, execution of a regular file with no execute bit.
#[cfg(target_os = "linux")]
#[test]
fn the_execute_probe_gives_the_kernel_s_answer_for_a_file_a_plain_file_and_no_file() {
    let scratch = Scratch::new("execute-access");
    let file = |name: &str, mode: u32| {
        let path = scratch.0.join(name);
        fs::write(&path, "#!/bin/sh\n").expect("the file is written");
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("the mode is set");
        path
    };
    let code = |path: &std::path::Path| execute_access(path).map_err(|error| error.raw_os_error());
    let granted = code(&file("runs", 0o755));
    assert_eq!(
        granted,
        Ok(()),
        "this case needs a host that answers the access probe for a file it may execute"
    );
    assert_eq!(code(&file("plain", 0o644)), Err(Some(libc::EACCES)));
    assert_eq!(code(&scratch.0.join("absent")), Err(Some(libc::ENOENT)));
    let held = execute_access(&scratch.0.join("a\0b")).expect_err("a NUL byte names no file");
    assert_eq!(
        (held.kind(), held.raw_os_error()),
        (std::io::ErrorKind::InvalidInput, None)
    );
}

#[cfg(target_os = "linux")]
const ROLE: &str = "KESTRIKE_PROBE_ROLE";
#[cfg(target_os = "linux")]
const STARTED: &str = "KESTRIKE_PROBE_STARTED";

/// The child process isolates changes to the working directory from the parent test.
#[cfg(target_os = "linux")]
#[test]
fn role_of_the_relative_probe() {
    if crate::restart::started_again(STARTED).is_none() {
        return;
    }
    let top = std::env::var_os(ROLE).expect("the role is given a directory");
    let top = std::path::PathBuf::from(top);
    let mode = fs::read_to_string(top.join("mode")).expect("the mode is read");
    std::env::set_current_dir(top.join(&mode)).expect("the role enters the directory");
    let probed = execute_access(std::path::Path::new("runs")).map_err(|error| error.raw_os_error());
    fs::write(top.join("result"), format!("{probed:?}")).expect("the result is written");
}

#[cfg(target_os = "linux")]
fn probe_tree(top: &std::path::Path, mode: &str) {
    fs::write(top.join("mode"), mode).expect("the mode is written");
    for directory in ["inside", "outside"] {
        fs::create_dir(top.join(directory)).expect("a directory of the case is made");
    }
    let runs = top.join("inside/runs");
    fs::write(&runs, "#!/bin/sh\n").expect("the file is written");
    fs::set_permissions(&runs, fs::Permissions::from_mode(0o755)).expect("the mode is set");
}

#[cfg(target_os = "linux")]
#[test]
fn the_execute_probe_reads_a_relative_name_from_the_working_directory() {
    for (mode, expected) in [("inside", "Ok(())"), ("outside", "Err(Some(2))")] {
        let scratch = Scratch::new("execute-relative");
        probe_tree(&scratch.0, mode);
        let mut command =
            std::process::Command::new(std::env::current_exe().expect("the test executable"));
        command
            .args([
                "--exact",
                "ownership::tests::role_of_the_relative_probe",
                "--test-threads=1",
            ])
            .env(ROLE, &scratch.0);
        let start = crate::restart::Start::of(&mut command, STARTED);
        let output = command.output().expect("the role starts");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
        start.expect_taken();
        assert_eq!(
            fs::read_to_string(scratch.0.join("result")).expect("the role wrote its result"),
            expected,
            "{mode}"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn the_probe_role_runs_only_with_the_token_of_its_start() {
    crate::restart::role_needs_its_token(
        module_path!(),
        "role_of_the_relative_probe",
        STARTED,
        &[ROLE],
        &|directory| probe_tree(directory, "inside"),
        "the mode is read",
    );
    crate::restart::runs_its_own_rows(
        module_path!(),
        "the_execute_probe_reads_a_relative_name_from_the_working_directory",
        STARTED,
        &[ROLE],
        2,
    );
}

#[test]
fn the_descriptor_decides_what_an_open_entry_is() {
    let scratch = Scratch::new("ownership-opened");
    let root = &scratch.0;
    fs::write(root.join("file"), "bytes").expect("the file is written");
    fs::create_dir(root.join("dir")).expect("the directory is made");
    let fifo = root.join("fifo");
    let named =
        std::ffi::CString::new(fifo.clone().into_os_string().into_encoded_bytes()).expect("no NUL");
    // SAFETY: `mkfifo` reads the NUL-terminated path, which outlives the call.
    assert_eq!(unsafe { libc::mkfifo(named.as_ptr(), 0o600) }, 0);

    let Ok(Opened::File(mut file)) = opened(&root.join("file")) else {
        panic!("a regular file opens as one");
    };
    let mut read = String::new();
    file.read_to_string(&mut read).expect("the file reads");
    assert_eq!(read, "bytes");
    assert!(matches!(opened(&root.join("dir")), Ok(Opened::Other)));

    let (sender, receiver) = mpsc::channel();
    let path = fifo.clone();
    let opener = std::thread::spawn(move || {
        let _ = sender.send(matches!(opened(&path), Ok(Opened::Other)));
    });
    let other = receiver.recv_timeout(Duration::from_secs(10));
    let rescue = other.is_err().then(|| {
        use std::os::unix::fs::OpenOptionsExt;
        let nonblocking = || {
            let mut options = fs::OpenOptions::new();
            options.custom_flags(libc::O_NONBLOCK);
            options
        };
        let reader = nonblocking().read(true).open(&fifo);
        let writer = nonblocking().write(true).open(&fifo);
        (reader, writer)
    });
    opener.join().expect("the opener ends");
    drop(rescue);
    assert_eq!(
        other,
        Ok(true),
        "a FIFO with no writer opens at once as Other"
    );

    let missing = root.join("missing");
    let error = opened(&missing).expect_err("a removed file is an error");
    assert_eq!(error.error().kind(), std::io::ErrorKind::NotFound);
    assert!(error.to_string().contains(missing.to_str().expect("UTF-8")));
}

/// `open_regular` decides by the status read first: it opens a path that read finds a regular file, so
/// a file removed after that read and before the open is an error that names the path, and it never
/// opens a directory or a FIFO that the read finds, while a missing path is absent.
#[test]
fn the_status_read_decides_before_the_open() {
    let scratch = Scratch::new("ownership-status");
    let root = &scratch.0;
    let file = root.join("file");
    fs::write(&file, "bytes").expect("the file is written");
    let error = open_regular_with(&file, |path| {
        fs::remove_file(path).expect("the file is removed before the open");
        opened(path)
    })
    .expect_err("the file is gone at the open");
    assert_eq!(error.error().kind(), std::io::ErrorKind::NotFound);
    assert!(error.to_string().contains(file.to_str().expect("UTF-8")));
    fs::write(&file, "bytes").expect("the file is written");
    let mut calls = 0;
    assert!(matches!(
        open_regular_with(&file, |path| {
            calls += 1;
            opened(path)
        }),
        Ok(Opened::File(_))
    ));
    assert_eq!(calls, 1, "a regular file is opened");
    fs::create_dir(root.join("dir")).expect("the directory is made");
    let fifo = std::ffi::CString::new(root.join("fifo").into_os_string().into_encoded_bytes())
        .expect("no NUL");
    // SAFETY: `mkfifo` reads the NUL-terminated path, which outlives the call.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    for name in ["dir", "fifo"] {
        let found = open_regular_with(&root.join(name), |_| panic!("{name} is opened"));
        assert!(matches!(found, Ok(Opened::Other)), "{name}");
    }
    let missing = open_regular_with(&root.join("missing"), |_| {
        panic!("a missing path is opened")
    });
    assert!(matches!(missing, Ok(Opened::Absent)));
}
