//! The owner lock's file is its directory's owner's alone, and a held lock refuses with one text.
//!
//! - LOCK-FILE: `OwnerLock::acquire` opens `bind.lock` and makes none; where none stands, a caller that is
//!   the directory's owner makes it, with mode `0o600`, and any other caller is refused with nothing made.
//!   That owner is the one `acquire` reads from the directory it opened, whoever calls it.
//!   Ahead of that open it refuses a directory whose owner reads as the kernel's overflow user ID.
//!   It refuses on the descriptor it opened
//!   a lock file whose owner is another user than the opened directory's, and sets the mode of a lock file it
//!   opened to `0o600` where it reads another, ahead of the lock's attempt, so a lock file a wider mode was
//!   left on is tightened by the acquisition that opens it, whether that acquisition takes the lock or its
//!   holder refuses it.
//! - LOCK-FILE: ahead of that change `acquire` refuses a lock file that is no inode of its own, one with a
//!   second name or on another mount than its directory, and leaves the mode of its inode as it stood.
//! - LOCK-FILE: with the lock in hand `acquire` reads the lock file's mode back and refuses, giving the lock
//!   back, a file on which a group or other permission bit still stands.
//! - A second `OwnerLock::acquire` of a directory whose lock is held ends with an error of the bare kind
//!   `WouldBlock`, whose `BindError::Lock` display opens with the code `Lock(Kind(WouldBlock))`.
//!
//! Each case reads what `acquire` did into values, removes its scratch directory, and asserts afterwards. Each is
//! a live member of the fixtures' count for as long as it runs, so no case of this process spawns a child
//! meanwhile: a child holds the open lock file, and with it the lock, from its fork to its `exec`.

use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use super::binder::BindError;
use super::fixture::{Live, ReplayScratch, StandInOverflow, euid, make_fifo, not_run, temp_base};
use super::held_directory::HeldDirectory;
use super::lock::{LockOwnerRefusal, OverflowUserRefusal, OwnerLock, overflow_uid};

fn scratch(name: &str) -> PathBuf {
    crate::scratch::own_dir(&temp_base(), &format!("lock-file-{name}"), 0o700)
}

/// The permission bits of `dir`'s `bind.lock`.
fn mode(dir: &Path) -> u32 {
    fs::metadata(dir.join("bind.lock")).unwrap().mode() & 0o7777
}

/// A lock file an acquisition makes reads mode `0o600`, and keeps it over a second acquisition.
#[test]
fn a_new_lock_file_reads_mode_0600() {
    let dir = scratch("new");
    let _live = Live::enter();
    let first = OwnerLock::acquire(&dir).map(drop).map(|()| mode(&dir));
    let second = super::fixture::acquired_once_free(&dir)
        .map(drop)
        .map(|()| mode(&dir));
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(first.unwrap(), 0o600, "the lock file as made");
    assert_eq!(second.unwrap(), 0o600, "the lock file as found");
}

/// A lock file reads mode `0o600` as `acquire` makes it: the case reads the entry's mode behind the open that
/// makes the file and ahead of the change of mode, through the step `acquire` makes between the two. Under a
/// umask that clears the group's and the others' bits a file made with `0o666` reads `0o600` as well, and the
/// case does not tell the two.
#[test]
fn a_lock_file_reads_mode_0600_as_made_ahead_of_the_lock() {
    let dir = scratch("made");
    let _live = Live::enter();
    let read = std::rc::Rc::new(std::cell::Cell::new(None));
    let (as_made, entry) = (std::rc::Rc::clone(&read), dir.join("bind.lock"));
    let ahead = super::replay_control::ahead_of("ownerLockMode", move || {
        let found = fs::metadata(&entry).map(|found| found.mode() & 0o7777);
        as_made.set(found.ok());
    });
    let made = OwnerLock::acquire(&dir).map(drop);
    drop(ahead);
    let _ = fs::remove_dir_all(&dir);
    made.expect("the acquisition that makes the lock file takes it");
    assert_eq!(read.get(), Some(0o600), "the lock file as made");
}

