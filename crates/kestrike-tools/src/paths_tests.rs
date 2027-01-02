//! `resolve` keeps a missing component as written, follows relative and absolute link targets, leaves a
//! link loop and what follows it unresolved, and refuses a final path that loops and links nested past
//! `DEPTH`.
//! The byte entries key a link in progress by the path's bytes and the spelled entries by the path's
//! text.

use std::ffi::OsStr;
use std::fs::{self, DirBuilder};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use crate::ownership::{SHARED, real_uid, shared_directories};
use crate::paths::{
    DEPTH, Leaves, Outside, confined, plain, reached, realpath, realpath_spelled, resolve,
    resolve_naming, resolve_spelled, resolve_spelled_text, single, within,
};
use crate::text::Text;

const MAIN_THREAD_STACK: usize = 8 << 20;

pub(crate) const SMALL_STACK: usize = 256 << 10;

pub(crate) fn on_main_thread_stack(body: impl FnOnce() + Send + 'static) {
    on_stack(MAIN_THREAD_STACK, body);
}

/// `on_stack` runs `body` on a thread of `bytes` bytes of stack that carries the calling thread's
/// name, and resumes a panic of `body` on the caller.
pub(crate) fn on_stack(bytes: usize, body: impl FnOnce() + Send + 'static) {
    let mut builder = std::thread::Builder::new().stack_size(bytes);
    if let Some(name) = std::thread::current().name() {
        builder = builder.name(name.to_owned());
    }
    builder
        .spawn(body)
        .expect("the thread starts")
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
}

/// The checked scratch helper is the text of `tests/paths/scratch.rs`, which the `tools` test
/// executable compiles too, from a module that holds no case. The text takes `SHARED` from this
/// module by `super::`, and the re-export keeps `crate::paths::tests::Scratch` and `private_dir` as
/// the names the library's test files import.
#[path = "../tests/paths/scratch.rs"]
mod scratch;

pub(crate) use scratch::{Scratch, private_dir};
use scratch::{
    exposed, exposes, foreign, kernel_owner, made_private, on_procfs, one_user, removed_under,
    root_id,
};

impl Scratch {
    /// `made` makes the directory in `parent` as `new` and `within` do behind their checks, and
    /// checks nothing of `parent` but that its path is absolute. It is for a caller that has
    /// established its parent itself: only this user and root rename an entry of the path, from the
    /// root down to `parent`, until the scratch has dropped. The drop removes by the absolute
    /// spelling that was passed in and holds nothing of the parent: a parent reached through a link
    /// that follows the working directory, such as `/proc/self/cwd`, follows it at the drop too. A
    /// directory inside another scratch is such a parent only while the containing value stays
    /// alive until this one has dropped, and a directory whose lineage the caller has checked
    /// itself is one while that check holds. A caller that has not established its parent uses
    /// [`Scratch::within`]. `made` returns an error of the making, so a caller with more than one
    /// parent can try the next. The `tools` test executable has no such entry.
    ///
    /// # Errors
    ///
    /// `made` returns the error `unchecked` of the helper's text makes for a `mkdir`, a mode step
    /// or the one read of the made entry that fails for another reason than a taken name,
    /// which it passes over for the next: an error of the system's kind that reads as the path, a
    /// colon and the system's text, and holds no system error code. For a made entry that does
    /// not read as a directory of mode 0700 behind its mode step, and for a made directory that
    /// does not belong to the real user id, it returns the refusal of the helper's `narrow` or
    /// `foreign`, which judge the status that one read returned, the same way: an error of the
    /// kind `PermissionDenied` that reads as the path, a
    /// colon and the helper's sentence, with the mode that was read or with both ids.
    ///
    /// # Panics
    ///
    /// `made` panics as `unchecked` of the helper's text does: before any `mkdir`, for a relative
    /// `parent` and for a label that holds `/`.
    pub(crate) fn made(parent: &Path, label: &str) -> io::Result<Self> {
        Self::unchecked(parent, label, real_uid())
    }

    /// `under` is [`Scratch::made`] for a caller that takes no error.
    ///
    /// # Panics
    ///
    /// `under` panics as [`Scratch::made`] does, and with the text of an error it returns.
    pub(crate) fn under(parent: &Path, label: &str) -> Self {
        Self::made(parent, label).unwrap_or_else(|error| panic!("{error}"))
    }

    /// `tried` creates the scratch directory under the canonical `parent` only after its lineage
    /// passes the ownership and permission checks.
    ///
    /// # Errors
    ///
    /// `tried` returns an error if `parent` does not resolve, if [`exposed`] returns a member of
    /// the resolved parent's lineage, or if the directory cannot be made.
    ///
    /// # Panics
    ///
    /// After `parent` resolves, `tried` panics if the real and effective user IDs differ. `tried`
    /// also propagates panics from [`exposed`] and [`Self::unchecked`].
    pub(crate) fn tried(parent: &Path, label: &str) -> io::Result<Self> {
        let resolved = parent.canonicalize().map_err(|error| {
            io::Error::new(error.kind(), format!("{}: {error}", parent.display()))
        })?;
        let uid = real_uid();
        if let Some(member) = exposed(&resolved, uid, root_id()) {
            let said = format!(
                "{} lies in {}, which another account owns or which group or others can write \
                 without the sticky bit",
                resolved.display(),
                member.display()
            );
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, said));
        }
        Self::unchecked(&resolved, label, uid)
    }

    /// `secluded` is [`Scratch::among`] over the temporary directory and the test executable's own.
    pub(crate) fn secluded(label: &str) -> Self {
        let exe = std::env::current_exe().expect("the test executable has a path");
        let beside = exe.parent().expect("the test executable has a directory");
        Self::among([std::env::temp_dir(), beside.to_path_buf()], label)
    }

    /// `among` makes the directory in the first of `candidates` for which [`shared_directories`]
    /// returns an empty list, so a sticky directory that others write, such as `/tmp`, is passed
    /// over.
    pub(crate) fn among(candidates: impl IntoIterator<Item = PathBuf>, label: &str) -> Self {
        for tried in candidates {
            let Ok(parent) = tried.canonicalize() else {
                continue;
            };
            if !shared_directories(&parent).is_ok_and(|shared| shared.is_empty()) {
                continue;
            }
            if let Ok(scratch) = Self::made(&parent, label) {
                return scratch;
            }
        }
        panic!(
            "premise: this user or root owns each directory on the route of the temporary \
             directory or of the test executable's directory, only its owner writes it, and \
             this user can make a directory in it"
        );
    }
}

/// `held_beneath` counts this process's descriptors whose target lies at or under `root`, skipping a
/// descriptor that closes between the listing and its lookup and one whose `read_link` fails with
/// `ENAMETOOLONG`.
#[cfg(target_os = "linux")]
pub(crate) fn held_beneath(root: &Path) -> usize {
    fs::read_dir("/proc/self/fd")
        .expect("the descriptors list")
        .filter_map(|entry| {
            let entry = entry.expect("the descriptors list");
            match fs::read_link(entry.path()) {
                Ok(target) => Some(target),
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                Err(error) if error.raw_os_error() == Some(libc::ENAMETOOLONG) => None,
                Err(error) => panic!("{}: {error}", entry.path().display()),
            }
        })
        .filter(|target| target.starts_with(root))
        .count()
}

/// A directory's default ACL filters each new entry's requested mode in place of the umask.
/// With the list removed from `path`, the umask filters the mode of each entry made there.
///
/// # Panics
///
/// `clear_default_list` panics if `path` contains a NUL byte or if `lremovexattr` returns an
/// error other than `ENODATA` or `ENOTSUP`.
#[cfg(target_os = "linux")]
pub(crate) fn clear_default_list(path: &Path) {
    let at = std::ffi::CString::new(path.as_os_str().as_bytes()).expect("the path holds no NUL");
    // SAFETY: both names are NUL-terminated and outlive the call.
    let removed = unsafe { libc::lremovexattr(at.as_ptr(), c"system.posix_acl_default".as_ptr()) };
    let error = io::Error::last_os_error();
    let absent = matches!(error.raw_os_error(), Some(libc::ENODATA | libc::ENOTSUP));
    assert!(removed == 0 || absent, "{}: {error}", path.display());
}

#[track_caller]
pub(crate) fn names_in(directory: &Path) -> Vec<String> {
    let listing = match fs::read_dir(directory) {
        Ok(listing) => listing,
        Err(error) => panic!("{}: {error}", directory.display()),
    };
    let mut names = Vec::new();
    for entry in listing {
        match entry {
            Ok(entry) => names.push(entry.file_name().to_string_lossy().into_owned()),
            Err(error) => panic!("{}: {error}", directory.display()),
        }
    }
    names.sort();
    names
}

/// `aged` sets the modification time of the directory `path` to the epoch. An entry made or removed
/// in a directory moves that time, so where [`unentered`] holds afterwards no entry was made in the
/// directory, also none that was removed again.
#[track_caller]
fn aged(path: &Path) {
    let set =
        fs::File::open(path).and_then(|directory| directory.set_modified(std::time::UNIX_EPOCH));
    if let Err(error) = set {
        panic!("{}: {error}", path.display());
    }
}

/// `unentered` holds where the directory `path` still has the modification time [`aged`] gave it.
#[track_caller]
fn unentered(path: &Path) -> bool {
    match fs::metadata(path).and_then(|status| status.modified()) {
        Ok(time) => time == std::time::UNIX_EPOCH,
        Err(error) => panic!("{}: {error}", path.display()),
    }
}

/// `private` makes the private directory `path` for a case and names it where the making fails.
#[track_caller]
fn private(path: &Path) {
    if let Err(error) = private_dir(path) {
        panic!("{}: {error}", path.display());
    }
}

/// `stranger` is the id of a simulated other user for a case: neither this user's, nor the one
/// [`root_id`] returns, nor 0.
fn stranger() -> u32 {
    let known = [real_uid(), root_id(), 0];
    (1..).find(|id| !known.contains(id)).expect("an id")
}

/// `refusal` returns the text of the panic that `call` ends in for `path`. It panics, naming
/// `path`, where `call` returns and where its panic carries no formatted text.
#[track_caller]
fn refusal<T>(path: &Path, call: impl FnOnce() -> T + std::panic::UnwindSafe) -> String {
    let Err(panic) = std::panic::catch_unwind(call) else {
        panic!("{} is not refused", path.display());
    };
    match panic.downcast::<String>() {
        Ok(said) => *said,
        Err(_) => panic!("{}: the refusal is no formatted text", path.display()),
    }
}

fn tree() -> Scratch {
    let scratch = Scratch::new("paths");
    let base = &scratch.0;
    fs::create_dir_all(base.join("real/deep")).expect("the tree is made");
    symlink("real", base.join("link")).expect("the link is made");
    symlink("loop", base.join("loop")).expect("the loop is made");
    symlink(base.join("real"), base.join("absolute")).expect("the absolute link is made");
    symlink("real/deep", base.join("down")).expect("the deeper link is made");
    symlink("../link", base.join("real/up")).expect("the link to a link is made");
    scratch
}

#[test]
fn links_resolve_as_far_as_the_path_exists() {
    let scratch = tree();
    let base = &scratch.0;
    let at = |rest: &str| PathBuf::from(format!("{}{rest}", base.display()));
    let resolves = |rest: &str| resolve(&at(rest)).expect("resolves");
    assert_eq!(resolves("/link/new/../x"), base.join("real/x"));
    assert_eq!(resolves("/missing/a/./b//"), base.join("missing/a/b"));
    assert_eq!(resolves("/link/.."), *base);
    assert_eq!(resolves("/link"), base.join("real"));
    assert_eq!(resolve(Path::new("/..")).expect("resolves"), Path::new("/"));
    assert_eq!(resolves("/absolute/x"), base.join("real/x"));
    assert_eq!(resolves("/down/.."), base.join("real"));
    assert_eq!(resolves("/real/up/x"), base.join("real/x"));
    assert_eq!(resolves("/link/up/up/x"), base.join("real/x"));
}

#[test]
fn a_link_loop_stays_unresolved_unless_the_final_path_loops() {
    let scratch = tree();
    let base = &scratch.0;
    let at = |rest: &str| PathBuf::from(format!("{}{rest}", base.display()));
    assert_eq!(
        resolve(&at("/loop/../out")).expect("resolves"),
        base.join("out")
    );
    assert_eq!(
        resolve(&at("/loop/../link/x")).expect("resolves"),
        base.join("link/x"),
        "the components after a loop are normalized as written"
    );
    assert_eq!(
        resolve(&at("/loop//../y")).expect("resolves"),
        base.join("y")
    );
    for (looping, named) in [
        ("/loop", "/loop"),
        ("/loop/x", "/loop/x"),
        ("/loop//x", "/loop/x"),
        ("//loop/./x", "/loop/x"),
    ] {
        let error = resolve(&at(looping)).expect_err("a looping final path is refused");
        assert_eq!(
            error.to_string(),
            format!("symlink loop from {}", Text::from_os(at(named).as_os_str())),
            "{looping}"
        );
    }
}

