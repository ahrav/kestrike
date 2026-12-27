//! Lock paths that hold something other than a regular file.
//!
//! A symbolic link at a device lock path (`<bdf>.lock`) or at an owner lock
//! path (`bind.lock`) is refused with `ELOOP`, whether it names a missing
//! path or a regular file: the link stays, a missing target is not created
//! and an existing target is not locked. A regular file at the same paths is
//! locked in place, and a FIFO there, or at the route-step lock's path
//! (`route-step.lock`), is refused by its type, without waiting and with no
//! open for data.
//!
//! Each test reads what `acquire` did into a value, lets the fixture go, and
//! asserts afterwards.

use std::cell::Cell;
use std::fs;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::exact_child::{self, ExactChild};

use super::fixture::{BDF, Fixture, NO_WATCH, data_opened, make_fifo, release, watch_tells_a_pin};
use super::fixture_tests::readable_within;
use super::held_directory::{CALLS, HeldDirectory};
use super::lock::{DeviceLock, OwnerLock, ROUTE_STEP_LOCK, RouteStepLock, overflow_uid};
use super::replay_control::{address, ahead_of};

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

/// Runs `act` under an inotify watch of `path` and returns its result with whether the watch read an open.
fn watched<T>(path: &Path, act: impl FnOnce() -> T) -> (T, bool) {
    let mut result = None;
    let opened = data_opened(path, || result = Some(act()));
    (result.expect("the watch runs the act"), opened)
}

/// Whether a writer that opens `fifo` without waiting came, which a FIFO with a reader grants. The writer is
/// dropped at once.
fn writer_came(fifo: &Path) -> bool {
    fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(fifo)
        .is_ok()
}

/// The bound of a FIFO case's run in a child of its own. An acquisition that waited in an open of a FIFO, as
/// a pin that became an open for reading would, ends with its child at this bound and fails its case; on the
/// suite's own thread it would hold the suite.
const CHILD: Duration = Duration::from_secs(60);

