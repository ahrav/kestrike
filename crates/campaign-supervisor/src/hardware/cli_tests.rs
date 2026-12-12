//! The hardware store a command opens is the child, named `hardware`, of the
//! state directory whose marker the command checked.

use std::fs;
use std::path::{Path, PathBuf};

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
        let mut reached = 0_usize;
        let (state, away, other) = (mine.state.clone(), aside.clone(), theirs.state.clone());
        let result = observed(
            move |_| {
                if reached == at {
                    replace(&state, &away, &other);
                }
                reached += 1;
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

/// The mode of the entry at `path`, with its set-ID bits, or `None` for no
/// entry.
fn mode(path: &Path) -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    fs::symlink_metadata(path)
        .ok()
        .map(|status| status.mode() & 0o7777)
}

/// For each step a first run of `hardware_store` reaches, the state
/// directory is replaced at that step by another marked state directory:
/// one with no entry `hardware`, then one whose `hardware` carries the
/// set-group-ID bit. A run whose view holds the replacement uses it as its
/// own state directory. Every other run leaves the replacement's entries
/// and the mode of its `hardware` unchanged.
#[test]
fn a_first_run_changes_no_directory_that_replaces_its_checked_parent() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let probe = Case::new();
    let (clean, steps) = scripted([], || hardware_store(&probe.state, true));
    assert!(
        clean.expect("the run returns").is_ok(),
        "premise: an undisturbed first run opens its hardware store"
    );
    let mut unchanged = 0;
    for (setgid, (at, step)) in [false, true]
        .into_iter()
        .flat_map(|setgid| steps.iter().enumerate().map(move |step| (setgid, step)))
    {
        let (mine, theirs) = (Case::new(), Case::new());
        drop(Store::open(&theirs.state).expect("the other state directory is marked"));
        if setgid {
            let child = theirs.state.join("hardware");
            fs::create_dir(&child).expect("the other directory takes a child");
            fs::set_permissions(&child, fs::Permissions::from_mode(0o2770))
                .expect("the child takes the set-group-ID bit");
        }
        let status = fs::metadata(&theirs.state).expect("the other directory is read");
        let replacement = (status.dev(), status.ino());
        let entries = store::fixture::snapshot(&theirs.state);
        let child = mode(&theirs.state.join("hardware"));
        let mut reached = 0_usize;
        let (state, away, other) = (
            mine.state.clone(),
            mine.root.join("aside"),
            theirs.state.clone(),
        );
        let result = observed(
            move |_| {
                if reached == at {
                    replace(&state, &away, &other);
                }
                reached += 1;
            },
            || hardware_store(&mine.state, true),
        );
        let own = result
            .as_ref()
            .is_ok_and(|(_, parent)| parent.root().identity() == replacement);
        drop(result);
        if own {
            continue;
        }
        unchanged += 1;
        assert_eq!(
            (
                store::fixture::snapshot(&mine.state),
                mode(&mine.state.join("hardware"))
            ),
            (entries, child),
            "a replacement at step {at} ({step:?}) is changed by a run that checked another \
             parent (set-group-ID child: {setgid})"
        );
    }
    assert!(
        unchanged > 0,
        "no replacement among {} steps stands outside its run's checked parent",
        steps.len()
    );
}

const DEFAULT_ACL: &std::ffi::CStr = c"system.posix_acl_default";

/// A default ACL as the attribute stores it: version 2, then the owner
/// with every permission, the owning group with read and search, and
/// others with none, each entry with the undefined ID.
const ACL: [u8; 28] = [
    2, 0, 0, 0, 1, 0, 7, 0, 255, 255, 255, 255, 4, 0, 5, 0, 255, 255, 255, 255, 32, 0, 0, 0, 255,
    255, 255, 255,
];

/// `default_acl` returns `None` when `path` has no default ACL. A file
/// system that refuses the attribute fails the case.
fn default_acl(path: &Path) -> Option<Vec<u8>> {
    let dir = fs::File::open(path).expect("the directory opens");
    crate::sys::xattr(&dir, DEFAULT_ACL, None).expect("the scratch file system reads a default ACL")
}

