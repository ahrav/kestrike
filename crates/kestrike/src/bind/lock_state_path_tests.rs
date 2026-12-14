//! The directory an owner lock holds is the one its state path names at the lock's open.
//!
//! - STATE-PATH: `OwnerLock::acquire` resolves the path it is given in one open and keeps that descriptor. The
//!   lock entry and the lock's directory belong to the opened directory, whatever directory the path's canonical
//!   name leads to before or after that open.
//!
//! Cleanup precedes the assertions, so a failed assertion leaves no scratch directory behind.

use std::cell::Cell;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::held_directory::HeldDirectory;
use super::lock::OwnerLock;
use super::lock_link_tests::locked;
use super::replay_control::ahead_of;

fn scratch(name: &str) -> PathBuf {
    crate::scratch::own_dir(&std::env::temp_dir(), &format!("state-path-{name}"), 0o700)
}

/// `Observed` distinguishes the first directory, which the replacement closure of [`replaced_ahead_of`] moves
/// aside, from the stand-in that closure makes at the first directory's former path.
#[derive(Debug, PartialEq, Eq)]
struct Observed {
    /// The pair holds the replacement closure's run count and whether its last run both renamed `state` to
    /// `aside` and created the stand-in.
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
    /// Whether the stand-in holds a `bind.lock` entry.
    stand_in_entry: bool,
}

/// Runs `acquire` on `given` with a closure registered ahead of `phase` that renames `state` to `aside` and
/// creates an empty directory at `state`. `first` is the metadata of the directory at `state` before the call.
fn replaced_ahead_of(
    phase: &'static str,
    given: &Path,
    (state, aside): (&Path, &Path),
    first: &fs::Metadata,
) -> Observed {
    let acted = Rc::new(Cell::new((0_usize, false)));
    let (ran, path, moved) = (Rc::clone(&acted), state.to_owned(), aside.to_owned());
    let ahead = ahead_of(phase, move || {
        let (runs, _) = ran.get();
        let replaced = fs::rename(&path, &moved).is_ok() && fs::create_dir(&path).is_ok();
        ran.set((runs + 1, replaced));
    });
    let held = OwnerLock::acquire(given);
    drop(ahead);
    let lock = held.as_ref().ok();
    Observed {
        acted: acted.get(),
        outcome: held.as_ref().map(drop).map_err(io::Error::kind),
        holds_first: lock.map(|lock| lock.directory().is(first).unwrap()),
        label: lock.map(|lock| lock.state_dir().to_owned()),
        first_locked: locked(&aside.join("bind.lock")),
        stand_in_entry: fs::symlink_metadata(state.join("bind.lock")).is_ok(),
    }
}

/// A caller that holds its state directory open and passes a path through that descriptor gets a lock on that
/// directory. After the replacement, the descriptor-relative path still names the first directory, while the
/// first directory's former canonical path names the stand-in.
#[test]
fn a_stand_in_at_the_canonical_name_ahead_of_the_open_leaves_the_lock_on_the_directory_the_given_path_names()
 {
    let dir = scratch("anchored");
    let (state, aside) = (dir.join("owner"), dir.join("owner-aside"));
    fs::create_dir(&state).unwrap();
    let anchor = HeldDirectory::open_nofollow(&state).unwrap();
    let first = anchor.metadata().unwrap();
    let given = anchor.anchored().join(".");
    let observed = replaced_ahead_of("ownerLockOpen", &given, (&state, &aside), &first);
    let still_named = fs::metadata(&given).map(|named| anchor.is(&named).unwrap());
    let moved = fs::canonicalize(&aside).unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        still_named.ok(),
        Some(true),
        "premise: the given path names the first directory behind the call"
    );
    assert_eq!(
        observed,
        Observed {
            acted: (1, true),
            outcome: Ok(()),
            holds_first: Some(true),
            label: Some(moved),
            first_locked: true,
            stand_in_entry: false,
        }
    );
}
