//! Under `CARGO_TARGET_TMPDIR`, each case creates a scratch directory of its own.
//!
//! Cargo creates `CARGO_TARGET_TMPDIR` and its parent, the target directory in Cargo's default
//! layout. When the umask governs creation of both directories, a umask of 002 lets the group write
//! both, and the guards of the tools and of the cases then refuse a scratch directory reached through
//! them. [`scratch_root`] clears the group and other write bits of those two directories, each where
//! the process's effective user owns it and its sticky bit is clear. Every directory above them keeps
//! its mode for the guards to judge.

use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use kestrike_tools::ownership::{SHARED, shared_directories};

use crate::pre_push_checks::push::{finished, fresh, probe, probe_to, spawn_with_input};
use crate::restart::{expect_child, started_again, unclaimed};

/// With these flags an open succeeds only where the last component itself is a directory.
const DIRECTORY: libc::c_int = libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;

/// The result of the process's one call of [`narrow`] on the scratch root.
static NARROWED: OnceLock<Result<(), String>> = OnceLock::new();

/// `scratch_root` returns the path `CARGO_TARGET_TMPDIR` names. The first call of a process passes it
/// to [`narrow`] and caches the result. If [`narrow`] returns an error, every call panics with that
/// error.
pub fn scratch_root() -> &'static Path {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"));
    if let Err(failure) = NARROWED.get_or_init(|| narrow(root)) {
        panic!("{failure}");
    }
    root
}

/// `prepared` holds once a call of [`scratch_root`] in this process has passed the root to [`narrow`]
/// and `NARROWED` has cached the result, including `Err`.
#[cfg(target_os = "linux")]
pub fn prepared() -> bool {
    NARROWED.get().is_some()
}

fn user() -> u32 {
    // SAFETY: `geteuid` takes no argument and always succeeds.
    unsafe { libc::geteuid() }
}

/// `narrowed` returns the replacement mode for a directory with owner `owner` and mode `mode` in a
/// process with effective user `user`: `(mode & 0o7777) & !SHARED` when `user` equals `owner`, a
/// [`SHARED`] bit is set and the sticky bit is clear. `None` keeps the directory's mode. A sticky
/// directory such as `/tmp` retains its write bits so other users can create entries. On a successful
/// mode change, the kernel clears the set-group-ID bit if the process lacks `CAP_FSETID` and the
/// directory's group matches neither its effective group nor a supplementary group.
fn narrowed(owner: u32, mode: u32, user: u32) -> Option<u32> {
    let mode = mode & 0o7777;
    (owner == user && mode & SHARED != 0 && mode & 0o1000 == 0).then_some(mode & !SHARED)
}

/// `narrow` creates `root` and its missing parents with mode 0755, which the umask masks. It opens
/// `root` with `O_NOFOLLOW` and its parent via `..` relative to that descriptor, since a second
/// lookup of `root` by name would follow a link placed there after the first. It sets on each
/// descriptor the mode [`narrowed`] gives for the process's effective user id, the id the kernel
/// compares with the owner at a mode change. Where another process renames `root` into another
/// directory between the two opens, `..` is that directory: `narrow` applies [`narrowed`] to it, and
/// the directory that `root`'s name stood in keeps its mode.
///
/// If opening `root` returns `ELOOP`, `ENOTDIR` or `EACCES`, `narrow` returns `Ok(())` before
/// changing any mode. If opening `..` returns one of them, `narrow` still applies [`narrowed`] to
/// `root`. A directory whose mode change returns `EPERM` or `EROFS` keeps its mode.
///
/// # Errors
///
/// `narrow` returns `Err` if directory creation or a metadata read fails, if an open fails with an
/// error other than `ELOOP`, `ENOTDIR` or `EACCES`, or if a mode change fails with an error other
/// than `EPERM` or `EROFS`. The text names the path, the step and the error.
fn narrow(root: &Path) -> Result<(), String> {
    narrow_between(root, || {})
}

