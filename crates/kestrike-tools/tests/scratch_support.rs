//! Under `CARGO_TARGET_TMPDIR`, each case creates a scratch directory of its own.
//!
//! Cargo makes `CARGO_TARGET_TMPDIR` and its parent, the target directory, with the mode the run's
//! umask leaves, so under a umask of 002 the group can write both, and the guards of the tools and of
//! the cases then refuse a scratch directory reached through them. [`scratch_root`] clears the group and
//! other write bits of those two directories, each where the process's effective user owns it and its
//! sticky bit is clear. Every other directory keeps its mode for the guards to judge.

use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use kestrike_tools::ownership::{SHARED, shared_directories};
use kestrike_tools::temp_dir::make_temp_dir;

/// With these flags an open succeeds only where the last component itself is a directory.
const DIRECTORY: libc::c_int = libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;

/// `scratch_root` returns the path `CARGO_TARGET_TMPDIR` names. The first call of a process passes it
/// to [`narrow`]. Each call returns the path after [`narrow`] completes.
pub fn scratch_root() -> &'static Path {
    static NARROWED: OnceLock<()> = OnceLock::new();
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"));
    NARROWED.get_or_init(|| narrow(root));
    root
}

/// `narrowed` returns the replacement mode for a directory with owner `owner` and mode `mode` in a
/// process with effective user `user`: `(mode & 0o7777) & !SHARED` when `user` equals `owner`, a
/// [`SHARED`] bit is set and the sticky bit is clear. `None` keeps the directory's mode.
fn narrowed(owner: u32, mode: u32, user: u32) -> Option<u32> {
    let mode = mode & 0o7777;
    (owner == user && mode & SHARED != 0 && mode & 0o1000 == 0).then_some(mode & !SHARED)
}

/// `narrow` creates `root` and its missing parents with mode 0755, which the umask masks. It opens
/// `root` with `O_NOFOLLOW` and the directory that holds it as the entry `..` of that descriptor, and
/// sets on each descriptor the mode [`narrowed`] gives for the process's effective user id, the id the
/// kernel compares with the owner at a mode change. If opening `root` fails with `ELOOP`, `ENOTDIR` or
/// `EACCES`, `narrow` returns before changing a mode. If opening `..` fails with one of those errors,
/// `narrow` still applies [`narrowed`] to `root`.
///
/// # Panics
///
/// `narrow` panics on a failed create, status read or mode change, and on an open that fails with an
/// error other than those three.
fn narrow(root: &Path) {
    let failed = |step: &str, error: io::Error| -> ! {
        panic!("{}: {step}: {error}", root.display());
    };
    let kept = |error: &io::Error| {
        matches!(
            error.raw_os_error(),
            Some(libc::ELOOP | libc::ENOTDIR | libc::EACCES)
        )
    };
    if let Err(error) = DirBuilder::new().recursive(true).mode(0o755).create(root) {
        failed("the scratch root is made", error);
    }
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(DIRECTORY)
        .open(root);
    let directory = match opened {
        Ok(directory) => directory,
        Err(error) if kept(&error) => return,
        Err(error) => failed("the scratch root opens", error),
    };
    let holder = match holder(&directory) {
        Ok(holder) => Some(holder),
        Err(error) if kept(&error) => None,
        Err(error) => failed("the directory that holds the scratch root opens", error),
    };
    // SAFETY: `geteuid` takes no argument and always succeeds.
    let user = unsafe { libc::geteuid() };
    for open in std::iter::once(&directory).chain(&holder) {
        let set =
            open.metadata()
                .and_then(|status| match narrowed(status.uid(), status.mode(), user) {
                    Some(mode) => open.set_permissions(Permissions::from_mode(mode)),
                    None => Ok(()),
                });
        if let Err(error) = set {
            failed(
                "the mode of the scratch root or of its holder is set",
                error,
            );
        }
    }
}

