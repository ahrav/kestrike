//! In each restarting unit test, a role runs only after its process claims the token for its start.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::bounded::bounded;
use super::claimed_line;
use super::own::Own;
use super::ran::Ran;
use super::token::{expect_child, started_again};
use crate::paths::tests::{Scratch, names_in};

const LIMIT: Duration = Duration::from_secs(120);

fn case_id(module: &str, name: &str) -> String {
    let (_, path) = module
        .split_once("::")
        .expect("a test module lies under the crate");
    format!("{path}::{name}")
}

/// A process whose environment names no profile file writes
/// `default_<signature>_<pool>_<pid>.profraw` into its working directory when its build is
/// instrumented for coverage. `profile` returns `true` for a name of that form whose three parts
/// are each one or more ASCII digits.
fn profile(name: &OsStr) -> bool {
    let parts = name.as_bytes().strip_prefix(b"default_");
    let Some(parts) = parts.and_then(|rest| rest.strip_suffix(b".profraw")) else {
        return false;
    };
    let numbers: Vec<&[u8]> = parts.split(|&byte| byte == b'_').collect();
    let number = |part: &&[u8]| !part.is_empty() && part.iter().all(u8::is_ascii_digit);
    numbers.len() == 3 && numbers.iter().all(number)
}

/// `beside_profiles` lists the names in `directory` in ascending order and leaves out each regular
/// file whose name [`profile`] accepts. It keeps matching directories and symbolic links.
/// `beside_profiles` matches raw name bytes and returns retained names as lossy UTF-8.
pub(crate) fn beside_profiles(directory: &Path) -> Vec<String> {
    let mut names = Vec::new();
    for entry in fs::read_dir(directory).expect("a directory lists") {
        let entry = entry.expect("a directory lists");
        let kind = entry.file_type().expect("an entry has a type");
        if !(profile(&entry.file_name()) && kind.is_file()) {
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    names.sort_unstable();
    names
}

/// `Holds` records the bytes of a regular file, the target of a symbolic link, or just the kind of
/// any other entry. [`tree`] traverses directories.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Holds {
    Directory,
    File(Vec<u8>),
    Link(OsString),
    Other,
}

/// `tree` lists `directory` under an empty path and each entry below it by its path from there,
/// with its mode, device and inode numbers and what it holds, in ascending order. It reads each
/// name as the directory gives it.
fn tree(directory: &Path) -> Vec<(PathBuf, [u64; 3], Holds)> {
    let identity = |status: &fs::Metadata| [status.mode().into(), status.dev(), status.ino()];
    let own = fs::symlink_metadata(directory).expect("the directory has a status");
    let mut listed = vec![(PathBuf::new(), identity(&own), Holds::Directory)];
    let mut pending = vec![directory.to_owned()];
    while let Some(at) = pending.pop() {
        for entry in fs::read_dir(&at).expect("a directory lists") {
            let path = entry.expect("a directory lists").path();
            let status = fs::symlink_metadata(&path).expect("an entry has a status");
            let holds = if status.is_dir() {
                pending.push(path.clone());
                Holds::Directory
            } else if status.is_file() {
                Holds::File(fs::read(&path).expect("a regular file reads"))
            } else if status.is_symlink() {
                Holds::Link(fs::read_link(&path).expect("a link reads").into_os_string())
            } else {
                Holds::Other
            };
            let below = path
                .strip_prefix(directory)
                .expect("an entry lies below the directory")
                .to_owned();
            listed.push((below, identity(&status), holds));
        }
    }
    listed.sort_unstable();
    listed
}

struct Rooms {
    named: Scratch,
    input: Scratch,
    working: Scratch,
    temporary: Scratch,
}

impl Rooms {
    fn new() -> Self {
        Self {
            named: Scratch::new("named"),
            input: Scratch::new("input"),
            working: Scratch::new("working"),
            temporary: Scratch::new("temporary"),
        }
    }

    /// `finished` runs `command` with the case `id` alone, in the working directory and with the
    /// `TMPDIR` of these rooms, within [`LIMIT`].
    ///
    /// # Panics
    ///
    /// [`beside_profiles`] lists an entry of the working directory once the run has ended.
    fn finished(&self, mut command: Command, id: &str, shows: bool) -> Ran {
        command.args(["--exact", id]);
        if shows {
            command.arg("--nocapture");
        }
        command
            .arg("--test-threads=1")
            .env("TMPDIR", &self.temporary.0)
            .current_dir(&self.working.0);
        let output = bounded(command, LIMIT);
        let ran = Ran::of(id, output, names_in(&self.named.0));
        assert_eq!(
            beside_profiles(&self.working.0),
            Vec::<String>::new(),
            "the working directory gained an entry\n{}",
            ran.shown
        );
        ran
    }

    /// `ran` runs the case `id` as [`Rooms::finished`] does, with `start` naming the start
    /// directory and each of `inputs` naming `input`.
    fn ran(&self, id: &str, shows: bool, start: &str, inputs: &[&str], input: &Path) -> Ran {
        let mut command = Command::new(std::env::current_exe().expect("the test executable"));
        command.env(start, &self.named.0);
        for name in inputs {
            command.env(name, input);
        }
        self.finished(command, id, shows)
    }

    /// `claimed` runs the case `id` as [`Rooms::ran`] does, with a token in the start directory.
    ///
    /// # Panics
    ///
    /// The start directory holds its token once the run has ended, or another directory stands
    /// at its path.
    fn claimed(&self, id: &str, start: &str, inputs: &[&str], input: &Path) -> Ran {
        let own = Own::of(&self.named.0);
        expect_child(&self.named.0);
        let ran = self.ran(id, false, start, inputs, input);
        assert!(own.taken_at(&self.named.0), "{}", ran.shown);
        ran
    }
}

/// The case must print one [`claimed_line`] for each child its own rows start, `claims` in all.
/// The case's variables point to an empty directory, so each claim counted here must come from a child.
pub(crate) fn runs_its_own_rows(
    module: &str,
    name: &str,
    start: &str,
    inputs: &[&str],
    claims: usize,
) {
    let id = case_id(module, name);
    let rooms = Rooms::new();
    let ran = rooms.ran(&id, true, start, inputs, &rooms.named.0);
    let stdout = ran.passed();
    assert_eq!(
        stdout.matches(&claimed_line(start)).count(),
        claims,
        "{}",
        ran.shown
    );
}

/// `passes_under` runs the case alone in a test executable that `/usr/bin/env` starts with
/// `options`, which set the signal state the case inherits.
///
/// # Panics
///
/// The case fails, or it ends past [`LIMIT`].
pub(crate) fn passes_under(module: &str, name: &str, options: &[&str]) {
    let id = case_id(module, name);
    let rooms = Rooms::new();
    let mut command = Command::new("/usr/bin/env");
    command
        .args(options)
        .arg(std::env::current_exe().expect("the test executable"));
    rooms.finished(command, &id, false).passed();
}

/// `role_needs_its_token` runs the role's case four times, each in directories of its own.
/// `usable` fills the input directory with what the role reads.
///
/// 1. An empty start directory and a missing input path: the case passes and leaves the start
///    directory empty.
/// 2. A start token and a missing path in the second run's input directory: the case claims the
///    token, exits with code 101, and prints `first_read`, the diagnostic from the role's first
///    read of the path.
/// 3. An empty start directory and the usable input: the case passes and leaves the input and the
///    start directory as they stood.
/// 4. A start token and the usable input: the case claims the token, passes, leaves the start
///    directory empty and changes the input. Runs 3 and 4 use separate directories that `usable`
///    fills, so run 4 shows that run 3 would see a role that ran.
pub(crate) fn role_needs_its_token(
    module: &str,
    name: &str,
    start: &str,
    inputs: &[&str],
    usable: &dyn Fn(&Path),
    first_read: &str,
) {
    let id = case_id(module, name);
    let rooms = Rooms::new();
    let absent = rooms.input.0.join("missing");
    let ran = rooms.ran(&id, false, start, inputs, &absent);
    ran.passed();
    assert_eq!(tree(&rooms.input.0).len(), 1, "{}", ran.shown);

    let rooms = Rooms::new();
    let absent = rooms.input.0.join("missing");
    let ran = rooms.claimed(&id, start, inputs, &absent);
    assert_eq!(tree(&rooms.input.0).len(), 1, "{}", ran.shown);
    assert_eq!(ran.output.status.code(), Some(101), "{}", ran.shown);
    assert!(ran.shown.contains(first_read), "{}", ran.shown);

    let rooms = Rooms::new();
    usable(&rooms.input.0);
    let stood = tree(&rooms.input.0);
    let ran = rooms.ran(&id, false, start, inputs, &rooms.input.0);
    ran.passed();
    assert_eq!(tree(&rooms.input.0), stood, "{}", ran.shown);

    let rooms = Rooms::new();
    usable(&rooms.input.0);
    let stood = tree(&rooms.input.0);
    let ran = rooms.claimed(&id, start, inputs, &rooms.input.0);
    ran.passed();
    assert_ne!(
        tree(&rooms.input.0),
        stood,
        "the role left its input as it stood\n{}",
        ran.shown
    );
}

const LEAVES: &str = "KESTRIKE_TOOLS_RESTART_LEAVES";
const LEAVES_NAME: &str = "KESTRIKE_TOOLS_RESTART_LEAVES_NAME";

/// A run passes its check of the working directory with a [`profile`] file there, and fails it
/// with the entry's name for any other file.
#[test]
fn a_run_s_working_directory_may_gain_a_profile_file_and_no_other_entry() {
    if started_again(LEAVES).is_some() {
        let name = std::env::var_os(LEAVES_NAME).expect("the role is given a name");
        assert!(crate::paths::single(&name), "{name:?} is one name");
        fs::File::create_new(&name).expect("the role creates its file");
        return;
    }
    let id = case_id(
        module_path!(),
        "a_run_s_working_directory_may_gain_a_profile_file_and_no_other_entry",
    );
    for (name, tolerated) in [
        ("default_11400714819323198485_0_4242.profraw", true),
        ("default_11400714819323198485_4242.profraw", false),
        ("default_marker_0_4242.profraw", false),
        ("default.profraw", false),
        ("default_1_2.profdata", false),
        ("left", false),
    ] {
        let rooms = Rooms::new();
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            rooms.claimed(&id, LEAVES, &[LEAVES_NAME], Path::new(name))
        }));
        let mut made = names_in(&rooms.working.0);
        made.retain(|entry| entry == name || !profile(entry.as_ref()));
        assert_eq!(made, [name], "the role made its file");
        match ran {
            Ok(ran) => {
                assert!(tolerated, "{name}: {}", ran.shown);
                ran.passed();
            }
            Err(payload) => {
                let message = payload
                    .downcast_ref::<String>()
                    .expect("the panic carries a formatted message");
                assert!(!tolerated, "{name}: {message}");
                assert!(
                    message.contains("the working directory gained an entry")
                        && message.contains(&format!("{name:?}")),
                    "{name}: {message}"
                );
            }
        }
    }
}