/// `narrow_between` is [`narrow`] with `between` called once, after `root` opens and before the open
/// of `..` on that descriptor. If opening `root` fails, `narrow_between` returns before the call.
fn narrow_between(root: &Path, between: impl FnOnce()) -> Result<(), String> {
    let failed = |step: &str, error: io::Error| format!("{}: {step}: {error}", root.display());
    let kept = |error: &io::Error, codes: &[i32]| {
        let code = error.raw_os_error();
        code.is_some_and(|code| codes.contains(&code))
    };
    let unopened = [libc::ELOOP, libc::ENOTDIR, libc::EACCES];
    DirBuilder::new()
        .recursive(true)
        .mode(0o755)
        .create(root)
        .map_err(|error| failed("the scratch root is made", error))?;
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(DIRECTORY)
        .open(root);
    let directory = match opened {
        Ok(directory) => directory,
        Err(error) if kept(&error, &unopened) => return Ok(()),
        Err(error) => return Err(failed("the scratch root opens", error)),
    };
    between();
    let holder = match holder(&directory) {
        Ok(holder) => Some(holder),
        Err(error) if kept(&error, &unopened) => None,
        Err(error) => return Err(failed("the scratch root's holder opens", error)),
    };
    let both = [
        ("the scratch root", Some(&directory)),
        ("the scratch root's holder", holder.as_ref()),
    ];
    for (name, open) in both {
        let Some(open) = open else { continue };
        let status = open
            .metadata()
            .map_err(|error| failed(&format!("the status of {name} reads"), error))?;
        let Some(mode) = narrowed(status.uid(), status.mode(), user()) else {
            continue;
        };
        match open.set_permissions(Permissions::from_mode(mode)) {
            Err(error) if !kept(&error, &[libc::EPERM, libc::EROFS]) => {
                return Err(failed(&format!("the mode of {name} is set"), error));
            }
            _ => {}
        }
    }
    Ok(())
}

