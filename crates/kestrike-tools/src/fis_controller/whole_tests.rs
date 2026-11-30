//! The steps of the whole-file write that a caller reaches through no public item: step 4's create
//! and its failure, the close's failure, the rename's failure over a regular file, a cleanup whose own
//! removal fails, the pure path's parent and partial name, the link check of a name no entry can
//! have, and a relative path, each with the previous version left where a step fails.

use std::fs;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::super::failure::Failure;
use super::{
    close, create_partial, is_symlink, parent, partial, pure, rename, write_file, write_file_by,
};
use crate::host_stop::{Delivered, Disk, Record};
use crate::paths::tests::Scratch;
use crate::restart::{Start, runs_its_own_rows, started_again};

static QUIET: Delivered = Delivered::new();

fn errno(failure: &Failure) -> Option<i32> {
    match failure {
        Failure::System(error) => error.errno(),
        other => panic!("a system error, not {other:?}"),
    }
}

/// A directory `<name>` under the scratch directory and the path `f.json` in it, with `old` written
/// there.
fn place(scratch: &Scratch, name: &str) -> (PathBuf, PathBuf) {
    let directory = scratch.0.join(name);
    fs::create_dir(&directory).expect("the directory is made");
    let target = directory.join("f.json");
    fs::write(&target, "old").expect("the file is written");
    (directory, target)
}