/// The walk reads every component of a path without a link loop, and stops at a link whose target
/// leads back to it: the components after that link are unread, a `..` that leaves the link included.
#[test]
fn a_walk_reads_every_component_up_to_a_link_that_leads_back_to_itself() {
    let scratch = tree();
    let whole = |rest: &str| {
        let path = format!("{}{rest}", scratch.0.display());
        super::walks_whole(path.as_bytes()).expect("the path is walked")
    };
    for rest in [
        "",
        "/",
        "/link/new/../x",
        "/missing/a",
        "/real/up/x",
        "/down/..",
    ] {
        assert!(whole(rest), "{rest}");
    }
    for rest in [
        "/loop",
        "/loop/",
        "/loop/x",
        "/loop/../real",
        "/link/../loop/..",
    ] {
        assert!(!whole(rest), "{rest}");
    }
    assert!(super::walks_whole(b"").expect("the empty path is walked"));
}

/// The walk takes a component whose lookup fails as a name that is no link and reads on: behind a
/// component of 256 bytes, which the lookup refuses as a name too long, a `..` leaves it, the path
/// that follows is read whole, and a link whose target leads back to itself still ends the walk.
#[test]
fn a_walk_reads_on_behind_a_component_whose_lookup_fails() {
    let scratch = tree();
    let long = "n".repeat(256);
    let refused = fs::symlink_metadata(scratch.0.join(&long)).expect_err("the name is too long");
    assert_eq!(refused.raw_os_error(), Some(libc::ENAMETOOLONG));
    let whole = |rest: &str| {
        let mut path = scratch.0.as_os_str().as_bytes().to_vec();
        path.extend_from_slice(format!("/{long}{rest}").as_bytes());
        super::walks_whole(&path).expect("the path is walked")
    };
    for rest in ["", "/x", "/../real", "/../link/new"] {
        assert!(whole(rest), "{rest}");
    }
    for rest in ["/../loop", "/../loop/x", "/../loop/x\0y/.."] {
        assert!(!whole(rest), "{rest:?}");
    }
}

#[test]
fn links_nested_past_the_depth_are_refused() {
    assert_eq!(DEPTH, 993);
    on_stack(SMALL_STACK, || {
        let scratch = Scratch::new("paths-depth");
        let base = &scratch.0;
        for at in 0..=DEPTH {
            symlink(format!("l{}", at + 1), base.join(format!("l{at}"))).expect("the link is made");
        }
        assert_eq!(
            resolve(&base.join("l1")).expect("a chain of DEPTH links resolves"),
            base.join(format!("l{}", DEPTH + 1))
        );
        let error = resolve(&base.join("l0")).expect_err("a chain past DEPTH is refused");
        assert!(
            error
                .to_string()
                .starts_with(&format!("links nest more than {DEPTH} deep at ")),
            "{error}"
        );
    });
}

/// `realpath` reads the components after a link loop as written, so a repeated separator there starts the
/// path again at the root, and it walks a component that holds a NUL as a name that is no link. Each
/// value of the first three rows is `os.path.realpath`'s on Python 3.9.25, which raises `ValueError` for
/// the fourth.
#[test]
fn realpath_reads_the_components_after_a_loop_as_written() {
    let scratch = tree();
    let base = &scratch.0;
    let at = |rest: &str| PathBuf::from(format!("{}{rest}", base.display()));
    let rows = [
        ("/loop//../y", PathBuf::from("/y")),
        ("/loop///x", PathBuf::from("//x")),
        ("/loop/../y", base.join("y")),
        ("/x\0/../y", base.join("y")),
    ];
    for (rest, expected) in rows {
        let found = realpath(&at(rest)).expect("the path resolves");
        assert_eq!(found.as_os_str(), expected.as_os_str(), "{rest:?}");
        let text = Text::from_os(at(rest).as_os_str());
        let found = realpath_spelled(&text).expect("the text resolves");
        assert_eq!(
            found.as_os_str(),
            expected.as_os_str(),
            "{rest:?} as a text"
        );
    }
}

#[test]
fn a_relative_path_starts_at_the_working_directory() {
    let here = std::env::current_dir().expect("the working directory reads");
    assert_eq!(resolve(Path::new("")).expect("resolves"), here);
    assert_eq!(
        resolve(Path::new("a/../b")).expect("resolves"),
        here.join("b")
    );
    assert_eq!(
        resolve(Path::new("../b")).expect("resolves"),
        here.parent().expect("the directory has a parent").join("b")
    );
}

/// A path is confined to a root where it is relative, holds no `..` component and, with each link
/// followed, stands under the root: each row gives the path and the reason it leaves, or none. The
/// refusal names the path as it was given, and a refused path is neither opened nor read: the fifo the
/// last link names would hold a read until a writer came.
#[test]
fn a_path_is_confined_where_no_name_and_no_link_leaves_the_root() {
    let scratch = Scratch::new("paths-confined");
    let root = scratch.0.join("top");
    fs::create_dir_all(root.join("a/b")).expect("the tree is made");
    fs::create_dir_all(scratch.0.join("outside/deep")).expect("the outside is made");
    fs::write(root.join("a/b/file"), "").expect("the file is written");
    fs::write(scratch.0.join("outside/file"), "").expect("the file is written");
    let fifo = std::ffi::CString::new(scratch.0.join("outside/fifo").as_os_str().as_bytes())
        .expect("no NUL");
    // SAFETY: `fifo` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    symlink("b/file", root.join("a/near")).expect("the link is made");
    symlink(root.join("a/b"), root.join("a/absolute")).expect("the link is made");
    symlink("../../outside/file", root.join("a/out")).expect("the link is made");
    symlink(scratch.0.join("outside"), root.join("a/away")).expect("the link is made");
    symlink("../../outside/fifo", root.join("a/pipe")).expect("the link is made");
    symlink("loop", root.join("a/loop")).expect("the link is made");
    symlink("../../outside/deep/../../top/a/b", root.join("a/round")).expect("the link is made");
    fs::create_dir(scratch.0.join("top-side")).expect("the sibling is made");
    fs::write(scratch.0.join("top-side/file"), "").expect("the file is written");
    symlink("../../top-side/file", root.join("a/beside")).expect("the link is made");
    let outside = scratch.0.join("outside/file").display().to_string();
    let rows: [(&str, Option<Leaves>); 22] = [
        ("a/b/file", None),
        ("a/./b//file", None),
        ("", None),
        (".", None),
        ("a/near", None),
        ("a/absolute/file", None),
        ("a/missing/file", None),
        ("a/loop", None),
        ("a/round/file", None),
        ("..", Some(Leaves::Parent)),
        ("../outside/file", Some(Leaves::Parent)),
        ("a/../a/b/file", Some(Leaves::Parent)),
        ("a/b/..", Some(Leaves::Parent)),
        ("a/..b", None),
        ("a/b..", None),
        (outside.as_str(), Some(Leaves::Absolute)),
        ("/", Some(Leaves::Absolute)),
        ("//a", Some(Leaves::Absolute)),
        ("a/out", Some(Leaves::Link)),
        ("a/away/file", Some(Leaves::Link)),
        ("a/pipe", Some(Leaves::Link)),
        ("a/beside", Some(Leaves::Link)),
    ];
    for (path, leaves) in rows {
        let found = confined(&root, Path::new(path));
        match (found, leaves) {
            (Ok(joined), None) => assert_eq!(joined, root.join(path), "{path}"),
            (Err(outside), Some(leaves)) => {
                assert_eq!(outside.leaves, leaves, "{path}");
                let reason = match leaves {
                    Leaves::Absolute => "is absolute",
                    Leaves::Parent => "holds a .. component",
                    Leaves::Link => "leaves the checkout through a link",
                    Leaves::Unknown => "cannot be followed to a place under the checkout",
                };
                assert_eq!(outside.to_string(), format!("{path} {reason}"), "{path}");
                assert_eq!(plain(Path::new(path)).is_err(), leaves != Leaves::Link);
                assert!(Outside::from_error(outside.into_error()).is_ok(), "{path}");
            }
            (found, leaves) => panic!("{path}: {leaves:?}, not {found:?}"),
        }
    }
    let error = confined(&root, Path::new("a/out"))
        .expect_err("the link leaves")
        .named("the declared file 'a/out'".to_owned())
        .into_error();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(
        Outside::of(&error).map(|outside| outside.leaves),
        Some(Leaves::Link)
    );
    assert_eq!(
        error.to_string(),
        "the declared file 'a/out' leaves the checkout through a link"
    );
    assert!(Outside::of(&io::Error::other("another error")).is_none());
    assert!(within(&root, &root.join("a/b/file")).is_ok());
    assert_eq!(
        within(&root, &root.join("a/away/file"))
            .expect_err("the link leaves")
            .to_string(),
        "a/away/file leaves the checkout through a link"
    );
    let alias = scratch.0.join("alias");
    symlink("top", &alias).expect("the link is made");
    assert!(confined(&alias, Path::new("a/b/file")).is_ok());
    assert!(confined(&alias, Path::new("a/out")).is_err());
}

/// One plain file-name component is not empty, `.` or `..` and holds no `/` and no NUL byte.
#[test]
fn a_single_component_holds_no_separator_and_names_no_directory_step() {
    for name in ["a", "a.b", "..a", "a..", "...", " ", "-a", "loom-m.t.txt"] {
        assert!(single(OsStr::new(name)), "{name:?}");
    }
    for name in ["", ".", "..", "a/b", "/", "/a", "a/", "a\0b", "\0"] {
        assert!(!single(OsStr::new(name)), "{name:?}");
    }
    assert!(single(OsStr::from_bytes(b"\xff")));
}

/// The place a path reaches is where its links lead, each `..` taken after the links before it: a
/// directory link followed by `..` reaches the parent of the link's target, which the path's text does
/// not name, and a path with no link reaches itself with its `..` taken by its text.
#[test]
fn a_path_reaches_the_place_its_links_lead_to_before_each_parent_step() {
    let scratch = Scratch::new("paths-reached");
    let root = scratch.0.join("top");
    fs::create_dir_all(root.join("a/b/c")).expect("the tree is made");
    fs::create_dir_all(scratch.0.join("outside/deep")).expect("the outside is made");
    symlink("b/c", root.join("a/hop")).expect("the link is made");
    symlink(scratch.0.join("outside/deep"), root.join("a/away")).expect("the link is made");
    let place = |path: &str| reached(&root, &root.join(path));
    assert_eq!(
        place("a/hop/../x.rs").expect("inside"),
        Path::new("a/b/x.rs")
    );
    assert_eq!(place("a/b/../x.rs").expect("inside"), Path::new("a/x.rs"));
    assert_eq!(
        place("a/missing/x.rs").expect("inside"),
        Path::new("a/missing/x.rs")
    );
    assert_eq!(
        place("a/away/../x.rs")
            .expect_err("the hop leaves")
            .to_string(),
        "a/away/../x.rs leaves the checkout through a link"
    );
    assert_eq!(
        place("a/../../x.rs")
            .expect_err("the text climbs out")
            .to_string(),
        "a/../../x.rs leaves the checkout through a link"
    );
}