fn holder(directory: &File) -> io::Result<File> {
    // SAFETY: `directory` keeps the descriptor open, and `openat` accesses caller memory only to read
    // the NUL-terminated name. `DIRECTORY` selects the three-argument form of `openat`; `O_CREAT` and
    // `O_TMPFILE` are the flags with which `openat` reads a mode argument.
    let fd = unsafe { libc::openat(directory.as_raw_fd(), c"..".as_ptr(), DIRECTORY) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `openat` returned `fd` as a new open descriptor, which this value alone owns.
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// A directory of mode 0700 that the case made under a random name in the scratch root; drop removes it.
struct Own(PathBuf);

impl Own {
    /// The stand-ins below this directory get write bits for their group and for other users, so `new`
    /// panics if another user owns or can write to the scratch root's resolved path or an ancestor
    /// of it. The case's directory stands under that resolved path.
    fn new() -> Self {
        let root = fs::canonicalize(scratch_root()).expect("the scratch root resolves");
        let shared = shared_directories(&root).expect("the scratch lineage reads");
        assert!(
            shared.is_empty(),
            "another user owns or can write {shared:?}; run the tests under a private directory"
        );
        Self(fresh(&root, "scratch-support-"))
    }

    /// `directory` makes `name` below the case's directory and sets its mode to `mode`, whatever the
    /// umask.
    fn directory(&self, name: &str, mode: u32) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir(&path).expect("the directory is made");
        fs::set_permissions(&path, Permissions::from_mode(mode)).expect("the mode is set");
        path
    }
}

impl Drop for Own {
    fn drop(&mut self) {
        let removed = fs::remove_dir_all(&self.0);
        if !std::thread::panicking() {
            removed.expect("the case's directory is removed");
        }
    }
}

fn mode(path: &Path) -> u32 {
    let status = fs::symlink_metadata(path).expect("the entry's status reads");
    status.mode() & 0o7777
}

#[test]
fn narrowed_changes_the_mode_of_a_shared_directory_for_its_owner_alone() {
    for (owner, mode, user, after) in [
        (7, 0o40775, 7, Some(0o755)),
        (7, 0o40777, 7, Some(0o755)),
        (7, 0o40770, 7, Some(0o750)),
        (7, 0o40757, 7, Some(0o755)),
        (7, 0o42775, 7, Some(0o2755)),
        (0, 0o40775, 0, Some(0o755)),
        (7, 0o40775, 8, None),
        (0, 0o40775, 7, None),
        (7, 0o40775, 0, None),
        (7, 0o41777, 7, None),
        (7, 0o41775, 7, None),
        (7, 0o40755, 7, None),
        (7, 0o40700, 7, None),
    ] {
        assert_eq!(
            narrowed(owner, mode, user),
            after,
            "owner {owner}, mode {mode:o}, user {user}"
        );
    }
}

/// The assertion detects skipped narrowing when the effective user owns the root or its parent, that
/// directory has a group or other write bit set, and its sticky bit is clear.
#[test]
fn scratch_root_returns_a_root_and_a_parent_that_narrowed_leaves() {
    for path in [scratch_root().to_path_buf(), scratch_root().join("..")] {
        let status = fs::metadata(&path).expect("the directory's status reads");
        let left = narrowed(status.uid(), status.mode(), user());
        assert_eq!(left, None, "{}", path.display());
    }
}

#[test]
fn narrow_clears_the_shared_write_bits_of_the_root_and_of_its_holder_alone() {
    for (holder, root, after) in [
        (0o775, 0o775, (0o755, 0o755)),
        (0o777, 0o777, (0o755, 0o755)),
        (0o755, 0o770, (0o755, 0o750)),
        (0o1777, 0o775, (0o1777, 0o755)),
        (0o775, 0o1777, (0o755, 0o1777)),
        (0o755, 0o700, (0o755, 0o700)),
        (0o700, 0o755, (0o700, 0o755)),
    ] {
        let own = Own::new();
        let top = own.directory("top", 0o775);
        let above = own.directory("top/holder", holder);
        let at = own.directory("top/holder/root", root);
        narrow(&at).expect("the stand-in is narrowed");
        assert_eq!(
            (mode(&top), mode(&above), mode(&at)),
            (0o775, after.0, after.1),
            "a holder of {holder:o} and a root of {root:o}"
        );
    }
}

/// A directory without its owner's read bit fails an open for reading with `EACCES` in a process
/// that lacks both `CAP_DAC_READ_SEARCH` and `CAP_DAC_OVERRIDE`. For such a root `narrow` returns
/// before any mode change, and for such a holder it narrows the root alone. If `read_dir(unread)`
/// succeeds, the row prints a line, expects both opens to succeed and checks the modes `narrowed`
/// gives. Each row gives both directories mode 0700 before its assertion, so the drop can list them.
#[test]
fn narrow_keeps_the_modes_at_a_root_and_narrows_past_a_holder_that_refuse_an_open_for_reading() {
    for (holder, root, refused, opened) in [
        (0o775, 0o300, (0o775, 0o300), (0o755, 0o300)),
        (0o775, 0o320, (0o775, 0o320), (0o755, 0o300)),
        (0o300, 0o775, (0o300, 0o755), (0o300, 0o755)),
        (0o320, 0o775, (0o320, 0o755), (0o300, 0o755)),
    ] {
        let own = Own::new();
        let above = own.directory("holder", holder);
        let at = own.directory("holder/root", root);
        let unread = if root & 0o400 == 0 { &at } else { &above };
        let listed = fs::read_dir(unread).is_ok();
        let narrowing = narrow(&at);
        let after = (mode(&above), mode(&at));
        for path in [&above, &at] {
            fs::set_permissions(path, Permissions::from_mode(0o700)).expect("the mode is set");
        }
        if listed {
            println!("this process lists a directory of mode {holder:o} or {root:o}: both open");
        }
        assert_eq!(
            narrowing,
            Ok(()),
            "a holder of {holder:o} and a root of {root:o}"
        );
        assert_eq!(
            after,
            if listed { opened } else { refused },
            "a holder of {holder:o} and a root of {root:o}"
        );
    }
}

/// Narrowing the target directly clears its group write bit, confirming that the first call preserved
/// its mode because the root's name held a link.
#[test]
fn narrow_keeps_the_modes_where_the_root_is_a_link_and_fails_where_it_is_a_file() {
    let own = Own::new();
    let named = own.directory("named", 0o775);
    let holder = own.directory("holder", 0o775);
    let link = holder.join("root");
    symlink(&named, &link).expect("the link is made");
    narrow(&link).expect("the link is left");
    let status = fs::symlink_metadata(&link).expect("the link's status reads");
    assert!(status.is_symlink(), "the root is still a link");
    assert_eq!((mode(&named), mode(&holder)), (0o775, 0o775));
    narrow(&named).expect("the linked directory is narrowed");
    assert_eq!(mode(&named), 0o755);
    fs::write(holder.join("file"), "").expect("the file is written");
    let failure = narrow(&holder.join("file")).expect_err("a file at the root fails the create");
    assert!(
        failure.contains("file: the scratch root is made: "),
        "{failure}"
    );
    assert_eq!(mode(&holder), 0o775);
}

/// `changed` makes `holder/root`, `other` and `other/inner`, each of mode 0775, and calls
/// `narrow_between` on the root with `change` between its two opens. It returns the modes of
/// `holder`, `other`, `other/inner` and the root's directory, which `change` leaves at `at` below
/// the case's directory.
fn changed(change: impl FnOnce(&Path, &Path), at: &str) -> [u32; 4] {
    let own = Own::new();
    let holder = own.directory("holder", 0o775);
    let root = own.directory("holder/root", 0o775);
    let other = own.directory("other", 0o775);
    let inner = own.directory("other/inner", 0o775);
    narrow_between(&root, || change(&root, &other)).expect("the opened root is narrowed");
    [&holder, &other, &inner, &own.0.join(at)].map(|path| mode(path))
}

/// After the root opens, the callback renames it to `holder/kept` and puts a link to `other/inner`
/// at its name. `narrow` opens `..` on the root's descriptor, so it narrows `holder`. A lookup of
/// `..` through the root's name would narrow `other`, as the moved case below shows `changed` can
/// observe.
#[test]
fn narrow_opens_the_holder_on_the_root_s_descriptor_where_a_link_takes_the_root_s_name() {
    let linked = |root: &Path, other: &Path| {
        fs::rename(root, root.with_file_name("kept")).expect("the root is renamed");
        symlink(other.join("inner"), root).expect("the link is made");
    };
    assert_eq!(changed(linked, "holder/kept"), [0o755, 0o775, 0o775, 0o755]);
}

/// A root that moves into `other` after it opens has `other` as `..` of its descriptor. `narrow`
/// clears the group write bit on both `other` and the moved root, and `holder`, where the root's
/// name stood, keeps its mode.
#[test]
fn narrow_clears_the_write_bits_of_the_directory_a_root_moves_into_between_the_opens() {
    let moved = |root: &Path, other: &Path| {
        fs::rename(root, other.join("kept")).expect("the root is moved");
    };
    assert_eq!(changed(moved, "other/kept"), [0o775, 0o755, 0o775, 0o755]);
}

const MADE: &str = "KESTRIKE_TOOLS_SCRATCH_ROOT_MADE";

const UMASKS: &str =
    "narrow_makes_a_missing_root_and_its_parents_with_mode_0755_under_a_umask_of_002_and_of_022";

/// The umask case prints this prefix and a row's mask in octal once that row's assertions passed.
const ROW: &str = "the umask row passed: ";

/// Each row runs the case in a child process because changing the umask affects every thread in a
/// process. The child claims the token of the row's directory, which [`MADE`] names, and calls
/// `narrow` on a path below that directory. Its directory `probe`, made with mode 0777, shows the
/// child's umask.
#[test]
fn narrow_makes_a_missing_root_and_its_parents_with_mode_0755_under_a_umask_of_002_and_of_022() {
    if let Some(place) = started_again(MADE) {
        let probe = DirBuilder::new().mode(0o777).create(place.join("probe"));
        probe.expect("the probe is made");
        narrow(&place.join("first/second/root")).expect("the missing root is made");
        return;
    }
    let case = crate::case_id(module_path!(), UMASKS);
    for (mask, probe) in [(0o002, 0o775), (0o022, 0o755)] {
        let own = Own::new();
        #[cfg(target_os = "linux")]
        crate::pre_push_checks::row_place::clear_default_list(&own.0);
        expect_child(&own.0);
        let mut child =
            Command::new(std::env::current_exe().expect("the test executable is known"));
        child
            .args(["--exact", &case, "--test-threads", "1"])
            .env(MADE, &own.0);
        // SAFETY: the closure runs in the child before `execve` and calls `umask` alone, which is
        // async-signal-safe.
        unsafe {
            child.pre_exec(move || {
                libc::umask(mask);
                Ok(())
            })
        };
        let ran = finished(spawn_with_input(&mut child, ""));
        assert!(
            ran.code == Some(0) && ran.stdout.contains("1 passed") && !unclaimed(&own.0),
            "umask {mask:o}: {}{}",
            ran.stdout,
            ran.stderr
        );
        let made = ["probe", "first", "first/second", "first/second/root"];
        assert_eq!(
            made.map(|name| mode(&own.0.join(name)) & 0o777),
            [probe, 0o755, 0o755, 0o755],
            "umask {mask:o}"
        );
        println!("{ROW}{mask:o}");
    }
}

/// The directory [`MADE`] names holds no token here, so the started process runs the rows of the
/// umask case itself and its children take directories of their own. `passed` requires one passed
/// test and an empty directory; a process that took the child's part there would make `probe` and
/// `first` in it. Each row's line shows that the started process ran that row to its end.
#[cfg(target_os = "linux")]
#[test]
fn the_made_variable_over_a_directory_without_a_token_still_runs_the_umask_rows() {
    let ran = crate::restart::without_token(&crate::case_id(module_path!(), UMASKS), &[MADE]);
    let stdout = ran.passed();
    for mask in ["2", "22"] {
        let row = format!("{ROW}{mask}");
        assert!(
            stdout.lines().any(|line| line.ends_with(&row)),
            "{}",
            ran.shown
        );
    }
}

#[test]
fn the_guards_refuse_a_shared_root_until_narrow_clears_its_write_bits() {
    let own = Own::new();
    let root = own.directory("root", 0o775);
    let shared = shared_directories(&root).expect("the lineage reads");
    assert!(shared.contains(&root), "{shared:?}");
    let reached = format!(
        "is reached through {}, which is writable by its group or by other users and has no sticky bit",
        root.display()
    );
    let refused = probe(&root);
    assert_eq!(refused.code, Some(2), "{}", refused.stderr);
    assert!(refused.stderr.contains(&reached), "{}", refused.stderr);
    narrow(&root).expect("the stand-in is narrowed");
    let shared = shared_directories(&root).expect("the lineage reads");
    assert!(!shared.contains(&root), "{shared:?}");
    let passed = probe(&root);
    assert_eq!((passed.code, passed.stderr.as_str()), (Some(0), ""));
}

/// [`probe`] isolates the scratch-directory guard from the lookup of the Git executable. Naming
/// `origin` makes the tool attempt `git remote`, and the lookup fails before Git starts.
#[test]
fn the_probe_starts_no_git_command() {
    let own = Own::new();
    let root = own.directory("root", 0o755);
    let named = probe_to(&root, "origin");
    assert_eq!(named.code, Some(1), "{}", named.stderr);
    assert!(
        named.stderr.starts_with("pre-push-checks: git: "),
        "{}",
        named.stderr
    );
    let unnamed = probe(&root);
    assert_eq!(
        (unnamed.code, unnamed.stderr.as_str()),
        (Some(0), ""),
        "the probed tool started a Git command"
    );
}

/// A case file that read the variable itself could meet the root before a first call of
/// [`scratch_root`]. The cases under `measure` keep their own read: in a run that starts with the
/// write bits set they pass once another case has called [`scratch_root`], and a run of them alone
/// fails.
#[test]
fn this_file_alone_names_the_variable_of_the_root_in_a_string() {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    assert_eq!(
        readers(&tests, fs::DirEntry::file_type),
        Ok(vec![PathBuf::from("scratch_support.rs")]),
        "a case takes its scratch root from `scratch_support::scratch_root`"
    );
}

/// `readers` matches the quotation marks as part of the search, so a bare `CARGO_TARGET_TMPDIR`
/// identifier does not match.
const NAMED: &str = "\"CARGO_TARGET_TMPDIR\"";

/// `readers` returns, relative to `tests` and sorted, each regular `.rs` file below `tests` whose
/// text holds [`NAMED`]. It skips dot-prefixed entries, the `measure` subtree directly under
/// `tests`, and each entry `kind` reports as neither a directory nor a regular file.
///
/// # Errors
///
/// The text names the directory whose listing failed, or the entry whose type or text failed to
/// read, followed by the error.
fn readers(
    tests: &Path,
    kind: impl Fn(&fs::DirEntry) -> io::Result<fs::FileType>,
) -> Result<Vec<PathBuf>, String> {
    let failed = |path: &Path, error: io::Error| format!("{}: {error}", path.display());
    let mut readers = Vec::new();
    let mut pending = vec![tests.to_owned()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).map_err(|error| failed(&directory, error))? {
            let entry = entry.map_err(|error| failed(&directory, error))?;
            let path = entry.path();
            let below = path.strip_prefix(tests).expect("below tests/");
            let dotted = entry.file_name().as_encoded_bytes().starts_with(b".");
            if dotted || below == Path::new("measure") {
                continue;
            }
            let kind = kind(&entry).map_err(|error| failed(&path, error))?;
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() && path.extension().is_some_and(|extension| extension == "rs")
            {
                let text = fs::read_to_string(&path).map_err(|error| failed(&path, error))?;
                if text.contains(NAMED) {
                    readers.push(below.to_owned());
                }
            }
        }
    }
    readers.sort_unstable();
    Ok(readers)
}