#[test]
fn a_profile_name_is_passed_over_for_a_regular_file_alone() {
    let scratch = Scratch::new("profiles");
    let at = |name: &str| scratch.0.join(name);
    fs::write(at("default_1_0_2.profraw"), "").expect("the file is written");
    fs::create_dir(at("default_3_0_4.profraw")).expect("the directory is made");
    std::os::unix::fs::symlink("default_1_0_2.profraw", at("default_5_0_6.profraw"))
        .expect("the link is made");
    assert_eq!(
        beside_profiles(&scratch.0),
        ["default_3_0_4.profraw", "default_5_0_6.profraw"]
    );
}

/// Each row is a regular file whose name differs from a profile file's in one part.
#[test]
fn a_profile_name_has_three_parts_of_digits_alone() {
    let scratch = Scratch::new("profile-names");
    let mut refused = vec![
        "default_1_0_+2.profraw",
        "default_1_0_.profraw",
        "default_1_0_2_3.profraw",
        "default_1_0_x.profraw",
        "default_1_2.profraw",
        "default_1__2.profraw",
        "default_1_x_2.profraw",
        "default__0_2.profraw",
        "default_x_0_2.profraw",
        "default_٣_0_2.profraw",
    ];
    for name in &refused {
        fs::write(scratch.0.join(name), "").expect("the file is written");
    }
    fs::write(scratch.0.join("default_7_0_8.profraw"), "").expect("the file is written");
    let raw = OsStr::from_bytes(b"default_1_0_\xff.profraw");
    fs::write(scratch.0.join(raw), "").expect("the file is written");
    let lossy = raw.to_string_lossy();
    refused.push(&lossy);
    refused.sort_unstable();
    assert_eq!(beside_profiles(&scratch.0), refused);
}