/// `open_directory` opens the directory `name` under the open directory `at`, or under the working
/// directory where `at` is `None`.
fn open_directory(at: Option<&std::os::fd::OwnedFd>, name: &[u8]) -> std::os::fd::OwnedFd {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    let name = std::ffi::CString::new(name).expect("no NUL");
    let at = at.map_or(libc::AT_FDCWD, AsRawFd::as_raw_fd);
    // SAFETY: `name` is a NUL-terminated path that outlives the call, and `at` is `AT_FDCWD` or an open
    // descriptor.
    let fd = unsafe {
        libc::openat(
            at,
            name.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    };
    assert!(fd >= 0, "{}", io::Error::last_os_error());
    // SAFETY: `fd` is a descriptor this call just opened and no other value owns.
    unsafe { OwnedFd::from_raw_fd(fd) }
}

/// `deep` makes the directories `names` one inside the next under the open directory `at` and returns
/// a descriptor of the last. Each is made and opened by its name under the one before it, so the whole
/// path may pass the system's limit on a path's length.
fn deep(mut at: std::os::fd::OwnedFd, names: &[String]) -> std::os::fd::OwnedFd {
    use std::os::fd::AsRawFd;
    for name in names {
        let made = std::ffi::CString::new(name.as_bytes()).expect("no NUL");
        // SAFETY: `made` is a NUL-terminated path that outlives the call, and `at` is open.
        let code = unsafe { libc::mkdirat(at.as_raw_fd(), made.as_ptr(), 0o700) };
        assert_eq!(code, 0, "{}", io::Error::last_os_error());
        at = open_directory(Some(&at), name.as_bytes());
    }
    at
}

/// `link_at` makes the link `name` to `target` in the directory `at`.
fn link_at(at: &std::os::fd::OwnedFd, name: &str, target: &[u8]) {
    use std::os::fd::AsRawFd;
    let (name, target) = (
        std::ffi::CString::new(name).expect("no NUL"),
        std::ffi::CString::new(target).expect("no NUL"),
    );
    // SAFETY: both are NUL-terminated paths that outlive the call, and `at` is open.
    let made = unsafe { libc::symlinkat(target.as_ptr(), at.as_raw_fd(), name.as_ptr()) };
    assert_eq!(made, 0, "{}", io::Error::last_os_error());
}

/// A link that stands so deep that its path passes the system's limit cannot be inspected by that path,
/// while a short path of relative hop links reaches it and a read through it follows it. Such a path is
/// refused, unread: six hops of four long directories each lead to a link to a file outside the root,
/// which a read by the short name `hop/hop/hop/hop/hop/hop/out` gives. In the control the directories'
/// names are short, the same hops lead to a link that names a file under the root, and the path is
/// confined.
#[test]
fn a_link_too_deep_to_inspect_is_refused_and_the_same_chain_within_the_limit_passes() {
    let scratch = Scratch::new("paths-deep");
    let outside = scratch.0.join("outside.rs");
    fs::write(&outside, "// outside\n").expect("the file is written");
    let hops = "hop/".repeat(6);
    let named = format!("{hops}out");
    for (label, width, target) in [
        ("long", 200, outside.as_os_str().as_bytes().to_vec()),
        (
            "short",
            3,
            format!("{}inside.rs", "../".repeat(24)).into_bytes(),
        ),
    ] {
        let root = scratch.0.join(label);
        fs::create_dir(&root).expect("the root is made");
        fs::write(root.join("inside.rs"), "// inside\n").expect("the file is written");
        let names: Vec<String> = (0..24).map(|index| format!("{index:0width$}")).collect();
        let mut at = open_directory(None, root.as_os_str().as_bytes());
        for group in names.chunks(4) {
            link_at(&at, "hop", group.join("/").as_bytes());
            at = deep(at, group);
        }
        link_at(&at, "out", &target);
        let read = fs::read_to_string(root.join(&named)).expect("the short path reads");
        let confined = confined(&root, Path::new(&named));
        if label == "long" {
            assert!(
                names.join("/").len() > 4096,
                "the directories pass the limit"
            );
            assert_eq!(read, "// outside\n", "the kernel follows the link");
            assert_eq!(
                confined
                    .expect_err("the link cannot be inspected")
                    .to_string(),
                format!("{named} cannot be followed to a place under the checkout")
            );
        } else {
            assert_eq!(read, "// inside\n");
            assert_eq!(confined.expect("the chain is inspected"), root.join(&named));
        }
    }
}

/// `pure_bytes` gives `pure`'s text for ASCII paths: a root of exactly two slashes stays, three or
/// more fold to one, empty and `.` components drop, `..` stays, and an empty path is `.`.
#[test]
fn pure_bytes_holds_the_rules_of_pure() {
    use crate::paths::{pure, pure_bytes};
    for (path, expected) in [
        ("//a", "//a"),
        ("///a", "/a"),
        ("a/./b//", "a/b"),
        ("../a/..", "../a/.."),
        ("", "."),
        (".", "."),
        ("/", "/"),
    ] {
        assert_eq!(pure_bytes(path.as_bytes()), expected.as_bytes(), "{path:?}");
        assert_eq!(pure(path), expected, "{path:?}");
    }
    assert_eq!(pure_bytes(b"x/\xff/./y"), b"x/\xff/y");
}

/// `spelled_tree` holds `F/é`, a link to `é/..`, `J/é`, a link to `é/down`, `R/é`, a link to the
/// directory `R/t`, the directory `dé` with `dé/loop`, a link to itself, and `lf\xff`, a link to
/// itself whose name is one byte outside UTF-8.
fn spelled_tree() -> Scratch {
    let scratch = Scratch::new("paths-spelled");
    let base = &scratch.0;
    for directory in ["F", "J", "R", "R/t", "dé"] {
        DirBuilder::new()
            .mode(0o700)
            .create(base.join(directory))
            .expect("the directory is made");
    }
    symlink("é/..", base.join("F/é")).expect("the link is made");
    symlink("é/down", base.join("J/é")).expect("the link is made");
    symlink("t", base.join("R/é")).expect("the link is made");
    symlink("loop", base.join("dé/loop")).expect("the link is made");
    let off = OsStr::from_bytes(b"lf\xff");
    symlink(off, base.join(off)).expect("the link is made");
    scratch
}

/// `escaped` is `rest` under `base` with each `é` written as the two surrogate escapes of its UTF-8
/// bytes. The result encodes to the same bytes as `decoded(base, rest)` and differs from that text
/// exactly when `rest` contains `é`.
fn escaped(base: &Path, rest: &str) -> Text {
    let mut text = Text::from_os(base.as_os_str());
    for code in rest.chars() {
        let codes: &[u32] = if code == 'é' {
            &[0xdcc3, 0xdca9]
        } else {
            &[u32::from(code)]
        };
        for &code in codes {
            text.push_code_point(code).expect("a code point of a text");
        }
    }
    text
}

fn decoded(base: &Path, rest: &str) -> Text {
    let mut text = Text::from_os(base.as_os_str());
    text.push_str(rest);
    text
}

/// A walk that keys by bytes meets a link in progress at its first return, whichever text spelled the
/// path: the escaped and the decoded text of each row encode to the one path the byte entries take.
#[test]
fn the_byte_entries_stop_at_the_first_return_to_a_link_in_progress() {
    let scratch = spelled_tree();
    let base = &scratch.0;
    for (rest, expected) in [
        ("/F/é/file", "F/file"),
        ("/J/é/../../out", "J/out"),
        ("/J/é/../../../out", "out"),
        ("/R/é/../é/x", "R/t/x"),
    ] {
        let bytes = decoded(base, rest).to_os().expect("the text has bytes");
        assert_eq!(escaped(base, rest).to_os().as_ref(), Some(&bytes), "{rest}");
        let path = Path::new(&bytes);
        assert_eq!(
            resolve(path).expect("resolves"),
            base.join(expected),
            "{rest}"
        );
        assert_eq!(
            realpath(path).expect("walks"),
            base.join(expected),
            "{rest}"
        );
        assert_eq!(
            super::walks_whole(bytes.as_bytes()).expect("walks"),
            rest.starts_with("/R/"),
            "{rest}"
        );
    }
}

/// A walk that keys by the path's text follows a link's target again where the path spelled the
/// link by escapes and the target names it decoded, since the two texts are two keys. Each row holds
/// the decoded spelling's result and the escaped spelling's, which are those of
/// `pathlib.Path(path).resolve()` on Python 3.9.25; a link that resolves gives both spellings one
/// result. `resolve_spelled` drops an empty component behind a link loop before it walks, and
/// `realpath_spelled` reads the same text as written, where that component starts the path again at
/// the root.
#[test]
fn the_spelled_entries_key_a_link_in_progress_by_the_text_that_reached_it() {
    let scratch = spelled_tree();
    let base = &scratch.0;
    let looping = format!(
        "symlink loop from {}/J/é/out",
        Text::from_os(base.as_os_str())
    );
    let rows = [
        ("/F/é/file", Ok("F/file"), Ok("file"), false),
        ("/J/é/../../out", Ok("J/out"), Err(looping.as_str()), false),
        ("/J/é/../../../out", Ok("out"), Ok("J/out"), false),
        ("/R/é/../é/x", Ok("R/t/x"), Ok("R/t/x"), true),
    ];
    for (rest, plain_result, escaped_result, whole) in rows {
        for (text, expected) in [
            (decoded(base, rest), plain_result),
            (escaped(base, rest), escaped_result),
        ] {
            let found = resolve_spelled(&text).map_err(|error| error.to_string());
            let expected = expected.map(|path| base.join(path)).map_err(str::to_owned);
            assert_eq!(found, expected, "{text}");
            assert_eq!(
                super::walks_whole_spelled(&text).expect("walks"),
                whole,
                "{text}"
            );
        }
    }
    assert_eq!(
        realpath_spelled(&escaped(base, "/J/é/../../out")).expect("walks"),
        base.join("J/é/out"),
        "the walk's result without the final lookup"
    );
    assert_eq!(
        realpath_spelled(&decoded(base, "/J/é/../../out")).expect("walks"),
        base.join("J/out")
    );
    assert_ne!(rows[0].1, rows[0].2, "the two spellings differ in a row");

    let doubled = decoded(base, "/dé/loop//../y");
    assert_eq!(
        resolve_spelled(&doubled).expect("resolves"),
        base.join("dé/y")
    );
    assert_eq!(
        realpath_spelled(&doubled).expect("walks").as_os_str(),
        OsStr::new("/y")
    );
    let single = decoded(base, "/dé/loop/../y");
    assert_eq!(realpath_spelled(&single).expect("walks"), base.join("dé/y"));
}

/// The loop error of `resolve` writes a byte outside UTF-8 as its escape, and the loop error of
/// `resolve_spelled` writes the final path as the walk spelled it: a directory the text spells by
/// escapes stays escaped, where `resolve` of the same bytes writes the decoded name.
#[test]
fn a_loop_error_names_the_path_by_its_text() {
    let scratch = spelled_tree();
    let base = &scratch.0;
    let shown = Text::from_os(base.as_os_str());
    let off = base.join(OsStr::from_bytes(b"lf\xff"));
    assert!(off.to_str().is_none(), "the name is outside UTF-8");
    let named = format!("symlink loop from {shown}/lf\\udcff");
    let error = resolve(&off).expect_err("the link loops");
    assert_eq!(error.to_string(), named);
    let error = resolve_spelled(&Text::from_os(off.as_os_str())).expect_err("the link loops");
    assert_eq!(error.to_string(), named);

    let bytes = decoded(base, "/dé/loop")
        .to_os()
        .expect("the text has bytes");
    let error = resolve(Path::new(&bytes)).expect_err("the link loops");
    assert_eq!(
        error.to_string(),
        format!("symlink loop from {shown}/dé/loop")
    );
    let error = resolve_spelled(&decoded(base, "/dé/loop")).expect_err("the link loops");
    assert_eq!(
        error.to_string(),
        format!("symlink loop from {shown}/dé/loop")
    );
    let error = resolve_spelled(&escaped(base, "/dé/loop")).expect_err("the link loops");
    assert_eq!(
        error.to_string(),
        format!("symlink loop from {shown}/d\\udcc3\\udca9/loop")
    );
}

/// `resolve_spelled_text` returns the whole path with the escapes of a regular file's name intact,
/// and `resolve_spelled` returns the path of the bytes those escapes encode.
#[test]
fn the_spelled_text_keeps_the_escapes_of_a_component_that_is_no_link() {
    let scratch = Scratch::new("paths-spelled-text");
    let base = &scratch.0;
    fs::File::create_new(base.join("é")).expect("the file is made");
    let text = escaped(base, "/é");
    assert_ne!(text, decoded(base, "/é"), "the two spellings differ");
    assert_eq!(resolve_spelled_text(&text).expect("resolves"), text);
    assert_eq!(resolve_spelled(&text).expect("resolves"), base.join("é"));
}

/// A text with a surrogate outside U+DC80 to U+DCFF has no bytes: each spelled entry returns an
/// `InvalidInput` error where the walk inspects such a component or the result holds one, and
/// `walks_whole_spelled` returns `Ok(false)` if the walk stops before reaching that component. A
/// surrogate in a component the walk leaves unread behind a link loop, which parent steps then
/// remove, leaves `resolve_spelled` and `realpath_spelled` able to return the remaining path. The
/// spelled entries treat NUL as part of the component: `..` removes the whole component, including
/// the NUL, a component that survives keeps its NUL in the returned bytes, and the walk skips a link
/// whose name matches only the bytes before the NUL.
#[test]
fn a_spelled_entry_refuses_a_text_without_bytes_and_walks_a_nul_as_a_name() {
    let scratch = spelled_tree();
    let base = &scratch.0;
    let lone = |rest: &str, tail: &str| {
        let mut text = decoded(base, rest);
        text.push_code_point(0xd800)
            .expect("a code point of a text");
        text.push_str(tail);
        text
    };
    let refused = |found: io::Result<PathBuf>| {
        let error = found.expect_err("the text has no bytes");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{error}");
        assert_eq!(
            error.to_string(),
            "the path holds a surrogate that names no file"
        );
    };
    for text in [lone("/a", ""), lone("/a", "/../b"), lone("/dé/loop/a", "")] {
        assert!(text.to_os().is_none(), "{text}");
        refused(resolve_spelled(&text));
        refused(realpath_spelled(&text));
    }
    let inspected = super::walks_whole_spelled(&lone("/a", "/b")).expect_err("no bytes");
    assert_eq!(inspected.kind(), io::ErrorKind::InvalidInput);
    assert!(!super::walks_whole_spelled(&lone("/dé/loop/a", "")).expect("the walk stops ahead"));
    let removed = lone("/dé/loop/a", "/../../../x");
    assert!(removed.to_os().is_none(), "{removed}");
    assert_eq!(
        resolve_spelled(&removed).expect("the surrogate is unread and removed"),
        base.join("x")
    );
    assert_eq!(
        realpath_spelled(&removed).expect("the surrogate is unread and removed"),
        base.join("x")
    );

    let nul = decoded(base, "/x\0/../y");
    assert_eq!(realpath_spelled(&nul).expect("walks"), base.join("y"));
    assert_eq!(resolve_spelled(&nul).expect("resolves"), base.join("y"));
    assert!(super::walks_whole_spelled(&nul).expect("walks"));

    let behind_a_link = decoded(base, "/dé/loop\0/child");
    let kept = base.join(OsStr::from_bytes(b"d\xc3\xa9/loop\0/child"));
    for found in [
        resolve_spelled(&behind_a_link),
        realpath_spelled(&behind_a_link),
    ] {
        let found = found.expect("the name with a NUL is no link");
        assert_eq!(found.as_os_str().as_bytes(), kept.as_os_str().as_bytes());
    }
    assert!(super::walks_whole_spelled(&behind_a_link).expect("walks"));
    assert!(!super::walks_whole_spelled(&decoded(base, "/dé/loop/child")).expect("walks"));
}

/// `in_directory` runs `call` on a thread whose working directory is `directory`, which leaves the
/// test process's own working directory as it is.
#[cfg(target_os = "linux")]
pub(crate) fn in_directory<T: Send>(directory: &Path, call: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                // SAFETY: `unshare(CLONE_FS)` takes no pointer; on success the calling thread holds
                // its own working directory.
                let unshared = unsafe { libc::unshare(libc::CLONE_FS) };
                assert_eq!(unshared, 0, "{}", io::Error::last_os_error());
                std::env::set_current_dir(directory).expect("the thread enters its directory");
                call()
            })
            .join()
            .expect("the thread's call returns")
    })
}