/// Each skipped entry holds the text of the two reported files, so a scan that lost a skip
/// reports that entry; the links lead to a reported file and to its directory. The texts are the
/// fixture's own: a changed [`NAMED`] changes no file of the tree. The tree's dot-prefixed name
/// keeps a scan that starts above the case's directory out of it. Each row with a changed type
/// read has one entry at which the scan can fail, so its error is the same in any listing order.
#[test]
fn the_scan_reports_regular_rs_files_alone_and_names_the_entry_whose_type_read_fails() {
    let own = Own::new();
    let tree = own.directory(".tree", 0o700);
    for directory in ["sub", "sub/measure", ".dot", "measure"] {
        own.directory(&format!(".tree/{directory}"), 0o700);
    }
    let source = "let root = std::env::var(\"CARGO_TARGET_TMPDIR\");";
    let skipped = [".dotted.rs", ".dot/in.rs", "measure/in.rs", "named.txt"];
    for file in ["sub/named.rs", "sub/measure/in.rs"].iter().chain(&skipped) {
        fs::write(tree.join(file), source).expect("the file is written");
    }
    let unnamed = "CARGO_TARGET_TMPDIR \"XCARGO_TARGET_TMPDIR\" \"CARGO_TARGET_TMPDIR_X\"";
    fs::write(tree.join("plain.rs"), unnamed).expect("the file is written");
    symlink(tree.join("sub/named.rs"), tree.join("link.rs")).expect("the link is made");
    symlink(tree.join("sub"), tree.join("linked")).expect("the link is made");
    let reported = Ok(["sub/measure/in.rs", "sub/named.rs"]
        .map(PathBuf::from)
        .to_vec());
    assert_eq!(readers(&tree, fs::DirEntry::file_type), reported);
    let typed = |name: &'static str, kind: fn() -> io::Result<fs::FileType>| {
        move |entry: &fs::DirEntry| match entry.file_name().to_str() {
            Some(entry) if entry == name => kind(),
            _ => entry.file_type(),
        }
    };
    let failed = |name: &str, code: i32| {
        let error = io::Error::from_raw_os_error(code);
        Err(format!("{}: {error}", tree.join(name).display()))
    };
    fs::write(tree.join("device.rs"), source).expect("the file is written");
    let device = || fs::metadata("/dev/null").map(|status| status.file_type());
    assert_eq!(
        readers(&tree, typed("device.rs", device)),
        reported,
        "an entry whose type is neither a directory nor a regular file is skipped"
    );
    fs::remove_file(tree.join("device.rs")).expect("the file is removed");
    let unread = || Err(io::Error::from_raw_os_error(libc::EIO));
    assert_eq!(
        readers(&tree, typed("sub", unread)),
        failed("sub", libc::EIO)
    );
    let directory = || fs::metadata("/").map(|status| status.file_type());
    assert_eq!(
        readers(&tree, typed("plain.rs", directory)),
        failed("plain.rs", libc::ENOTDIR),
        "a failed listing names the directory it listed"
    );
    fs::write(tree.join("sub/bytes.rs"), [0xff]).expect("the file is written");
    let text = readers(&tree, fs::DirEntry::file_type).expect_err("the bytes are no UTF-8 text");
    let file = format!("{}: ", tree.join("sub/bytes.rs").display());
    assert!(text.starts_with(&file), "{text}");
}