/// Runs the case `id` in a one-case child of the test executable, where the case makes its fixture, and fails
/// it where that child does not pass within [`CHILD`].
fn passed_in_a_child(id: &str) {
    let outcome = ExactChild::spawn(id, &[])
        .unwrap_or_else(|error| panic!("spawn {id}: {error}"))
        .finish(Instant::now() + CHILD);
    let credited = exact_child::credited(id, &outcome);
    assert!(credited, "{id} in a fresh child: {outcome:?}");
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

/// A FIFO at the device lock's path, the owner lock's or the route-step lock's is refused without waiting as an
/// entry that is no regular file, with `PermissionDenied`, while it has no reader and once it has one, and it
/// stays a FIFO. The route-step lock waits for a holder, and makes no lock request on an entry that is no
/// regular file.
#[test]
fn a_fifo_at_a_lock_path_is_refused_with_permission_denied_with_and_without_a_reader() {
    let fixture = Fixture::new(4096);
    let locks = device_locks(&fixture);
    let state = state_dir(&fixture);
    let fifos = [
        locks.join(format!("{BDF}.lock")),
        state.join("bind.lock"),
        locks.join(ROUTE_STEP_LOCK),
    ];
    for fifo in &fifos {
        make_fifo(fifo);
    }
    let acquire = || {
        [
            DeviceLock::acquire(&locks, BDF).map(drop),
            OwnerLock::acquire(&state).map(drop),
            RouteStepLock::acquire(&locks).map(drop),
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
            [Err(io::ErrorKind::PermissionDenied); 3],
            [Err(io::ErrorKind::PermissionDenied); 3],
            [true, true, true]
        )
    );
}

/// A directory and a Unix socket at either lock path are refused as entries that are no regular file, with
/// `PermissionDenied` and no OS error behind it: the refusal is the lock's own, read on the pin, where an open
/// for writing answers `EISDIR` for the directory and `ENXIO` for the socket. Each entry stays what it was.
/// A socket's address holds a path shorter than 108 bytes, and the fixture's tree lies under the scratch base,
/// whose path alone can be longer: each socket binds by its entry's name under a descriptor of its directory.
#[test]
fn a_directory_and_a_socket_at_a_lock_path_are_refused_with_permission_denied() {
    let fixture = Fixture::new(4096);
    let locks = device_locks(&fixture);
    let state = state_dir(&fixture);
    let paths = [locks.join(format!("{BDF}.lock")), state.join("bind.lock")];
    let acquire = || {
        [
            DeviceLock::acquire(&locks, BDF).map(drop),
            OwnerLock::acquire(&state).map(drop),
        ]
        .map(|result| result.map_err(|error| (error.kind(), error.raw_os_error())))
    };
    let kinds = || paths.each_ref().map(|path| fs::symlink_metadata(path).ok());
    for path in &paths {
        fs::create_dir(path).unwrap();
    }
    let directories = acquire();
    let still_directories = kinds().map(|meta| meta.is_some_and(|meta| meta.is_dir()));
    for path in &paths {
        fs::remove_dir(path).unwrap();
        let above = fs::File::open(path.parent().unwrap()).unwrap();
        let name = Path::new(path.file_name().unwrap());
        drop(UnixListener::bind(address(&above, name)).unwrap());
    }
    let sockets = acquire();
    let still_sockets = kinds().map(|meta| meta.is_some_and(|meta| meta.file_type().is_socket()));
    drop(fixture);
    let refusal = Err((io::ErrorKind::PermissionDenied, None));
    assert_eq!(
        (directories, still_directories, sockets, still_sockets),
        ([refusal; 2], [true; 2], [refusal; 2], [true; 2]),
        "([the device lock, the owner lock] over a directory, each still a directory, over a Unix socket, \
         each still a socket)"
    );
}

/// The access modes of the calling process's open descriptors of `path`, read from procfs: for each descriptor
/// whose link names `path`, the access bits of the `flags` its `fdinfo` states. The reading holds for a caller
/// whose capabilities override a file's mode, where the mode of a lock file shows nothing of the open.
fn access_modes(path: &Path) -> Vec<libc::c_int> {
    let path = fs::canonicalize(path).unwrap();
    let mut modes = Vec::new();
    for entry in fs::read_dir("/proc/self/fd").unwrap().flatten() {
        if fs::read_link(entry.path()).is_ok_and(|named| named == path) {
            let info = Path::new("/proc/self/fdinfo").join(entry.file_name());
            let flags = fs::read_to_string(info).ok().and_then(|info| {
                let flags = info.lines().find_map(|line| line.strip_prefix("flags:"))?;
                libc::c_int::from_str_radix(flags.trim(), 8).ok()
            });
            modes.extend(flags.map(|flags| flags & libc::O_ACCMODE));
        }
    }
    modes
}

/// A regular lock file whose mode withholds reading, here `0o200`, is taken at either lock path: each lock
/// opens its file for writing alone. A second acquisition is refused with `WouldBlock` while the first is
/// held, which shows that the first took the file's lock. Where the caller's capabilities override a file's
/// mode, as root's do, an open that also asked to read passes as well, so the case reads the access mode of
/// each held lock's descriptor from procfs beside it: write alone.
#[test]
fn a_lock_file_whose_mode_withholds_reading_is_taken_at_either_lock_path() {
    let fixture = Fixture::new(4096);
    let locks = device_locks(&fixture);
    let state = state_dir(&fixture);
    let paths = [locks.join(format!("{BDF}.lock")), state.join("bind.lock")];
    for path in &paths {
        fs::write(path, "").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o200)).unwrap();
    }
    let device = DeviceLock::acquire(&locks, BDF).map_err(|error| error.kind());
    let owner = OwnerLock::acquire(&state).map_err(|error| error.kind());
    let modes = paths.each_ref().map(|path| access_modes(path));
    let second = [
        DeviceLock::acquire(&locks, BDF).map(drop),
        OwnerLock::acquire(&state).map(drop),
    ]
    .map(|result| result.map_err(|error| error.kind()));
    let first = [device.map(drop), owner.map(drop)];
    drop(fixture);
    assert_eq!(
        (first, second, modes),
        (
            [Ok(()); 2],
            [Err(io::ErrorKind::WouldBlock); 2],
            [vec![libc::O_WRONLY], vec![libc::O_WRONLY]]
        ),
        "([the device lock, the owner lock] taken, a second acquisition of each while the first is held, \
         the access modes of each held lock's descriptors)"
    );
}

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
        (Ok(()), Ok(()), Some(3)),
        "(the overflow user ID's read, the device lock taken, the acquisition's opens beyond that read). The \
         opens are those of the bind module's bounded open, three by hand: the lock directory's open, the \
         entry's pin and the open of the regular file through the pin. The counter holds that module's opens \
         alone, so a directory open or a pin made through the standard library's open leaves two. On a GNU \
         target a FIFO at the name shows neither wrong form, since such a pin keeps `O_PATH` there: the \
         standard library clears from its custom flags what the C library's access mask holds, and under a \
         mask that holds `O_PATH` the pin is an open for reading"
    );
}