/// A relative text starts at the working directory, which a spelled walk decodes as it decodes a
/// link's target. Every resolved path retains the working directory's `0xFF` byte, including paths
/// that traverse the relative link `hop`.
#[cfg(target_os = "linux")]
#[test]
fn a_relative_text_starts_at_the_working_directory_as_its_bytes_decode() {
    let scratch = Scratch::new("paths-relative");
    let here = scratch.0.join(OsStr::from_bytes(b"w\xff"));
    DirBuilder::new()
        .mode(0o700)
        .create(&here)
        .expect("the directory is made");
    DirBuilder::new()
        .mode(0o700)
        .create(here.join("real"))
        .expect("the directory is made");
    symlink("real", here.join("hop")).expect("the link is made");
    in_directory(&here, || {
        assert_eq!(resolve_spelled(&Text::new()).expect("resolves"), here);
        for (text, expected) in [
            ("hop/x", "real/x"),
            ("hop/../y", "y"),
            ("absent/./z", "absent/z"),
        ] {
            let expected = here.join(expected);
            let found = resolve_spelled(&Text::from(text)).expect("resolves");
            assert_eq!(
                found.as_os_str().as_bytes(),
                expected.as_os_str().as_bytes()
            );
            let found = realpath_spelled(&Text::from(text)).expect("walks");
            assert_eq!(
                found.as_os_str().as_bytes(),
                expected.as_os_str().as_bytes()
            );
            let found = resolve(Path::new(text)).expect("resolves");
            assert_eq!(
                found.as_os_str().as_bytes(),
                expected.as_os_str().as_bytes()
            );
        }
        assert!(super::walks_whole_spelled(&Text::from("hop/x")).expect("walks"));
    });
}

/// A ring of [`DEPTH`] links starts at `é` and returns to it by that name. A walk that starts at the
/// decoded name meets its own key at the ring's end and stops there. A walk that starts at the escaped
/// spelling holds another key for the first link, so the ring's end is one link deeper than [`DEPTH`]
/// and the walk refuses it; the refusal names the bytes of the lookup, a byte outside UTF-8 as one
/// U+FFFD. The byte entry stops at the ring's end for the bytes of both spellings.
#[test]
fn a_ring_of_the_depth_ends_at_its_first_key_or_one_link_deeper_by_the_spelling_of_its_start() {
    on_stack(SMALL_STACK, || {
        let scratch = Scratch::new("paths-ring");
        let ring = scratch.0.join(OsStr::from_bytes(b"r\xff"));
        DirBuilder::new()
            .mode(0o700)
            .create(&ring)
            .expect("the directory is made");
        symlink("l1", ring.join("é")).expect("the link is made");
        for at in 1..DEPTH - 1 {
            symlink(format!("l{}", at + 1), ring.join(format!("l{at}"))).expect("the link is made");
        }
        symlink("é", ring.join(format!("l{}", DEPTH - 1))).expect("the link is made");
        let (plain, spelled) = (decoded(&ring, "/é"), escaped(&ring, "/é"));
        let bytes = plain.to_os().expect("the text has bytes");
        assert_eq!(spelled.to_os().as_ref(), Some(&bytes));

        assert!(!super::walks_whole(bytes.as_bytes()).expect("the byte walk stops at its key"));
        assert!(!super::walks_whole_spelled(&plain).expect("the walk stops at its key"));
        let nested = format!(
            "links nest more than {DEPTH} deep at {}",
            ring.join("é").display()
        );
        assert!(nested.contains("/r\u{fffd}/é"), "{nested}");
        let error = super::walks_whole_spelled(&spelled).expect_err("one link past the depth");
        assert_eq!(error.to_string(), nested);
        let error = resolve_spelled(&spelled).expect_err("one link past the depth");
        assert_eq!(error.to_string(), nested);
        let error = resolve_spelled(&plain).expect_err("the ring loops");
        assert_eq!(
            error.to_string(),
            format!("symlink loop from {}/é", Text::from_os(ring.as_os_str()))
        );
    });
}

#[test]
fn the_bytes_of_a_text_read_back_as_that_text_and_other_bytes_as_none() {
    let codes = [
        0x2f, 0x61, 0xe9, 0x20ac, 0x1f600, 0xd800, 0xdbff, 0xdc80, 0xdcff, 0xdfff, 0xd7ff, 0xe000,
        0, 0x10ffff,
    ];
    let text = Text::from_code_points(codes).expect("code points of a text");
    assert_eq!(super::text_of(text.as_bytes()), Some(text.clone()));
    assert_eq!(super::text_of(b""), Some(Text::new()));
    for code in codes {
        let one = Text::from_code_points([code]).expect("a code point of a text");
        assert_eq!(super::text_of(one.as_bytes()), Some(one), "{code:x}");
    }
    for malformed in [
        &b"\x80"[..],
        b"\xff",
        b"a\xed",
        b"a\xed\xa0",
        b"\xed\xa0\x41",
        b"\xed\x41\x80",
        b"\xc3",
        b"\xf4\x90\x80\x80",
    ] {
        assert_eq!(super::text_of(malformed), None, "{malformed:?}");
    }
}

const ROLE: &str = "KESTRIKE_PATHS_SCRATCH_ROLE";
const ROLE_FILTER: &str = "paths::tests::role_that_makes_a_scratch";

/// Each row starts the role with `TMPDIR` on a directory of the row's mode inside a scratch
/// directory. For a refused mode, the role panics before `mkdir` and advises setting `TMPDIR` to a
/// private directory, so the directory stays empty and keeps the modification time the row gave
/// it, which an entry made and removed there would move for a user of any privilege. For an
/// unprivileged owner at mode 0502, `mkdir` fails, so a `mkdir` ahead of the check would panic
/// with another text. For an admitted mode, the role leaves the file `made`, which names the
/// scratch it made there.
#[test]
fn a_temporary_directory_that_group_or_others_can_write_is_refused_unless_it_is_sticky() {
    for (mode, refused) in [
        (0o777, true),
        (0o770, true),
        (0o702, true),
        (0o502, true),
        (0o1777, false),
        (0o700, false),
    ] {
        let scratch = Scratch::new("paths-parent");
        let parent = scratch.0.join("tmp");
        DirBuilder::new()
            .mode(0o700)
            .create(&parent)
            .expect("the directory is made");
        fs::set_permissions(&parent, fs::Permissions::from_mode(mode)).expect("the mode is set");
        aged(&parent);
        let output = std::process::Command::new(std::env::current_exe().expect("the executable"))
            .args(["--exact", ROLE_FILTER, "--test-threads=1"])
            .env(ROLE, &parent)
            .env("TMPDIR", &parent)
            .stdin(std::process::Stdio::null())
            .output()
            .expect("the role starts");
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).expect("set to 0700");
        let printed = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        if refused {
            let sentence = format!(
                "the temporary directory {0} lies in {0}, which another account owns or which \
                 group or others can write without the sticky bit; set TMPDIR to a private \
                 directory, one that you own and only you can write",
                parent.display()
            );
            assert!(!output.status.success(), "{mode:o}: {printed}");
            assert!(printed.contains(&sentence), "{mode:o}: {printed}");
            assert_eq!(names_in(&parent), Vec::<String>::new(), "{mode:o}");
            assert!(
                unentered(&parent),
                "{mode:o}: an entry was made and removed"
            );
        } else {
            assert!(output.status.success(), "{mode:o}: {printed}");
            assert_eq!(names_in(&parent), ["made"], "{mode:o}");
            let made = fs::read_to_string(parent.join("made")).expect("the role's note reads");
            assert!(
                made.starts_with("kestrike-tools-paths-role-"),
                "{mode:o}: {made}"
            );
        }
    }
}

#[test]
fn a_temporary_directory_whose_path_holds_the_path_separator_is_refused_before_mkdir() {
    let scratch = Scratch::new("paths-separator");
    let parent = scratch.0.join("prefix:suffix");
    DirBuilder::new()
        .mode(0o500)
        .create(&parent)
        .expect("the directory is made");
    aged(&parent);
    let output = std::process::Command::new(std::env::current_exe().expect("the executable"))
        .args(["--exact", ROLE_FILTER, "--test-threads=1"])
        .env(ROLE, &parent)
        .env("TMPDIR", &parent)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("the role starts");
    let printed = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let sentence = format!(
        "the temporary directory {} holds ':', which splits a PATH value into two entries; set \
         TMPDIR to a directory whose path holds no ':'",
        parent.display()
    );
    assert!(!output.status.success(), "{printed}");
    assert!(printed.contains(&sentence), "{printed}");
    assert_eq!(names_in(&parent), Vec::<String>::new());
    assert!(unentered(&parent), "an entry was made and removed");
}

/// A parent the caller names gets the check of the temporary directory. In a private parent
/// reached through a link, `within` makes a directory of mode 0700 with the helper's name in the
/// directory the link resolves to, and the drop removes it with its entry. A parent is judged by
/// the lineage it resolves to: one that a link reaches below a directory that group and others can
/// write with no sticky bit is refused by the sentence that names both, and one whose path holds
/// `:` by the sentence on `PATH`. Neither refused parent has its owner's write bit, so for an
/// unprivileged user a `mkdir` ahead of a check would panic with another text, and each keeps the
/// modification time the case gave it, which an entry made and removed there would move for a user
/// of any privilege. A parent that is a file resolves and is refused as no directory, by a sentence
/// that claims no change of the lineage.
#[test]
fn a_parent_the_caller_names_is_checked_as_the_temporary_directory_is() {
    let scratch = Scratch::new("paths-named");
    let private = scratch.0.join("private");
    DirBuilder::new()
        .mode(0o700)
        .create(&private)
        .expect("the directory is made");
    symlink("private", scratch.0.join("link")).expect("the link is made");
    let made = Scratch::within(&scratch.0.join("link"), "paths-within");
    assert_eq!(made.0.parent(), Some(private.as_path()));
    let name = made.0.file_name().expect("a scratch has a name");
    let name = name.to_str().expect("the name is UTF-8");
    assert!(name.starts_with("kestrike-tools-paths-within-"), "{name}");
    let mode = fs::metadata(&made.0).expect("the directory reads").mode();
    assert_eq!(mode & 0o7777, 0o700);
    fs::File::create_new(made.0.join("entry")).expect("an entry is made");
    drop(made);
    assert_eq!(names_in(&private), Vec::<String>::new());

    let refused = |parent: &Path| refusal(parent, || Scratch::within(parent, "paths-within"));
    let (open, split) = (scratch.0.join("open"), scratch.0.join("left:right"));
    let inner = open.join("inner");
    for (path, mode) in [(&open, 0o700), (&inner, 0o500), (&split, 0o500)] {
        DirBuilder::new()
            .mode(mode)
            .create(path)
            .expect("the directory is made");
    }
    symlink("open/inner", scratch.0.join("via")).expect("the link is made");
    fs::set_permissions(&open, fs::Permissions::from_mode(0o777)).expect("the mode is set");
    aged(&inner);
    aged(&split);
    let said = refused(&scratch.0.join("via"));
    fs::set_permissions(&open, fs::Permissions::from_mode(0o700)).expect("set to 0700");
    let sentence = format!(
        "the scratch parent {} lies in {}, which another account owns or which group or others \
         can write without the sticky bit; use a private directory, one that you own and only you \
         can write",
        inner.display(),
        open.display()
    );
    assert_eq!(said, sentence);
    assert_eq!(names_in(&inner), Vec::<String>::new());
    assert!(unentered(&inner), "an entry was made and removed");
    let sentence = format!(
        "the scratch parent {} holds ':', which splits a PATH value into two entries; use a \
         directory whose path holds no ':'",
        split.display()
    );
    assert_eq!(refused(&split), sentence);
    assert_eq!(names_in(&split), Vec::<String>::new());
    assert!(unentered(&split), "an entry was made and removed");
    let file = scratch.0.join("file");
    fs::File::create_new(&file).expect("the file is made");
    let sentence = format!("{} is no directory", file.display());
    assert_eq!(refused(&file), sentence);
}