/// The stand-in writes `ran` beside itself, so the same script works across case directories.
pub const MARK: &str = "echo ran > \"${0%/*}/ran\"";

/// SIGXFSZ's bit in a `SigIgn` mask of `/proc/<pid>/status`.
pub const FILE_SIZE: u64 = 1 << (libc::SIGXFSZ - 1);

/// `executable_on` panics when no entry of `path` holds a regular file named `program` that this
/// process may execute.
pub fn executable_on(program: &str, path: &std::ffi::OsStr) -> PathBuf {
    let found = std::env::split_paths(path)
        .map(|directory| directory.join(program))
        .find(|candidate| {
            fs::metadata(candidate).is_ok_and(|status| status.is_file()) && runnable(candidate)
        })
        .unwrap_or_else(|| panic!("an executable {program} stands on {path:?}"));
    std::path::absolute(&found).expect("the program's path is made absolute")
}

/// `searched` is the file that `execvp` starts for the bare name `program` in a child whose
/// environment is `env`: [`executable_on`] over the last `PATH` of `env`, or over `/bin:/usr/bin`,
/// the C library's search, where `env` holds none. Each entry of that `PATH` must be absolute,
/// since a relative entry reads against the child's directory and this search against the test
/// process's.
///
/// A helper that starts one program again and again starts the returned path in the name's place:
/// the standard library starts a bare name under a replaced `PATH` through `fork`, whose cost grows
/// with the resident memory of the test process, and a path through `posix_spawn`.
///
/// `searched` panics where [`executable_on`] does.
pub fn searched(program: &str, env: &[(std::ffi::OsString, std::ffi::OsString)]) -> PathBuf {
    let path = env
        .iter()
        .rev()
        .find(|(name, _)| name == "PATH")
        .map_or(std::ffi::OsStr::new("/bin:/usr/bin"), |(_, value)| {
            value.as_os_str()
        });
    executable_on(program, path)
}

