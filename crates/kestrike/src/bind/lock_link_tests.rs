//! Lock paths that hold something other than a regular file.
//!
//! A symbolic link at a device lock path (`<bdf>.lock`) or at an owner lock
//! path (`bind.lock`) is refused with `ELOOP`, whether it names a missing
//! path or a regular file: the link stays, a missing target is not created
//! and an existing target is not locked. A regular file at the same paths is
//! locked in place, and a FIFO there is refused by its type, without waiting
//! and with no open for data.
//!
//! Each test reads what `acquire` did into a value, lets the fixture go, and
//! asserts afterwards.

use std::cell::Cell;
use std::fs;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use super::fixture::{BDF, Fixture, data_opened, make_fifo, release};
use super::fixture_tests::readable_within;
use super::held_directory::CALLS;
use super::lock::{DeviceLock, OwnerLock, overflow_uid};
use super::replay_control::ahead_of;

/// What one `acquire` did at a lock path that holds a link to `target`.
#[derive(Debug, PartialEq, Eq)]
struct Observed {
    /// `Ok` when the lock was taken, else the error's OS error number.
    outcome: Result<(), Option<i32>>,
    /// The lock path still holds a symbolic link.
    link_kept: bool,
    /// The link's target exists after the call.
    target_exists: bool,
    /// Another open file of the target cannot take its lock while the result of `acquire` is held.
    target_locked: bool,
}

/// Whether a second open file of `path` is refused the lock, which an exclusive lock on any other open file
/// of it causes. A path that cannot be opened is not locked.
fn locked(path: &Path) -> bool {
    fs::File::open(path)
        .is_ok_and(|file| matches!(file.try_lock(), Err(fs::TryLockError::WouldBlock)))
}

/// Places a link to `target` at `link`, runs `acquire` and reads the lock path and the target while the
/// result of `acquire` is still held, so a lock taken through the link shows on the target.
fn acquire_at_link<L>(
    link: &Path,
    target: &Path,
    acquire: impl FnOnce() -> io::Result<L>,
) -> Observed {
    symlink(target, link).unwrap();
    let held = acquire();
    let target_locked = locked(target);
    Observed {
        outcome: held.map(drop).map_err(|error| error.raw_os_error()),
        link_kept: fs::symlink_metadata(link).is_ok_and(|meta| meta.file_type().is_symlink()),
        target_exists: fs::symlink_metadata(target).is_ok(),
        target_locked,
    }
}

/// The refusal the property states: `ELOOP`, the link in place, and a target that is as it was and unlocked.
fn refused(target_exists: bool) -> Observed {
    Observed {
        outcome: Err(Some(libc::ELOOP)),
        link_kept: true,
        target_exists,
        target_locked: false,
    }
}

/// The fixture's device lock directory, created with the mode `DeviceLock::acquire` requires by a lock of
/// another address.
fn device_locks(fixture: &Fixture) -> PathBuf {
    drop(fixture.lock_device("0000:00:1e.0"));
    fixture.device_locks()
}

/// An owner state directory of the fixture's tree.
fn state_dir(fixture: &Fixture) -> PathBuf {
    let state = fixture.root.join("link-owner");
    fs::create_dir_all(&state).unwrap();
    state
}

/// A device lock path that links to a missing path fails with `ELOOP`; following the link would create the
/// target and lock it.
#[test]
fn a_device_lock_link_to_a_missing_path_fails_with_eloop_and_creates_nothing() {
    let fixture = Fixture::new(4096);
    let locks = device_locks(&fixture);
    let target = fixture.root.join("missing-device-target");
    let observed = acquire_at_link(&locks.join(format!("{BDF}.lock")), &target, || {
        DeviceLock::acquire(&locks, BDF)
    });
    drop(fixture);
    assert_eq!(observed, refused(false));
}

/// A device lock path that links to a regular file fails with `ELOOP`; following the link would take the
/// device's lock on the target file.
#[test]
fn a_device_lock_link_to_a_regular_file_fails_with_eloop_and_locks_nothing() {
    let fixture = Fixture::new(4096);
    let locks = device_locks(&fixture);
    let target = fixture.root.join("regular-device-target");
    fs::write(&target, "").unwrap();
    let observed = acquire_at_link(&locks.join(format!("{BDF}.lock")), &target, || {
        DeviceLock::acquire(&locks, BDF)
    });
    drop(fixture);
    assert_eq!(observed, refused(true));
}

