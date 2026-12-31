use std::cell::{Cell, RefCell};
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::fixture::{Live, once_free, temp_base, tmpfs_or_temp_dir, would_block};
use super::lock::{
    DIRECTORY_BYTE, DirectoryLockRefusal, LockNameRefusal, OwnerLock, alone_on, path_still_names,
};
use super::lock_link_tests::locked;
use super::replay_control::{Ahead, ahead_of};

fn scratch(name: &str) -> PathBuf {
    crate::scratch::own_dir(&temp_base(), &format!("lock-name-{name}"), 0o700)
}

fn inode(path: &Path) -> Option<u64> {
    fs::symlink_metadata(path).ok().map(|meta| meta.ino())
}

fn kind<T>(result: io::Result<T>) -> Result<(), io::ErrorKind> {
    result.map(drop).map_err(|error| error.kind())
}

#[derive(Debug, PartialEq, Eq)]
struct Beside {
    entry_named_the_holder_s_file_ahead_of_the_act: bool,
    entry_names_another_file_or_none_behind_the_act: bool,
    second_acquire: Result<(), io::ErrorKind>,
    entry_names_another_file_behind_the_second_acquire: bool,
    acquire_behind_the_holder_s_drop: Result<(), io::ErrorKind>,
}

const REFUSED: Beside = Beside {
    entry_named_the_holder_s_file_ahead_of_the_act: true,
    entry_names_another_file_or_none_behind_the_act: true,
    second_acquire: Err(io::ErrorKind::WouldBlock),
    entry_names_another_file_behind_the_second_acquire: true,
    acquire_behind_the_holder_s_drop: Ok(()),
};

fn beside(name: &str, act: impl FnOnce(&Path, &Path)) -> Beside {
    beside_in(&temp_base(), name, act)
}

fn beside_in(base: &Path, name: &str, act: impl FnOnce(&Path, &Path)) -> Beside {
    let dir = crate::scratch::own_dir(base, &format!("lock-name-{name}"), 0o700);
    let _live = Live::enter();
    let (entry, aside) = (dir.join("bind.lock"), dir.join("bind.lock.aside"));
    let holder = OwnerLock::acquire(&dir).unwrap();
    let own = inode(&entry);
    act(&entry, &aside);
    let moved = inode(&entry) != own;
    let second = kind(OwnerLock::acquire(&dir));
    let another = inode(&entry).is_some_and(|found| Some(found) != own);
    drop(holder);
    let later = kind(OwnerLock::acquire(&dir));
    let _ = fs::remove_dir_all(&dir);
    Beside {
        entry_named_the_holder_s_file_ahead_of_the_act: own.is_some(),
        entry_names_another_file_or_none_behind_the_act: moved,
        second_acquire: second,
        entry_names_another_file_behind_the_second_acquire: another,
        acquire_behind_the_holder_s_drop: later,
    }
}

#[test]
fn a_lock_file_removed_under_a_live_holder_admits_no_second_holder() {
    let seen = beside("removed", |entry, _| fs::remove_file(entry).unwrap());
    assert_eq!(seen, REFUSED);
}

#[test]
fn a_lock_file_removed_under_a_live_holder_admits_no_second_holder_on_the_tmpfs_base_of_the_host() {
    let base = tmpfs_or_temp_dir();
    let seen = beside_in(&base, "removed-tmpfs", |entry, _| {
        fs::remove_file(entry).unwrap();
    });
    assert_eq!(seen, REFUSED, "under {}", base.display());
}

#[test]
fn a_lock_file_moved_aside_under_a_live_holder_admits_no_second_holder() {
    let seen = beside("moved", |entry, aside| fs::rename(entry, aside).unwrap());
    assert_eq!(seen, REFUSED);
}

#[test]
fn a_lock_file_replaced_under_a_live_holder_admits_no_second_holder() {
    let seen = beside("replaced", |entry, aside| {
        fs::write(aside, "").unwrap();
        fs::rename(aside, entry).unwrap();
    });
    assert_eq!(seen, REFUSED);
}

#[test]
fn a_share_refuses_a_second_acquisition_behind_its_owner_lock_s_drop_and_its_lock_file_s_removal() {
    let dir = scratch("share");
    let _live = Live::enter();
    let holder = OwnerLock::acquire(&dir).unwrap();
    let share = holder.share();
    drop(holder);
    let removed = fs::remove_file(dir.join("bind.lock")).is_ok();
    let second = kind(OwnerLock::acquire(&dir));
    drop(share);
    let later = kind(OwnerLock::acquire(&dir));
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(
        (removed, second, later),
        (true, Err(io::ErrorKind::WouldBlock), Ok(())),
        "(the lock file removed, a second acquire beside the share, an acquire behind the share's drop)"
    );
}

