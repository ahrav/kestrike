//! In each restarting unit test, a role runs only after its process claims the token for its start.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::bounded::bounded;
use super::case_id;
use super::claimed_line;
use super::own::Own;
use super::ran::Ran;
use super::token::{claimed, expect_child, started_again};
use crate::paths::tests::{Scratch, names_in};

const LIMIT: Duration = Duration::from_secs(120);

/// `profile` returns `true` for a name the profile runtime writes under the prefix `default_`:
/// one, two or three parts joined by `_`, each one or more ASCII digits, and the suffix
/// `.profraw`. A build instrumented for coverage whose environment names no profile file writes
/// `default_<signature>_<pool>_<pid>.profraw` into its working directory, by the pattern
/// `default_%m_%p.profraw`, where `%m` expands to the binary's signature and the pool's index. A
/// build made with `-C profile-generate` and no path writes `default_<signature>_<pool>.profraw`,
/// and a runner's pattern `default_%p.profraw` gives `default_<pid>.profraw`.
fn profile(name: &OsStr) -> bool {
    let parts = name.as_bytes().strip_prefix(b"default_");
    let Some(parts) = parts.and_then(|rest| rest.strip_suffix(b".profraw")) else {
        return false;
    };
    let numbers: Vec<&[u8]> = parts.split(|&byte| byte == b'_').collect();
    let number = |part: &&[u8]| !part.is_empty() && part.iter().all(u8::is_ascii_digit);
    (1..=3).contains(&numbers.len()) && numbers.iter().all(number)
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

/// The mode, device and inode numbers of a status.
fn identity(status: &fs::Metadata) -> [u64; 3] {
    [status.mode().into(), status.dev(), status.ino()]
}

/// A directory's identity and the name of the first entry it lists.
type Seen = ([u64; 3], Option<OsString>);

/// `root` opens `directory` once, refusing a link at its name, and reads through the descriptor
/// the directory's identity and the name of the first entry it lists.
fn root(directory: &Path) -> io::Result<(fs::File, Seen)> {
    use std::os::unix::fs::OpenOptionsExt;
    let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    let mut options = fs::OpenOptions::new();
    let held = options.read(true).custom_flags(flags).open(directory)?;
    let own = held.metadata().expect("an open directory has a status");
    let listed = format!("/proc/self/fd/{}", held.as_raw_fd());
    let first = fs::read_dir(listed).expect("a directory lists").next();
    let first = first.map(|entry| entry.expect("a directory lists").file_name());
    Ok((held, (identity(&own), first)))
}

/// `pinned` opens `directory` and each entry that `listed` names, without following a link and
/// without reading the entry, and holds that each opened entry has the identity its row records.
/// While the returned descriptors stand open, the file system gives the inode number of none of
/// these entries to another file.
fn pinned(directory: &Path, listed: &[(PathBuf, [u64; 3], Holds)]) -> Vec<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let flags = libc::O_PATH | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    let open = |row: &(PathBuf, [u64; 3], Holds)| {
        let path = directory.join(&row.0);
        let mut options = fs::OpenOptions::new();
        let held = options.read(true).custom_flags(flags).open(&path);
        let held = held.unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let status = held.metadata().expect("an open entry has a status");
        assert_eq!(identity(&status), row.1, "{}", path.display());
        held
    };
    listed.iter().map(open).collect()
}

/// `tree` lists `directory` under an empty path and each entry below it by its path from there,
/// with its mode, device and inode numbers and what it holds, in ascending order. It reads each
/// name as the directory gives it, and walks from the descriptor that [`root`] opened.
fn tree(directory: &Path) -> Vec<(PathBuf, [u64; 3], Holds)> {
    let (held, own) = root(directory).expect("the input's directory opens");
    let base = PathBuf::from(format!("/proc/self/fd/{}", held.as_raw_fd()));
    let mut listed = vec![(PathBuf::new(), own.0, Holds::Directory)];
    let mut pending = vec![base.clone()];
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
                .strip_prefix(&base)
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
    /// The scratch that holds `input` and the directory [`beside`] it.
    _around: Scratch,
}