/// A label is one fragment of the directory's name. With a label that holds `/`, the directory
/// would lie below `kestrike-tools-first`, a directory no entry checks, so each entry refuses the
/// label before any `mkdir`: the directory of that name, made here ahead of the calls, stays empty
/// and keeps its modification time.
#[test]
fn a_label_that_holds_a_slash_is_refused_before_mkdir() {
    let scratch = Scratch::new("paths-label");
    let below = scratch.0.join("kestrike-tools-first");
    private(&below);
    aged(&below);
    let entries: [fn(&Path, &str) -> Scratch; 2] = [Scratch::within, Scratch::under];
    for (at, entry) in entries.into_iter().enumerate() {
        let said = refusal(&scratch.0, || entry(&scratch.0, "first/rest"));
        let sentence = format!(
            "the scratch label \"first/rest\" holds '/', so its directory would not lie in {} \
             itself; pass one fragment of a file's name",
            scratch.0.display()
        );
        assert_eq!(said, sentence, "entry {at}");
        assert_eq!(names_in(&below), Vec::<String>::new(), "entry {at}");
        assert!(
            unentered(&below),
            "entry {at}: an entry was made and removed"
        );
    }
}

/// The library's entries that check no lineage take an absolute parent, since the drop removes by
/// the spelling of the path the scratch holds. A relative parent is refused by the sentence that
/// names it, where a `mkdir` below the working directory would fail with another text.
#[test]
fn a_relative_parent_is_refused_by_the_entries_that_check_no_lineage() {
    let parent = Path::new("absent/parent");
    let said = refusal(parent, || Scratch::under(parent, "paths"));
    let sentence = "the scratch parent absent/parent is relative; pass an absolute path: the drop \
                    removes the directory by the spelling it was made at";
    assert_eq!(said, sentence);
    let said = refusal(parent, || Scratch::unchecked(parent, "paths", real_uid()));
    assert_eq!(said, sentence, "the entry that holds the refusal");
}

/// The lineage check reads each member as it stands, from the root down, follows no link and
/// passes over no member. `exposed` takes a resolved path, so a link or an absent directory stands
/// above its last member only where the lineage changes behind the resolution. For a path through
/// a link to a private directory and for a path below an absent directory, `exposed` panics and
/// names that member, the first one from the root: a walk from the parent up names the path below
/// the absent directory. It reads nothing below a member it returns: for a path below an absent
/// directory inside one that group and others can write, it returns the open directory, where a
/// walk from the parent up panics.
#[test]
fn a_lineage_member_that_is_a_link_or_absent_is_refused() {
    let scratch = Scratch::new("paths-member");
    let (uid, root) = (real_uid(), root_id());
    let inner = scratch.0.join("private/inner");
    private(&scratch.0.join("private"));
    private(&inner);
    symlink("private", scratch.0.join("link")).expect("the link is made");
    assert_eq!(exposed(&inner, uid, root), None);
    let refused = |path: &Path| refusal(path, || exposed(path, uid, root));
    let link = scratch.0.join("link");
    let sentence = format!(
        "{} is no directory: the lineage changed behind its resolution",
        link.display()
    );
    assert_eq!(refused(&link.join("inner")), sentence);
    let absent = scratch.0.join("absent");
    let said = refused(&absent.join("inner"));
    assert!(
        said.starts_with(&format!("{}: ", absent.display())),
        "{said}"
    );
    let open = scratch.0.join("open");
    private(&open);
    fs::set_permissions(&open, fs::Permissions::from_mode(0o777)).expect("the mode is set");
    let first = std::panic::catch_unwind(|| exposed(&open.join("absent/inner"), uid, root));
    fs::set_permissions(&open, fs::Permissions::from_mode(0o700)).expect("set to 0700");
    assert_eq!(first.ok(), Some(Some(open)));
}

/// The walk reads a lineage from the root down, so it refuses a relative parent before any read,
/// by a sentence that names it. Built from the path's components, the walk would otherwise read
/// such a path's members below the working directory, and return `None` for an empty path.
#[test]
fn a_relative_parent_is_refused_by_the_walk_before_any_read() {
    for relative in ["", "relative/parent"] {
        let parent = Path::new(relative);
        let said = refusal(parent, || exposed(parent, real_uid(), root_id()));
        let sentence = "is relative; the lineage is read from the root down";
        assert_eq!(said, format!("the scratch parent {relative} {sentence}"));
    }
}

/// The walk judges the member that a path names, however the path's end is spelled: it builds its
/// members from the path's components, so a trailing `/` or `/.` names no member through which a
/// lookup follows the last one. A link to a private directory is refused as no directory, by
/// name, under the bare spelling, with a trailing `/` and with a trailing `/.`; a lookup of either
/// longer spelling reads the private directory behind the link, which the rule passes.
#[test]
fn a_last_member_that_is_a_link_is_refused_however_the_end_of_the_path_is_spelled() {
    let scratch = Scratch::new("paths-spelled");
    let (uid, root) = (real_uid(), root_id());
    let link = scratch.0.join("link");
    private(&scratch.0.join("private"));
    symlink("private", &link).expect("the link is made");
    let sentence = format!("{} is no directory", link.display());
    for end in ["", "/", "/."] {
        let mut spelled = link.clone().into_os_string();
        spelled.push(end);
        let spelled = PathBuf::from(spelled);
        let followed = fs::symlink_metadata(&spelled).expect("the spelling reads");
        assert_eq!(followed.is_dir(), !end.is_empty(), "{end:?}");
        let said = refusal(&spelled, || exposed(&spelled, uid, root));
        assert_eq!(said, sentence, "{end:?}");
    }
}

/// On drop a scratch that no entry consumed removes the directory that was made for it, whatever
/// its first field then names: a directory whose path a holder wrote into the field stands behind
/// the drop.
#[test]
fn a_scratch_removes_on_drop_the_directory_it_made_whatever_its_field_names() {
    let outer = Scratch::new("paths-drop");
    let mut made = Scratch::under(&outer.0, "made");
    let other = outer.0.join("other");
    private(&other);
    made.0.clone_from(&other);
    drop(made);
    assert_eq!(names_in(&outer.0), ["other"]);
}

/// A case that removes its scratch ahead of its end hands the value to `removed`, the entry for a
/// holder whose own tree still stands at the made path. The entry removes the tree and returns
/// the removal's result, and it consumes the value. What the case holds of that: nothing removes
/// the name behind the call's return. A directory made with a file at the name it gave up,
/// behind the return, stands behind the end of the scope that held the value. The case plants
/// nothing inside the call, so it does not tell one removal inside the call from two. The entry
/// takes the made path and not the first field: the case writes another directory's path into
/// that field ahead of the call, and that directory stands behind it. A holder that renames its
/// directory away gives the path up through the other entry, `released`, ahead of the rename.
/// The case's last lines rename under a live value on purpose and hand such a value to `removed`
/// all the same, to read the error the drop ignores, of the kind `NotFound`.
#[test]
fn a_scratch_handed_to_removed_returns_the_removal_s_error_and_gives_its_name_up() {
    let outer = Scratch::new("paths-removed");
    let old = {
        let mut made = Scratch::under(&outer.0, "made");
        let old = made.0.clone();
        fs::File::create_new(old.join("own")).expect("a file is made");
        let other = outer.0.join("other");
        private(&other);
        made.0.clone_from(&other);
        made.removed().expect("the tree is removed");
        assert_eq!(names_in(&outer.0), ["other"]);
        private(&old);
        fs::File::create_new(old.join("kept")).expect("a file is made");
        old
    };
    assert_eq!(names_in(&old), ["kept"]);
    let gone = Scratch::under(&outer.0, "gone");
    fs::rename(&gone.0, outer.0.join("moved")).expect("the scratch moves");
    let left = gone.removed().map_err(|error| error.kind());
    assert_eq!(left, Err(io::ErrorKind::NotFound));
    assert_eq!(names_in(&outer.0).len(), 3, "another tree is removed");
}

/// A case that takes its directory from its name by hand gives the value to `released`, which
/// returns the path the directory was made at and removes nothing; the helper's rule puts that
/// call ahead of the first act by hand. This case acts first, under a live value and on purpose,
/// to show that `released` removes nothing at a name the directory has left. The first value's
/// directory is
/// renamed away and the second one's is removed under its live value; at each old name the case
/// then makes another directory with a file in it. Behind the end of the scope that held the
/// values, each of those directories stands with its file, and so does the renamed tree. The
/// entry returns the made path and not the first field, into which the case writes another path
/// ahead of each call.
#[test]
fn a_scratch_handed_to_released_removes_nothing_at_the_name_its_directory_left() {
    let outer = Scratch::new("paths-released");
    let moved = outer.0.join("moved");
    let names = {
        let mut renamed = Scratch::under(&outer.0, "renamed");
        let mut removed = Scratch::under(&outer.0, "removed");
        let names = [renamed.0.clone(), removed.0.clone()];
        fs::File::create_new(names[0].join("own")).expect("a file is made");
        fs::rename(&names[0], &moved).expect("the scratch moves");
        fs::remove_dir(&names[1]).expect("the scratch is removed by hand");
        for name in &names {
            private(name);
            fs::File::create_new(name.join("kept")).expect("a file is made");
        }
        renamed.0.clone_from(&moved);
        removed.0.clone_from(&moved);
        assert_eq!(renamed.released(), names[0]);
        assert_eq!(removed.released(), names[1]);
        names
    };
    for name in &names {
        assert_eq!(names_in(name), ["kept"], "{}", name.display());
    }
    assert_eq!(names_in(&moved), ["own"]);
}

/// A value given up through `disowned` stays in place to read and removes nothing, also where a
/// panic unwinds past it. Its first field names the made path behind the call, and a second call
/// has no path to give. The case then takes the directory from its name by hand, plants another
/// with a file there and panics with the value alive: behind the unwinding, which the case
/// catches, the planted directory stands with its file.
#[test]
fn a_scratch_given_up_through_disowned_removes_nothing_where_a_panic_unwinds_past_it() {
    let outer = Scratch::new("paths-disowned");
    let mut made = Scratch::under(&outer.0, "made");
    let path = made.0.clone();
    assert_eq!(made.disowned(), Some(path.clone()));
    assert_eq!(made.disowned(), None);
    assert_eq!(made.0, path);
    let unwound = std::panic::catch_unwind(move || {
        fs::remove_dir(&made.0).expect("the scratch is removed by hand");
        private(&made.0);
        fs::File::create_new(made.0.join("kept")).expect("a file is planted");
        panic!("the case fails with its value alive");
    });
    assert!(unwound.is_err(), "the panic is caught");
    assert_eq!(names_in(&path), ["kept"]);
}

/// `spelled` writes `path` as the kernel writes a mount point into its mount table: a space, a
/// tab, a line feed and a backslash each as a backslash and the byte's three octal digits, and
/// every other byte as it stands.
fn spelled(path: &Path) -> Vec<u8> {
    let mut field = Vec::new();
    for &byte in path.as_os_str().as_bytes() {
        match byte {
            b' ' => field.extend(b"\\040"),
            b'\t' => field.extend(b"\\011"),
            b'\n' => field.extend(b"\\012"),
            b'\\' => field.extend(b"\\134"),
            _ => field.push(byte),
        }
    }
    field
}

/// `mounts` is a mount table in the form of `/proc/self/mountinfo`: the root mount, and one
/// mount at each of `points`, each a fifth field as the table spells it.
fn mounts(points: &[&[u8]]) -> Vec<u8> {
    let mut table = b"21 1 259:1 / / rw,relatime shared:1 - xfs /dev/root rw\n".to_vec();
    for point in points {
        table.extend(b"36 21 0:31 / ");
        table.extend(*point);
        table.extend(b" rw,nosuid shared:7 - tmpfs tmpfs rw,mode=700\n");
    }
    table
}

/// `planted` is the path of a scratch made in `parent` that holds one file, `own`, with its value
/// released: the case removes it through `removed_under` alone.
fn planted(parent: &Path) -> PathBuf {
    let made = Scratch::under(parent, "made").released();
    fs::File::create_new(made.join("own")).expect("a file is made");
    made
}