#[test]
fn a_take_asked_once_free_gets_the_lock_a_share_kept_behind_its_owner_lock_s_drop_at_a_later_ask() {
    let dir = scratch("once-free");
    let _live = Live::enter();
    let holder = OwnerLock::acquire(&dir).unwrap();
    let share = Cell::new(Some(holder.share()));
    drop(holder);
    let asks = Cell::new(0u32);
    let asked = |at: &Path| {
        asks.set(asks.get() + 1);
        let taken = OwnerLock::acquire(at);
        drop(share.take());
        taken
    };
    let taken = kind(once_free(|| asked(&dir), would_block));
    let behind_the_share = asks.take();
    let file = dir.join("a-file");
    let written = fs::write(&file, "").is_ok();
    let below_a_file = kind(once_free(|| asked(&file), would_block));
    let at_another_error = asks.take();
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(
        (taken, behind_the_share >= 2),
        (Ok(()), true),
        "(the take behind the share's drop, an ask beside the share and one behind it): {behind_the_share} asks"
    );
    assert!(written, "premise: a regular file below the directory");
    assert!(
        below_a_file.is_err() && below_a_file != Err(io::ErrorKind::WouldBlock),
        "premise: a lock below a regular file is refused with another kind: {below_a_file:?}"
    );
    assert_eq!(
        at_another_error, 1,
        "an error of another kind is the first ask's"
    );
}

/// The duplicate shares the open file description of the descriptor that carries the directory's byte lock,
/// as a descriptor inherited across `fork` does.
#[test]
fn a_duplicate_of_the_directory_s_descriptor_refuses_no_acquisition_behind_the_owner_lock_s_drop() {
    let dir = scratch("duplicate");
    let _live = Live::enter();
    let holder = OwnerLock::acquire(&dir).unwrap();
    let copy = holder.held_copy();
    drop(holder);
    let later = kind(super::fixture::acquired_once_free(&dir));
    let copied = copy.is_ok();
    drop(copy);
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(
        (copied, later),
        (true, Ok(())),
        "(a duplicate of the directory's descriptor was taken, an acquire behind the holder's drop while the \
         duplicate stays open)"
    );
}

/// LOCK-END: the duplicate shares the open file of the descriptor that carries the lock of `bind.lock`, as a
/// descriptor inherited across `fork` does, and the acquisition behind the holder's drop is asked once. Rejects
/// an owner lock whose lock of the file ends at the last close of that open file.
#[test]
fn a_duplicate_of_the_lock_file_s_descriptor_refuses_no_acquisition_behind_the_owner_lock_s_drop() {
    let dir = scratch("file-duplicate");
    let _live = Live::enter();
    let holder = OwnerLock::acquire(&dir).unwrap();
    let copy = holder.file_copy();
    let beside = kind(OwnerLock::acquire(&dir));
    drop(holder);
    let later = kind(OwnerLock::acquire(&dir));
    let copied = copy.is_ok();
    drop(copy);
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(
        (copied, beside, later),
        (true, Err(io::ErrorKind::WouldBlock), Ok(())),
        "(a duplicate of the lock file's descriptor was taken, an acquire beside the holder, one acquire behind \
         the holder's drop while the duplicate stays open)"
    );
}

#[test]
fn a_directory_lock_held_through_another_descriptor_refuses_the_acquisition_with_would_block() {
    let dir = scratch("directory");
    let _live = Live::enter();
    let reader = File::open(&dir).unwrap();
    let alone = alone_on(&reader, DIRECTORY_BYTE).ok();
    let refused = OwnerLock::acquire(&dir).map(drop);
    let named = refused.as_ref().err().and_then(DirectoryLockRefusal::of);
    let refused = kind(refused);
    let made = inode(&dir.join("bind.lock")).is_some();
    let file_locked = locked(&dir.join("bind.lock"));
    drop(reader);
    let later = kind(OwnerLock::acquire(&dir));
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(
        alone,
        Some(true),
        "premise: the reader holds the byte alone"
    );
    assert_eq!(
        (refused, named, made, file_locked, later),
        (
            Err(io::ErrorKind::WouldBlock),
            Some(DirectoryLockRefusal),
            true,
            false,
            Ok(())
        ),
        "(acquire beside the directory's lock, its named refusal, a lock file was made, the lock file's lock is held behind the \
         refusal, an acquire behind the descriptor's close)"
    );
}