/// An owner lock path that links to a missing path fails with `ELOOP`; following the link would create the
/// target and lock it.
#[test]
fn an_owner_lock_link_to_a_missing_path_fails_with_eloop_and_creates_nothing() {
    let fixture = Fixture::new(4096);
    let state = state_dir(&fixture);
    let target = fixture.root.join("missing-owner-target");
    let observed = acquire_at_link(&state.join("bind.lock"), &target, || {
        OwnerLock::acquire(&state)
    });
    drop(fixture);
    assert_eq!(observed, refused(false));
}

/// An owner lock path that links to a regular file fails with `ELOOP`; following the link would take the
/// owner's lock on the target file.
#[test]
fn an_owner_lock_link_to_a_regular_file_fails_with_eloop_and_locks_nothing() {
    let fixture = Fixture::new(4096);
    let state = state_dir(&fixture);
    let target = fixture.root.join("regular-owner-target");
    fs::write(&target, "").unwrap();
    let observed = acquire_at_link(&state.join("bind.lock"), &target, || {
        OwnerLock::acquire(&state)
    });
    drop(fixture);
    assert_eq!(observed, refused(true));
}

/// The same steps with a regular file where the link was: both locks are taken on that file, which shows
/// that the refusals above come from the link and that `locked` sees a held lock.
#[test]
fn a_regular_file_at_a_lock_path_is_locked_in_place() {
    let fixture = Fixture::new(4096);
    let locks = device_locks(&fixture);
    let state = state_dir(&fixture);
    let paths = [locks.join(format!("{BDF}.lock")), state.join("bind.lock")];
    for path in &paths {
        fs::write(path, "").unwrap();
    }
    let device = DeviceLock::acquire(&locks, BDF).map_err(|error| error.kind());
    let owner = OwnerLock::acquire(&state).map_err(|error| error.kind());
    let while_held = paths.each_ref().map(|path| locked(path));
    let outcomes = (device.map(drop), owner.map(drop));
    let after_release = paths.each_ref().map(|path| locked(path));
    drop(fixture);
    assert_eq!(
        (outcomes, while_held, after_release),
        ((Ok(()), Ok(())), [true, true], [false, false])
    );
}

/// A FIFO at either lock path is refused without waiting as an entry that is no regular file, with
/// `PermissionDenied`, while it has no reader and once it has one, and it stays a FIFO.
#[test]
fn a_fifo_at_a_lock_path_is_refused_with_permission_denied_with_and_without_a_reader() {
    let fixture = Fixture::new(4096);
    let locks = device_locks(&fixture);
    let state = state_dir(&fixture);
    let fifos = [locks.join(format!("{BDF}.lock")), state.join("bind.lock")];
    for fifo in &fifos {
        make_fifo(fifo);
    }
    let acquire = || {
        [
            DeviceLock::acquire(&locks, BDF).map(drop),
            OwnerLock::acquire(&state).map(drop),
        ]
    };
    let without_reader = acquire().map(|result| result.map_err(|error| error.kind()));
    let readers = fifos.each_ref().map(|fifo| release(fifo));
    let readers_opened = readers.iter().all(Option::is_some);
    let with_reader = acquire().map(|result| result.map_err(|error| error.kind()));
    drop(readers);
    let still_fifos = fifos
        .each_ref()
        .map(|fifo| fs::symlink_metadata(fifo).is_ok_and(|meta| meta.file_type().is_fifo()));
    drop(fixture);
    assert!(
        readers_opened,
        "premise: each FIFO opens for reading without waiting"
    );
    assert_eq!(
        (without_reader, with_reader, still_fifos),
        (
            [Err(io::ErrorKind::PermissionDenied); 2],
            [Err(io::ErrorKind::PermissionDenied); 2],
            [true, true]
        )
    );
}

