//! The stand over a bound volume with no device behind it: the directory it admits, the directory its steps act in when another takes its path, and its refusal behind an unproven stop.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use super::super::cell::binding::{self, OwnerLock};
use super::super::cell::measure::{Stopped, closed, custody_begun};
use super::super::cell::owner::{Cut, KEPT, keep_store, recover_store};
use super::super::cell::phases::{Plan, gated};
use super::super::cell::tape::Tape;
use super::stand::Volume;
use super::tenure::{Stand, captured, held_form};
use super::tenure_tests::{
    Dir, FIRST_US, Swap, TAPE, entries, furnished, plan, start_form, swapped, zeroed,
};
use crate::native::Environment;
use crate::storage::BufferArena;
use crate::storage::owner_fixture::TestPlatform;

/// A stand of `plan` over `lock`, a detached environment and a heap arena, with no driver started; `unstopped` is the state an earlier stretch left.
fn volume<'a, 'l>(
    lock: &'l mut OwnerLock,
    (env, arena): (&'a Environment, &'a BufferArena<TestPlatform>),
    plan: &Plan,
    unstopped: bool,
) -> Volume<'a, 'l> {
    Volume {
        lock,
        env,
        arena,
        serial: String::new(),
        run: plan.run.clone(),
        cycle: 1,
        bytes: plan.shape.bytes,
        depth: plan.shape.values().table_depth,
        unstopped,
        io: None,
        started: Vec::new(),
        drawn: VecDeque::new(),
    }
}

/// The stand admits the directory its owner lock holds, in the held form: a path through the lock's descriptor, closed by `.`, that leads to that directory. It refuses every other directory by the cell's words; a capture tenure given another directory is cut there, ahead of its zeroing.
#[test]
fn the_stand_admits_the_directory_its_owner_lock_holds_and_no_other() {
    use std::os::unix::fs::MetadataExt;
    let (plan, dir, other) = (plan(), Dir::new(), Dir::new());
    let tape = Tape::parse(TAPE).unwrap();
    let mut lock = OwnerLock::acquire(dir.path()).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = Environment::detached();
    let mut volume = volume(&mut lock, (&env, &arena), &plan, false);
    let admitted = volume.admits(dir.path()).unwrap();
    assert_eq!(Ok(&admitted), held_form(volume.lock, dir.path()).as_ref());
    if !start_form() {
        let descriptor = binding::held_state(volume.lock);
        let spelled = format!("{}/.", descriptor.display());
        assert_eq!(admitted.to_str(), Some(spelled.as_str()));
    }
    let identity = |path: &Path| {
        let meta = std::fs::symlink_metadata(path).unwrap();
        (meta.is_dir(), meta.dev(), meta.ino())
    };
    assert_eq!(identity(&admitted), identity(dir.path()));
    let elsewhere = Cut::new("state-directory: the owner lock holds another");
    assert_eq!(volume.admits(other.path()), Err(elsewhere.clone()));
    let capture = captured(&mut volume, other.path(), &plan, &tape, || Some(FIRST_US));
    assert_eq!(capture.cut, Some(elsewhere));
    assert!(capture.open.is_none() && volume.started.is_empty());
}