fn holder(directory: &File) -> io::Result<File> {
    // SAFETY: `directory` keeps the descriptor open, and `openat` accesses caller memory only to read
    // the NUL-terminated name.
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
    fn new() -> Self {
        let made = make_temp_dir("scratch-support-", scratch_root());
        Self(made.expect("the case's directory is made"))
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
        narrow(&at);
        assert_eq!(
            (mode(&top), mode(&above), mode(&at)),
            (0o775, after.0, after.1),
            "a holder of {holder:o} and a root of {root:o}"
        );
    }
}

/// The second call names the linked directory itself and clears its bits, so the first call kept the
/// mode because the root's name held a link.
#[test]
fn narrow_keeps_the_modes_where_the_root_is_a_link() {
    let own = Own::new();
    let named = own.directory("named", 0o775);
    let holder = own.directory("holder", 0o775);
    let link = holder.join("root");
    symlink(&named, &link).expect("the link is made");
    narrow(&link);
    let status = fs::symlink_metadata(&link).expect("the link's status reads");
    assert!(status.is_symlink(), "the root is still a link");
    assert_eq!((mode(&named), mode(&holder)), (0o775, 0o775));
    narrow(&named);
    assert_eq!(mode(&named), 0o755);
}

const MADE: &str = "KESTRIKE_TOOLS_SCRATCH_ROOT_MADE";

/// The umask belongs to the whole process, so each row starts this case in a child of the row's umask;
/// the child calls `narrow` on the path [`MADE`] names.
#[test]
fn narrow_makes_a_missing_root_and_its_parents_with_mode_0755_under_a_umask_of_002_and_of_022() {
    if let Some(root) = std::env::var_os(MADE) {
        narrow(Path::new(&root));
        return;
    }
    let case = crate::case_id(
        module_path!(),
        "narrow_makes_a_missing_root_and_its_parents_with_mode_0755_under_a_umask_of_002_and_of_022",
    );
    for mask in [0o002, 0o022] {
        let own = Own::new();
        let root = own.0.join("first/second/root");
        let mut child =
            Command::new(std::env::current_exe().expect("the test executable is known"));
        child
            .args(["--exact", &case, "--test-threads", "1"])
            .env(MADE, &root)
            .stdin(Stdio::null());
        // SAFETY: the closure runs in the child before `execve` and calls `umask` alone, which is
        // async-signal-safe.
        unsafe {
            child.pre_exec(move || {
                libc::umask(mask);
                Ok(())
            })
        };
        let ran = child.output().expect("the test executable starts");
        let stdout = String::from_utf8_lossy(&ran.stdout);
        assert!(
            ran.status.success() && stdout.contains("1 passed"),
            "umask {mask:o}: {stdout}{}",
            String::from_utf8_lossy(&ran.stderr)
        );
        let made = ["first", "first/second", "first/second/root"];
        assert_eq!(
            made.map(|name| mode(&own.0.join(name)) & 0o777),
            [0o755; 3],
            "umask {mask:o}"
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
    let refusal = crate::pre_push_checks::push::refusal(&root).expect("the tool refuses the root");
    assert!(refusal.contains(&reached), "{refusal}");
    narrow(&root);
    let shared = shared_directories(&root).expect("the lineage reads");
    assert!(!shared.contains(&root), "{shared:?}");
    assert_eq!(crate::pre_push_checks::push::refusal(&root), None);
}

/// A case file that read the variable itself could meet the root before a first call of
/// [`scratch_root`]. The cases under `measure` keep their own read.
#[test]
fn this_file_alone_reads_the_variable_that_names_the_root() {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let read = concat!("env!(\"CARGO_TARGET_", "TMPDIR\")");
    let mut readers = Vec::new();
    let mut pending = vec![tests.clone()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).expect("a directory of cases lists") {
            let entry = entry.expect("a directory of cases lists");
            let path = entry.path();
            let below = path
                .strip_prefix(&tests)
                .expect("the entry is below tests/");
            if entry.file_type().expect("the entry's type reads").is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs")
                && !below.starts_with("measure")
                && fs::read_to_string(&path)
                    .expect("a case file reads")
                    .contains(read)
            {
                readers.push(below.to_owned());
            }
        }
    }
    assert_eq!(
        readers,
        [Path::new("scratch_support.rs")],
        "a case takes its scratch root from `scratch_support::scratch_root`"
    );
}