/// A removal under a mount table that names a mount point at the scratch's directory or below
/// it unlinks nothing and returns an error that names the mount point. Each row makes the
/// scratch in a directory of the row's first name, and gives that directory's resolved name,
/// the table's spelling of it, worked by hand, and the mount point's place below the scratch:
/// the scratch's own directory, a directory in it and one two levels down. One row makes the
/// scratch through a link, and the table names the directory the link leads to: a helper that
/// compares the path as it was made misses that mount. Five names hold the four bytes the table
/// escapes and a byte that is no UTF-8 text, which compares as it stands: a helper that
/// compares the escaped field misses the mount below such a name. Each such helper removes the
/// row's tree, as does one that removes ahead of the look. The mount's line stands between two
/// others, so a helper that reads the table's first or last line alone misses it too.
#[test]
fn a_removal_leaves_a_tree_whose_directory_or_one_below_it_the_mount_table_names() {
    let outer = Scratch::new("paths-mounted");
    private(&outer.0.join("plain"));
    symlink("plain", outer.0.join("link")).expect("a link is made");
    type Row = (&'static [u8], &'static [u8], &'static [u8], &'static [u8]);
    let rows: [Row; 9] = [
        (b"plain", b"plain", b"plain", b""),
        (b"plain", b"plain", b"plain", b"/bound"),
        (b"plain", b"plain", b"plain", b"/deep/bound"),
        (b"link", b"plain", b"plain", b"/bound"),
        (b"a b", b"a b", b"a\\040b", b"/bound"),
        (b"a\tb", b"a\tb", b"a\\011b", b"/bound"),
        (b"a\nb", b"a\nb", b"a\\012b", b"/bound"),
        (b"a\\b", b"a\\b", b"a\\134b", b"/bound"),
        (b"a\xffb", b"a\xffb", b"a\xffb", b"/bound"),
    ];
    for (name, resolved, field, below) in rows {
        let parent = outer.0.join(OsStr::from_bytes(name));
        if !parent.exists() {
            private(&parent);
        }
        let made = planted(&parent);
        let own = made.file_name().expect("a scratch has a name").as_bytes();
        let point = [
            outer.0.as_os_str().as_bytes(),
            b"/",
            resolved,
            b"/",
            own,
            below,
        ]
        .concat();
        let point = PathBuf::from(OsStr::from_bytes(&point));
        let field = [&spelled(&outer.0), &b"/"[..], field, b"/", own, below].concat();
        let table = mounts(&[b"/proc", &field, b"/sys"]);
        let refused = removed_under(&made, Ok(table)).map_err(|error| {
            assert_eq!(error.kind(), io::ErrorKind::ResourceBusy, "{error}");
            error.to_string()
        });
        let named = format!("the mount point {};", point.display());
        assert!(
            refused.as_ref().is_err_and(|said| said.contains(&named)),
            "{refused:?}"
        );
        assert_eq!(names_in(&made), ["own"], "{}", point.display());
    }
}

/// A removal under a mount table that names no mount point at the scratch's directory or below
/// it removes the tree, as a removal by name does. The table names the root, the scratch's
/// parent, a sibling whose name begins with the scratch's name and a mount point below that
/// sibling: none lies at the scratch's directory or below it, so a helper that compares the
/// paths as text and not by their components leaves the tree. A link that a holder put at the
/// made path passes the same look and is removed as a link: its target stays.
#[test]
fn a_removal_takes_a_tree_that_lies_beside_or_below_the_mount_points_the_table_names() {
    let outer = Scratch::new("paths-unmounted");
    let made = planted(&outer.0);
    let root = spelled(&made);
    let sibling = [root.as_slice(), b"-2"].concat();
    let below_sibling = [root.as_slice(), b"-2/bound"].concat();
    let table = mounts(&[b"/proc", &spelled(&outer.0), &sibling, &below_sibling]);
    removed_under(&made, Ok(table)).expect("a tree that holds no mount point is removed");
    assert_eq!(names_in(&outer.0), [""; 0]);
    let (link, target) = (outer.0.join("link"), outer.0.join("target"));
    private(&target);
    symlink(&target, &link).expect("a link is made");
    removed_under(&link, Ok(mounts(&[b"/proc"]))).expect("a link is removed as a link");
    assert_eq!(names_in(&outer.0), ["target"]);
}

/// A mount table that does not read, that holds no line, or that holds a line whose mount point
/// does not decode to an absolute path counts as a mount found: the removal unlinks nothing and
/// returns an error. The rows are a read that failed, an empty table and one of blank lines, a
/// line of four fields, a relative mount point, an escape cut short, one of a digit that is no
/// octal digit, one past a byte's value, a lone backslash, a whole table with one such line
/// behind its good ones, and two tables cut inside their last line: a whole one that lacks its
/// last line feed, and one cut inside the scratch's own name, where the part that is left
/// names a directory beside the scratch. A helper that passes over a line it cannot read, or
/// that takes a table cut inside a line for a whole one, removes the tree.
#[test]
fn a_removal_leaves_a_tree_under_a_mount_table_that_does_not_read_or_parse() {
    let outer = Scratch::new("paths-no-table");
    let made = planted(&outer.0);
    let denied = io::Error::new(io::ErrorKind::PermissionDenied, "the read is refused");
    let unread = removed_under(&made, Err(denied)).expect_err("the tree is removed");
    assert_eq!(unread.kind(), io::ErrorKind::PermissionDenied, "{unread}");
    let said = unread.to_string();
    assert!(said.contains("mountinfo: the read is refused;"), "{said}");
    assert_eq!(names_in(&made), ["own"]);
    let behind = [
        mounts(&[b"/proc"]).as_slice(),
        b"37 21 0:32 / /mnt\\x40 rw - tmpfs tmpfs rw\n",
    ]
    .concat();
    let mut cut = mounts(&[b"/proc"]);
    cut.pop();
    let beside = spelled(&made);
    let inside = [
        mounts(&[]).as_slice(),
        b"36 21 0:31 / ",
        &beside[..beside.len() - 3],
    ]
    .concat();
    let tables: [&[u8]; 11] = [
        b"",
        b"\n\n",
        b"21 1 259:1 /\n",
        b"21 1 259:1 / relative rw - xfs /dev/root rw\n",
        b"21 1 259:1 / /a\\04 rw - xfs /dev/root rw\n",
        b"21 1 259:1 / /a\\048 rw - xfs /dev/root rw\n",
        b"21 1 259:1 / /a\\777 rw - xfs /dev/root rw\n",
        b"21 1 259:1 / /a\\ rw - xfs /dev/root rw\n",
        &behind,
        &cut,
        &inside,
    ];
    for table in tables {
        let shown = String::from_utf8_lossy(table);
        let refused = removed_under(&made, Ok(table.to_vec())).map_err(|error| error.kind());
        assert_eq!(refused, Err(io::ErrorKind::InvalidData), "{shown:?}");
        assert_eq!(names_in(&made), ["own"], "{shown:?}");
    }
}

const TAKEN: &str = "KESTRIKE_PATHS_TAKEN_ROLE";
const TAKEN_FILTER: &str = "paths::tests::role_that_meets_a_taken_name";
/// The words a start of the role carries, which the role holds its own start to.
const TAKEN_WORDS: [&str; 3] = ["--exact", TAKEN_FILTER, "--test-threads=1"];

/// The constructor passes over a taken name and leaves it. The helper's counter is the process's,
/// one for every label, and a taken name leaves no trace, so beside other cases no reading of
/// counters tells a taken name met from a counter another thread drew. The case therefore runs
/// its two makings in a child of this executable, [`role_that_meets_a_taken_name`], which is the
/// one case of its process: there a second counter exactly two past the first shows that the call
/// drew the planted name, left it and took the next. A filter that matches no case ends with
/// success as well, so the case reads what the role left in its scratch: the planted directory
/// with its file, and no other entry.
#[test]
fn the_constructor_passes_over_a_taken_name_and_leaves_it() {
    let scratch = Scratch::new("paths-taken");
    let (passed, printed) = taken_role(&scratch.0);
    assert!(passed, "{printed}");
    let left = names_in(&scratch.0);
    let [planted] = left.as_slice() else {
        panic!("the role left {left:?}: {printed}");
    };
    assert!(planted.starts_with("kestrike-tools-taken-"), "{planted}");
    assert_eq!(names_in(&scratch.0.join(planted)), ["kept"]);
}

/// `taken_role` starts this executable again as [`role_that_meets_a_taken_name`], with `parent`
/// in the role's variable and the null device as its standard input, and returns whether the
/// child succeeded and what it printed.
fn taken_role(parent: &Path) -> (bool, String) {
    let output = std::process::Command::new(std::env::current_exe().expect("the executable"))
        .args(TAKEN_WORDS)
        .env(TAKEN, parent)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("the role starts");
    let printed = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.success(), printed)
}

/// The role takes its parent from its variable, so it makes its scratches by the checking entry:
/// a start with a parent that group and others can write, with no sticky bit, fails with the
/// entry's refusal, which names that parent, and leaves it empty and unentered: its modification
/// time is the one the case set ahead of the start, so nothing was made in it and removed.
#[test]
fn the_role_that_meets_a_taken_name_makes_nothing_in_a_parent_that_others_can_write() {
    let scratch = Scratch::new("paths-taken-open");
    let open = scratch.0.join("open");
    private(&open);
    fs::set_permissions(&open, fs::Permissions::from_mode(0o777)).expect("the mode is set");
    aged(&open);
    let (passed, printed) = taken_role(&open);
    fs::set_permissions(&open, fs::Permissions::from_mode(0o700)).expect("set to 0700");
    assert!(!passed, "{printed}");
    let refusal = format!(
        "the scratch parent {0} lies in {0}, which another account owns or which group or others \
         can write without the sticky bit",
        open.display()
    );
    assert!(printed.contains(&refusal), "{printed}");
    assert!(names_in(&open).is_empty(), "{printed}");
    assert!(unentered(&open), "an entry was made and removed");
}

/// The role of [`the_constructor_passes_over_a_taken_name_and_leaves_it`]: it returns at once
/// unless it was started as that case starts it. Alone in its process, it makes a first scratch
/// by [`Scratch::within`], which checks the lineage of the parent its variable names, plants a
/// directory with a file at the one next name in the first scratch's own parent, and makes a
/// second scratch there, whose counter must be exactly two past the first. The second is gone
/// behind its drop and the planted file stands; the first goes with the role's end, so the
/// planted directory is all the role leaves.
#[test]
fn role_that_meets_a_taken_name() {
    let started: Vec<String> = std::env::args().skip(1).collect();
    if started != TAKEN_WORDS {
        return;
    }
    let Some(parent) = std::env::var_os(TAKEN) else {
        return;
    };
    let counter = |path: &Path| -> (String, usize) {
        let name = path.file_name().and_then(OsStr::to_str);
        let (stem, at) = name
            .and_then(|name| name.rsplit_once('-'))
            .expect("a counter");
        (stem.to_owned(), at.parse().expect("a counter"))
    };
    let first = Scratch::within(Path::new(&parent), "taken");
    let parent = first.0.parent().expect("a scratch has a parent").to_owned();
    let (stem, at) = counter(&first.0);
    let planted = parent.join(format!("{stem}-{}", at + 1));
    private(&planted);
    fs::File::create_new(planted.join("kept")).expect("a file is planted");
    let second = Scratch::within(&parent, "taken");
    let made = second.0.clone();
    assert_eq!(counter(&made), (stem, at + 2), "{}", made.display());
    drop(second);
    let left = fs::symlink_metadata(&made).map_err(|error| error.kind());
    assert_eq!(
        left.err(),
        Some(io::ErrorKind::NotFound),
        "{}",
        made.display()
    );
    assert!(planted.join("kept").is_file(), "{}", planted.display());
}

/// Where the making fails for another reason than a taken name, `made` returns the error with the
/// system's kind and a text that is the path it tried, a colon and the system's text: here the
/// parent is a file. The path is the whole one the constructor tried: the parent, the helper's
/// name with the label and this process's id, and a counter, which the case reads as a number
/// and holds to no value: the counter is the process's own, and the other cases of the executable
/// move it.
#[test]
fn a_making_that_fails_gives_made_the_error_with_its_kind_and_the_path() {
    let scratch = Scratch::new("paths-error");
    let file = scratch.0.join("file");
    fs::File::create_new(&file).expect("the file is made");
    let error = Scratch::made(&file, "paths")
        .err()
        .expect("the making fails");
    assert_eq!(error.kind(), io::ErrorKind::NotADirectory);
    let said = error.to_string();
    let stem = format!("kestrike-tools-paths-{}-", std::process::id());
    let system = io::Error::from_raw_os_error(libc::ENOTDIR);
    let counter = said
        .strip_prefix(&format!("{}/{stem}", file.display()))
        .and_then(|rest| rest.strip_suffix(&format!(": {system}")));
    let counted = counter.is_some_and(|at| at.parse::<usize>().is_ok());
    assert!(counted, "{said}");
}

