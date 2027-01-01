//! The walk opens each child through its parent descriptor and checks the opened descriptor. It returns the
//! directory at the end of that chain.
//!
//! The fixture's directory mode determines the expected `PathFault::Writable` value.

use std::fs;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use super::binder::{OPENED, PathFault, Trusted};
use super::binder_tests::private_base;
use super::fixture::{ReplayScratch, euid};

/// Every directory from the root through the scratch base passes the walk's checks, so each refusal identifies
/// an entry in the test fixture.
fn scratch(name: &str) -> ReplayScratch {
    ReplayScratch::create(&private_base(), name)
}

fn tree(path: &Path) -> PathBuf {
    let state = path.join("state");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&state)
        .unwrap();
    state
}

fn place(entry: &fs::Metadata) -> (u64, u64) {
    (entry.dev(), entry.ino())
}

thread_local! {
    /// How many entries the last [`walked`] walk on this thread opened behind its first open of `at`.
    static OPENED_BEHIND: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `walked` runs `act` immediately after the first open at `at` during the walk of `path`, and counts the
/// entries the walk opens behind that open into [`OPENED_BEHIND`].
fn walked(
    path: &Path,
    at: &Path,
    act: impl FnOnce() + 'static,
) -> Result<(PathBuf, (u64, u64)), (PathBuf, PathFault)> {
    let (at, mut act) = (at.to_owned(), Some(act));
    let mut behind = None;
    OPENED_BEHIND.set(0);
    OPENED.set(Some(Box::new(move |opened: &Path| {
        behind = behind.map(|behind: usize| behind + 1);
        if opened == at && behind.is_none() {
            behind = Some(0);
            act.take().into_iter().for_each(|act| act());
        }
        OPENED_BEHIND.set(behind.unwrap_or(0));
    })));
    let trusted = Trusted::read(euid()).unwrap();
    let walked = trusted.judged(path);
    OPENED.set(None);
    walked
        .map(|(canonical, held)| (canonical, place(&held.metadata().unwrap())))
        .map_err(|refused| (refused.path, refused.fault))
}

fn swap(shared: &Path, private: &Path, aside: &Path) -> impl FnOnce() + 'static {
    let (shared, private, aside) = (shared.to_owned(), private.to_owned(), aside.to_owned());
    move || {
        fs::rename(&shared, &aside).unwrap();
        fs::rename(&private, &shared).unwrap();
    }
}

/// A world-writable directory is the last entry the walk opens: the walk judges it on the descriptor of that
/// open and opens nothing below it. A private directory takes its name behind that open and ahead of the
/// judgment. The opened directory's `0o777` mode determines the refusal.
#[test]
fn a_directory_swapped_behind_the_last_entry_s_open_is_judged_as_the_walk_reached_it() {
    let scratch = scratch("walk-plain");
    let root = scratch.path();
    let (shared, private, aside) = (root.join("at"), root.join("private"), root.join("aside"));
    let (state, _) = (tree(&shared), tree(&private));
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).unwrap();
    let refused = walked(&state, &shared, swap(&shared, &private, &aside));
    assert!(aside.join("state").is_dir(), "the swap ran");
    assert_eq!(refused, Err((shared, PathFault::Writable(0o777))));
    assert_eq!(
        OPENED_BEHIND.get(),
        0,
        "the walk opens nothing behind the entry it refuses"
    );
}

/// The path reaches the world-writable directory through a link, and the swap runs behind the walk's open of
/// the link's target, the last entry the walk opens. The opened target's `0o777` mode determines the refusal.
#[test]
fn a_link_s_target_swapped_behind_the_last_entry_s_open_is_judged_as_the_walk_reached_it() {
    let scratch = scratch("walk-linked");
    let root = fs::canonicalize(scratch.path()).unwrap();
    let (shared, private, aside) = (root.join("at"), root.join("private"), root.join("aside"));
    for directory in [&shared, &private] {
        tree(directory);
    }
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).unwrap();
    let hop = root.join("hop");
    symlink(&shared, &hop).unwrap();
    let refused = walked(&hop.join("state"), &shared, swap(&shared, &private, &aside));
    assert!(aside.join("state").is_dir(), "the swap ran");
    assert_eq!(refused, Err((shared, PathFault::Writable(0o777))));
    assert_eq!(
        OPENED_BEHIND.get(),
        0,
        "the walk opens nothing behind the entry it refuses"
    );
}