fn names(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .expect("the directory lists")
        .map(|entry| {
            entry
                .expect("reads")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

/// A failure of step 4's create, or of the close after the sync, returns the system's error with
/// the previous version at the name and no partial file. Control: the same write with the system's
/// create and close writes the new text.
#[test]
fn a_failed_create_or_close_leaves_the_previous_version() {
    let scratch = Scratch::new("fis-whole-steps");
    let (directory, target) = place(&scratch, "create");
    let refused = |_: &Path| Err(io::Error::from_raw_os_error(libc::EACCES));
    let error = write_file_by(
        &Disk,
        &mut Record::new(&QUIET),
        refused,
        close,
        rename,
        &target,
        "new\n",
    )
    .expect_err("refused");
    let shown = format!("{}", directory.join("f.json.partial").display());
    assert_eq!(
        error.to_string(),
        format!("[Errno 13] Permission denied: '{shown}'")
    );
    assert_eq!(fs::read_to_string(&target).expect("reads"), "old");
    assert_eq!(names(&directory), ["f.json"]);

    let (directory, target) = place(&scratch, "close");
    let failing = |file: fs::File| {
        drop(file);
        Err(io::Error::from_raw_os_error(libc::EIO))
    };
    let error = write_file_by(
        &Disk,
        &mut Record::new(&QUIET),
        create_partial,
        failing,
        rename,
        &target,
        "new\n",
    )
    .expect_err("refused");
    assert_eq!(error.to_string(), "[Errno 5] Input/output error");
    assert_eq!(fs::read_to_string(&target).expect("reads"), "old");
    assert_eq!(names(&directory), ["f.json"], "the partial file is removed");

    let (directory, target) = place(&scratch, "control");
    write_file_by(
        &Disk,
        &mut Record::new(&QUIET),
        create_partial,
        close,
        rename,
        &target,
        "new\n",
    )
    .expect("written");
    assert_eq!(fs::read_to_string(&target).expect("reads"), "new\n");
    assert_eq!(names(&directory), ["f.json"]);
}

/// A rename refused while a regular file with the previous version stands at the name returns the
/// rename's error with the previous version at the name and the partial file removed; the staged
/// file holds the whole new text when the rename is asked. Control: the system's rename publishes it.
#[test]
fn a_refused_rename_over_a_regular_file_leaves_the_previous_version() {
    let scratch = Scratch::new("fis-whole-rename");
    let (directory, target) = place(&scratch, "refused");
    let refuse = |staged: &Path, named: &Path| {
        assert_eq!(fs::read(staged).expect("the staged file reads"), b"new\n");
        assert_eq!(fs::read(named).expect("the name reads"), b"old");
        Err(io::Error::from_raw_os_error(libc::EACCES))
    };
    let error = write_file_by(
        &Disk,
        &mut Record::new(&QUIET),
        create_partial,
        close,
        refuse,
        &target,
        "new\n",
    )
    .expect_err("refused");
    assert_eq!(errno(&error), Some(libc::EACCES));
    assert_eq!(fs::read(&target).expect("reads"), b"old");
    assert_eq!(names(&directory), ["f.json"], "the partial file is removed");

    let (directory, target) = place(&scratch, "control");
    write_file_by(
        &Disk,
        &mut Record::new(&QUIET),
        create_partial,
        close,
        rename,
        &target,
        "new\n",
    )
    .expect("written");
    assert_eq!(fs::read(&target).expect("reads"), b"new\n");
    assert_eq!(names(&directory), ["f.json"]);
}

/// Where the cleanup's own removal of `<name>.partial` fails, the write returns the error of the step
/// that failed, the close's `EIO` here, and the cleanup's `EISDIR` is passed over; the previous
/// version stands. Control: a close that fails with the partial file in place leaves no partial.
#[test]
fn a_failed_cleanup_keeps_the_error_of_the_step_that_failed() {
    let scratch = Scratch::new("fis-whole-cleanup");
    let (directory, target) = place(&scratch, "cleanup");
    let staged = directory.join("f.json.partial");
    let failing = |file: fs::File| {
        drop(file);
        fs::remove_file(&staged).expect("the partial file is removed");
        fs::create_dir(&staged).expect("a directory takes its name");
        Err(io::Error::from_raw_os_error(libc::EIO))
    };
    let error = write_file_by(
        &Disk,
        &mut Record::new(&QUIET),
        create_partial,
        failing,
        rename,
        &target,
        "new\n",
    )
    .expect_err("refused");
    assert_eq!(error.to_string(), "[Errno 5] Input/output error");
    assert_eq!(fs::read_to_string(&target).expect("reads"), "old");
    assert_eq!(names(&directory), ["f.json", "f.json.partial"]);
    assert!(
        staged.is_dir(),
        "the cleanup could not remove the directory"
    );

    let (directory, target) = place(&scratch, "control");
    let failing = |file: fs::File| {
        drop(file);
        Err(io::Error::from_raw_os_error(libc::EIO))
    };
    let error = write_file_by(
        &Disk,
        &mut Record::new(&QUIET),
        create_partial,
        failing,
        rename,
        &target,
        "new\n",
    )
    .expect_err("refused");
    assert_eq!(error.to_string(), "[Errno 5] Input/output error");
    assert_eq!(names(&directory), ["f.json"]);
}

/// A name that holds a NUL byte reads as no link, as no entry can be named by it, so the write's and
/// the removal's link checks pass over it. Control: a link at a plain name reads as a link.
#[test]
fn a_name_with_a_nul_byte_is_no_link() {
    let scratch = Scratch::new("fis-whole-nul");
    let named = scratch.0.join("a\0b");
    assert_eq!(is_symlink(&Disk, &named), Ok(false));
    let link = scratch.0.join("link");
    symlink("absent", &link).expect("the link is made");
    assert_eq!(is_symlink(&Disk, &link), Ok(true));
}

/// Step 4 creates `<name>.partial` exclusively: an entry or a link at its name is `EEXIST` and the
/// link's target is not made. Control: with nothing at the name the create succeeds.
#[test]
fn the_partial_file_is_made_exclusively() {
    let scratch = Scratch::new("fis-whole-create");
    let partial = scratch.0.join("f.json.partial");
    fs::write(&partial, "junk").expect("the file is written");
    let error = create_partial(&partial).expect_err("an existing file is refused");
    assert_eq!(error.raw_os_error(), Some(libc::EEXIST));
    fs::remove_file(&partial).expect("removed");
    symlink(scratch.0.join("nowhere"), &partial).expect("linked");
    let error = create_partial(&partial).expect_err("a link is refused");
    assert_eq!(error.raw_os_error(), Some(libc::EEXIST));
    assert!(
        !scratch.0.join("nowhere").exists(),
        "the link's target is not made"
    );
    fs::remove_file(&partial).expect("removed");
    drop(create_partial(&partial).expect("the control is made"));
    assert!(
        partial.is_file(),
        "with nothing at the name the create succeeds"
    );
}

const CHILD: &str = "KESTRIKE_TOOLS_FIS_WHOLE_CHILD";

/// Runs the case `name` of this file again in a child that `/bin/sh` starts after `setup` (a shell
/// command), in `directory`, and requires that the child ran that one case and it passed.
fn in_child(name: &str, setup: &str, directory: &Path) {
    let exe = std::env::current_exe().expect("the test executable resolves");
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(format!(
            "{setup} && exec \"$0\" --exact --test-threads=1 \"$1\""
        ))
        .arg(&exe)
        .arg(format!("fis_controller::whole::tests::{name}"))
        .current_dir(directory)
        .stdin(Stdio::null());
    let start = Start::of(&mut command, CHILD);
    let output = command.output().expect("the child runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "the child's case passes: {stdout}");
    assert!(
        stdout.contains("test result: ok. 1 passed"),
        "the child ran its one case: {stdout}"
    );
    start.expect_taken();
}

/// The partial file is made with mode 0644 and the rename keeps it at the name. A umask of 0 is
/// process-wide, so the case runs again in a child after `umask 0`, where any other requested mode
/// shows, and asserts the exact mode there.
#[test]
fn the_partial_file_has_mode_0644_and_keeps_it_at_the_name() {
    let mode = |path: &Path| fs::metadata(path).expect("stat").permissions().mode() & 0o7777;
    if started_again(CHILD).is_none() {
        let scratch = Scratch::new("fis-whole-mode-parent");
        return in_child(
            "the_partial_file_has_mode_0644_and_keeps_it_at_the_name",
            "umask 0",
            &scratch.0,
        );
    }
    let scratch = Scratch::new("fis-whole-mode");
    let partial = scratch.0.join("f.json.partial");
    drop(create_partial(&partial).expect("the partial file is made"));
    assert_eq!(mode(&partial), 0o644, "the partial file's mode");
    fs::remove_file(&partial).expect("removed");
    let target = scratch.0.join("f.json");
    write_file(&Disk, &mut Record::new(&QUIET), &target, "new\n").expect("the file is written");
    assert_eq!(mode(&target), 0o644, "the mode at the name");
}

/// A relative path is taken in its pure form from the working directory: `./rel//sub/f.json` makes
/// `rel` and `rel/sub` there and writes `rel/sub/f.json`. The working directory is process-wide, so
/// the case runs again in a child started in a scratch directory.
#[test]
fn a_relative_path_is_written_from_the_working_directory() {
    if started_again(CHILD).is_none() {
        let scratch = Scratch::new("fis-whole-relative");
        in_child(
            "a_relative_path_is_written_from_the_working_directory",
            "true",
            &scratch.0,
        );
        let written = fs::read_to_string(scratch.0.join("rel/sub/f.json")).expect("reads");
        assert_eq!(written, "new\n");
        return;
    }
    write_file(
        &Disk,
        &mut Record::new(&QUIET),
        Path::new("./rel//sub/f.json"),
        "new\n",
    )
    .expect("the file is written");
}

/// A path's pure form, its parent and its partial name: empty and `.` components dropped, `..` kept,
/// `.` the parent of one relative component, the root its own parent, `//` kept as a root; the root
/// and `.` have no name, and a write to either is `EINVAL` with nothing written.
#[test]
fn a_pure_path_has_python_s_parent_and_partial_name() {
    let pure_of = |path: &str| pure(Path::new(path)).into_os_string().into_vec();
    assert_eq!(pure_of("./custody//x/"), b"custody/x");
    assert_eq!(pure_of(""), b".");
    assert_eq!(pure_of("//a"), b"//a");
    assert_eq!(pure_of("///a"), b"/a");
    for (path, above) in [
        ("a", "."),
        ("a/b", "a"),
        ("/a", "/"),
        ("/", "/"),
        (".", "."),
        ("..", "."),
        ("a/..", "a"),
        ("//a", "//"),
    ] {
        assert_eq!(
            parent(Path::new(path)).as_os_str().as_bytes(),
            above.as_bytes(),
            "{path}"
        );
    }
    assert_eq!(
        partial(Path::new("a/..")).map(PathBuf::into_os_string),
        Some("a/...partial".into())
    );
    assert_eq!(partial(Path::new("/")), None);
    assert_eq!(partial(Path::new(".")), None);
    for nameless in ["/", "."] {
        let error = write_file(&Disk, &mut Record::new(&QUIET), Path::new(nameless), "x")
            .expect_err("no name");
        assert_eq!(errno(&error), Some(libc::EINVAL), "{nameless}");
    }
}

/// Under `SIGXFSZ` ignored and a soft `RLIMIT_FSIZE` of 512 bytes, a write past the limit fails with
/// `EFBIG`, the previous version stands and no partial file is left. Control: a text under the limit
/// is written. The limit and the disposition are process-wide, so the case runs again in a child
/// that `/bin/sh` starts after `trap '' XFSZ` and `ulimit -f 1`.
#[test]
fn a_write_past_the_file_size_limit_fails_with_efbig_and_leaves_the_previous_version() {
    if started_again(CHILD).is_none() {
        let scratch = Scratch::new("fis-whole-fsize-parent");
        return in_child(
            "a_write_past_the_file_size_limit_fails_with_efbig_and_leaves_the_previous_version",
            "trap '' XFSZ && ulimit -f 1",
            &scratch.0,
        );
    }
    let scratch = Scratch::new("fis-whole-fsize");
    let (directory, target) = place(&scratch, "large");
    let error = write_file(&Disk, &mut Record::new(&QUIET), &target, &"x".repeat(2048))
        .expect_err("past the limit");
    assert_eq!(errno(&error), Some(libc::EFBIG));
    assert_eq!(fs::read_to_string(&target).expect("reads"), "old");
    assert_eq!(names(&directory), ["f.json"], "no partial file is left");
    let (_, small) = place(&scratch, "small");
    write_file(&Disk, &mut Record::new(&QUIET), &small, &"x".repeat(100)).expect("under the limit");
    assert_eq!(fs::read(&small).expect("reads").len(), 100);
}

#[test]
fn a_child_case_runs_only_with_the_token_of_its_start() {
    for name in [
        "the_partial_file_has_mode_0644_and_keeps_it_at_the_name",
        "a_relative_path_is_written_from_the_working_directory",
        "a_write_past_the_file_size_limit_fails_with_efbig_and_leaves_the_previous_version",
    ] {
        runs_its_own_rows(module_path!(), name, CHILD, &[], 1);
    }
}