/// `runnable` holds for a path that this process may execute, judged by its effective user and
/// groups.
pub fn runnable(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(name) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `name` is a NUL-terminated string that outlives the call, and `faccessat` takes its other
    // three arguments by value.
    unsafe { libc::faccessat(libc::AT_FDCWD, name.as_ptr(), libc::X_OK, libc::AT_EACCESS) == 0 }
}

/// The stand-in runs `record` and then becomes the program whose path the environment variable
/// `delegate` holds. When `interpreter` is false, the script starts with `record`, so direct execution
/// fails with `ENOEXEC` if `record` starts with an ordinary shell command.
pub fn delegating(interpreter: bool, record: &str, delegate: &str) -> String {
    let line = if interpreter { "#!/bin/sh\n" } else { "" };
    format!("{line}{record}\nexec \"${delegate}\" \"$@\"\n")
}

/// A stand-in's line that appends `name` and the stand-in's own `SigIgn` mask to the file `ignored`
/// beside the stand-in. The mask is the shell's, which inherits each ignored signal across `exec`.
pub fn mask_record(name: &str) -> String {
    format!(
        "echo \"{name} $(awk '/^SigIgn:/ {{ print $2 }}' /proc/$$/status)\" >> \"${{0%/*}}/ignored\""
    )
}