#[test]
fn the_input_s_listing_changes_with_a_file_s_bytes_its_mode_and_a_link_s_target() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("listing");
    let (file, link) = (scratch.0.join("below/file"), scratch.0.join("link"));
    fs::create_dir(scratch.0.join("below")).expect("the directory is made");
    fs::write(&file, "ab").expect("the file is written");
    std::os::unix::fs::symlink("below", &link).expect("the link is made");
    let stood = tree(&scratch.0);
    assert_eq!(stood.len(), 4, "the link's target is not walked: {stood:?}");
    assert_eq!(tree(&scratch.0), stood);
    fs::write(&file, "cd").expect("the file is rewritten");
    let rewritten = tree(&scratch.0);
    assert_ne!(rewritten, stood, "a rewrite of equal length");
    let mode = fs::metadata(&file).expect("the file has a status").mode();
    fs::set_permissions(&file, fs::Permissions::from_mode(mode ^ 0o100)).expect("the mode is set");
    let changed = tree(&scratch.0);
    assert_ne!(changed, rewritten, "a change of mode");
    fs::remove_file(&link).expect("the link is removed");
    std::os::unix::fs::symlink("below/file", &link).expect("the link is made");
    let retargeted = tree(&scratch.0);
    assert_ne!(retargeted, changed, "another target of the link");
    fs::remove_file(&link).expect("the link is removed");
    std::os::unix::fs::symlink("below/file/", &link).expect("the link is made");
    let trailed = tree(&scratch.0);
    assert_ne!(trailed, retargeted, "a trailing separator");
    fs::copy(&file, scratch.0.join("copy")).expect("the file is copied");
    fs::rename(scratch.0.join("copy"), &file).expect("the copy takes the file's name");
    let replaced = tree(&scratch.0);
    assert_ne!(replaced, trailed, "another file of equal bytes and mode");
    let modes = [0o700, 0o750].map(|mode| {
        fs::set_permissions(&scratch.0, fs::Permissions::from_mode(mode)).expect("the mode is set");
        tree(&scratch.0)
    });
    assert_ne!(modes[0], modes[1], "another mode of the directory itself");
}

