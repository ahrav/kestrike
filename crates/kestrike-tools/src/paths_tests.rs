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

use crate::paths::{DEPTH, Leaves, Outside, confined, plain, realpath, resolve, single, within};

/// `Scratch` is a directory the test process created itself, with mode 0700, and removes on drop. A name
/// that already exists is left as it is and the next name is tried.
pub(crate) struct Scratch(pub(crate) PathBuf);

impl Scratch {
    pub(crate) fn new(label: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let at = NEXT.fetch_add(1, Ordering::Relaxed);
            let parent = std::env::temp_dir()
                .canonicalize()
                .expect("the temporary directory resolves");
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

#[test]
fn links_nested_past_the_depth_are_refused() {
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
    let outside = scratch.0.join("outside/file").display().to_string();
    let rows: [(&str, Option<Leaves>); 21] = [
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
    ];
    for (path, leaves) in rows {
        let found = confined(&root, Path::new(path));
        match (found, leaves) {
            (Ok(joined), None) => assert_eq!(joined, root.join(path), "{path}"),
            (Err(outside), Some(leaves)) => {
                assert_eq!(outside.leaves(), leaves, "{path}");
                let reason = match leaves {
                    Leaves::Absolute => "is absolute",
                    Leaves::Parent => "holds a .. component",
                    Leaves::Link => "leaves the checkout through a link",
                };
                assert_eq!(outside.to_string(), format!("{path} {reason}"), "{path}");
                assert_eq!(plain(Path::new(path)).is_err(), leaves != Leaves::Link);
            }
            (found, leaves) => panic!("{path}: {leaves:?}, not {found:?}"),
        }
    }
    let error = confined(&root, Path::new("a/out"))
        .expect_err("the link leaves")
        .named("the declared file 'a/out'".to_owned())
        .into_error();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(Outside::of(&error).map(Outside::leaves), Some(Leaves::Link));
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
