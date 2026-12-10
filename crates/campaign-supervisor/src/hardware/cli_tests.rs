//! The hardware store a command opens is the child, named `hardware`, of the
//! state directory whose marker the command checked.

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::hardware_store;
use crate::campaign::Error;
use crate::store::fixture::{Case, name, observed, scripted};
use crate::store::{self, Store, View};

/// Makes the hardware store of `case` and writes the record `mark` in it.
fn initialized(case: &Case, mark: &str) {
    let (store, _parent) = hardware_store(&case.state, true).expect("the hardware store opens");
    store
        .create_once(store.root(), &name(mark), b"history")
        .expect("the store takes a record");
}

/// Moves the state directory at `state` to `aside` and the one at `other`
/// into its place, as a process of the same account can between two calls
/// of a command.
fn replace(state: &Path, aside: &Path, other: &Path) {
    fs::rename(state, aside).expect("the state directory moves aside");
    fs::rename(other, state).expect("another state directory takes its place");
}

/// Whether `opened` holds a store over the `hardware` child of the parent it
/// came with.
fn own_child(opened: &(Store, View)) -> bool {
    let (store, parent) = opened;
    let child = parent
        .open_dir(parent.root(), &name("hardware"))
        .expect("the parent reads its entry");
    child.is_some_and(|child| child.identity() == store.root().identity())
}

/// Whether `store` holds the record `mark`.
fn holds(store: &Store, mark: &str) -> bool {
    let read = store.read(store.root(), &name(mark), 64);
    read.expect("the store reads its entry").is_some()
}

/// For each step a run of `hardware_store` reaches, the state directory is
/// replaced at that step by another marked state directory with a hardware
/// store of its own. Each run then refuses, or returns a store and a parent
/// that is its own `hardware` child. At one step or more the run refuses
/// with [`store::Error::Replaced`].
fn a_replaced_state_directory_admits_no_other_history(initialize: bool) {
    let (mine, theirs) = (Case::new(), Case::new());
    initialized(&mine, "mine");
    initialized(&theirs, "theirs");
    let aside: PathBuf = mine.root.join("aside");
    let (clean, steps) = scripted([], || hardware_store(&mine.state, initialize));
    assert!(
        clean
            .expect("the run returns")
            .is_ok_and(|opened| own_child(&opened) && holds(&opened.0, "mine")),
        "premise: an undisturbed run opens its own hardware store"
    );
    let mut replaced = 0;
    for (at, step) in steps.iter().enumerate() {
        let reached = Rc::new(Cell::new(0_usize));
        let (state, away, other) = (mine.state.clone(), aside.clone(), theirs.state.clone());
        let result = observed(
            move |_| {
                if reached.replace(reached.get() + 1) == at {
                    replace(&state, &away, &other);
                }
            },
            || hardware_store(&mine.state, initialize),
        );
        match &result {
            Ok(opened) => assert!(
                own_child(opened),
                "a replacement at step {at} ({step:?}) admits the history of a directory that is \
                 no child of the checked parent"
            ),
            Err(Error::Store(store::Error::Replaced)) => replaced += 1,
            Err(_) => {}
        }
        drop(result);
        replace(&mine.state, &theirs.state, &aside);
    }
    assert!(
        replaced > 0,
        "no replacement among {} steps is refused as one",
        steps.len()
    );
}

#[test]
fn a_run_opens_the_hardware_store_beneath_the_parent_it_checked() {
    a_replaced_state_directory_admits_no_other_history(true);
}

#[test]
fn a_disposal_opens_the_hardware_store_beneath_the_parent_it_checked() {
    a_replaced_state_directory_admits_no_other_history(false);
}