/// The capture tenure over the stand's admission acts in the directory the stand's owner lock holds. Another private directory that takes the state directory's path behind the admission keeps every entry and byte, whether it takes the path ahead of the zeroing's admission of the store, ahead of its retirement of the owner file, ahead of its driver and its removal of the store, or at the end of the draw, ahead of the open. The held directory is the one zeroed.
#[test]
fn a_directory_that_takes_the_path_behind_the_stand_s_admission_keeps_its_entries() {
    if start_form() {
        return;
    }
    let another = "the state directory's path names another directory than the locked one";
    let zeroings = [1, 2, 3].map(Swap::Reading);
    for at in zeroings.into_iter().chain([Swap::Drawn]) {
        let (plan, dir) = (plan(), Dir::new());
        furnished(dir.path(), "the locked cell");
        let mut lock = OwnerLock::acquire(dir.path()).unwrap();
        let arena = plan.shape.arena(TestPlatform::heap(4096));
        let env = Environment::detached();
        let volume = volume(&mut lock, (&env, &arena), &plan, false);
        let admit = |given: &Path| volume.admits(given);
        let found = swapped(&dir, &*volume.lock, &admit, at);
        let (before, behind) = &found.other;
        assert_eq!(behind, before, "{at:?}: the directory at the path");
        let (before, behind) = &found.held;
        assert_eq!(behind, &zeroed(before), "{at:?}: the held directory");
        let (cut, opened) = match at {
            Swap::Drawn => (None, true),
            Swap::Reading(_) => (Some(Cut::new(another)), false),
        };
        assert_eq!(found.ran.cut, cut, "{at:?}");
        let open = found.ran.open.as_ref();
        assert_eq!(open.is_some(), opened, "{at:?}");
        assert!(open.is_none_or(|open| !open.owner_file), "{at:?}");
    }
}

/// The steps of the tenure's setup and end that take a directory act in the one the stand's owner lock holds, given the directory the stand admits. Behind a swap the store's recovery puts the held directory's kept store back at its name, the stop mark is lodged there, taken off there behind a clean end and left there behind an unproven one, and the directory at the path, which holds a kept store of its own, keeps every entry and byte.
#[test]
fn the_setup_s_recovery_and_stop_mark_act_in_the_held_directory_when_another_takes_its_path() {
    if start_form() {
        return;
    }
    const BOOT: &str = "01234567-89ab-cdef-0123-456789abcdef";
    let (plan, dir, other) = (plan(), Dir::new(), Dir::new());
    for (dir, word) in [(&dir, "the locked cell"), (&other, "another cell")] {
        furnished(dir.path(), word);
        assert_eq!(keep_store(dir.path()), Ok(()));
    }
    let mut lock = OwnerLock::acquire(dir.path()).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = Environment::detached();
    let volume = volume(&mut lock, (&env, &arena), &plan, false);
    let admitted = volume.admits(dir.path()).unwrap();
    let moved = PathBuf::from(format!("{}.moved", dir.path().display()));
    std::fs::rename(dir.path(), &moved).unwrap();
    std::fs::rename(other.path(), dir.path()).unwrap();
    let before = entries(dir.path());
    let count = |dir: &Path| std::fs::read_dir(dir).unwrap().count();
    let kept = count(&moved);

    let recovered = recover_store(&admitted);
    let store = moved.join(crate::soak::STORE_DIR);
    let put_back = std::fs::read_to_string(store.join("watermark"));
    let aside = moved.join(KEPT).exists();
    let settled = count(&moved);
    let begun = custody_begun(&admitted, BOOT, true).map_err(|refused| refused.why().to_owned());
    let marked = count(&moved);
    let clean = closed(&admitted, BOOT, true, (None, Ok(((), Stopped::Clean))));
    let unmarked = count(&moved);
    let unproven = Stopped::Unproven("a driver's stop is unproven".to_owned());
    let left = closed(&admitted, BOOT, true, (None, Ok(((), unproven))));
    let left_marked = count(&moved);
    let at_path = entries(dir.path());
    std::fs::rename(dir.path(), other.path()).unwrap();
    std::fs::rename(&moved, dir.path()).unwrap();

    assert_eq!(recovered, Ok(()));
    assert_eq!(put_back.ok().as_deref(), Some("the locked cell\n"));
    assert!(!aside, "the kept store left its kept name");
    assert_eq!(settled + 1, kept, "the keep marker went with the recovery");
    assert_eq!(begun, Ok(()));
    assert_eq!(
        marked,
        settled + 1,
        "the stop mark is lodged in the held directory"
    );
    assert!(matches!(clean, Ok(((), Stopped::Clean))));
    assert_eq!(unmarked, settled, "a clean end takes the stop mark off");
    assert!(matches!(left, Ok(((), Stopped::Unproven(_)))));
    assert_eq!(
        left_marked,
        settled + 1,
        "an unproven end leaves the stop mark"
    );
    assert_eq!(at_path, before, "the directory at the path");
}