#[test]
fn a_private_directory_whose_mode_step_fails_is_removed_and_a_taken_name_is_left() {
    let scratch = Scratch::new("paths-private");
    let path = scratch.0.join("made");
    let refused = made_private(
        &path,
        |made| {
            assert!(made.is_dir(), "the mode step runs behind the mkdir");
            Err(io::Error::from_raw_os_error(libc::ENOTSUP))
        },
        |_| panic!("a failed mode step gets no judgment"),
    );
    assert_eq!(
        refused.map_err(|error| error.raw_os_error()),
        Err(Some(libc::ENOTSUP))
    );
    assert_eq!(names_in(&scratch.0), Vec::<String>::new());
    private_dir(&path).expect("the name is free");
    let mode = fs::metadata(&path).expect("the directory reads").mode();
    assert_eq!(mode & 0o7777, 0o700);
    fs::File::create_new(path.join("kept")).expect("an entry under the taken name");
    let unmade = |_: &Path| -> io::Result<()> { panic!("a taken name gets no mode step") };
    let taken = made_private(&path, unmade, |_| Ok(()));
    assert_eq!(
        taken.map_err(|error| error.kind()),
        Err(io::ErrorKind::AlreadyExists)
    );
    assert_eq!(names_in(&path), ["kept"]);
}

/// The helper reads the owner of the directory it made. A made directory that belongs to another
/// id than the real user id, for which a lineage is checked, is refused by a sentence that names
/// both ids, and the making removes it; this user's own passes.
#[test]
fn a_made_directory_that_belongs_to_another_user_id_is_refused_and_removed() {
    let scratch = Scratch::new("paths-foreign");
    let path = scratch.0.join("made");
    let tight = |made: &Path| fs::set_permissions(made, fs::Permissions::from_mode(0o700));
    let refused = made_private(&path, tight, |_| foreign(8, 7));
    let refused = refused.expect_err("another owner is refused");
    let sentence = "the directory that was made belongs to the user id 8 and not to this \
                    process's real user id 7, the one a lineage is checked for";
    assert_eq!(refused.to_string(), sentence);
    assert_eq!(names_in(&scratch.0), Vec::<String>::new());
    assert!(foreign(7, 7).is_ok());
}

/// A mode step that reports success proves no mode. The making reads the entry behind the step
/// and refuses one that is no directory whose permission bits are exactly 0700, by a sentence
/// that names the mode it read, and removes the directory it made: here the step leaves the
/// modes 0755, 0500 and 01700 in turn, and the judgment of the owner is not asked. A step that
/// puts a regular file of mode 0700 in the directory's place is refused the same way; that file
/// is no directory the making could remove, and the case removes it. The same name is then made
/// with a step that sets the mode: the judgment is handed a status of the made entry, a
/// directory of mode 0700 with the inode the name reads. The case does not tell one read of
/// that entry from two.
#[test]
fn a_mode_step_that_leaves_another_mode_is_refused_and_the_directory_removed() {
    let scratch = Scratch::new("paths-mode");
    let path = scratch.0.join("made");
    let unasked = |_: &fs::Metadata| -> io::Result<()> { panic!("another mode gets no judgment") };
    let said = |mode: u32| {
        format!(
            "the entry that was made reads as mode {mode:o} behind its mode step, or as no \
             directory, and not as a directory of mode 700"
        )
    };
    for mode in [0o755, 0o500, 0o1700] {
        let loose = |made: &Path| fs::set_permissions(made, fs::Permissions::from_mode(mode));
        let refused = made_private(&path, loose, unasked).expect_err("another mode is refused");
        assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied, "{mode:o}");
        assert_eq!(refused.to_string(), said(mode));
        assert_eq!(names_in(&scratch.0), Vec::<String>::new(), "{mode:o}");
    }
    let filed = |made: &Path| {
        fs::remove_dir(made)?;
        fs::File::create_new(made)?;
        fs::set_permissions(made, fs::Permissions::from_mode(0o700))
    };
    let refused = made_private(&path, filed, unasked).expect_err("a file is refused");
    assert_eq!(refused.to_string(), said(0o700));
    fs::remove_file(&path).expect("the file is removed");
    let tight = |made: &Path| fs::set_permissions(made, fs::Permissions::from_mode(0o700));
    let mut judged = None;
    let seen = |status: &fs::Metadata| {
        judged = Some((status.is_dir(), status.mode() & 0o7777, status.ino()));
        Ok(())
    };
    made_private(&path, tight, seen).expect("a step that sets the mode passes");
    let named = fs::symlink_metadata(&path).expect("the directory reads");
    assert_eq!(judged, Some((true, 0o700, named.ino())));
}

/// Cases write a scratch's path into a `PATH` value and other text by its display form, which
/// names another path where the bytes are no UTF-8 text. The checking entry refuses a parent
/// that resolves to such a path, reached here through a link with a plain name, ahead of any
/// `mkdir`: the directory stays empty and keeps the modification time the case set. The refusal
/// names the parent with the byte that is no text escaped, and not by its display form.
#[cfg(target_os = "linux")]
#[test]
fn a_parent_that_resolves_to_a_path_that_is_no_utf_8_text_is_refused_before_mkdir() {
    let scratch = Scratch::new("paths-bytes");
    let odd = scratch.0.join(OsStr::from_bytes(b"odd-\xff"));
    private(&odd);
    aged(&odd);
    let link = scratch.0.join("via");
    symlink(&odd, &link).expect("the link is made");
    let said = refusal(&link, || Scratch::within(&link, "paths-bytes"));
    let sentence = format!(
        "the scratch parent {odd:?} is no UTF-8 text, and cases write a scratch's path into a \
         PATH value and other text, where it would read as another path; use a directory whose \
         path is UTF-8 text"
    );
    assert_eq!(said, sentence);
    assert!(said.contains(r"/odd-\xFF"), "{said}");
    assert!(names_in(&odd).is_empty());
    assert!(unentered(&odd), "an entry was made and removed");
}

/// The making compares the owner of the directory it made with the id it is handed, which each
/// entry passes as the real user id. Handed the simulated other user's id, it refuses the
/// directory it made, which is this user's: the error reads as the path it tried, a colon and the
/// sentence with both ids, and the directory is gone. A making whose check left the comparison
/// out, swapped its ids or read another id than the one it is handed fails the case.
#[test]
fn a_making_handed_another_user_s_id_refuses_the_directory_it_made_and_removes_it() {
    let scratch = Scratch::new("paths-handed");
    let (uid, other) = (real_uid(), stranger());
    let refused = Scratch::unchecked(&scratch.0, "made", other);
    let error = refused.err().expect("the making is refused");
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    let said = error.to_string();
    let stem = format!("{}/kestrike-tools-made-", scratch.0.display());
    let sentence = format!(
        ": the directory that was made belongs to the user id {uid} and not to this process's \
         real user id {other}, the one a lineage is checked for"
    );
    assert!(
        said.starts_with(&stem) && said.ends_with(&sentence),
        "{said}"
    );
    assert_eq!(names_in(&scratch.0), Vec::<String>::new());
}

#[test]
fn role_that_makes_a_scratch() {
    let started: Vec<String> = std::env::args().skip(1).collect();
    if started != ["--exact", ROLE_FILTER, "--test-threads=1"] {
        return;
    }
    let Some(parent) = std::env::var_os(ROLE) else {
        return;
    };
    let scratch = Scratch::new("paths-role");
    assert_eq!(scratch.0.parent(), Some(Path::new(&parent)));
    let name = scratch.0.file_name().expect("a scratch has a name");
    fs::File::create_new(Path::new(&parent).join("made"))
        .and_then(|mut made| made.write_all(name.as_bytes()))
        .expect("the note is written");
}

/// The checking entries check a lineage for one user, the real one, and refuse a process whose
/// effective user id differs from it. With the two ids apart `one_user` refuses, by the sentence
/// that names both; with the two equal it returns that id. Which two ids the helper's own
/// `real_uid`, the private function of `tests/paths/scratch.rs`, hands to `one_user` is held by
/// no case; the `real_uid` this file imports from the library's `ownership` module reads the
/// real id alone and calls no `one_user`. An unprivileged test process cannot arrange a real and
/// an effective user id that differ, and no case changes its process's credentials, so no case
/// makes that call refuse: this case hands `one_user` its ids itself, and the helper has no seam
/// for the reading.
#[test]
fn a_process_whose_real_and_effective_user_ids_differ_is_refused() {
    let said = refusal(Path::new("the ids 7 and 8"), || one_user(7, 8));
    let sentence = "the real user id 7 and the effective user id 8 differ, so the lineage would be \
                    checked for one account and the scratch made for the other; run the tests \
                    with the real and effective user ids equal";
    assert_eq!(said, sentence);
    assert_eq!(one_user(7, 7), 7);
}

/// The walk refuses a member for its owner. For a simulated user that is not 0 and owns no member
/// of the scratch's lineage, with that user's id in the root's place too, `exposed` names a member
/// of the lineage that neither that user nor 0 owns. For this process's own ids the same lineage
/// has no exposed member, so no member's mode is refused, and the simulated user's member is named
/// for its owner. On a usual host that member is the first directory from the root that the id 0
/// does not own: the scratch itself in a temporary directory of the root's, a directory of this
/// user's above it where the temporary directory lies in one, or the first directory that reads as
/// the overflow id in a user namespace that leaves the root unmapped. Which of them it is depends
/// on the host's temporary directory and on its id map, so the case names the member by its place
/// in the lineage and by its owner, and not by a path. A leaf, a directory of this user's made
/// inside the scratch, shows that the walk reads the members above the last one: on the leaf it
/// names the same member as on the scratch, which is not the leaf and which the leaf's path
/// starts with. Where this user is 0
/// the lineage can be the root's own throughout, and the case asserts nothing of the walk for
/// another user.
#[test]
fn the_walk_names_a_member_that_another_account_owns() {
    let scratch = Scratch::new("paths-walk-owner");
    let (uid, root) = (real_uid(), root_id());
    assert_eq!(exposed(&scratch.0, uid, root), None);
    if uid == 0 {
        return;
    }
    let other = stranger();
    let member = exposed(&scratch.0, other, other);
    let member = member.expect("the walk names a member for a user that owns none");
    assert!(scratch.0.starts_with(&member), "{}", member.display());
    let owner = fs::symlink_metadata(&member).map(|status| status.uid());
    let owner = owner.expect("the member reads");
    assert!(![other, 0].contains(&owner), "{}", member.display());
    let leaf = scratch.0.join("leaf");
    private(&leaf);
    let above = exposed(&leaf, other, other);
    assert_eq!(
        above.as_deref(),
        Some(member.as_path()),
        "the walk on the leaf"
    );
}

/// The further root id comes from a file that the kernel serves and from no other. An ordinary
/// file of mode 0600, in a scratch, stands in for the sysctl, with the scratch as the root: the
/// root lies on no procfs, so no name is opened beneath it, the stand-in's owner is not read and
/// the id is 0, which adds no id to the ones the rule trusts. With that id in the root's place, a
/// simulated other user still finds this user's directory exposed where this user is not 0;
/// where the test runs as the id 0 the scratch is the id 0's own, which the rule trusts for
/// every user, and the case asserts that it is not exposed. Where the test runs as the id
/// 0, the case tries to give the stand-in to that other user, so a reading that took the
/// stand-in's owner would differ from 0 there as well. That change can be refused: a user
/// namespace that maps no second id refuses it as an invalid argument, and a process with no
/// right to change owners, or a file system that takes no change of owner, refuses it for want
/// of permission. Whatever the failure, the stand-in then stays this user's and the case goes on
/// with every assertion: where the owner could not be set, the two readings of the id do not
/// differ, and the case shows nothing of the stand-in's reading in that state. An absent name
/// gives 0. The case then reads the kernel's own file by itself: where `/proc` is the root of a
/// procfs, whatever process that procfs numbers as its own, which the case takes from readings
/// of its own that call nothing of the helper, and the file opens beneath it as a regular file
/// on that procfs, `root_id` is that file's owner; where the case's readings find no such root
/// or no such file, `root_id` is 0. The case takes the owner from its own descriptor and closes
/// that descriptor ahead of its call of `root_id`. That last assertion has two limits. The case
/// reads the file by its names beneath the root it holds, each with no link followed, a lookup
/// of its own beside the helper's, so the two can read different files where a name changes
/// between them. And where the file belongs to the id 0, as on a host outside a user namespace,
/// a `root_id` that returned a constant 0 would pass it.
#[test]
fn the_further_root_id_is_the_owner_of_a_file_on_a_procfs_and_of_no_other() {
    let scratch = Scratch::new("paths-root-id");
    let stand_in = scratch.0.join("overflowuid");
    fs::write(&stand_in, "65534\n").expect("the stand-in is written");
    fs::set_permissions(&stand_in, fs::Permissions::from_mode(0o600)).expect("set to 0600");
    let (uid, other) = (real_uid(), stranger());
    let opened = fs::File::open(&stand_in).expect("the stand-in opens");
    if uid == 0 {
        let _ = std::os::unix::fs::chown(&stand_in, Some(other), None);
    }
    assert!(!on_procfs(&opened), "an ordinary file lies on no procfs");
    let read = kernel_owner(&scratch.0, &["overflowuid"]);
    assert_eq!(read, 0, "an ordinary file's owner is taken as the root");
    let status = fs::symlink_metadata(&scratch.0).expect("the directory reads");
    assert_eq!(
        exposes(&status, other, read),
        uid != 0,
        "the stand-in's owner gains the trust of the root"
    );
    assert_eq!(kernel_owner(&scratch.0, &["absent"]), 0);
    let kernel = procfs_root(Path::new("/proc")).and_then(|root| {
        let file = beneath(root, &["sys", "kernel", "overflowuid"])?;
        let status = file.metadata().ok()?;
        (status.is_file() && served(&file)).then_some((file, status))
    });
    if let Some((file, _)) = &kernel {
        assert!(
            on_procfs(file),
            "the kernel's file reads as one on a procfs"
        );
    }
    let owner = kernel.map_or(0, |(_, status)| status.uid());
    assert_eq!(root_id(), owner);
}

