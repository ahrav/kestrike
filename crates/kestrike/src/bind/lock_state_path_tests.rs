//! The directory an owner lock holds is the one its state path names at the lock's open.
//!
//! - STATE-PATH: `OwnerLock::acquire` resolves the path it is given in one open and keeps that descriptor. The
//!   lock entry and the lock's directory belong to the opened directory, whatever directory the path's canonical
//!   name leads to before or after that open. The lock's `state_dir` is the canonical path of the given path,
//!   and `acquire` returns a lock when that path and the given path each named the opened directory at its
//!   lookup.
//!
//! Cleanup precedes the assertions, so a failed assertion leaves no scratch directory behind.

use std::cell::{Cell, RefCell};
use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::held_directory::HeldDirectory;
use super::lock::OwnerLock;
use super::lock_link_tests::locked;
use super::replay_control::ahead_of;

/// `Observed` distinguishes the directory `Scene::replaced_ahead_of` moves aside, the first directory, from the
/// stand-in at its former path.
#[derive(Debug, PartialEq, Eq)]
struct Observed {
    /// The pair holds the replacement closure's run count and whether its last run both renamed the first
    /// directory and created the stand-in.
    acted: (usize, bool),
    outcome: Result<(), io::ErrorKind>,
    /// Whether the returned lock's directory has the first directory's device and inode. `None` when `acquire`
    /// returned an error.
    holds_first: Option<bool>,
    /// The returned lock's `state_dir`. `None` when `acquire` returned an error.
    label: Option<PathBuf>,
    /// Whether a second descriptor of the first directory's `bind.lock` meets lock contention while the caller
    /// holds the `acquire` result.
    first_locked: bool,
    /// Whether the stand-in is a directory that holds a `bind.lock` entry.
    stand_in_entry: bool,
    /// The outcome of a second `acquire` on the same path once the first result is dropped.
    later: Result<(), io::ErrorKind>,
}

/// The entry the replacement closure creates at the first directory's former path.
#[derive(Clone, Copy)]
enum StandIn {
    Directory,
    /// A symbolic link to the first directory at its new path.
    LinkToFirst,
}

/// A scratch directory that holds the first directory at `state`. `anchor` holds the first directory open, so
/// `anchor.anchored()` names it wherever a rename puts it.
struct Scene {
    dir: PathBuf,
    state: PathBuf,
    aside: PathBuf,
    anchor: HeldDirectory,
}

impl Scene {
    fn new(name: &str) -> Self {
        let dir = crate::scratch::own_dir(
            &fs::canonicalize(std::env::temp_dir()).unwrap(),
            &format!("state-path-{name}"),
            0o700,
        );
        let (state, aside) = (dir.join("owner"), dir.join("owner-aside"));
        fs::create_dir(&state).unwrap();
        let anchor = HeldDirectory::open(&state).unwrap();
        Self {
            dir,
            state,
            aside,
            anchor,
        }
    }

    fn anchored(&self) -> PathBuf {
        self.anchor.anchored().join(".")
    }

    /// During `acquire(given)`, the closure moves `state` to `aside` and creates `stand_in` at `state` before
    /// `phase`. `replaced_ahead_of` removes the scratch directory before returning.
    fn replaced_ahead_of(self, phase: &'static str, given: &Path, stand_in: StandIn) -> Observed {
        let first = self.anchor.metadata().unwrap();
        let acted = Rc::new(Cell::new((0_usize, false)));
        let (ran, state, aside) = (Rc::clone(&acted), self.state.clone(), self.aside.clone());
        let ahead = ahead_of(phase, move || {
            let (runs, _) = ran.get();
            let moved = fs::rename(&state, &aside).is_ok();
            let made = match stand_in {
                StandIn::Directory => fs::create_dir(&state).is_ok(),
                StandIn::LinkToFirst => symlink(&aside, &state).is_ok(),
            };
            ran.set((runs + 1, moved && made));
        });
        let held = OwnerLock::acquire(given);
        drop(ahead);
        let lock = held.as_ref().ok();
        let at_state = fs::symlink_metadata(&self.state);
        let mut observed = Observed {
            acted: acted.get(),
            outcome: held.as_ref().map(drop).map_err(io::Error::kind),
            holds_first: lock.map(|lock| lock.directory().is(&first).unwrap()),
            label: lock.map(|lock| lock.state_dir().to_owned()),
            first_locked: locked(&self.aside.join("bind.lock")),
            stand_in_entry: at_state.is_ok_and(|entry| entry.is_dir())
                && fs::symlink_metadata(self.state.join("bind.lock")).is_ok(),
            later: Ok(()),
        };
        drop(held);
        observed.later = OwnerLock::acquire(given)
            .map(drop)
            .map_err(|error| error.kind());
        fs::remove_dir_all(self.dir).unwrap();
        observed
    }
}

/// The lock `acquire` returns on the first directory, labelled with the path the rename gave it.
fn locked_first(aside: PathBuf) -> Observed {
    Observed {
        acted: (1, true),
        outcome: Ok(()),
        holds_first: Some(true),
        label: Some(aside),
        first_locked: true,
        stand_in_entry: false,
        later: Ok(()),
    }
}

/// When the state path or `state_dir` names a different directory than the opened one, `acquire` returns an
/// error and releases the first directory's lock. The stand-in's entries remain unchanged, and a second
/// `acquire` succeeds.
fn refused() -> Observed {
    Observed {
        acted: (1, true),
        outcome: Err(io::ErrorKind::Other),
        holds_first: None,
        label: None,
        first_locked: false,
        stand_in_entry: false,
        later: Ok(()),
    }
}