#[test]
fn the_walk_resolves_each_spelling_to_the_kernel_s_path_and_directory() {
    let scratch = scratch("walk-spellings");
    let root = fs::canonicalize(scratch.path()).unwrap();
    let (one, _) = (root.join("one"), tree(&root.join("two")));
    tree(&one);
    symlink("one", root.join("relative")).unwrap();
    symlink(&one, root.join("absolute")).unwrap();
    symlink("relative/state", root.join("nested")).unwrap();
    symlink("../two", one.join("up")).unwrap();
    let spellings = [
        "one/state",
        "one/state/",
        "one/./state/.",
        "one/../one/state",
        "one/state/../../two/state",
        "relative/state",
        "absolute/state",
        "nested",
        "nested/",
        "one/up/state",
        "relative",
    ];
    for spelled in spellings {
        let spelled = root.join(spelled);
        let resolved = fs::canonicalize(&spelled).unwrap();
        let kernel = (resolved, place(&fs::metadata(&spelled).unwrap()));
        let found = walked(&spelled, Path::new(""), || {});
        assert_eq!(found, Ok(kernel), "{spelled:?}");
    }
    let file = one.join("file");
    fs::write(&file, b"").unwrap();
    for (spelled, fault) in [
        ("one/absent", PathFault::Unread),
        ("one/file/", PathFault::Unread),
        ("one/file/..", PathFault::Unread),
        ("one/file/state", PathFault::Unread),
    ] {
        let spelled = root.join(spelled);
        assert!(fs::metadata(&spelled).is_err(), "premise: {spelled:?}");
        let refused = walked(&spelled, Path::new(""), || {});
        assert_eq!(refused, Err((spelled, fault)));
    }
}

/// `hop0` counts as the first link, so `hop39` reaches the 40-link limit and `hop40` exceeds it.
#[test]
fn the_walk_follows_forty_links_as_the_kernel_does_and_refuses_the_next() {
    let scratch = scratch("walk-links");
    let root = fs::canonicalize(scratch.path()).unwrap();
    let state = tree(&root.join("one"));
    symlink("one/state", root.join("hop0")).unwrap();
    for hop in 1..=40 {
        symlink(format!("hop{}", hop - 1), root.join(format!("hop{hop}"))).unwrap();
    }
    let (most, more) = (root.join("hop39"), root.join("hop40"));
    let kernel = place(&fs::metadata(&most).unwrap());
    assert!(fs::metadata(&more).is_err(), "premise: 41 links");
    assert_eq!(walked(&most, Path::new(""), || {}), Ok((state, kernel)));
    let refused = walked(&more, Path::new(""), || {});
    assert_eq!(refused, Err((more, PathFault::Unresolved)));
}

/// After the rename, `..` from the directory the walk entered as `one/state` leads to `two`.
#[test]
fn a_directory_moved_under_the_walk_does_not_lead_its_parent_step_elsewhere() {
    let scratch = scratch("walk-moved");
    let root = scratch.path();
    let (state, other) = (tree(&root.join("one")), tree(&root.join("two")));
    let moved = other.parent().unwrap().join("moved");
    let spelled = state.join("../state");
    let refused = walked(&spelled, &state.clone(), move || {
        fs::rename(&state, &moved).unwrap();
    });
    assert!(other.is_dir(), "premise: the other parent holds a `state`");
    assert_eq!(refused, Err((spelled, PathFault::Unread)));
}