/// `planted` requires `path` to retain mode `bits` and a default ACL. A
/// file system that refuses the attribute fails the case.
fn planted(path: &Path, bits: u32) -> (Option<u32>, Option<Vec<u8>>) {
    use std::os::unix::fs::PermissionsExt;
    fs::create_dir(path).expect("the directory is made");
    fs::set_permissions(path, fs::Permissions::from_mode(bits)).expect("the mode is set");
    let dir = fs::File::open(path).expect("the directory opens");
    crate::sys::xattr(&dir, DEFAULT_ACL, Some(&ACL))
        .expect("the scratch file system takes a default ACL");
    let read = (mode(path), default_acl(path));
    assert_eq!(read.0, Some(bits), "premise: the directory takes its mode");
    assert!(
        read.1.is_some(),
        "premise: the directory takes a default ACL"
    );
    read
}

/// On a first run, the test renames a substitute directory onto
/// `hardware` between `mkdir` and `open`. The substitute has the
/// set-group-ID bit and a default ACL in both runs. The first substitute
/// contains `kept`; the second is empty and grants group read and execute
/// permissions.
#[test]
fn a_first_run_changes_no_directory_renamed_onto_the_entry_it_made() {
    use crate::step::Step;
    let probe = Case::new();
    drop(Store::open(&probe.state).expect("the probe's state directory is marked"));
    let (clean, steps) = scripted([], || hardware_store(&probe.state, true));
    assert!(
        clean.expect("the run returns").is_ok(),
        "premise: an undisturbed first run opens its hardware store"
    );
    let made = steps.iter().position(|step| *step == Step::Mkdir);
    let made = made.expect("a first run makes its entry");
    assert_eq!(
        steps.get(made + 1),
        Some(&Step::Open),
        "premise: the open of the made entry follows its creation"
    );
    for (bits, entry) in [(0o2700, true), (0o2750, false)] {
        let case = Case::new();
        drop(Store::open(&case.state).expect("the state directory is marked"));
        let substitute = case.root.join("substitute");
        let before = planted(&substitute, bits);
        if entry {
            fs::write(substitute.join("kept"), b"kept").expect("the substitute takes an entry");
        }
        let entries = store::fixture::snapshot(&substitute);
        let hardware = case.state.join("hardware");
        let mut reached = 0_usize;
        let (from, onto) = (substitute, hardware.clone());
        let result = observed(
            move |_| {
                if reached == made + 1 {
                    fs::rename(&from, &onto).expect("the substitute takes the made entry's name");
                }
                reached += 1;
            },
            || hardware_store(&case.state, true),
        );
        let Err(error) = result else {
            panic!("a run whose made entry was replaced opens a store (mode {bits:o})");
        };
        assert_eq!(
            (mode(&hardware), default_acl(&hardware)),
            before,
            "the run changes the mode or default ACL of a directory it did not make (mode \
             {bits:o}, holds an entry: {entry})"
        );
        assert_eq!(store::fixture::snapshot(&hardware), entries);
        assert!(
            matches!(
                &error,
                Error::Store(store::Error::Io(error))
                    if error.kind() == std::io::ErrorKind::InvalidData
                        && error.to_string().contains("directory entry hardware")
            ),
            "the run refuses with another error (mode {bits:o}): {error}"
        );
    }
}