/// A caller that holds its state directory open and passes a path through that descriptor gets a lock on that
/// directory. After the replacement, the descriptor-relative path still names the first directory, while the
/// first directory's former canonical path names the stand-in.
#[test]
fn a_stand_in_at_the_canonical_name_ahead_of_the_open_leaves_the_lock_on_the_directory_the_given_path_names()
 {
    let scene = Scene::new("anchored");
    let (given, aside) = (scene.anchored(), scene.aside.clone());
    let observed = scene.replaced_ahead_of("ownerLockOpen", &given, StandIn::Directory);
    assert_eq!(observed, locked_first(aside));
}

/// If the given path names the stand-in at open time, `acquire` locks the stand-in and returns its path in
/// `state_dir`.
#[test]
fn a_path_re_pointed_ahead_of_the_open_locks_the_directory_it_names_at_the_open() {
    let scene = Scene::new("named-at-open");
    let state = scene.state.clone();
    let observed = scene.replaced_ahead_of("ownerLockOpen", &state, StandIn::Directory);
    assert_eq!(
        observed,
        Observed {
            acted: (1, true),
            outcome: Ok(()),
            holds_first: Some(false),
            label: Some(state),
            first_locked: false,
            stand_in_entry: true,
            later: Ok(()),
        }
    );
}

/// `acquire` resolves `state_dir` once it holds the lock, so a rename between the directory's open and the lock
/// entry's open yields the first directory's new path.
#[test]
fn a_held_directory_renamed_while_its_lock_is_taken_is_labelled_with_its_new_path() {
    let scene = Scene::new("renamed");
    let (given, aside) = (scene.anchored(), scene.aside.clone());
    let observed = scene.replaced_ahead_of("ownerLockFile", &given, StandIn::Directory);
    assert_eq!(observed, locked_first(aside));
}

/// Once `acquire` holds the first directory's lock, the given path names the stand-in.
#[test]
fn a_path_re_pointed_while_the_lock_is_taken_refuses_the_lock() {
    let scene = Scene::new("re-pointed");
    let state = scene.state.clone();
    let observed = scene.replaced_ahead_of("ownerLockFile", &state, StandIn::Directory);
    assert_eq!(observed, refused());
}

/// The rename follows the resolution of `state_dir`, so that path names the stand-in when `acquire` compares
/// it with the held directory. The given path still names the first directory.
#[test]
fn a_state_dir_that_names_a_stand_in_refuses_the_lock() {
    let scene = Scene::new("label-stand-in");
    let given = scene.anchored();
    let observed = scene.replaced_ahead_of("ownerLockNames", &given, StandIn::Directory);
    assert_eq!(observed, refused());
}

/// `acquire` compares the final `state_dir` entry itself with the held directory. If that entry is a link to
/// the held directory, `acquire` returns an error.
#[test]
fn a_state_dir_that_names_a_link_to_the_held_directory_refuses_the_lock() {
    let scene = Scene::new("label-link");
    let given = scene.anchored();
    let observed = scene.replaced_ahead_of("ownerLockNames", &given, StandIn::LinkToFirst);
    assert_eq!(observed, refused());
}

/// The configured path is a link to the state directory. The directory moves aside for a stand-in once
/// `acquire` holds it open and returns to its name ahead of `acquire`'s comparisons, so `acquire` resolves
/// the configured name while the kernel reports the held directory under its name aside. `acquire` returns
/// the lock on the first directory, and `state_dir` equals `fs::canonicalize` of the configured link.
#[test]
fn a_lock_taken_through_a_final_link_has_the_canonical_path_of_the_configured_name_as_its_state_dir()
 {
    let scene = Scene::new("configured-link");
    let configured = scene.dir.join("configured");
    symlink(&scene.state, &configured).unwrap();
    let first = scene.anchor.metadata().unwrap();
    let acted = Rc::new(Cell::new((false, false)));
    let pending = Rc::new(RefCell::new(None));
    let (left_at, returns, state, aside) = (
        Rc::clone(&acted),
        Rc::clone(&pending),
        scene.state.clone(),
        scene.aside.clone(),
    );
    let ahead = ahead_of("ownerLockFile", move || {
        let left = fs::rename(&state, &aside).is_ok() && fs::create_dir(&state).is_ok();
        left_at.set((left, false));
        let returned_at = Rc::clone(&left_at);
        let back = ahead_of("ownerLockNames", move || {
            let returned = fs::remove_dir(&state).is_ok() && fs::rename(&aside, &state).is_ok();
            returned_at.set((left, returned));
        });
        *returns.borrow_mut() = Some(back);
    });
    let held = OwnerLock::acquire(&configured);
    drop((ahead, pending.borrow_mut().take()));
    let taken = held
        .as_ref()
        .map(|lock| {
            let holds_first = lock.directory().is(&first).unwrap();
            (holds_first, lock.state_dir().to_owned())
        })
        .map_err(io::Error::kind);
    let canonical = fs::canonicalize(&configured).map_err(|error| error.kind());
    let state = scene.state.clone();
    drop(held);
    fs::remove_dir_all(scene.dir).unwrap();
    assert_eq!(
        (acted.get(), taken, canonical),
        ((true, true), Ok((true, state.clone())), Ok(state)),
        "((the directory left its name, it returned), (the lock holds the first directory, state_dir), the canonical path of the configured link)"
    );
}