/// The stand refuses a name that leads to another directory than the one its owner lock holds, though the name's text is the one the lock resolved: behind a rename of the locked directory, with another private directory put at its name, the stand admits nothing and a capture tenure is cut there, ahead of its zeroing, with no entry made in the other directory.
#[test]
fn the_stand_refuses_its_directory_s_name_once_it_leads_to_another_directory() {
    use std::os::unix::fs::PermissionsExt;
    let (plan, dir) = (plan(), Dir::new());
    let tape = Tape::parse(TAPE).unwrap();
    let mut lock = OwnerLock::acquire(dir.path()).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = Environment::detached();
    let mut volume = volume(&mut lock, (&env, &arena), &plan, false);
    let moved = std::path::PathBuf::from(format!("{}.moved", dir.path().display()));
    std::fs::rename(dir.path(), &moved).unwrap();
    std::fs::create_dir(dir.path()).unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let admitted = volume.admits(dir.path());
    let capture = match &admitted {
        Err(_) => Some(captured(&mut volume, dir.path(), &plan, &tape, || {
            Some(FIRST_US)
        })),
        Ok(_) => None,
    };
    let entries = std::fs::read_dir(dir.path()).unwrap().count();
    std::fs::remove_dir_all(dir.path()).unwrap();
    std::fs::rename(&moved, dir.path()).unwrap();
    let another =
        Cut::new("the state directory's path names another directory than the locked one");
    assert_eq!(admitted, Err(another.clone()));
    let capture = capture.unwrap();
    assert_eq!(capture.cut, Some(another));
    assert!(capture.open.is_none() && volume.started.is_empty());
    assert_eq!(entries, 0, "nothing is made in the other directory");
}

/// What the cell's bench leaves of its drivers stands in the stand behind it: a bench that left an unproven stop and its I/O figures hands both back, and the stand then refuses its next draw.
#[test]
fn the_stand_keeps_what_the_bench_left_of_its_drivers() {
    let (plan, dir) = (plan(), Dir::new());
    let mut lock = OwnerLock::acquire(dir.path()).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = Environment::detached();
    let mut volume = volume(&mut lock, (&env, &arena), &plan, false);
    let figures = serde_json::json!({"reads": 7});
    let seen = volume.benched(|bench| {
        let seen = (bench.unstopped, bench.io.clone());
        (bench.unstopped, bench.io) = (true, Some(figures.clone()));
        seen
    });
    assert_eq!(
        seen,
        (false, None),
        "the bench starts from the stand's state"
    );
    assert!(volume.unstopped);
    assert_eq!(volume.io, Some(figures));
    let unproven = Cut::unproven("a driver's stop is unproven");
    assert_eq!(volume.draw(), Err(unproven));
}

/// A stand that an unproven driver stop left refuses its draw and every stretch of the capture tenure, and hands the cell's bench the same state, so the five phases start no driver over the arena either; the state stands behind both.
#[test]
fn a_stand_behind_an_unproven_stop_starts_no_driver_in_either_arm() {
    let (plan, dir, tape) = (plan(), Dir::new(), Tape::parse(TAPE).unwrap());
    let mut lock = OwnerLock::acquire(dir.path()).unwrap();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = Environment::detached();
    let mut volume = volume(&mut lock, (&env, &arena), &plan, true);
    let unproven = Cut::unproven("a driver's stop is unproven");
    assert_eq!(volume.draw(), Err(unproven.clone()));
    let capture = captured(&mut volume, dir.path(), &plan, &tape, || Some(FIRST_US));
    assert_eq!(capture.cut.as_ref(), Some(&unproven));
    assert!(capture.open.is_none() && !capture.stands());
    let none =
        volume.benched(|bench| gated(bench, dir.path(), &plan, &tape, || Some(FIRST_US), None));
    assert_eq!(none.cut.as_ref(), Some(&unproven));
    assert!(none.opens.is_empty() && volume.unstopped);
    assert!(volume.started.is_empty() && volume.drawn.is_empty());
}