/// A device lock file that an acquisition makes reads mode `0o600`, the mode the opener hands its exclusive
/// create through the bind module's bounded open, and a second acquisition finds it at that mode. A create
/// that handed the kernel another mode, or none, reads otherwise here; the standing case of the lock
/// directory holds the made file within `0o600` and so admits `0o200`. The mode a new file reads is the
/// create's less the bits of the process's umask, so under a umask of `0o022` a create handed `0o622` reads
/// `0o600` as well: the case runs its body in a child of its own, which sets its umask to zero ahead of its
/// fixture, and the body reads that umask as a premise. A default ACL on the lock directory would take the
/// umask's place, and a directory inherits one from the base it is made under: ahead of the acquisitions the
/// body asserts that the lock directory inherits none, so a base that carries one fails the case there.
#[test]
fn a_device_lock_file_reads_mode_0600_as_made() {
    const ID: &str = "bind::lock_link_tests::a_device_lock_file_reads_mode_0600_as_made";
    if !exact_child::is_child(ID) {
        return passed_in_a_child(ID);
    }
    exact_child::report(&exact_child::entered(ID));
    // SAFETY: `umask` reads no memory, and the child runs this one test, so no other test sees the changed mask.
    unsafe { libc::umask(0) };
    let status = fs::read_to_string("/proc/self/status").unwrap();
    let umask = status.lines().find_map(|line| line.strip_prefix("Umask:"));
    let fixture = Fixture::new(4096);
    let locks = device_locks(&fixture);
    let inherits = HeldDirectory::open(&locks).and_then(|held| held.inherits_acl());
    let premise = (umask.map(str::trim), inherits.map_err(|error| error.kind()));
    if premise != (Some("0000"), Ok(false)) {
        drop(fixture);
        panic!(
            "premise: (the child's umask, whether the lock directory inherits a default ACL): {premise:?}"
        );
    }
    let entry = locks.join(format!("{BDF}.lock"));
    let absent = fs::symlink_metadata(&entry).is_err();
    let read = |taken: io::Result<()>| {
        let mode = fs::metadata(&entry).map(|found| found.mode() & 0o7777);
        taken.and(mode).map_err(|error| error.kind())
    };
    let made = read(DeviceLock::acquire(&locks, BDF).map(drop));
    let found = read(DeviceLock::acquire(&locks, BDF).map(drop));
    drop(fixture);
    assert_eq!(
        (absent, made, found),
        (true, Ok(0o600), Ok(0o600)),
        "(no entry stood at the name, the lock file as made, the lock file as a second acquisition found it)"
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
/// FIFO stands while its acquisition runs and reads no open: the kernel queues the watch's event at an open
/// for reading or for writing, and at no pin since the change that stopped a watch's events for `O_PATH`
/// descriptors. The case reads that premise by a pin of its own under a watch; where the watch reads the pin,
/// it holds the poll's reading alone and fails with that premise's line. The watch's control: it reads the open of
/// each writer the case opens.
#[test]
fn a_fifo_at_a_lock_path_is_refused_with_no_open_for_data() {
    const ID: &str =
        "bind::lock_link_tests::a_fifo_at_a_lock_path_is_refused_with_no_open_for_data";
    if !exact_child::is_child(ID) {
        return passed_in_a_child(ID);
    }
    exact_child::report(&exact_child::entered(ID));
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
    let tells = fifos.each_ref().map(|fifo| watch_tells_a_pin(fifo));
    let kind = |result: io::Result<()>| result.map_err(|error| error.kind());
    let (device, device_opened) = watched(&fifos[0], || {
        kind(DeviceLock::acquire(&locks, BDF).map(drop))
    });
    let (owner, owner_opened) = watched(&fifos[1], || kind(OwnerLock::acquire(&state).map(drop)));
    let behind = hung_up();
    let writers = fifos
        .each_ref()
        .map(|fifo| watched(fifo, || writer_came(fifo)));
    let control = hung_up();
    drop(fixture);
    assert_eq!(
        (before, writers, control),
        ([Some(false); 2], [(true, true); 2], [Some(true); 2]),
        "premise: ([the device lock's FIFO, the owner lock's] hung up ahead of the acquisitions, a writer \
         of the case opened each and a watch read that open, each hung up behind that writer)"
    );
    let opened = [tells[0] && device_opened, tells[1] && owner_opened];
    assert_eq!(
        ([device, owner], opened, behind),
        (
            [Err(io::ErrorKind::PermissionDenied); 2],
            [false; 2],
            [Some(false); 2]
        ),
        "([the device lock, the owner lock] refused, a watch read an open of each FIFO, \
         a writer came to and left each FIFO)"
    );
    assert_eq!(tells, [true; 2], "{NO_WATCH}");
}

/// What one lock's acquisitions did over entries that took its name between the pin and the create.
#[derive(Debug, PartialEq, Eq)]
struct Raced {
    /// The acquisition over a FIFO renamed onto the name ahead of the create.
    fifo: Result<bool, io::ErrorKind>,
    /// A watch of the FIFO read an open while that acquisition ran.
    fifo_opened: bool,
    /// The FIFO's reader read a hang-up behind that acquisition.
    hung_up: Option<bool>,
    /// The control: a writer of the case opened the FIFO at the lock's name, a watch read that open, and the
    /// reader then read a hang-up.
    control: (bool, bool, Option<bool>),
    /// The FIFO and then the link left the lock's name ahead of the next pass.
    removed: [bool; 2],
    /// The acquisition over a link to a regular file renamed onto the name ahead of the create.
    link: Observed,
    /// A watch of the link's target read an open while that acquisition ran.
    target_opened: bool,
    /// The acquisition over a regular file made at the name ahead of the create, with whether a second open of
    /// that file read it as locked while the guard lived.
    regular: Result<bool, io::ErrorKind>,
    /// The regular file holds the bytes the case wrote, read behind a taken lock alone.
    kept: bool,
    /// For a `0o400` regular file at `entry`, `ownerLockMade` records the initial mode, the `acquire` result,
    /// and the final mode.
    unwritable: Option<Unwritable>,
}

/// What the race over a regular file of mode `0o400` read: the file's mode ahead of the acquisition, the
/// acquisition's result, and the file's mode behind it.
type Unwritable = (Option<u32>, Result<bool, io::ErrorKind>, Option<u32>);

/// An entry that takes a lock's name between the acquisition's pin, which found none, and its create is pinned
/// in its turn and judged as an entry that stood at the first pin. The case makes a FIFO beside each lock's
/// name, holds a reader on it and, ahead of the lock's create, renames it onto the lock's name. The create
/// fails where the FIFO stands, the acquisition is refused with `PermissionDenied`, the reader sees no writer
/// come and a watch of the FIFO reads no open, as in `a_fifo_at_a_lock_path_is_refused_with_no_open_for_data`,
/// with the same controls and the same premise of the watch. In a second pass the case renames a link to a
/// regular file onto the name ahead of the create: the acquisition is refused with `ELOOP`, the link stays,
/// a watch of its target reads no open while the acquisition runs, and the target is not locked behind it,
/// read by a probe of the case's own whatever the acquisition answered and ahead of the drop of any guard it
/// returned. No pin of the lock's name reaches the target's inode, so that watch rests on no premise of the
/// kernel. In a third pass the case writes a regular file there ahead of the create,
/// and the acquisition takes that file: a second open of it reads the lock while the guard lives, and it
/// holds the bytes the case wrote. The case removes each entry it placed and reads the file behind a taken
/// lock alone, so an entry that stays at the name fails the case and makes no read of it wait.
/// When a `0o400` regular file appears at `bind.lock` between the pin and the create, the owner lock sets its
/// mode to `0o600` before opening it for writing, and the acquisition holds the lock on that file. An
/// unprivileged owner cannot open a `0o400` file for writing. A caller with `CAP_DAC_OVERRIDE` opens the
/// file at either mode, so only an unprivileged run detects a write-open attempt at `0o400`.
#[test]
fn an_entry_made_between_the_pin_and_the_create_is_judged_as_one_that_stood() {
    const ID: &str = "bind::lock_link_tests::an_entry_made_between_the_pin_and_the_create_is_judged_as_one_that_stood";
    if !exact_child::is_child(ID) {
        return passed_in_a_child(ID);
    }
    exact_child::report(&exact_child::entered(ID));
    let fixture = Fixture::new(4096);
    let locks = device_locks(&fixture);
    let state = state_dir(&fixture);
    let device = ("deviceLockMade", locks.join(format!("{BDF}.lock")));
    let owner = ("ownerLockMade", state.join("bind.lock"));
    let mut tells = true;
    let observed = [device, owner].map(|(step, entry)| {
        // Each guard lives until its holder ends, so a probe reads the lock of a file while it is taken.
        let take = || -> io::Result<Box<dyn std::any::Any>> {
            match step {
                "deviceLockMade" => {
                    DeviceLock::acquire(&locks, BDF).map(|guard| Box::new(guard) as _)
                }
                _ => OwnerLock::acquire(&state).map(|guard| Box::new(guard) as _),
            }
        };
        let acquire = |held: &Path| take().map(|_guard| locked(held));
        let aside = entry.with_extension("aside");
        make_fifo(&aside);
        let reader = release(&aside);
        let hung_up = || {
            let reader = reader.as_ref()?;
            readable_within(reader.as_raw_fd(), Duration::ZERO).ok()
        };
        let told = watch_tells_a_pin(&aside);
        tells &= told;
        let (from, to) = (aside.clone(), entry.clone());
        let ahead = ahead_of(step, move || fs::rename(&from, &to).unwrap());
        let (fifo, opened) = watched(&aside, || acquire(&entry).map_err(|error| error.kind()));
        drop(ahead);
        let behind = hung_up();
        let (came, read) = watched(&entry, || writer_came(&entry));
        let control = (came, read, hung_up());
        let fifo_left = fs::remove_file(&entry).is_ok();
        let (target, link) = (entry.with_extension("target"), entry.with_extension("link"));
        fs::write(&target, "").unwrap();
        symlink(&target, &link).unwrap();
        let (from, to) = (link, entry.clone());
        let ahead = ahead_of(step, move || fs::rename(&from, &to).unwrap());
        let (through, target_opened) = watched(&target, take);
        drop(ahead);
        let target_locked = locked(&target);
        let link = Observed {
            target_locked,
            outcome: through.map(drop).map_err(|error| error.raw_os_error()),
            link_kept: fs::symlink_metadata(&entry).is_ok_and(|meta| meta.file_type().is_symlink()),
            target_exists: fs::symlink_metadata(&target).is_ok(),
        };
        let link_left = fs::remove_file(&entry).is_ok();
        let at = entry.clone();
        let ahead = ahead_of(step, move || {
            fs::write(&at, "made ahead of the create").unwrap()
        });
        let regular = acquire(&entry).map_err(|error| error.kind());
        drop(ahead);
        let kept = regular.is_ok()
            && fs::read(&entry).is_ok_and(|bytes| bytes == b"made ahead of the create");
        let unwritable = (step == "ownerLockMade").then(|| {
            let _ = fs::remove_file(&entry);
            let mode = |at: &Path| fs::metadata(at).map(|found| found.mode() & 0o7777).ok();
            let made = Rc::new(Cell::new(None));
            let (as_made, at) = (Rc::clone(&made), entry.clone());
            let ahead = ahead_of(step, move || {
                fs::write(&at, "").unwrap();
                fs::set_permissions(&at, fs::Permissions::from_mode(0o400)).unwrap();
                as_made.set(mode(&at));
            });
            let taken = acquire(&entry).map_err(|error| error.kind());
            drop(ahead);
            (made.get(), taken, mode(&entry))
        });
        Raced {
            fifo,
            fifo_opened: told && opened,
            hung_up: behind,
            control,
            removed: [fifo_left, link_left],
            link,
            target_opened,
            regular,
            kept,
            unwritable,
        }
    });
    drop(fixture);
    let judged = |unwritable| Raced {
        fifo: Err(io::ErrorKind::PermissionDenied),
        fifo_opened: false,
        hung_up: Some(false),
        control: (true, true, Some(true)),
        removed: [true; 2],
        link: refused(true),
        target_opened: false,
        regular: Ok(true),
        kept: true,
        unwritable,
    };
    let owner = judged(Some((Some(0o400), Ok(true), Some(0o600))));
    assert_eq!(
        observed,
        [judged(None), owner],
        "for the device lock and for the owner lock: an entry that took the lock's name ahead of the create \
         is judged as one that stood; where `hung_up` reads true, \
         a writer came to and left the FIFO behind it"
    );
    assert!(tells, "{NO_WATCH}");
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
/// opens on the FIFO under a watch reads as an open and, once dropped, as a hang-up. The owner lock's last
/// lookup pins the entry at its name, by then the FIFO, so the watch's reading rests on the premise the other
/// FIFO cases read by a pin of their own: where the watch reads that pin, the case holds the hang-up and the
/// locks' answers alone and fails with that premise's line.
#[test]
fn a_fifo_that_takes_a_lock_name_behind_the_type_s_read_is_not_opened() {
    let fixture = Fixture::new(4096);
    let locks = device_locks(&fixture);
    let state = state_dir(&fixture);
    let entries = [locks.join(format!("{BDF}.lock")), state.join("bind.lock")];
    let mut tells = true;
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
        let told = watch_tells_a_pin(&aside);
        tells &= told;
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
        let (came, read) = watched(entry, || writer_came(entry));
        Reopened {
            acted: acted.get(),
            taken,
            fifo_opened: told && fifo_opened,
            hung_up: hung_up_behind,
            control: (came, read, hung_up()),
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
    assert!(tells, "{NO_WATCH}");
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