const UNGUARDED: &str = "KESTRIKE_TOOLS_RESTART_UNGUARDED";
const GUARDED: &str = "KESTRIKE_TOOLS_RESTART_GUARDED";
const MARKED: &str = "KESTRIKE_TOOLS_RESTART_MARKED";

fn marks(directory: &std::ffi::OsStr) {
    fs::write(Path::new(directory).join("ran"), "").expect("the role writes its mark");
}

/// The role writes its mark without the token of its start, in a process that claims a token
/// from the directory [`MARKED`] names. The `ran` mark lets `role_needs_its_token` detect the
/// unguarded write on its third run, whose input directory [`unguarded_input`] fills.
#[test]
fn unguarded_role() {
    let Some(directory) = std::env::var_os(MARKED) else {
        return;
    };
    if started_again(UNGUARDED).is_some() || started_again(MARKED).is_some() {
        marks(&directory);
    }
}

fn unguarded_input(input: &Path) {
    expect_child(input);
}

/// The test executable runs [`unguarded_role`] alone with [`MARKED`] naming `directory`, and
/// `marked` returns the names the run leaves there.
fn marked(directory: &Path) -> Vec<String> {
    let rooms = Rooms::new();
    let id = case_id(module_path!(), "unguarded_role");
    rooms
        .ran(&id, false, UNGUARDED, &[MARKED], directory)
        .passed();
    names_in(directory)
}

/// The two runs differ in the token alone: the mark stands where the role's process claimed
/// one, and a directory without a token stays empty.
#[test]
fn the_unguarded_role_writes_its_mark_in_a_process_that_claimed_a_token_alone() {
    let unclaimed = Scratch::new("unmarked");
    assert_eq!(marked(&unclaimed.0), Vec::<String>::new());
    let claimed = Scratch::new("marked");
    expect_child(&claimed.0);
    assert_eq!(marked(&claimed.0), ["ran"]);
}

#[test]
fn guarded_role() {
    if started_again(GUARDED).is_some() {
        marks(&std::env::var_os(MARKED).expect("the role is given a directory"));
    }
}

const IDLE: &str = "KESTRIKE_TOOLS_RESTART_IDLE";

/// The role lists its input with the token of its start and writes nothing.
#[test]
fn idle_role() {
    if started_again(IDLE).is_some() {
        let directory = std::env::var_os(MARKED).expect("the role is given a directory");
        fs::read_dir(directory).expect("the role lists its input");
    }
}

/// The guard's fourth run fails a role that leaves its usable input as it stood.
#[test]
fn the_guard_fails_a_role_that_leaves_its_input_as_it_stood_with_its_token() {
    let failed = std::panic::catch_unwind(|| {
        let first_read = "the role lists its input";
        role_needs_its_token(
            module_path!(),
            "idle_role",
            IDLE,
            &[MARKED],
            &|_| {},
            first_read,
        );
    });
    let payload = failed.expect_err("the guard fails the idle role");
    let message = payload
        .downcast_ref::<String>()
        .expect("a formatted message");
    let run = "the role left its input as it stood\nrestart::guard::idle_role: exit status: 0";
    assert!(message.contains(run), "{message}");
}

#[test]
fn the_guard_fails_a_role_that_runs_without_a_token_where_its_input_exists() {
    let first_read = "the role writes its mark";
    role_needs_its_token(
        module_path!(),
        "guarded_role",
        GUARDED,
        &[MARKED],
        &|_| {},
        first_read,
    );
    let failed = std::panic::catch_unwind(|| {
        let name = "unguarded_role";
        role_needs_its_token(
            module_path!(),
            name,
            UNGUARDED,
            &[MARKED],
            &unguarded_input,
            first_read,
        );
    });
    let payload = failed.expect_err("the guard fails the unguarded role");
    let message = payload
        .downcast_ref::<String>()
        .expect("the panic carries a formatted message");
    assert!(
        message.contains("restart::guard::unguarded_role: exit status: 0")
            && message.contains("\"ran\""),
        "the third run names the role's mark in its input: {message}"
    );
}