#[test]
fn a_first_run_under_a_plain_parent_changes_no_substitute_with_an_attribute_it_cannot_pass_on() {
    use crate::step::Step;
    use std::os::unix::fs::PermissionsExt;
    let probe = Case::new();
    drop(Store::open(&probe.state).expect("the probe's state directory is marked"));
    let (clean, steps) = scripted([], || hardware_store(&probe.state, true));
    assert!(
        clean.expect("the run returns").is_ok(),
        "premise: an undisturbed first run opens its hardware store"
    );
    let made = steps.iter().position(|step| *step == Step::Mkdir);
    let made = made.expect("a first run makes its entry");
    assert_eq!(
        steps.get(made + 1),
        Some(&Step::Open),
        "premise: the open of the made entry follows its creation"
    );
    for (bits, acl) in [(0o2700, false), (0o700, true)] {
        let case = Case::new();
        drop(Store::open(&case.state).expect("the state directory is marked"));
        assert_eq!(
            (mode(&case.state), default_acl(&case.state)),
            (Some(0o700), None),
            "premise: the parent has mode 0700 and no default ACL"
        );
        let substitute = case.root.join("substitute");
        fs::create_dir(&substitute).expect("the substitute is made");
        fs::set_permissions(&substitute, fs::Permissions::from_mode(bits))
            .expect("the substitute takes its mode");
        if acl {
            let dir = fs::File::open(&substitute).expect("the substitute opens");
            crate::sys::xattr(&dir, DEFAULT_ACL, Some(&ACL))
                .expect("the scratch file system takes a default ACL");
        }
        let before = (mode(&substitute), default_acl(&substitute));
        assert_eq!(
            (before.0, before.1.is_some()),
            (Some(bits), acl),
            "premise: the substitute has its mode and default ACL"
        );
        let hardware = case.state.join("hardware");
        let mut reached = 0_usize;
        let (from, onto) = (substitute, hardware.clone());
        let result = observed(
            move |_| {
                if reached == made + 1 {
                    fs::rename(&from, &onto).expect("the substitute takes the made entry's name");
                }
                reached += 1;
            },
            || hardware_store(&case.state, true),
        );
        let refused = result.map(drop);
        assert_eq!(
            (mode(&hardware), default_acl(&hardware)),
            before,
            "the run changes the mode or default ACL of a directory its parent could not have \
             given them (mode {bits:o}, default ACL: {acl})"
        );
        assert!(store::fixture::snapshot(&hardware).is_empty());
        assert!(
            matches!(
                &refused,
                Err(Error::Store(store::Error::Io(error)))
                    if error.kind() == std::io::ErrorKind::InvalidData
                        && error.to_string().contains("directory entry hardware")
            ),
            "the run does not refuse with `InvalidData` (mode {bits:o}, default ACL: {acl}): \
             {refused:?}"
        );
    }
}

/// A first run's store opens over the entry `hardware` that the run made
/// and holds. The test renames another marked store directory, with a
/// record of its own, onto that entry once the creation's checks are
/// done. The run refuses with [`store::Error::Replaced`] and leaves that
/// directory as it stood.
#[test]
fn a_first_run_opens_no_directory_that_takes_its_entry_s_name_behind_the_creation() {
    a_first_run_refuses_a_substitute_behind_the_creation(true);
}

#[test]
fn a_first_run_starts_no_store_over_an_unmarked_directory_that_takes_its_entry_s_name() {
    a_first_run_refuses_a_substitute_behind_the_creation(false);
}

fn a_first_run_refuses_a_substitute_behind_the_creation(marked: bool) {
    use crate::step::Step;
    use std::os::unix::fs::PermissionsExt;
    let probe = Case::new();
    drop(Store::open(&probe.state).expect("the probe's state directory is marked"));
    let (clean, steps) = scripted([], || hardware_store(&probe.state, true));
    assert!(
        clean.expect("the run returns").is_ok(),
        "premise: an undisturbed first run opens its hardware store"
    );
    let made = steps.iter().position(|step| *step == Step::Mkdir);
    let made = made.expect("premise: a first run makes its entry");
    let changes = steps[made..].iter().enumerate();
    let mut changes = changes.filter(|(_, step)| **step == Step::Chmod);
    let (last, _) = changes
        .nth(1)
        .expect("premise: the creation changes two permissions");
    let behind = made + last + 1;
    let case = Case::new();
    drop(Store::open(&case.state).expect("the state directory is marked"));
    let substitute = case.root.join("substitute");
    fs::create_dir(&substitute).expect("the substitute is made");
    fs::set_permissions(&substitute, fs::Permissions::from_mode(0o700))
        .expect("the substitute takes its mode");
    if marked {
        let theirs = Store::open(&substitute).expect("the substitute is marked");
        theirs
            .create_once(theirs.root(), &name("theirs"), b"history")
            .expect("the substitute takes a record");
    }
    let entries = store::fixture::snapshot(&substitute);
    assert_eq!(
        entries.is_empty(),
        !marked,
        "premise: an unmarked substitute holds no entry, so a store's start over it shows"
    );
    let hardware = case.state.join("hardware");
    let mut reached = 0_usize;
    let (from, onto) = (substitute, hardware.clone());
    let result = observed(
        move |_| {
            if reached == behind {
                fs::rename(&from, &onto).expect("the substitute takes the made entry's name");
            }
            reached += 1;
        },
        || hardware_store(&case.state, true),
    );
    let result = result.map(|(store, _)| holds(&store, "theirs"));
    assert!(
        matches!(&result, Err(Error::Store(store::Error::Replaced))),
        "a first run whose made entry was replaced behind its checks does not refuse the \
         replacement (a store that holds the other history: {result:?})"
    );
    assert_eq!(
        store::fixture::snapshot(&hardware),
        entries,
        "the run wrote into the directory that took its entry's name (marked: {marked})"
    );
}