/// A caller that is another user than the directory's owner makes no lock file: in a directory that holds no
/// `bind.lock`, an acquisition held to the next user ID as the directory's owner is refused with
/// `PermissionDenied`, carries no refusal of a file's owner, and leaves the directory empty. The control, the
/// same directory acquired against its own owner, makes the lock file and takes it; an acquisition held to
/// the next user ID then opens the file that stands and is refused for its owner, with the file left.
#[test]
fn a_caller_that_is_not_the_directory_s_owner_leaves_no_lock_file_behind_its_refusal() {
    let dir = scratch("absent");
    let _live = Live::enter();
    let own = euid();
    let other = own.wrapping_add(1);
    let entries = || fs::read_dir(&dir).unwrap().count();
    let refused = OwnerLock::acquire_expecting_owner(&dir, other).map(drop);
    let left = entries();
    let made = OwnerLock::acquire(&dir).map(drop).map(|()| mode(&dir));
    let stands = OwnerLock::acquire_expecting_owner(&dir, other).map(drop);
    let kept = entries();
    let _ = fs::remove_dir_all(&dir);
    let kind = refused.as_ref().err().map(io::Error::kind);
    assert_eq!(kind, Some(io::ErrorKind::PermissionDenied), "{refused:?}");
    let of_file = refused.as_ref().err().and_then(LockOwnerRefusal::of);
    assert_eq!(of_file, None, "no file's owner is refused: {refused:?}");
    let said = refused.err().map(|error| error.to_string());
    let absent = format!(
        "the directory of user {other} holds no lock file bind.lock, and user {own} makes none there"
    );
    assert_eq!(said, Some(absent));
    assert_eq!(left, 0, "the refused call made no file");
    let made = made.expect("the control: the directory's owner makes the lock file");
    assert_eq!(made, 0o600, "the control: the lock file as made and taken");
    let refusal = stands.as_ref().err().and_then(LockOwnerRefusal::of);
    let expected = LockOwnerRefusal {
        owner: own,
        directory: other,
    };
    assert_eq!(refusal, Some(expected), "{stands:?}");
    assert_eq!(kept, 1, "the lock file that stood is left");
}

/// `acquire` holds its caller to the owner it reads from the directory it opened, and not to the caller's own
/// user: in another user's directory that the caller may search and that holds no `bind.lock`, an acquisition
/// through `acquire` itself is refused with `PermissionDenied` and the text that names that user and the
/// caller, carries no refusal of a file's owner, and makes no file. An acquisition that took its caller's
/// effective user for the directory's owner would attempt the create: a plain user's then ends with the
/// kernel's own text, and root's makes a lock file of its own and takes it.
///
/// A plain user takes the nearest directory, from the scratch base upward, that root owns and that neither
/// its group nor others can write, on a file system the lock admits and with no `bind.lock`, and makes and
/// removes nothing there; the owner it expects is the one `std::fs::metadata` reads of that directory.
///
/// Root keeps a scratch directory of its own at mode `0o700` from its making to its removal and gives away
/// a child of it alone, so no user without root's capabilities reaches the path root acquires and creates
/// through, and none can turn those calls onto another entry. The child's new owner is the first of users 1
/// and 2 that is not the kernel's overflow ID, the owner root then expects, and its mode is `0o777`, set
/// ahead of the change of owner, so a root without the override capabilities still searches and writes it.
/// Behind the first acquisition root also stands a lock file of its own there, by a create that follows no
/// link and takes no entry that stands: the acquisition that opens it is refused with `LockOwnerRefusal`,
/// whose `directory` is that user.
///
/// A host that cannot stage the case runs no body of it: one with no such directory at or above the scratch
/// base, and one on which root's change of owner is refused for a missing privilege or an unmapped user. The
/// case then returns through `not_run`, and that pass shows nothing of `acquire`.
#[test]
fn an_acquisition_in_another_user_s_directory_is_held_to_the_owner_read_from_that_directory() {
    let caller = euid();
    // The directory of another user, that user, and for root the directory of its own that holds the given one.
    let (dir, owner, outer) = if caller == 0 {
        let overflow = overflow_uid().expect("premise: the kernel's overflow user ID reads");
        let other = [1, 2].into_iter().find(|&user| user != overflow);
        let other = other.expect("one of two users is not the overflow user");
        let outer = ReplayScratch::create(&temp_base(), "lock-file-given");
        let dir = outer.path().join("given");
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o777)).unwrap();
        if let Err(refused) = std::os::unix::fs::chown(&dir, Some(other), None) {
            drop(outer);
            let limit = matches!(refused.raw_os_error(), Some(libc::EPERM | libc::EINVAL));
            assert!(
                limit,
                "root gives a directory of its own to user {other}: {refused}"
            );
            return not_run(&format!(
                "root gives no directory to user {other} here: {refused}"
            ));
        }
        (dir, other, Some(outer))
    } else {
        let base = temp_base();
        let borrowed = |dir: &&Path| {
            fs::metadata(dir).is_ok_and(|found| found.uid() == 0 && found.mode() & 0o022 == 0)
                && HeldDirectory::open(dir).is_ok_and(|held| held.is_local())
                && fs::symlink_metadata(dir.join("bind.lock"))
                    .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
        };
        let Some(dir) = base.ancestors().find(borrowed) else {
            return not_run(
                "no directory of root's that neither its group nor others can write, on a file system the \
                 lock admits and with no bind.lock, stands at or above the scratch base",
            );
        };
        (dir.to_owned(), fs::metadata(dir).unwrap().uid(), None)
    };
    let _live = Live::enter();
    let entry = dir.join("bind.lock");
    let refused = OwnerLock::acquire(&dir).map(drop);
    let left = fs::symlink_metadata(&entry).map(|_| ());
    // Root's own lock file, by a create that follows no link and takes no entry that stands, and the
    // acquisition that opens it.
    let stands = outer.is_some().then(|| {
        let stood = fs::File::create_new(&entry).map(drop);
        (stood, OwnerLock::acquire(&dir).map(drop))
    });
    drop(outer);
    let kind = refused.as_ref().err().map(io::Error::kind);
    assert_eq!(kind, Some(io::ErrorKind::PermissionDenied), "{refused:?}");
    let of_file = refused.as_ref().err().and_then(LockOwnerRefusal::of);
    assert_eq!(of_file, None, "no file's owner is refused: {refused:?}");
    let said = refused.err().map(|error| error.to_string());
    let absent = format!(
        "the directory of user {owner} holds no lock file bind.lock, and user {caller} makes none there"
    );
    assert_eq!(said, Some(absent));
    let left = left.err().map(|error| error.kind());
    let none = Some(io::ErrorKind::NotFound);
    assert_eq!(left, none, "the refused call made no lock file");
    if let Some((stood, stands)) = stands {
        stood.expect("premise: root stands a lock file of its own in the directory it gave away");
        let refusal = stands.as_ref().err().and_then(LockOwnerRefusal::of);
        let expected = LockOwnerRefusal {
            owner: caller,
            directory: owner,
        };
        assert_eq!(refusal, Some(expected), "root's own lock file: {stands:?}");
    }
}