/// A directory at either lock path is refused as an entry that is no regular file, with `PermissionDenied` and
/// no OS error behind it: the refusal is the lock's own, read on the pin, where an open of the directory for
/// writing answers `EISDIR`. It stays a directory.
#[test]
fn a_directory_at_a_lock_path_is_refused_with_permission_denied() {
    let fixture = Fixture::new(4096);
    let locks = device_locks(&fixture);
    let state = state_dir(&fixture);
    let paths = [locks.join(format!("{BDF}.lock")), state.join("bind.lock")];
    for path in &paths {
        fs::create_dir(path).unwrap();
    }
    let refused = [
        DeviceLock::acquire(&locks, BDF).map(drop),
        OwnerLock::acquire(&state).map(drop),
    ]
    .map(|result| result.map_err(|error| (error.kind(), error.raw_os_error())));
    let still_directories = paths
        .each_ref()
        .map(|path| fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir()));
    drop(fixture);
    assert_eq!(
        (refused, still_directories),
        (
            [Err((io::ErrorKind::PermissionDenied, None)); 2],
            [true, true]
        )
    );
}

/// A regular lock file whose mode withholds reading, here `0o200`, is taken at either lock path: each lock
/// opens its file for writing alone. A second acquisition is refused with `WouldBlock` while the first is
/// held, which shows that the first took the file's lock. Where the caller's capabilities override a file's
/// mode, as root's do, an open that also asked to read passes as well, and the case does not tell the two.
#[test]
fn a_lock_file_whose_mode_withholds_reading_is_taken_at_either_lock_path() {
    let fixture = Fixture::new(4096);
    let locks = device_locks(&fixture);
    let state = state_dir(&fixture);
    for path in [locks.join(format!("{BDF}.lock")), state.join("bind.lock")] {
        fs::write(&path, "").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o200)).unwrap();
    }
    let device = DeviceLock::acquire(&locks, BDF).map_err(|error| error.kind());
    let owner = OwnerLock::acquire(&state).map_err(|error| error.kind());
    let second = [
        DeviceLock::acquire(&locks, BDF).map(drop),
        OwnerLock::acquire(&state).map(drop),
    ]
    .map(|result| result.map_err(|error| error.kind()));
    let first = [device.map(drop), owner.map(drop)];
    drop(fixture);
    assert_eq!(
        (first, second),
        ([Ok(()); 2], [Err(io::ErrorKind::WouldBlock); 2]),
        "([the device lock, the owner lock] taken, a second acquisition of each while the first is held)"
    );
}

/// The device lock pins a lock entry that stands by the bind module's own bounded open. Beside the opens of
/// the overflow user ID's read, which the case counts by a read of its own, an acquisition of a standing lock
/// file makes two of those opens on the calling thread, worked by hand from the two lookups of the entry: its
/// pin, and the open of the regular file through the pin. A pin made through the standard library's open
/// leaves one. No FIFO at the name shows that wrong form on a GNU target, where such a pin keeps `O_PATH`
/// either way: the standard library clears from its custom flags what the C library's access mask holds, and
/// under a mask that holds `O_PATH` the pin would be an open for reading.
#[test]
fn the_device_lock_pins_a_standing_lock_file_by_the_module_s_bounded_open() {
    let fixture = Fixture::new(4096);
    let locks = device_locks(&fixture);
    fs::write(locks.join(format!("{BDF}.lock")), "").unwrap();
    CALLS.set(0);
    let overflow = overflow_uid().map(drop).map_err(|error| error.kind());
    let read = CALLS.replace(0);
    let taken = DeviceLock::acquire(&locks, BDF)
        .map(drop)
        .map_err(|error| error.kind());
    let acquired = CALLS.replace(0);
    drop(fixture);
    assert_eq!(
        (overflow, taken, acquired.checked_sub(read)),
        (Ok(()), Ok(()), Some(2)),
        "(the overflow user ID's read, the device lock taken, the acquisition's opens beyond that read)"
    );
}