#[derive(Debug, PartialEq, Eq)]
struct Relocked {
    act_runs: u32,
    entry_locked_at_the_act: bool,
    replaced: bool,
    acquire: Result<(), io::ErrorKind>,
    moved_file_locked_while_held: bool,
    entry_locked_while_held: bool,
    moved_file_locked_behind_the_drop: bool,
    entry_locked_behind_the_drop: bool,
}

fn replaced_once_ahead_of(phase: &'static str) -> Relocked {
    let dir = scratch("again");
    let _live = Live::enter();
    let (entry, aside) = (dir.join("bind.lock"), dir.join("bind.lock.aside"));
    fs::write(&entry, "").unwrap();
    let acted = Rc::new(Cell::new((0, false, false)));
    let (ran, at, moved) = (Rc::clone(&acted), entry.clone(), aside.clone());
    let ahead = ahead_of(phase, move || {
        let (runs, ..) = ran.get();
        let held = locked(&at);
        let replaced = fs::rename(&at, &moved).is_ok() && fs::write(&at, "").is_ok();
        ran.set((runs + 1, held, replaced));
    });
    let taken = OwnerLock::acquire(&dir);
    drop(ahead);
    let while_held = [locked(&aside), locked(&entry)];
    let acquire = kind(taken);
    let behind = [locked(&aside), locked(&entry)];
    let _ = fs::remove_dir_all(&dir);
    let (act_runs, entry_locked_at_the_act, replaced) = acted.get();
    Relocked {
        act_runs,
        entry_locked_at_the_act,
        replaced,
        acquire,
        moved_file_locked_while_held: while_held[0],
        entry_locked_while_held: while_held[1],
        moved_file_locked_behind_the_drop: behind[0],
        entry_locked_behind_the_drop: behind[1],
    }
}

#[test]
fn a_lock_entry_replaced_behind_its_lock_is_locked_again_under_its_name() {
    for phase in ["ownerLockNames", "ownerLockLook"] {
        assert_eq!(
            replaced_once_ahead_of(phase),
            Relocked {
                act_runs: 1,
                entry_locked_at_the_act: true,
                replaced: true,
                acquire: Ok(()),
                moved_file_locked_while_held: false,
                entry_locked_while_held: true,
                moved_file_locked_behind_the_drop: false,
                entry_locked_behind_the_drop: false,
            },
            "{phase}"
        );
    }
}

#[test]
fn a_lock_entry_removed_behind_its_lock_is_made_and_locked_again() {
    let dir = scratch("removed");
    let _live = Live::enter();
    let entry = dir.join("bind.lock");
    fs::write(&entry, "").unwrap();
    let kept_open = File::open(&entry).unwrap();
    let first = inode(&entry);
    let acted = Rc::new(Cell::new((0, false)));
    let (ran, at) = (Rc::clone(&acted), entry.clone());
    let ahead = ahead_of("ownerLockLook", move || {
        let (runs, _) = ran.get();
        ran.set((runs + 1, fs::remove_file(&at).is_ok()));
    });
    let taken = OwnerLock::acquire(&dir);
    drop(ahead);
    let made = inode(&entry);
    let entry_locked = locked(&entry);
    let acquire = kind(taken);
    drop(kept_open);
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(
        (
            acted.get(),
            acquire,
            made.is_some() && made != first,
            entry_locked
        ),
        ((1, true), Ok(()), true, true),
        "((act runs, the entry removed), acquire, a new file stands at the entry, the entry's file is locked \
         while the lock is held)"
    );
}

#[test]
fn an_unswept_acquisition_whose_lock_entry_is_removed_makes_none_and_leaves_a_staging_file() {
    let dir = scratch("removed-unswept");
    let _live = Live::enter();
    let (entry, stage) = (dir.join("bind.lock"), dir.join("authority.tmp"));
    fs::write(&entry, "").unwrap();
    fs::write(&stage, "").unwrap();
    let acted = Rc::new(Cell::new((0, false)));
    let (ran, at) = (Rc::clone(&acted), entry.clone());
    let ahead = ahead_of("ownerLockLook", move || {
        let (runs, _) = ran.get();
        ran.set((runs + 1, fs::remove_file(&at).is_ok()));
    });
    let taken = OwnerLock::acquire_unswept(&dir);
    drop(ahead);
    let stands = (inode(&entry).is_some(), inode(&stage).is_some());
    let acquire = kind(taken);
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(
        (acted.get(), acquire, stands),
        ((1, true), Err(io::ErrorKind::NotFound), (false, true)),
        "((act runs, the entry removed), acquire, (a lock entry stands, the staging file stands))"
    );
}