impl Rooms {
    fn new() -> Self {
        let around = Scratch::new("input");
        Self {
            named: Scratch::new("named"),
            input: Scratch::under(&around.0, "input"),
            working: Scratch::new("working"),
            temporary: Scratch::new("temporary"),
            _around: around,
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
/// `options`. `env` takes each word as an option of its own, such as `--ignore-signal=CHLD`, or as
/// a `NAME=VALUE` assignment, and the case inherits the signal state and the variables they set.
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
///    directory empty, and the directory of the missing path stands empty as it stood.
///    The guard holds that directory open across each of runs 1 and 2 ([`root`]).
/// 2. A start token and a missing path in the second run's input directory: the case claims the
///    token, exits with code 101, and prints `first_read`, the diagnostic from the role's first
///    read of the path, and the directory of the missing path stands empty as it stood.
/// 3. An empty start directory and the usable input: the case passes and leaves the input and the
///    start directory as they stood. The guard holds each listed entry open across runs 3 and 4
///    ([`pinned`]), so an entry made during the run has another inode number.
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
    role_checked(module, name, start, inputs, usable, first_read, &|_, _| {});
}

const LEFT: &str = "the run changed the directory of its missing input";
const CHANGED: &str = "the role changed its input without the token of its start";

/// `role_checked` is [`role_needs_its_token`] with `behind` called behind each of the first two
/// runs, ahead of the look at the missing path's directory, with the run's number and that path.
/// `behind` may take that directory, the input's scratch, from its name by hand, so the input
/// gives its path up first: the scratch around it removes whatever then stands there.
fn role_checked(
    module: &str,
    name: &str,
    start: &str,
    inputs: &[&str],
    usable: &dyn Fn(&Path),
    first_read: &str,
    behind: &dyn Fn(usize, &Path),
) {
    let id = case_id(module, name);
    let left = |input: &Path| root(input).ok().map(|now| now.1);
    let mut rooms = Rooms::new();
    let (absent, stood) = (rooms.input.0.join("missing"), root(&rooms.input.0));
    let ran = rooms.ran(&id, false, start, inputs, &absent);
    ran.passed();
    rooms.input.disowned();
    behind(1, &absent);
    let stood = Some(stood.expect("the missing input's directory opened").1);
    assert_eq!(left(&rooms.input.0), stood, "{LEFT}\n{}", ran.shown);

    let mut rooms = Rooms::new();
    let (absent, stood) = (rooms.input.0.join("missing"), root(&rooms.input.0));
    let ran = rooms.claimed(&id, start, inputs, &absent);
    rooms.input.disowned();
    behind(2, &absent);
    let stood = Some(stood.expect("the missing input's directory opened").1);
    assert_eq!(left(&rooms.input.0), stood, "{LEFT}\n{}", ran.shown);
    assert_eq!(ran.output.status.code(), Some(101), "{}", ran.shown);
    assert!(ran.shown.contains(first_read), "{}", ran.shown);

    let rooms = Rooms::new();
    usable(&rooms.input.0);
    let stood = tree(&rooms.input.0);
    let held = pinned(&rooms.input.0, &stood);
    let ran = rooms.ran(&id, false, start, inputs, &rooms.input.0);
    ran.passed();
    assert_eq!(tree(&rooms.input.0), stood, "{CHANGED}\n{}", ran.shown);
    drop(held);

    let rooms = Rooms::new();
    usable(&rooms.input.0);
    let stood = tree(&rooms.input.0);
    let _held = pinned(&rooms.input.0, &stood);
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
/// `LLVM_PROFILE_FILE` keeps the role's own profile outside the working directory.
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
        ("default_11400714819323198485_0.profraw", true),
        ("default_4242.profraw", true),
        ("default_marker_0_4242.profraw", false),
        ("default.profraw", false),
        ("default_1_0_2.profdata", false),
        ("left", false),
    ] {
        let rooms = Rooms::new();
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut role = Command::new(std::env::current_exe().expect("the test executable"));
            role.env(LEAVES, &rooms.named.0).env(LEAVES_NAME, name);
            role.env("LLVM_PROFILE_FILE", rooms.temporary.0.join("role.profraw"));
            expect_child(&rooms.named.0);
            rooms.finished(role, &id, false)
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
fn a_profile_name_has_one_to_three_parts_of_digits_alone() {
    let scratch = Scratch::new("profile-names");
    let mut refused = vec![
        "default_1_0_+2.profraw",
        "default_1_0_.profraw",
        "default_1_0_2_3.profraw",
        "default_1_0_x.profraw",
        "default_.profraw",
        "default_1__2.profraw",
        "default_1_x_2.profraw",
        "default__0_2.profraw",
        "default_x_0_2.profraw",
        "default_x.profraw",
        "default_1_x.profraw",
        "default_x_0.profraw",
        "default_٣_0_2.profraw",
    ];
    for name in &refused {
        fs::write(scratch.0.join(name), "").expect("the file is written");
    }
    for passed in [
        "default_7_0_8.profraw",
        "default_7_0.profraw",
        "default_8.profraw",
    ] {
        fs::write(scratch.0.join(passed), "").expect("the file is written");
    }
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
    let own = fs::symlink_metadata(&scratch.0).expect("the directory has a status");
    let own = [own.mode().into(), own.dev(), own.ino()];
    assert_eq!(stood[0], (PathBuf::new(), own, Holds::Directory));
    let target = |listed: &[(PathBuf, [u64; 3], Holds)], to: &str| {
        let link = listed.iter().find(|row| row.0 == Path::new("link"));
        assert_eq!(link.map(|row| &row.2), Some(&Holds::Link(to.into())));
    };
    target(&stood, "below");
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
    target(&retargeted, "below/file");
    fs::remove_file(&link).expect("the link is removed");
    std::os::unix::fs::symlink("below/file/", &link).expect("the link is made");
    let trailed = tree(&scratch.0);
    assert_ne!(trailed, retargeted, "a trailing separator");
    target(&trailed, "below/file/");
    let held = pinned(&scratch.0, &trailed);
    fs::copy(&file, scratch.0.join("copy")).expect("the file is copied");
    fs::rename(scratch.0.join("copy"), &file).expect("the copy takes the file's name");
    let replaced = tree(&scratch.0);
    assert_ne!(replaced, trailed, "another file of equal bytes and mode");
    let listed = trailed
        .iter()
        .position(|row| row.0 == Path::new("below/file"));
    let at = listed.expect("the file is listed");
    let pin = held[at].metadata().expect("a held entry has a status");
    let stands = (pin.nlink(), pin.ino());
    assert_eq!(
        stands,
        (0, trailed[at].1[2]),
        "the replaced file stays held"
    );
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

/// The directory beside `directory` that holds the unguarded role's second token.
fn beside(directory: &Path) -> PathBuf {
    directory.with_extension("token")
}

/// The role writes its mark without the token of its start, in a process that claims a token
/// from the directory [`beside`] the one [`MARKED`] names, and removes that directory. The `ran`
/// mark is then the one change that `role_needs_its_token` meets in its third run's input,
/// beside which [`unguarded_input`] plants the token.
#[test]
fn unguarded_role() {
    let Some(directory) = std::env::var_os(MARKED) else {
        return;
    };
    if authorized(&directory, UNGUARDED) {
        marks(&directory);
    }
}

/// `authorized` returns `true` in a process that claims the token [`beside`] `directory`, whose
/// directory it then removes, or the token of the start that `start` names. It claims each of
/// the two that stands.
fn authorized(directory: &OsStr, start: &str) -> bool {
    let by = beside(Path::new(directory));
    let planted = claimed(by.clone().into_os_string()).is_some();
    if planted {
        fs::remove_dir(&by).expect("the token's directory is removed");
    }
    let started = started_again(start).is_some();
    planted || started
}

const REPLACING: &str = "KESTRIKE_TOOLS_RESTART_REPLACING";

/// The role removes the file `file` of its input and writes it again with equal bytes and the
/// mode 0600, in a process that [`authorized`] admits.
#[test]
fn replacing_role() {
    use std::os::unix::fs::PermissionsExt;
    let Some(directory) = std::env::var_os(MARKED) else {
        return;
    };
    if authorized(&directory, REPLACING) {
        let file = Path::new(&directory).join("file");
        let bytes = fs::read(&file).expect("the role reads its file");
        fs::remove_file(&file).expect("the file is removed");
        fs::write(&file, bytes).expect("the file is written again");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("the mode is set");
    }
}

/// The guard's third run fails a role that replaces a file of its input by an equal copy.
#[test]
fn the_guard_fails_a_role_that_replaces_a_file_by_an_equal_copy_without_its_token() {
    use std::os::unix::fs::PermissionsExt;
    let usable = |input: &Path| {
        let file = input.join("file");
        fs::write(&file, "ab").expect("the file is written");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("the mode is set");
        unguarded_input(input);
    };
    let failed = std::panic::catch_unwind(|| {
        let first_read = "the role reads its file";
        role_needs_its_token(
            module_path!(),
            "replacing_role",
            REPLACING,
            &[MARKED],
            &usable,
            first_read,
        );
    });
    let payload = failed.expect_err("the guard fails the replacing role");
    let message = payload
        .downcast_ref::<String>()
        .expect("a formatted message");
    assert!(message.contains(CHANGED), "{message}");
}

/// `unguarded_input` makes the directory [`beside`] `input` with mode 0700 and a token in it.
fn unguarded_input(input: &Path) {
    use std::os::unix::fs::DirBuilderExt;
    let by = beside(input);
    let made = fs::DirBuilder::new().mode(0o700).create(&by);
    made.expect("the token's directory is made");
    expect_child(&by);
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
    let around = Scratch::new("marked");
    let claimed = Scratch::under(&around.0, "input");
    unguarded_input(&claimed.0);
    assert_eq!(marked(&claimed.0), ["ran"]);
    assert!(fs::symlink_metadata(beside(&claimed.0)).is_err());
}

#[test]
fn a_control_role_claims_the_token_beside_its_input_and_the_token_of_its_start() {
    let rooms = Rooms::new();
    unguarded_input(&rooms.input.0);
    let id = case_id(module_path!(), "unguarded_role");
    let ran = rooms.claimed(&id, UNGUARDED, &[MARKED], &rooms.input.0);
    ran.passed();
    assert_eq!(names_in(&rooms.input.0), ["ran"]);
    assert!(fs::symlink_metadata(beside(&rooms.input.0)).is_err());
}

/// The plant `""` replaces the directory of the missing input by another of mode 0700, whose
/// inode number differs while the guard holds the first one open, and `"/"` or `"x"` by a link.
#[test]
fn the_guard_fails_a_run_that_leaves_an_entry_beside_its_missing_input() {
    use std::os::unix::fs::{DirBuilderExt, symlink};
    let private = |at: &Path| fs::DirBuilder::new().mode(0o700).create(at);
    let rows = [1, 2].map(|run| ["missing", "left", "", "/", "x"].map(|name| (run, name)));
    for (run, name) in rows.into_iter().flatten() {
        let plant = |at: usize, absent: &Path| {
            let directory = absent.parent().expect("the missing path has a directory");
            let put = match name {
                _ if at != run => Ok(()),
                "" => fs::remove_dir(directory).and_then(|()| private(directory)),
                "/" | "x" => fs::remove_dir(directory).and_then(|()| symlink(name, directory)),
                _ => private(&directory.join(name)),
            };
            put.expect("the plant is put");
        };
        let failed = std::panic::catch_unwind(|| {
            let first_read = "the role writes its mark";
            role_checked(
                module_path!(),
                "guarded_role",
                GUARDED,
                &[MARKED],
                &|_| {},
                first_read,
                &plant,
            );
        });
        let payload = failed.expect_err("the guard fails the run");
        let message = payload
            .downcast_ref::<String>()
            .expect("a formatted message");
        assert!(
            message.contains(LEFT) && (name.len() < 2 || message.contains(&format!("{name:?}"))),
            "{run}: {message}"
        );
    }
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
