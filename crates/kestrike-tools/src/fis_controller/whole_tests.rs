//! The steps of the whole-file write that a caller reaches through no public item: step 4's create
//! and its failure, the close's failure, the pure path's parent and partial name, and a relative
//! path, each with the previous version left where a step fails.

use std::fs;
use std::io;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::{close, create_partial, parent, partial, pure, write_file, write_file_by};
use crate::host_stop::Disk;
use crate::paths::tests::Scratch;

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
    let error = write_file_by(&Disk, refused, close, &target, "new\n").expect_err("refused");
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
    let error =
        write_file_by(&Disk, create_partial, failing, &target, "new\n").expect_err("refused");
    assert_eq!(error.to_string(), "[Errno 5] Input/output error");
    assert_eq!(fs::read_to_string(&target).expect("reads"), "old");
    assert_eq!(names(&directory), ["f.json"], "the partial file is removed");

    let (directory, target) = place(&scratch, "control");
    write_file_by(&Disk, create_partial, close, &target, "new\n").expect("written");
    assert_eq!(fs::read_to_string(&target).expect("reads"), "new\n");
    assert_eq!(names(&directory), ["f.json"]);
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

/// The variable that marks a child run of one case of this file.
const CHILD: &str = "KESTRIKE_TOOLS_FIS_WHOLE_CHILD";

/// Runs the case `name` of this file again in a child that `/bin/sh` starts after `setup` (a shell
/// command), in `directory`, and requires that the child ran that one case and it passed.
fn in_child(name: &str, setup: &str, directory: &Path) {
    let exe = std::env::current_exe().expect("the test executable resolves");
    let output = Command::new("/bin/sh")
        .arg("-c")
        .arg(format!(
            "{setup} && exec \"$0\" --exact --test-threads=1 \"$1\""
        ))
        .arg(&exe)
        .arg(format!("fis_controller::whole::tests::{name}"))
        .current_dir(directory)
        .env(CHILD, "1")
        .stdin(Stdio::null())
        .output()
        .expect("the child runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "the child's case passes: {stdout}");
    assert!(
        stdout.contains("test result: ok. 1 passed"),
        "the child ran its one case: {stdout}"
    );
}

/// The partial file is made with mode 0644 and the rename keeps it at the name. A umask of 0 is
/// process-wide, so the case runs again in a child after `umask 0`, where any other requested mode
/// shows, and asserts the exact mode there.
#[test]
fn the_partial_file_has_mode_0644_and_keeps_it_at_the_name() {
    let mode = |path: &Path| fs::metadata(path).expect("stat").permissions().mode() & 0o7777;
    if std::env::var_os(CHILD).is_none() {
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
    write_file(&Disk, &target, "new\n").expect("the file is written");
    assert_eq!(mode(&target), 0o644, "the mode at the name");
}

/// A relative path is taken in its pure form from the working directory: `./rel//sub/f.json` makes
/// `rel` and `rel/sub` there and writes `rel/sub/f.json`. The working directory is process-wide, so
/// the case runs again in a child started in a scratch directory.
#[test]
fn a_relative_path_is_written_from_the_working_directory() {
    if std::env::var_os(CHILD).is_none() {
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
    write_file(&Disk, Path::new("./rel//sub/f.json"), "new\n").expect("the file is written");
}

/// A path's pure form, its parent and its partial name: empty and `.` components dropped, `..` kept,
/// `.` the parent of one relative component, the root its own parent, `//` kept as a root; the root
/// and `.` have no name, and a write to either is `EINVAL` with nothing written.
#[test]
fn a_pure_path_has_python_s_parent_and_partial_name() {
    let pure_of = |path: &str| pure(Path::new(path));
    assert_eq!(pure_of("./custody//x/"), Path::new("custody/x"));
    assert_eq!(pure_of(""), Path::new("."));
    assert_eq!(pure_of("//a"), Path::new("//a"));
    assert_eq!(pure_of("///a"), Path::new("/a"));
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
        assert_eq!(parent(Path::new(path)), Path::new(above), "{path}");
    }
    assert_eq!(
        partial(Path::new("a/..")),
        Some(PathBuf::from("a/...partial"))
    );
    assert_eq!(partial(Path::new("/")), None);
    assert_eq!(partial(Path::new(".")), None);
    for nameless in ["/", "."] {
        let error = write_file(&Disk, Path::new(nameless), "x").expect_err("no name");
        assert_eq!(error.errno(), Some(libc::EINVAL), "{nameless}");
    }
}
