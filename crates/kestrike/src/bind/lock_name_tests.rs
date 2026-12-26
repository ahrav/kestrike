use std::cell::{Cell, RefCell};
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::fixture::{Live, temp_base};
use super::lock::{LockNameRefusal, OwnerLock, path_still_names};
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
    let second = kind(OwnerLock::acquire(&dir));
    drop(ahead);
    let acted = stood.borrow().is_some();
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