/// On undisturbed creation, `create_dir_beneath` clears the inherited
/// default ACL and sets the child's mode to 0700.
#[test]
fn an_undisturbed_creation_clears_the_inherited_set_group_id_bit_and_default_acl() {
    let case = Case::new();
    let parent = case.state.join("parent");
    planted(&parent, 0o2700);
    let plain = parent.join("plain");
    fs::create_dir(&plain).expect("a plain directory is made");
    assert!(
        mode(&plain).is_some_and(|mode| mode & 0o2000 != 0) && default_acl(&plain).is_some(),
        "premise: a directory made in the parent inherits its set-group-ID bit and default ACL"
    );
    let view = View::open(&case.state).expect("the state directory opens");
    let beneath = view.open_dir(view.root(), &name("parent"));
    let beneath = beneath
        .expect("the parent reads")
        .expect("the parent is there");
    let held =
        store::create_dir_beneath(&beneath, &name("hardware")).expect("the directory is made");
    let made = parent.join("hardware");
    assert_eq!((mode(&made), default_acl(&made)), (Some(0o700), None));
    let entry = view.open_dir(&beneath, &name("hardware"));
    let entry = entry.expect("the parent reads its entry");
    assert_eq!(
        entry.map(|entry| entry.identity()),
        Some(held.identity()),
        "the returned handle is the made directory"
    );
}

#[test]
fn a_run_opens_no_store_through_a_symlink_that_takes_its_state_directory_s_place() {
    let probe = Case::new();
    drop(Store::open(&probe.state).expect("the probe's state directory is marked"));
    let (clean, steps) = scripted([], || hardware_store(&probe.state, true));
    assert!(
        clean.expect("the run returns").is_ok(),
        "premise: an undisturbed first run opens its hardware store"
    );
    for (at, step) in steps.iter().enumerate() {
        let case = Case::new();
        drop(Store::open(&case.state).expect("the state directory is marked"));
        let mut reached = 0_usize;
        let (state, away) = (case.state.clone(), case.root.join("aside"));
        let result = observed(
            move |_| {
                if reached == at {
                    fs::rename(&state, &away).expect("the state directory moves aside");
                    std::os::unix::fs::symlink(&away, &state)
                        .expect("a symlink takes the state directory's place");
                }
                reached += 1;
            },
            || hardware_store(&case.state, true),
        );
        assert!(
            result.is_err(),
            "a run whose state directory became a symlink at step {at} ({step:?}) opens a store \
             through the link"
        );
    }
}

#[test]
fn a_first_run_whose_made_entry_is_removed_behind_the_creation_refuses_it_as_replaced() {
    use crate::step::Step;
    let probe = Case::new();
    drop(Store::open(&probe.state).expect("the probe's state directory is marked"));
    let (clean, steps) = scripted([], || hardware_store(&probe.state, true));
    assert!(
        clean.expect("the run returns").is_ok(),
        "premise: an undisturbed first run opens its hardware store"
    );
    let made = steps.iter().position(|step| *step == Step::Mkdir);
    let made = made.expect("premise: a first run makes its entry");
    let changes = steps[made..].iter().enumerate();
    let mut changes = changes.filter(|(_, step)| **step == Step::Chmod);
    let (last, _) = changes
        .nth(1)
        .expect("premise: the creation changes two permissions");
    let behind = made + last + 1;
    let case = Case::new();
    drop(Store::open(&case.state).expect("the state directory is marked"));
    let hardware = case.state.join("hardware");
    let mut reached = 0_usize;
    let entry = hardware.clone();
    let result = observed(
        move |_| {
            if reached == behind {
                fs::remove_dir(&entry).expect("the made entry is removed");
            }
            reached += 1;
        },
        || hardware_store(&case.state, true),
    );
    let result = result.map(drop);
    assert!(
        matches!(&result, Err(Error::Store(store::Error::Replaced))),
        "a first run whose made entry was removed behind its checks returns {result:?}"
    );
    assert!(!hardware.exists(), "the run made the entry a second time");
}