/// `beneath` opens `names` one by one beneath the held directory `root`, each for reading with
/// no link followed and no wait for a writer, as `kernel_owner` opens its names, and returns the
/// last one it opened. A link or an absent name on the way gives `None`. Each name is one plain
/// name, which the function asserts: a name of more components would follow a link above its
/// last.
fn beneath(root: fs::File, names: &[&str]) -> Option<fs::File> {
    use rustix::fs::{Mode, OFlags, openat};
    let plain = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY;
    let mut held = std::os::fd::OwnedFd::from(root);
    for name in names {
        let one = !name.is_empty() && !name.contains('/') && ![".", ".."].contains(name);
        assert!(one, "{name:?} is no single plain name");
        held = openat(&held, *name, plain | OFlags::CLOEXEC, Mode::empty()).ok()?;
    }
    Some(fs::File::from(held))
}

/// `procfs_root` returns `root`, opened as `kernel_owner` opens its root, as a directory with no
/// link followed and no wait, where that descriptor is the root of a procfs: the state in which
/// `kernel_owner` reads beneath it, whatever process that procfs numbers as its own. It opens
/// first and gives `None` where the open fails, as it does for a link, a FIFO or a directory
/// this process may not read. It then takes the state from readings of that descriptor that
/// call nothing of the helper: its inode is 1 and its file system's type is the procfs's, by
/// [`served`]. In that state the helper's predicate must read the root as a procfs, so a
/// predicate that read none fails the case that asks and does not skip its reading. Another
/// file system at that name gives `None`, and no name holds the caller. The readings stand for
/// the descriptor at the call: `kernel_owner` opens the name again by itself.
#[cfg(target_os = "linux")]
fn procfs_root(root: &Path) -> Option<fs::File> {
    use rustix::fs::{Mode, OFlags, open};
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let held = open(
        root,
        flags | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let held = fs::File::from(held);
    let top = held.metadata().is_ok_and(|status| status.ino() == 1);
    if !(top && served(&held)) {
        return None;
    }
    assert!(on_procfs(&held), "the root of a procfs reads as one");
    Some(held)
}

/// Where the system is not Linux the helper reads no procfs, and the gate gives none.
#[cfg(not(target_os = "linux"))]
fn procfs_root(_: &Path) -> Option<fs::File> {
    None
}

/// `numbered` holds where the procfs whose root `root` is spells this process's id at its link
/// `self`, read beneath the descriptor: that procfs then numbers this process by the id the
/// process reads of itself, and the directory of that number beneath the root is this
/// process's. It matches a spelling and authenticates no process namespace.
fn numbered(root: &fs::File) -> bool {
    let id = std::process::id().to_string();
    let named = rustix::fs::readlinkat(root, "self", Vec::new());
    named.is_ok_and(|to| to.as_bytes() == id.as_bytes())
}

/// `served` holds where `file` lies on a procfs, by the cases' own reading of its file system's
/// type, which calls nothing of the helper.
#[cfg(target_os = "linux")]
fn served(file: &fs::File) -> bool {
    rustix::fs::fstatfs(file).is_ok_and(|system| system.f_type == rustix::fs::PROC_SUPER_MAGIC)
}

/// Where the system is not Linux no file reads as one on a procfs.
#[cfg(not(target_os = "linux"))]
fn served(_: &fs::File) -> bool {
    false
}

/// The cases' own gate takes a name for the root of a procfs by no open that follows a link or
/// waits for a writer: a link to `/proc` and a FIFO with no writer each give none. The calls run
/// on a thread whose answer the case awaits for five seconds, so a gate that waited would fail
/// the case and not hang it.
#[test]
fn the_cases_own_gate_takes_no_link_and_no_fifo_for_the_root_of_a_procfs() {
    let scratch = Scratch::new("paths-gate");
    let link = scratch.0.join("proc");
    symlink("/proc", &link).expect("the link is made");
    let fifo = scratch.0.join("fifo");
    let name = std::ffi::CString::new(fifo.as_os_str().as_bytes()).expect("no NUL");
    // SAFETY: `name` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let (answer, read) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        answer.send((procfs_root(&link).is_some(), procfs_root(&fifo).is_some()))
    });
    let gates = read.recv_timeout(std::time::Duration::from_secs(5));
    assert_eq!(gates, Ok((false, false)), "a gate follows a link or waits");
}

/// A FIFO with no writer gives no id, at the root's place and at the last name beneath an
/// ordinary root: each call returns 0. Neither call opens the FIFO. At the root's place the open
/// as a directory refuses it, and beneath an ordinary root the procfs test returns ahead of any
/// name's open. The calls run on a thread whose answer the case awaits for five seconds, so a
/// call that did not return would fail the case and not hang it.
#[test]
fn a_fifo_at_the_kernel_s_path_gives_no_root_id_and_holds_no_caller() {
    let scratch = Scratch::new("paths-fifo");
    let fifo = scratch.0.join("overflowuid");
    let name = std::ffi::CString::new(fifo.as_os_str().as_bytes()).expect("no NUL");
    // SAFETY: `name` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let (answer, read) = std::sync::mpsc::channel();
    let root = scratch.0.clone();
    std::thread::spawn(move || {
        let beneath = kernel_owner(&root, &["overflowuid"]);
        answer.send((kernel_owner(&fifo, &[]), beneath))
    });
    let owners = read.recv_timeout(std::time::Duration::from_secs(5));
    assert_eq!(owners, Ok((0, 0)), "an open waits for a writer");
}

/// A link gives no id, at the root's place and at a name beneath the root, and neither does a
/// directory of a procfs below its root. Each path here leads to the `status` file of this
/// process: through a link to `/proc` as the root, through `/proc/self` as the root, through the
/// name `self` beneath `/proc`, and through this process's directory as the root. A reading that
/// followed a link, or took a directory below the root for the root, would give that file's
/// owner as the root's, which is this user's id for an ordinary process. Where that owner is 0,
/// or where `/proc` is no procfs, each reading is 0 for another cause and the case shows
/// nothing. Where `/proc` is the root of a procfs that numbers this process by its own id, which
/// the case takes from readings that call nothing of the helper, the case first opens that
/// `status` file itself, name by name beneath the root it holds, and holds the helper's reading
/// by the plain names, this process's id and `status`, to the owner that descriptor reports: the
/// one arm of `kernel_owner` that returns an id, without which the four readings of 0 show no
/// refusal. The kernel gives that file to the id 0 for a process it does not let others inspect,
/// and an owner of 0 there shows nothing of the arm: a reader that returned a constant 0 would
/// pass. In that state the helper's predicate must read the root as a procfs, so a predicate
/// that read none fails the case and does not skip the reading.
#[test]
fn a_link_or_a_directory_below_the_root_of_a_procfs_gives_no_root_id() {
    let id = std::process::id().to_string();
    let own = PathBuf::from(format!("/proc/{id}"));
    let root = procfs_root(Path::new("/proc")).filter(numbered);
    let status = root.and_then(|root| beneath(root, &[id.as_str(), "status"]));
    let status = status.filter(served).and_then(|file| file.metadata().ok());
    if let Some(status) = status.filter(fs::Metadata::is_file) {
        let plain = kernel_owner(Path::new("/proc"), &[id.as_str(), "status"]);
        assert_eq!(plain, status.uid(), "this process's file beneath the root");
    }
    let scratch = Scratch::new("paths-link");
    let link = scratch.0.join("proc");
    symlink("/proc", &link).expect("the link is made");
    assert_eq!(
        kernel_owner(&link, &[id.as_str(), "status"]),
        0,
        "a link as the root"
    );
    let linked = kernel_owner(Path::new("/proc/self"), &["status"]);
    assert_eq!(linked, 0, "the kernel's link as the root");
    let beneath = kernel_owner(Path::new("/proc"), &["self", "status"]);
    assert_eq!(beneath, 0, "a link beneath the root");
    assert_eq!(
        kernel_owner(&own, &["status"]),
        0,
        "a directory below the root"
    );
}

/// The directory is this user's, a child of the case's private scratch, so no mode the case sets
/// opens the scratch itself. Where this user is not 0, the rule of the lineage check holds
/// for it for another user at mode 1777 and at mode 0700, unless the root id reads as its owner's,
/// as the directories of root read as the overflow id in a user namespace that maps one user alone.
/// The rule is read on the directory's own status: the walk names the first member from the root
/// that the rule holds for, and for another user that can be a directory of this user's above the
/// scratch.
#[test]
fn a_sticky_directory_of_another_account_is_refused() {
    let scratch = Scratch::new("paths-owner");
    let subject = scratch.0.join("subject");
    private(&subject);
    fs::set_permissions(&subject, fs::Permissions::from_mode(0o1777)).expect("the mode is set");
    let (uid, root) = (real_uid(), root_id());
    let other = stranger();
    let first = |uid: u32, root: u32| {
        let status = fs::symlink_metadata(&subject).expect("the directory reads");
        exposes(&status, uid, root)
    };
    assert_eq!(exposed(&subject, uid, root), None);
    assert_eq!(first(other, other), uid != 0);
    assert!(!first(other, uid));
    fs::set_permissions(&subject, fs::Permissions::from_mode(0o777)).expect("the mode is set");
    assert!(first(other, uid));
    fs::set_permissions(&subject, fs::Permissions::from_mode(0o700)).expect("set to 0700");
    assert_eq!(exposed(&subject, uid, root), None);
    assert_eq!(first(other, other), uid != 0);
    assert!(!first(other, uid));
}

#[test]
fn resolve_naming_resolves_as_resolve_does_and_names_the_path_of_a_loop() {
    let scratch = Scratch::new("paths-naming");
    let top = fs::canonicalize(&scratch.0).expect("the scratch resolves");
    let plain = scratch.0.join("missing/name");
    assert_eq!(
        resolve_naming(&plain, DEPTH).map_err(|(_, link)| link),
        resolve(&plain).map_err(|_| None)
    );
    symlink("loop", scratch.0.join("loop")).expect("a link to itself");
    let (looped, link) = resolve_naming(&scratch.0.join("loop/x"), DEPTH).expect_err("a loop");
    let end = top.join("loop/x");
    assert_eq!(
        (looped.raw_os_error(), link.as_deref()),
        (None, Some(end.as_os_str().as_bytes()))
    );
}

#[test]
fn the_limit_counts_the_links_under_resolution_and_frees_a_link_at_its_end() {
    let scratch = tree();
    let base = fs::canonicalize(&scratch.0).expect("the scratch resolves");
    let behind = resolve_naming(&base.join("link/../down/x"), 1).map_err(|(error, _)| error);
    assert_eq!(behind.expect("two links in turn"), base.join("real/deep/x"));
    let (nested, _) = resolve_naming(&base.join("real/up/x"), 1).expect_err("a link in a link");
    let inner = nested.get_ref().expect("a nesting error");
    assert!(inner.is::<super::Nested>(), "{nested}");
    let within = resolve_naming(&base.join("real/up/x"), 2).map_err(|(error, _)| error);
    assert_eq!(within.expect("two nested links"), base.join("real/x"));
}

/// `/proc/1/cwd` is a link whose `readlink` the kernel denies a user who may not inspect the
/// process with PID 1. The test runs its assertions when `lstat` identifies the symlink and
/// `readlink` fails with `EACCES`, and prints that it skipped elsewhere.
#[cfg(target_os = "linux")]
#[test]
fn resolve_naming_names_the_link_the_walk_cannot_read_and_resolve_keeps_its_error() {
    let unreadable = Path::new("/proc/1/cwd");
    let link = fs::symlink_metadata(unreadable).is_ok_and(|status| status.is_symlink());
    let denied = match fs::read_link(unreadable) {
        Err(denied) if link && denied.raw_os_error() == Some(libc::EACCES) => denied,
        _ => {
            println!("skipped: /proc/1/cwd is no link this user is denied");
            return;
        }
    };
    let scratch = Scratch::new("paths-unread");
    symlink(unreadable, scratch.0.join("through")).expect("a link to the link");
    for path in [
        unreadable.to_owned(),
        unreadable.join("below"),
        scratch.0.join("through/below"),
    ] {
        let plain = resolve(&path).expect_err("the link is unread");
        assert_eq!(plain.raw_os_error(), denied.raw_os_error(), "{path:?}");
        assert!(plain.get_ref().is_none(), "{path:?}");
        let (error, link) = resolve_naming(&path, DEPTH).expect_err("the link is unread");
        assert_eq!(error.raw_os_error(), denied.raw_os_error(), "{path:?}");
        assert_eq!(link.as_deref(), Some(&b"/proc/1/cwd"[..]), "{path:?}");
    }
}