/// A directory whose owner reads as the kernel's overflow user ID is refused with `OverflowUserRefusal` ahead
/// of the lock entry's open: an empty directory holds no `bind.lock` behind the refusal, and a lock file that
/// stands there at mode `0o644` keeps that mode. The overflow ID is a stand-in file's, which holds this
/// user's ID. The control reads the next user ID as the overflow ID: the same directory's lock file is then
/// set to `0o600` and taken.
#[test]
fn a_directory_whose_owner_reads_as_the_overflow_user_is_refused_ahead_of_the_lock_entry_s_open() {
    let (dir, aside) = (scratch("overflow"), scratch("overflow-id"));
    let _live = Live::enter();
    let own = euid();
    let acquired_under = |overflow: u32| {
        let _overflow = StandInOverflow::holding(&aside, &format!("{overflow}\n"));
        OwnerLock::acquire(&dir).map(drop)
    };
    let empty = acquired_under(own);
    let left = fs::read_dir(&dir).unwrap().count();
    let entry = dir.join("bind.lock");
    fs::write(&entry, b"").unwrap();
    fs::set_permissions(&entry, fs::Permissions::from_mode(0o644)).unwrap();
    let standing = acquired_under(own);
    let stood = mode(&dir);
    let control = acquired_under(own.wrapping_add(1)).map(|()| mode(&dir));
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&aside);
    let expected = Some(OverflowUserRefusal::expected_owner(own));
    for (what, refused) in [("an empty directory", empty), ("a lock file", standing)] {
        let kind = refused.as_ref().err().map(io::Error::kind);
        assert_eq!(kind, Some(io::ErrorKind::PermissionDenied), "{what}");
        let refusal = refused.as_ref().err().and_then(OverflowUserRefusal::of);
        assert_eq!(refusal, expected, "{what}: {refused:?}");
    }
    assert_eq!(left, 0, "the refused call opened and made no lock entry");
    assert_eq!(stood, 0o644, "the refused call changed no mode");
    assert_eq!(control.unwrap(), 0o600, "the control: another overflow ID");
}

