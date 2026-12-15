use std::ffi::OsStr;
use std::fs::{DirBuilder, File};
use std::io;
use std::os::fd::AsFd;
use std::os::unix::fs::DirBuilderExt;

use kestrike_tools::git::caller_environ;
use kestrike_tools::research_artifacts::scan;

use super::{Repo, TOOL, summary};
use crate::pre_push_checks::push::{finished, spawn_with_input};
use crate::restart::{expect_child, started_again};

/// The environment variable that names the token directory a child uses to claim the test role.
const ROLE: &str = "SCAN_RESEARCH_ARTIFACTS_ROLE";

/// The variable that tells the role which stream takes the refusal lines: `stdout` or `stderr`.
const REFUSALS: &str = "SCAN_RESEARCH_ARTIFACTS_REFUSALS";

/// The role scans with standard error as the summary's descriptor: `HEAD` with the stream [`REFUSALS`]
/// names as the refusals' descriptor, then `HEAD` with `/dev/null` opened for reading as the refusals'
/// descriptor, then `HEAD` with the write end of a pipe whose read end is closed as the refusals'
/// descriptor. It then hands the `/dev/null` descriptor as the summary's, with standard error for the
/// refusals, to a scan of `HEAD` and of a revision Git cannot read. Each scan whose write fails
/// returns 120.
fn role() {
    let stdout = io::stdout();
    let stderr = io::stderr();
    let refusals = match std::env::var(REFUSALS).as_deref() {
        Ok("stdout") => stdout.as_fd(),
        Ok("stderr") => stderr.as_fd(),
        other => panic!("{REFUSALS} names a stream: {other:?}"),
    };
    let head = OsStr::new("HEAD");
    assert_eq!(scan(&caller_environ(), head, refusals, stderr.as_fd()), 1);
    let unwritable = File::open("/dev/null").expect("the null device opens");
    assert_eq!(
        scan(&caller_environ(), head, unwritable.as_fd(), stderr.as_fd()),
        120
    );
    let (reader, writer) = io::pipe().expect("a pipe opens");
    drop(reader);
    assert_eq!(
        scan(&caller_environ(), head, writer.as_fd(), stderr.as_fd()),
        120
    );
    assert_eq!(
        scan(&caller_environ(), head, stderr.as_fd(), unwritable.as_fd()),
        120
    );
    let unread = OsStr::new("no-such-rev");
    assert_eq!(
        scan(
            &caller_environ(),
            unread,
            stderr.as_fd(),
            unwritable.as_fd()
        ),
        120
    );
}

#[test]
fn the_scan_writes_its_lines_to_the_descriptors_it_is_given() {
    if started_again(ROLE).is_some() {
        role();
        return;
    }
    let repo = Repo::new("descriptors");
    let head = repo.commit(&[("a.folded", "\n"), ("docs/benches/notes.md", "\n")]);
    let lines = "refuses benches-path:docs/benches/notes.md lies under a benches directory\n\
                 refuses profile-output:a.folded is named as folded stacks\n";
    let unwritten = format!(
        "{TOOL}: the refusal lines: Bad file descriptor (os error 9)\n\
         {TOOL}: the refusal lines: Broken pipe (os error 32)\n"
    );
    let id = crate::case_id(
        module_path!(),
        "the_scan_writes_its_lines_to_the_descriptors_it_is_given",
    );
    for stream in ["stderr", "stdout"] {
        let place = repo.temp.join(format!("role-{stream}"));
        DirBuilder::new()
            .mode(0o700)
            .create(&place)
            .expect("the role's directory is made");
        expect_child(&place);
        let mut command =
            repo.command(std::env::current_exe().expect("the test executable is known"));
        command
            .args(["--exact", &id, "--nocapture", "--test-threads", "1"])
            .env(ROLE, &place)
            .env(REFUSALS, stream);
        let run = finished(spawn_with_input(&mut command, ""));
        let shown = format!("{stream}: {:?}\n{}{}", run.code, run.stdout, run.stderr);
        assert_eq!(run.code, Some(0), "{shown}");
        assert!(run.stdout.contains("1 passed"), "{shown}");
        let written = format!("{}{unwritten}{lines}", summary(&head, 2));
        if stream == "stderr" {
            assert_eq!(run.stderr, format!("{lines}{written}"), "{shown}");
            assert!(!run.stdout.contains("refuses "), "{shown}");
            assert!(!run.stdout.contains(TOOL), "{shown}");
        } else {
            assert_eq!(run.stderr, written, "{shown}");
            assert!(run.stdout.contains(lines), "{shown}");
        }
    }
}