pub fn ignored_masks(directory: &Path, name: &str) -> Vec<u64> {
    let log = directory.join("ignored");
    fs::read_to_string(&log)
        .unwrap_or_else(|error| panic!("{}: {error}", log.display()))
        .lines()
        .filter_map(|line| line.strip_prefix(name)?.strip_prefix(' '))
        .map(|mask| u64::from_str_radix(mask, 16).expect("a SigIgn mask is hexadecimal"))
        .collect()
}

/// `ignoring_file_size` removes the record beside `wrapper`, starts `wrapper` under a shell that
/// ignores SIGXFSZ, and returns SIGXFSZ's bit of each mask that start recorded. A result of
/// [`FILE_SIZE`] alone shows that the wrapper's record detects an inherited ignored disposition.
pub fn ignoring_file_size(wrapper: &Path, delegate: &str, real: &Path) -> Vec<u64> {
    let directory = wrapper.parent().expect("the wrapper stands in a directory");
    fs::remove_file(directory.join("ignored")).expect("the record is removed");
    let name = wrapper
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .expect("the wrapper has a UTF-8 name");
    let ignoring = Command::new("/bin/sh")
        .args(["-c", "trap '' XFSZ; exec \"$0\" --version"])
        .arg(wrapper)
        .env(delegate, real)
        .output()
        .expect("the wrapper runs");
    assert!(ignoring.status.success(), "{ignoring:?}");
    ignored_masks(directory, name)
        .iter()
        .map(|mask| mask & FILE_SIZE)
        .collect()
}