/// A lock file whose owner is another user than the one it is held to is refused with `LockOwnerRefusal`,
/// which names both users, and the refused call takes no lock: the file's lock is free behind it. The lock
/// file here is this user's, held to the next user ID. Where this user may give the file to that user, as
/// root may, the case also does so and acquires as `acquire` does, against the directory's own owner.
#[test]
fn a_lock_file_of_another_owner_is_refused_with_its_own_error() {
    let dir = scratch("owner");
    let _live = Live::enter();
    drop(OwnerLock::acquire(&dir).unwrap());
    let own = euid();
    let other = own.wrapping_add(1);
    let refused = OwnerLock::acquire_expecting_owner(&dir, other).map(drop);
    let refusal = refused.as_ref().err().and_then(LockOwnerRefusal::of);
    let kind = refused.as_ref().err().map(io::Error::kind);
    let free = super::fixture::acquired_once_free(&dir).map(drop);
    let entry = dir.join("bind.lock");
    let given = std::os::unix::fs::chown(&entry, Some(other), None).is_ok();
    let reopens = given && fs::File::options().write(true).open(&entry).is_ok();
    let chowned = given.then(|| {
        let refused = OwnerLock::acquire(&dir).map(drop);
        let kind = refused.as_ref().err().map(io::Error::kind);
        (kind, refused.as_ref().err().and_then(LockOwnerRefusal::of))
    });
    let _ = fs::remove_dir_all(&dir);
    let expected = LockOwnerRefusal {
        owner: own,
        directory: other,
    };
    assert_eq!(refusal, Some(expected), "{refused:?}");
    assert_eq!(kind, Some(io::ErrorKind::PermissionDenied));
    free.expect("the refused call left the lock free");
    if let Some((kind, named)) = chowned {
        let denied = Some(io::ErrorKind::PermissionDenied);
        assert_eq!(kind, denied, "a lock file given to another user");
        let expected = reopens.then_some(LockOwnerRefusal {
            owner: other,
            directory: own,
        });
        assert_eq!(
            named, expected,
            "the refusal where this user reopens: {reopens}"
        );
    }
}

/// While one acquisition holds a state directory's lock, a second is refused, and `BindError::Lock` over that
/// refusal displays as `Lock(Kind(WouldBlock)): operation would block`. `kestrike-bind` prints a refused bind or release as
/// `kestrike-bind: ` and that display, so this is the text an operator matches for a held lock. The lock is
/// free once its holder lets go.
#[test]
fn a_second_acquisition_of_a_held_lock_displays_as_the_bare_kind_would_block() {
    let dir = scratch("held");
    let _live = Live::enter();
    let first = OwnerLock::acquire(&dir);
    let second = OwnerLock::acquire(&dir).map(drop).map_err(BindError::Lock);
    let held = first.map(drop);
    let free = super::fixture::acquired_once_free(&dir).map(drop);
    let _ = fs::remove_dir_all(&dir);
    held.expect("the premise: the first acquisition holds the lock");
    let refused = second.expect_err("a held lock refuses a second acquisition");
    assert_eq!(
        refused.to_string(),
        "Lock(Kind(WouldBlock)): operation would block"
    );
    let runbook = super::binder_tests::runbook_words();
    let item = "`: another holder has a lock the tool takes.";
    let quoted: Vec<String> = runbook
        .match_indices(item)
        .map(|(at, _)| runbook[..at].rsplit('`').next().unwrap_or_default())
        .map(|code| format!("{code}: operation would block"))
        .collect();
    let printed = format!("kestrike-bind: {refused}");
    assert_eq!(quoted, [printed], "the bind runbook's item for a held lock");
    free.expect("the lock is free once its holder let go");
}

/// A lock file of the directory's owner that stands at a wider mode, here `0o644` and `0o666`, is taken, and
/// reads `0o600` once the acquisition holds it.
#[test]
fn a_lock_file_left_at_a_wider_mode_is_taken_and_tightened() {
    let dir = scratch("wider");
    let _live = Live::enter();
    let entry = dir.join("bind.lock");
    let taken: Vec<_> = [0o644, 0o666]
        .into_iter()
        .map(|wide| {
            let _ = fs::remove_file(&entry);
            fs::write(&entry, b"").unwrap();
            fs::set_permissions(&entry, fs::Permissions::from_mode(wide)).unwrap();
            let stood = mode(&dir);
            let held = OwnerLock::acquire(&dir).map(|lock| (mode(&dir), lock));
            (wide, stood, held.map(|(tightened, _)| tightened))
        })
        .collect();
    let _ = fs::remove_dir_all(&dir);
    for (wide, stood, tightened) in taken {
        assert_eq!(stood, wide, "the premise: the lock file stood at {wide:o}");
        assert_eq!(tightened.unwrap(), 0o600, "a lock file left at {wide:o}");
    }
}

