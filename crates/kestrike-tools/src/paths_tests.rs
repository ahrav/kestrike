//! `resolve` keeps a missing component as written, follows relative and absolute link targets, leaves a
//! link loop and what follows it unresolved, and refuses a final path that loops and links nested past
//! `DEPTH`.

use std::ffi::OsStr;
use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::paths::{
    DEPTH, Leaves, Outside, confined, plain, reached, realpath, resolve, single, within,
};

const MAIN_THREAD_STACK: usize = 8 << 20;

/// `on_main_thread_stack` runs `body` on a thread of [`MAIN_THREAD_STACK`] bytes that carries the calling
/// thread's name, and resumes a panic of `body` on the caller. In an unoptimized build the walk of
/// [`DEPTH`] nested links overflows a thread's default 2 MiB stack.
pub(crate) fn on_main_thread_stack(body: impl FnOnce() + Send + 'static) {
    let mut builder = std::thread::Builder::new().stack_size(MAIN_THREAD_STACK);
    if let Some(name) = std::thread::current().name() {
        builder = builder.name(name.to_owned());
    }
    builder
        .spawn(body)
        .expect("the thread starts")
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
}

/// `Scratch` is a directory the test process created itself, with mode 0700, and removes on drop. A name
/// that already exists is left as it is and the next name is tried.
pub(crate) struct Scratch(pub(crate) PathBuf);

impl Scratch {
    pub(crate) fn new(label: &str) -> Self {
        let parent = std::env::temp_dir()
            .canonicalize()
            .expect("the temporary directory resolves");
        Self::under(&parent, label)
    }

    pub(crate) fn under(parent: &Path, label: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let at = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!(
                "kestrike-tools-{label}-{}-{at}",
                std::process::id()
            ));
            match DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("{}: {error}", path.display()),
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn names_in(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .expect("lists")
        .map(|entry| {
            entry
                .expect("lists")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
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
            format!("symlink loop from {}", at(named).display()),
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
    on_main_thread_stack(|| {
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
