//! The host stop cases in a process whose `TMPDIR` names a symbolic link to a scratch directory.

use std::fs::{self, DirBuilder, File};
use std::os::fd::AsRawFd;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::process::Command;

use super::started::LIMIT;
use super::steps::named_fd;
use super::{CHILD, expect_child, started_again, unclaimed};
use crate::case_id;
use crate::host_stop_support::{NO_LINK, Scratch, linked};
use crate::restart::{bounded, without_token};

const LINKED: &str = "the_cases_pass_under_a_temporary_directory_named_through_a_link";

const SCRATCH: &str = "host_stop_support::the_cases_stand_where_o_direct_is_served_or_the_self_test_ends_naming_the_directories";

/// A case that delivers its signal at the sync of a file whose `/proc/self/fd` name equals the
/// file's path under the case's scratch directory.
const SEALED: &str = "host_stop_controller::sealed::a_signal_during_the_collection_reads_ends_the_seal_with_nothing_written";

/// The parent prints this prefix and the count of the cases that passed in the child.
const PASSED: &str = "the cases that passed under the linked temporary directory: ";

/// In the process started with `TMPDIR` naming the link `link` of `place`: a scratch directory
/// stands in the link's target `real` under its resolved path. A file of it opened through the
/// link has the resolved path as its `/proc/self/fd` name, which differs from the path the open
/// named.
fn under_the_link(place: &Path) {
    let (real, link) = (place.join("real"), place.join("link"));
    assert_eq!(std::env::temp_dir(), link);
    assert_eq!(
        fs::read_link(&link).expect("TMPDIR names a symbolic link"),
        real
    );
    let scratch = Scratch::new("under-link");
    assert_eq!(
        scratch.0.parent(),
        Some(real.as_path()),
        "{} stands in the link's target under its resolved path",
        scratch.0.display()
    );
    let resolved = scratch.write("named", b"");
    let name = scratch.0.file_name().expect("the scratch has a name");
    let through = link.join(name).join("named");
    let open = File::open(&through).expect("the file opens through the link");
    let given = named_fd(open.as_raw_fd());
    assert_eq!(given, resolved);
    assert_ne!(given, through);
}

/// The test selects [`under_the_link`] when it finds the parent's token in the directory
/// [`CHILD`] names. If that directory lacks the token, the test attempts to create a link and
/// returns if `linked` yields `false`. On success, the test starts the executable again with
/// `TMPDIR` set to the link, passing its own case ID, [`SEALED`], and [`SCRATCH`] to `--exact`.
/// The parent finishes by printing how many cases passed in the child.
#[test]
fn the_cases_pass_under_a_temporary_directory_named_through_a_link() {
    if let Some(place) = started_again(CHILD) {
        under_the_link(&place);
        return;
    }
    let place = Scratch::new("linked");
    let real = place.0.join("real");
    DirBuilder::new()
        .mode(0o700)
        .create(&real)
        .expect("the link's target is made");
    let link = place.0.join("link");
    if !linked(&real, &link) {
        return;
    }
    let own = case_id(module_path!(), LINKED);
    let cases = [own.as_str(), SEALED, SCRATCH];
    expect_child(&place.0);
    let mut command = Command::new(std::env::current_exe().expect("the test executable"));
    command
        .arg("--exact")
        .args(cases)
        .args(["--nocapture", "--test-threads", "1"])
        .env_clear()
        .env(CHILD, &place.0)
        .env("TMPDIR", &link);
    let output = bounded(command, LIMIT);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let shown = format!(
        "{}\n{stdout}{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{shown}");
    assert!(!unclaimed(&place.0), "the child left its token: {shown}");
    for case in cases {
        assert!(stdout.contains(&format!("test {case} ... ")), "{shown}");
    }
    let passed = format!(
        "test result: ok. {} passed; 0 failed; 0 ignored",
        cases.len()
    );
    assert!(stdout.contains(&passed), "{shown}");
    assert!(!stdout.contains(PASSED), "{shown}");
    assert!(!stdout.contains(NO_LINK), "{shown}");
    println!("{PASSED}{}", cases.len());
}

/// When [`CHILD`] names an empty directory, the linked case runs as the parent: it prints
/// [`PASSED`] followed by `3`, or the [`NO_LINK`] line if link creation fails. The directory
/// named by [`CHILD`] stays empty.
#[test]
fn the_child_variable_without_the_parents_token_starts_the_linked_run() {
    let ran = without_token(&case_id(module_path!(), LINKED), &[CHILD]);
    let stdout = ran.passed();
    assert!(
        stdout.contains(&format!("{PASSED}3\n")) || stdout.contains(NO_LINK),
        "{}",
        ran.shown
    );
}