/// A FIFO at either lock path is refused by its type with no open for data: a reader the case holds on each
/// FIFO, opened without waiting, sees no writer come. The kernel reports a hang-up to such a reader's poll
/// only once a writer has opened the FIFO and left: the reader's open keeps the count of the writers' opens
/// it found, and the poll reports a hang-up where no writer stands and that count has moved (`fifo_open` and
/// `pipe_poll` of the kernel's `fs/pipe.c`). A pin of the entry opens nothing: an `O_PATH` open returns
/// ahead of the file's own open (`do_dentry_open` of `fs/open.c`). The FIFOs hold no byte, so each reader is
/// ready at a hang-up alone. The control: a writer the case opens and drops on each FIFO then reads as a
/// hang-up on the same descriptors. The hang-up shows an open for writing alone, so an inotify watch of each
/// FIFO stands while the acquisitions run and reads no open: the kernel queues the watch's event at an open
/// for reading or for writing and at no pin.
#[test]
fn a_fifo_at_a_lock_path_is_refused_with_no_open_for_data() {
    let fixture = Fixture::new(4096);
    let locks = device_locks(&fixture);
    let state = state_dir(&fixture);
    let fifos = [locks.join(format!("{BDF}.lock")), state.join("bind.lock")];
    for fifo in &fifos {
        make_fifo(fifo);
    }
    let readers = fifos.each_ref().map(|fifo| release(fifo));
    let hung_up = || {
        readers.each_ref().map(|reader| {
            let reader = reader.as_ref()?;
            readable_within(reader.as_raw_fd(), Duration::ZERO).ok()
        })
    };
    let before = hung_up();
    let (mut refused, mut owner_opened) = (None, false);
    let device_opened = data_opened(&fifos[0], || {
        owner_opened = data_opened(&fifos[1], || {
            let acquired = [
                DeviceLock::acquire(&locks, BDF).map(drop),
                OwnerLock::acquire(&state).map(drop),
            ];
            refused = Some(acquired.map(|result| result.map_err(|error| error.kind())));
        });
    });
    let behind = hung_up();
    let writers_came = fifos.each_ref().map(|fifo| {
        let writer = fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(fifo);
        writer.is_ok()
    });
    let control = hung_up();
    drop(fixture);
    assert_eq!(
        (before, writers_came, control),
        ([Some(false); 2], [true; 2], [Some(true); 2]),
        "premise: ([the device lock's FIFO, the owner lock's] hung up ahead of the acquisitions, a writer \
         of the case opened each, each hung up behind that writer)"
    );
    assert_eq!(
        (refused, [device_opened, owner_opened], behind),
        (
            Some([Err(io::ErrorKind::PermissionDenied); 2]),
            [false; 2],
            [Some(false); 2]
        ),
        "([the device lock, the owner lock] refused, a watch read an open of each FIFO, \
         a writer came to and left each FIFO)"
    );
}

/// An entry that takes a lock's name between the acquisition's pin, which found none, and its create is pinned
/// in its turn and judged as an entry that stood at the first pin. The case makes a FIFO beside each lock's
/// name, holds a reader on it and, ahead of the lock's create, renames it onto the lock's name. The create
/// fails where the FIFO stands, the acquisition is refused with `PermissionDenied`, the reader sees no writer
/// come and a watch of the FIFO reads no open, as in `a_fifo_at_a_lock_path_is_refused_with_no_open_for_data`,
/// with the same control. In a second pass the case writes a regular file there ahead of the create, and the
/// acquisition takes that file: it holds the bytes the case wrote.
#[test]
fn an_entry_made_between_the_pin_and_the_create_is_judged_as_one_that_stood() {
    let fixture = Fixture::new(4096);
    let locks = device_locks(&fixture);
    let state = state_dir(&fixture);
    let device = ("deviceLockMade", locks.join(format!("{BDF}.lock")));
    let owner = ("ownerLockMade", state.join("bind.lock"));
    let observed = [device, owner].map(|(step, entry)| {
        let acquire = || match step {
            "deviceLockMade" => DeviceLock::acquire(&locks, BDF).map(drop),
            _ => OwnerLock::acquire(&state).map(drop),
        };
        let aside = entry.with_extension("aside");
        make_fifo(&aside);
        let reader = release(&aside);
        let hung_up = || {
            let reader = reader.as_ref()?;
            readable_within(reader.as_raw_fd(), Duration::ZERO).ok()
        };
        let (from, to) = (aside.clone(), entry.clone());
        let ahead = ahead_of(step, move || fs::rename(&from, &to).unwrap());
        let mut refused = None;
        let opened = data_opened(&aside, || {
            refused = Some(acquire().map_err(|error| error.kind()));
        });
        drop(ahead);
        let behind = hung_up();
        let writer = fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&entry);
        let writer_came = writer.map(drop).is_ok();
        let control = hung_up();
        let _ = fs::remove_file(&entry);
        let at = entry.clone();
        let ahead = ahead_of(step, move || {
            fs::write(&at, "made ahead of the create").unwrap()
        });
        let taken = acquire().map_err(|error| error.kind());
        drop(ahead);
        let kept = fs::read(&entry).is_ok_and(|bytes| bytes == b"made ahead of the create");
        (refused, opened, behind, writer_came, control, taken, kept)
    });
    drop(fixture);
    let judged = (
        Some(Err(io::ErrorKind::PermissionDenied)),
        false,
        Some(false),
        true,
        Some(true),
        Ok(()),
        true,
    );
    assert_eq!(
        observed, [judged; 2],
        "for the device lock and for the owner lock: (the acquisition over a FIFO renamed onto the name \
         ahead of the create, a watch read an open of the FIFO, \
         a writer came to and left the FIFO behind it, a writer of the case opened the FIFO, the FIFO \
         hung up behind that writer, the acquisition over a regular file made ahead of the create, the \
         file holds the bytes the case wrote)"
    );
}