#[test]
fn an_unswept_acquisition_beside_a_live_holder_whose_lock_file_was_replaced_is_refused_by_the_directory_s_lock()
 {
    let dir = scratch("replaced-unswept");
    let _live = Live::enter();
    let (entry, aside) = (dir.join("bind.lock"), dir.join("bind.lock.aside"));
    let holder = OwnerLock::acquire(&dir).unwrap();
    let own = inode(&entry);
    fs::write(&aside, "").unwrap();
    fs::rename(&aside, &entry).unwrap();
    let replaced = inode(&entry) != own;
    let second = OwnerLock::acquire_unswept(&dir);
    let named = second.as_ref().err().and_then(DirectoryLockRefusal::of);
    let second = kind(second);
    drop(holder);
    let later = kind(OwnerLock::acquire_unswept(&dir));
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(
        (replaced, second, named, later),
        (
            true,
            Err(io::ErrorKind::WouldBlock),
            Some(DirectoryLockRefusal),
            Ok(())
        ),
        "(the entry names another file behind the act, the unswept acquisition beside the holder, its \
         refusal, the same acquisition behind the holder's drop)"
    );
}

#[test]
fn a_flock_of_the_directory_and_the_owner_lock_refuse_each_other_in_neither_order() {
    let dir = scratch("flock");
    let _live = Live::enter();
    let first = File::open(&dir).unwrap();
    let flocked = first.try_lock().is_ok();
    let under = kind(OwnerLock::acquire(&dir));
    drop(first);
    let holder = super::fixture::acquired_once_free(&dir).unwrap();
    let second = File::open(&dir).unwrap();
    let beside = second.try_lock().is_ok();
    let byte = alone_on(&File::open(&dir).unwrap(), DIRECTORY_BYTE).ok();
    let control = kind(OwnerLock::acquire(&dir));
    drop((holder, second));
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(
        (flocked, under, beside, byte, control),
        (
            true,
            Ok(()),
            true,
            Some(false),
            Err(io::ErrorKind::WouldBlock)
        ),
        "(a flock of the directory was taken, an acquire under it, a flock of the directory under a held \
         owner lock, another descriptor is alone on the owner lock's byte under that holder, a second \
         acquire beside the holder)"
    );
}

#[test]
fn a_lock_of_byte_0_stands_beside_the_owner_lock_s_byte() {
    let dir = scratch("byte-0");
    let _live = Live::enter();
    let cycle = File::open(&dir).unwrap();
    let first = alone_on(&cycle, 0).ok();
    let holder = OwnerLock::acquire(&dir);
    let taken = holder.as_ref().map(|_| ()).map_err(|error| error.kind());
    let busy = alone_on(&File::open(&dir).unwrap(), 0).ok();
    drop(cycle);
    let free = alone_on(&File::open(&dir).unwrap(), 0).ok();
    let own = alone_on(&File::open(&dir).unwrap(), DIRECTORY_BYTE).ok();
    drop(holder);
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(
        (first, taken, busy, free, own),
        (Some(true), Ok(()), Some(false), Some(true), Some(false)),
        "(a descriptor is alone on byte 0, an acquire under its holder, a second descriptor is alone on \
         byte 0 beside that holder, a descriptor is alone on byte 0 under the owner lock alone, a \
         descriptor is alone on the owner lock's byte under the owner lock)"
    );
}

#[test]
fn a_holder_of_the_file_lock_alone_on_the_name_refuses_an_acquisition_whose_file_lost_the_name() {
    let dir = scratch("file-alone");
    let _live = Live::enter();
    let (entry, aside) = (dir.join("bind.lock"), dir.join("bind.lock.aside"));
    fs::write(&entry, "").unwrap();
    let stood = Rc::new(RefCell::new(None));
    let (holder, at, moved) = (Rc::clone(&stood), entry.clone(), aside.clone());
    let ahead = ahead_of("ownerLockLook", move || {
        fs::rename(&at, &moved).unwrap();
        let fresh = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&at)
            .unwrap();
        fresh.try_lock().unwrap();
        *holder.borrow_mut() = Some(fresh);
    });
    let second = OwnerLock::acquire(&dir).map(drop);
    let by_directory = second.as_ref().err().and_then(DirectoryLockRefusal::of);
    let second = kind(second);
    drop(ahead);
    let acted = stood.borrow().is_some() && by_directory.is_none();
    let first_file_locked = locked(&aside);
    drop(stood.take());
    let later = kind(OwnerLock::acquire(&dir));
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(
        (acted, second, first_file_locked, later),
        (true, Err(io::ErrorKind::WouldBlock), false, Ok(())),
        "(the act ran, acquire beside the holder of the new file's lock, the file acquire first locked is \
         still locked, an acquire behind that holder's close)"
    );
}