/// A lock file left at mode `0o644` whose lock another open holds, here a read-only open as another user's
/// would be, refuses an acquisition with `WouldBlock` and reads `0o600` behind the refused call: `acquire`
/// sets the mode on the descriptor it opened, ahead of the lock's attempt. The holder keeps its lock, and the
/// lock is free once it lets go.
#[test]
fn a_held_lock_file_left_at_a_wider_mode_is_tightened_by_the_acquisition_its_holder_refuses() {
    let dir = scratch("held-wider");
    let _live = Live::enter();
    let entry = dir.join("bind.lock");
    fs::write(&entry, b"").unwrap();
    fs::set_permissions(&entry, fs::Permissions::from_mode(0o644)).unwrap();
    let holder = fs::File::open(&entry).unwrap();
    let held = holder.try_lock();
    let stood = mode(&dir);
    let refused = OwnerLock::acquire(&dir).map(drop);
    let tightened = mode(&dir);
    drop(holder);
    let free = OwnerLock::acquire(&dir).map(drop);
    let _ = fs::remove_dir_all(&dir);
    held.expect("the premise: a read-only open holds the lock");
    assert_eq!(stood, 0o644, "the premise: the lock file stood at 644");
    let kind = refused.as_ref().err().map(io::Error::kind);
    assert_eq!(kind, Some(io::ErrorKind::WouldBlock), "{refused:?}");
    assert_eq!(tightened, 0o600, "a held lock file left at 644");
    free.expect("the lock is free once its holder let go");
}

/// A `bind.lock` entry that is a second name of another file, here an `end` record left at mode `0o666`, is
/// refused with `PermissionDenied` ahead of the change of mode: the record's inode keeps its mode and both its
/// names, and the refused call took no lock on it. The control, the same record with no second name, stands
/// beside a lock file of its own that the acquisition makes and takes.
#[test]
fn a_lock_file_that_is_a_second_name_of_a_record_is_refused_with_the_record_s_mode_as_it_stood() {
    let dir = scratch("second-name");
    let _live = Live::enter();
    let (entry, record) = (dir.join("bind.lock"), dir.join("end"));
    let stand = |linked: bool| {
        let _ = fs::remove_file(&entry);
        let _ = fs::remove_file(&record);
        fs::write(&record, b"format=1\n").unwrap();
        fs::set_permissions(&record, fs::Permissions::from_mode(0o666)).unwrap();
        if linked {
            fs::hard_link(&record, &entry).unwrap();
        }
        let acquired = OwnerLock::acquire(&dir).map(drop);
        let found = fs::metadata(&record).unwrap();
        let free = fs::File::open(&record).and_then(|record| Ok(record.try_lock()?));
        (acquired, found.mode() & 0o7777, found.nlink(), free.is_ok())
    };
    let (alone, linked) = (stand(false), stand(true));
    let _ = fs::remove_dir_all(&dir);
    let (acquired, mode, links, _) = alone;
    acquired.expect("the control: a lock file of its own beside the record is taken");
    assert_eq!((mode, links), (0o666, 1), "the control: the record stands");
    let (refused, mode, links, free) = linked;
    let kind = refused.as_ref().err().map(io::Error::kind);
    assert_eq!(kind, Some(io::ErrorKind::PermissionDenied), "{refused:?}");
    let said = refused.err().map(|error| error.to_string());
    assert_eq!(
        said.as_deref(),
        Some("the lock file bind.lock has 2 names, and a lock file has one")
    );
    assert_eq!((mode, links), (0o666, 2), "the record's mode as it stood");
    assert!(free, "the refused call took no lock on the record's inode");
}