/// What one acquisition did where a FIFO took the lock's name between the type's read and the open.
#[derive(Debug, PartialEq, Eq)]
struct Reopened {
    /// The case's act ran at the step between the type's read on the pin and the open.
    acted: bool,
    /// The acquisition's result and, where it took the lock, whether a second open of the file moved aside
    /// read it as locked while the guard lived.
    taken: Option<Result<bool, io::ErrorKind>>,
    /// A watch of the FIFO read an open while the acquisition ran.
    fifo_opened: bool,
    /// The FIFO's reader read a hang-up behind the acquisition.
    hung_up: Option<bool>,
    /// The control: a writer of the case opened the FIFO at the lock's name, a watch read that open, and the
    /// reader then read a hang-up.
    control: (bool, bool, Option<bool>),
}

/// An acquisition opens the file whose type it read: the open of a regular lock file goes through the pin and
/// not by the lock's name again. The case makes a FIFO beside each lock's name, holds a reader on it and, at
/// the step between the type's read on the pin and the open, moves the lock file aside and renames the FIFO
/// onto the lock's name. The open reaches the file the pin holds: the reader sees no writer come and a watch
/// of the FIFO reads no open. The device lock is taken on the file moved aside. The owner lock takes that
/// file's lock and refuses with `Other` at its last lookup, which finds another entry at the name than the
/// file it locked. An open by the lock's name would open the FIFO for writing. The control: a writer the case
/// opens on the FIFO under a watch reads as an open and, once dropped, as a hang-up.
#[test]
fn a_fifo_that_takes_a_lock_name_behind_the_type_s_read_is_not_opened() {
    let fixture = Fixture::new(4096);
    let locks = device_locks(&fixture);
    let state = state_dir(&fixture);
    let entries = [locks.join(format!("{BDF}.lock")), state.join("bind.lock")];
    let observed = [false, true].map(|owner| {
        let entry = &entries[usize::from(owner)];
        let (aside, moved) = (entry.with_extension("aside"), entry.with_extension("moved"));
        fs::write(entry, "").unwrap();
        make_fifo(&aside);
        let reader = release(&aside);
        let hung_up = || {
            let reader = reader.as_ref()?;
            readable_within(reader.as_raw_fd(), Duration::ZERO).ok()
        };
        let acted = Rc::new(Cell::new(false));
        let (ran, at, fifo, kept) = (
            Rc::clone(&acted),
            entry.clone(),
            aside.clone(),
            moved.clone(),
        );
        let ahead = ahead_of("lockEntryOpened", move || {
            fs::rename(&at, &kept).unwrap();
            fs::rename(&fifo, &at).unwrap();
            ran.set(true);
        });
        let mut taken = None;
        let fifo_opened = data_opened(&aside, || {
            // Each guard lives until its closure ends, so the probe reads the lock while it is held.
            let acquired = match owner {
                false => DeviceLock::acquire(&locks, BDF).map(|_guard| locked(&moved)),
                true => OwnerLock::acquire(&state).map(|_guard| locked(&moved)),
            };
            taken = Some(acquired.map_err(|error| error.kind()));
        });
        drop(ahead);
        let hung_up_behind = hung_up();
        let mut writer_came = false;
        let writer_opened = data_opened(entry, || {
            let writer = fs::OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(entry);
            writer_came = writer.is_ok();
        });
        Reopened {
            acted: acted.get(),
            taken,
            fifo_opened,
            hung_up: hung_up_behind,
            control: (writer_came, writer_opened, hung_up()),
        }
    });
    drop(fixture);
    let expected = |taken| Reopened {
        acted: true,
        taken: Some(taken),
        fifo_opened: false,
        hung_up: Some(false),
        control: (true, true, Some(true)),
    };
    assert_eq!(
        observed.each_ref().map(|seen| seen.acted),
        [true; 2],
        "premise: for the device lock and for the owner lock, the case's act ran at the step between the \
         type's read and the open"
    );
    assert_eq!(
        observed,
        [expected(Ok(true)), expected(Err(io::ErrorKind::Other))],
        "for the device lock and for the owner lock: \
         an acquisition opened the FIFO that took the lock's name behind the type's read"
    );
}