pub(super) fn replace_ahead_of_each_look(
    entry: PathBuf,
    runs: Rc<Cell<u32>>,
    kept: Rc<RefCell<Vec<Ahead>>>,
) {
    if runs.get() >= 5 {
        return;
    }
    let (again, counted) = (Rc::clone(&kept), Rc::clone(&runs));
    let ahead = ahead_of("ownerLockLook", move || {
        let fresh = entry.with_extension("fresh");
        fs::write(&fresh, "").unwrap();
        fs::rename(&fresh, &entry).unwrap();
        counted.set(counted.get() + 1);
        replace_ahead_of_each_look(entry, counted, again);
    });
    kept.borrow_mut().push(ahead);
}

#[test]
fn a_lock_entry_replaced_ahead_of_every_last_lookup_ends_in_the_named_refusal_at_the_bound() {
    let dir = scratch("bound");
    let _live = Live::enter();
    let entry = dir.join("bind.lock");
    let (runs, kept) = (Rc::new(Cell::new(0)), Rc::new(RefCell::new(Vec::new())));
    replace_ahead_of_each_look(entry.clone(), Rc::clone(&runs), Rc::clone(&kept));
    let refused = OwnerLock::acquire(&dir).map(drop);
    kept.borrow_mut().clear();
    let named = refused.as_ref().err().and_then(LockNameRefusal::of);
    let text = refused.as_ref().err().map(ToString::to_string);
    let entry_locked = locked(&entry);
    let later = kind(OwnerLock::acquire(&dir));
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(
        (runs.get(), kind(refused), named, entry_locked, later),
        (
            4,
            Err(io::ErrorKind::Other),
            Some(LockNameRefusal { tries: 4 }),
            false,
            Ok(())
        ),
        "(replacements, acquire, its refusal, the entry's file is locked behind the refusal, a later acquire)"
    );
    assert_eq!(
        text.as_deref(),
        Some(
            "the lock file bind.lock was removed, moved aside or replaced under each of 4 tries at its lock"
        )
    );
}

#[test]
fn a_path_names_its_file_until_the_entry_is_removed_moved_aside_replaced_or_a_link() {
    let dir = scratch("helper");
    let (path, aside) = (dir.join("lock"), dir.join("aside"));
    let answers = |change: &dyn Fn()| {
        fs::write(&path, "").unwrap();
        let held = File::open(&path).unwrap();
        let ahead = path_still_names(&held, &path).unwrap();
        change();
        let behind = path_still_names(&held, &path).unwrap();
        for left in [&path, &aside] {
            let _ = fs::remove_file(left);
        }
        (ahead, behind)
    };
    let seen = [
        answers(&|| {}),
        answers(&|| fs::remove_file(&path).unwrap()),
        answers(&|| fs::rename(&path, &aside).unwrap()),
        answers(&|| {
            fs::write(&aside, "").unwrap();
            fs::rename(&aside, &path).unwrap();
        }),
        answers(&|| {
            fs::rename(&path, &aside).unwrap();
            symlink(&aside, &path).unwrap();
        }),
        answers(&|| {
            fs::rename(&path, &aside).unwrap();
            fs::rename(&aside, &path).unwrap();
        }),
    ];
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(
        seen,
        [
            (true, true),
            (true, false),
            (true, false),
            (true, false),
            (true, false),
            (true, true)
        ],
        "(ahead, behind) of: no change, a removal, a move aside, a replacement, a link to the moved file, a \
         move aside and back"
    );
}

#[test]
fn a_lookup_error_other_than_an_absent_entry_is_the_error_of_the_answer() {
    let dir = scratch("helper-error");
    let file = dir.join("lock");
    fs::write(&file, "").unwrap();
    let held = File::open(&file).unwrap();
    let below = path_still_names(&held, &file.join("below")).map_err(|error| error.kind());
    let absent = path_still_names(&held, &dir.join("absent")).map_err(|error| error.kind());
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(
        (below, absent),
        (Err(io::ErrorKind::NotADirectory), Ok(false)),
        "(a path below a regular file, a path that names no entry)"
    );
}