/// The judgment `acquire` holds a lock file's inode to: one name, on the mount of the directory it was opened
/// in. No case stands a lock file on another mount, which takes a mount only root makes, so this case calls
/// the judgment with what such a file's descriptor reads.
#[test]
fn a_lock_file_on_another_mount_than_its_directory_is_refused_by_the_judgment_of_its_inode() {
    OwnerLock::sole(1, true).expect("one name, on the directory's mount");
    for (links, mounted) in [(1, false), (2, true), (0, true), (2, false)] {
        let refused = OwnerLock::sole(links, mounted).map_err(|error| error.kind());
        let denied = Err(io::ErrorKind::PermissionDenied);
        assert_eq!(refused, denied, "{links} names, mounted {mounted}");
    }
    let said = OwnerLock::sole(1, false).unwrap_err().to_string();
    assert_eq!(
        said,
        "the lock file bind.lock stands on another mount than its directory"
    );
}

/// A lock file whose mode reads wider than `0o600` behind the change `acquire` made is refused with
/// `PermissionDenied`, and the refused call gives its lock back: the file's lock is free behind it. No file
/// system of the host takes a change of mode without an error and does not make it, so the case sets the mode
/// back to `0o644` between the change and the read behind it, through the step `acquire` makes with the lock
/// in hand. An acquisition whose change holds then takes the lock. The judgment itself admits a mode with no
/// group and no other bit and refuses each mode with one.
#[test]
fn a_lock_file_whose_mode_reads_wider_behind_its_change_is_refused_and_its_lock_given_back() {
    let dir = scratch("unchanged");
    let _live = Live::enter();
    let entry = dir.join("bind.lock");
    fs::write(&entry, b"").unwrap();
    fs::set_permissions(&entry, fs::Permissions::from_mode(0o644)).unwrap();
    let widened = entry.clone();
    let ahead = super::replay_control::ahead_of("ownerLockHeld", move || {
        fs::set_permissions(&widened, fs::Permissions::from_mode(0o644)).unwrap();
    });
    let refused = OwnerLock::acquire(&dir).map(drop);
    drop(ahead);
    let stood = mode(&dir);
    let free = fs::File::open(&entry).and_then(|file| Ok(file.try_lock()?));
    let later = OwnerLock::acquire(&dir).map(drop).map(|()| mode(&dir));
    let _ = fs::remove_dir_all(&dir);
    let kind = refused.as_ref().err().map(io::Error::kind);
    assert_eq!(kind, Some(io::ErrorKind::PermissionDenied), "{refused:?}");
    let said = refused.err().map(|error| error.to_string());
    assert_eq!(
        said.as_deref(),
        Some("the lock file bind.lock reads mode 644 behind its change to 600")
    );
    assert_eq!(stood, 0o644, "the file as the refused call found it");
    free.expect("the refused call gave its lock back");
    assert_eq!(later.unwrap(), 0o600, "a change of mode that holds");
    for closed in [0o600, 0o400, 0o700, 0o000] {
        OwnerLock::closed(closed).expect("no group and no other bit");
    }
    for open in [0o640, 0o604, 0o610, 0o601, 0o666, 0o1644] {
        let refused = OwnerLock::closed(open).map_err(|error| error.kind());
        let denied = Err(io::ErrorKind::PermissionDenied);
        assert_eq!(refused, denied, "mode {open:o}");
    }
}