#[test]
fn a_lock_entry_replaced_behind_its_open_refuses_the_owner_lock() {
    let fixture = Fixture::new(4096);
    let state = state_dir(&fixture);
    let entry = state.join("bind.lock");
    fs::write(&entry, "").unwrap();
    let acted = std::rc::Rc::new(std::cell::Cell::new((0_usize, false)));
    let (ran, at) = (std::rc::Rc::clone(&acted), entry.clone());
    let ahead = super::replay_control::ahead_of("ownerLockLook", move || {
        let (runs, _) = ran.get();
        let replaced = fs::remove_file(&at).is_ok() && fs::write(&at, "").is_ok();
        ran.set((runs + 1, replaced));
    });
    let refused = OwnerLock::acquire(&state)
        .map(drop)
        .map_err(|error| error.kind());
    drop(ahead);
    let replacement_free = !locked(&entry);
    let later = OwnerLock::acquire(&state)
        .map(drop)
        .map_err(|error| error.kind());
    drop(fixture);
    assert_eq!(
        (acted.get(), refused, replacement_free, later),
        ((1, true), Err(io::ErrorKind::Other), true, Ok(())),
        "((act runs, replaced), acquire, the replacement unlocked, a later acquire)"
    );
}

/// The act replaces the `bind.lock` entry while `acquire` holds the entry's lock, ahead of `acquire`'s
/// comparison of the state path. `acquire` returns `io::ErrorKind::Other` and leaves both files unlocked.
#[test]
fn a_lock_entry_replaced_while_the_state_path_is_compared_refuses_the_owner_lock() {
    let fixture = Fixture::new(4096);
    let state = state_dir(&fixture);
    let (entry, aside) = (state.join("bind.lock"), state.join("bind.lock.aside"));
    let acted = std::rc::Rc::new(std::cell::Cell::new((0_usize, false, false)));
    let (ran, at, moved) = (std::rc::Rc::clone(&acted), entry.clone(), aside.clone());
    let ahead = super::replay_control::ahead_of("ownerLockNames", move || {
        let (runs, ..) = ran.get();
        let held = locked(&at);
        let replaced = fs::rename(&at, &moved).is_ok() && fs::write(&at, "").is_ok();
        ran.set((runs + 1, held, replaced));
    });
    let refused = OwnerLock::acquire(&state)
        .map(drop)
        .map_err(|error| error.kind());
    drop(ahead);
    let still_locked = [locked(&aside), locked(&entry)];
    let later = OwnerLock::acquire(&state)
        .map(drop)
        .map_err(|error| error.kind());
    drop(fixture);
    assert_eq!(
        (acted.get(), refused, still_locked, later),
        (
            (1, true, true),
            Err(io::ErrorKind::Other),
            [false, false],
            Ok(())
        ),
        "((act runs, the entry locked at the act, replaced), acquire, [the file acquire locked, the replacement] still locked, a later acquire)"
    );
}

#[test]
fn the_owner_lock_keeps_the_path_it_was_taken_with_as_an_absolute_path_that_resolves_no_link() {
    let fixture = Fixture::new(4096);
    let state = state_dir(&fixture);
    let link = fixture.root.join("link-to-owner");
    symlink(&state, &link).unwrap();
    let lock = OwnerLock::acquire(&link).unwrap();
    let taken = (lock.named().to_owned(), lock.state_dir().to_owned());
    let relative = lock
        .reached_by(Path::new("relative/state"))
        .map(|lock| lock.named().to_owned());
    let canonical = fs::canonicalize(&state).unwrap();
    let joined = std::env::current_dir().unwrap().join("relative/state");
    drop(fixture);
    assert_eq!(taken, (link, canonical));
    assert_eq!(relative.ok(), Some(joined));
}