/// For an unprivileged owner, the owner write bit controls write access even when the group and other write
/// bits are set. `OwnerLock::acquire` sets a lock file whose mode lacks that bit to `0o600`, then opens and
/// locks it. Root can open all four modes for writing, so the case requires mode `0o600` immediately before
/// `OwnerLock::acquire` opens the file.
///
/// `OwnerLock::acquire` requires the expected owner and a link count of one before tightening permissions.
/// When `bind.lock` names the same inode as the record, refusal preserves mode `0o444` and both names. When
/// the expected owner is another user's ID, refusal preserves mode `0o444`.
///
/// `OwnerLock::acquire` requires `statx` to report a mount ID before it tightens the lock file's permissions.
/// When `statx` omits the mount ID, `acquire` returns `Unsupported` and preserves mode `0o444`. When `statx`
/// reports the mount ID for the same file, `acquire` takes the lock and sets mode `0o600`.
#[test]
fn a_lock_file_whose_mode_withholds_writing_from_its_owner_is_tightened_and_taken() {
    let dir = scratch("unwritable");
    let _live = Live::enter();
    let (entry, record) = (dir.join("bind.lock"), dir.join("end"));
    let stand = |path: &Path, closed: u32| {
        let _ = fs::remove_file(&entry);
        fs::write(path, b"").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(closed)).unwrap();
    };
    let taken: Vec<_> = [0o444, 0o400, 0o066, 0o000]
        .into_iter()
        .map(|closed| {
            stand(&entry, closed);
            let stood = mode(&dir);
            let read = std::rc::Rc::new(std::cell::Cell::new(None));
            let (ahead_of_open, at) = (std::rc::Rc::clone(&read), entry.clone());
            let ahead = super::replay_control::ahead_of("lockEntryOpened", move || {
                let found = fs::metadata(&at).map(|found| found.mode() & 0o7777);
                ahead_of_open.set(found.ok());
            });
            let held = OwnerLock::acquire(&dir).map(|lock| (mode(&dir), lock));
            drop(ahead);
            let tightened = held.map(|(tightened, _)| tightened);
            (closed, stood, read.get(), tightened)
        })
        .collect();
    stand(&record, 0o444);
    fs::hard_link(&record, &entry).unwrap();
    let linked = OwnerLock::acquire(&dir).map(drop);
    let found = fs::metadata(&record).unwrap();
    let kept = (found.mode() & 0o7777, found.nlink());
    stand(&entry, 0o444);
    let other = euid().wrapping_add(1);
    let foreign = OwnerLock::acquire_expecting_owner(&dir, other).map(drop);
    let left = mode(&dir);
    stand(&entry, 0o444);
    super::held_directory::UNREPORTED.set(libc::STATX_MNT_ID);
    let unplaced = OwnerLock::acquire(&dir).map(drop);
    super::held_directory::UNREPORTED.set(0);
    let unplaced = (unplaced.map_err(|error| error.kind()), mode(&dir));
    let placed = OwnerLock::acquire(&dir).map(|_lock| mode(&dir));
    let _ = fs::remove_dir_all(&dir);
    for (closed, stood, ahead_of_open, tightened) in taken {
        assert_eq!(
            stood, closed,
            "the premise: the lock file stood at {closed:o}"
        );
        assert_eq!(
            ahead_of_open,
            Some(0o600),
            "a lock file left at {closed:o}, ahead of its open"
        );
        assert_eq!(tightened.unwrap(), 0o600, "a lock file left at {closed:o}");
    }
    let said = linked.map_err(|error| (error.kind(), error.to_string()));
    let names = "the lock file bind.lock has 2 names, and a lock file has one";
    let denied = io::ErrorKind::PermissionDenied;
    assert_eq!(said, Err((denied, names.to_owned())), "a second name");
    assert_eq!(
        kept,
        (0o444, 2),
        "the record's mode and names as they stood"
    );
    let kind = foreign.as_ref().err().map(io::Error::kind);
    assert_eq!(kind, Some(denied), "another user's ID: {foreign:?}");
    assert_eq!(left, 0o444, "the mode of a lock file held to another user");
    let unsupported = Err(io::ErrorKind::Unsupported);
    assert_eq!(unplaced, (unsupported, 0o444), "no mount ID is read");
    assert_eq!(placed.unwrap(), 0o600, "the control: a mount ID is read");
}

/// `OwnerLock::acquire` rejects a `bind.lock` FIFO at mode `0o444` with `PermissionDenied` and preserves its
/// mode. The FIFO has one name and the directory's owner, so its type alone stops the mode change.
#[test]
fn a_fifo_in_the_lock_file_s_place_keeps_a_mode_that_withholds_writing_behind_its_refusal() {
    use std::os::unix::fs::FileTypeExt;
    let dir = scratch("unwritable-fifo");
    let _live = Live::enter();
    let entry = dir.join("bind.lock");
    make_fifo(&entry);
    fs::set_permissions(&entry, fs::Permissions::from_mode(0o444)).unwrap();
    let read = || {
        let found = fs::symlink_metadata(&entry).unwrap();
        let kind = found.file_type().is_fifo();
        (kind, found.mode() & 0o7777, found.nlink(), found.uid())
    };
    let stood = read();
    let refused = OwnerLock::acquire(&dir).map(drop);
    let left = read();
    let _ = fs::remove_dir_all(&dir);
    let fifo = (true, 0o444, 1, euid());
    assert_eq!(
        stood, fifo,
        "the premise: (a FIFO, its mode, its names, its owner)"
    );
    let kind = refused.as_ref().err().map(io::Error::kind);
    assert_eq!(kind, Some(io::ErrorKind::PermissionDenied), "{refused:?}");
    assert_eq!(left, fifo, "the FIFO as the refused call left it");
}
