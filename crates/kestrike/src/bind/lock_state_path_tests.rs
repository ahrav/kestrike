//! The directory an owner lock holds is the one its state path names at the lock's open.
//!
//! - STATE-PATH: `OwnerLock::acquire` resolves the path it is given in one open and keeps that descriptor. The
//!   lock entry and the lock's directory belong to the opened directory, whatever directory the path's canonical
//!   name leads to before or after that open. The lock's `state_dir` is the canonical path of the given path,
//!   and `acquire` returns a lock when that path and the given path each named the opened directory at its
//!   lookup.
//!
//! Each scene changes what the state path names during one `acquire`, at a named step of the call. Cleanup
//! precedes the assertions, so a failed assertion leaves no scratch directory behind.

use std::cell::{Cell, RefCell};
use std::fs;
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::fixture::{Live, not_run, run_body};
use super::held_directory::HeldDirectory;
use super::lock::{DIRECTORY_BYTE, DirectoryLockRefusal, OwnerLock, alone_on};
use super::replay_control::ahead_of;
use crate::exact_child;

const CHILD_DEADLINE: Duration = Duration::from_secs(60);

const SLEEP_SECONDS: libc::c_uint = 60;

const WITHIN: Duration = Duration::from_secs(5);

/// What a probe of a directory's `bind.lock` entry finds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Entry {
    Absent,
    /// The entry is a regular file and the probe took its lock.
    Free,
    /// Another open file holds the entry's lock.
    Locked,
}

/// Probes `dir`'s `bind.lock`. The probe opens the entry for reading, so it creates none, and holds the lock it
/// takes only until it returns. The open reads the entry itself where it is a link and returns at once on a
/// FIFO.
///
/// # Panics
///
/// When the open fails for a reason other than an absent entry, when the entry is not a regular file, and
/// when the lock attempt fails for a reason other than a held lock.
fn probed(dir: &Path) -> Entry {
    let entry = dir.join("bind.lock");
    let opened = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&entry);
    let file = match opened {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Entry::Absent,
        Err(error) => panic!("open {}: {error}", entry.display()),
    };
    let regular = file.metadata().unwrap().is_file();
    assert!(regular, "{} is a regular file", entry.display());
    match file.try_lock() {
        Ok(()) => Entry::Free,
        Err(fs::TryLockError::WouldBlock) => Entry::Locked,
        Err(fs::TryLockError::Error(error)) => panic!("lock {}: {error}", entry.display()),
    }
}

/// Whether an open file of `dir` that the question makes is alone on the directory's byte: `Some(false)` where
/// another open file holds a lock of it. The file closes ahead of the return, and the read lock that the
/// question placed ends with it, so it refuses no later acquisition.
fn alone_on_the_byte(dir: &Path) -> Option<bool> {
    let reader = fs::File::open(dir).ok()?;
    alone_on(&reader, DIRECTORY_BYTE).ok()
}

/// One `acquire` under a scene. The first directory is the one the scene made at `state`; the scene's act
/// moves it to `aside`.
#[derive(Debug, PartialEq, Eq)]
struct Observed {
    /// The act's run count, and whether its last run both renamed the first directory and left the stand-in.
    acted: (usize, bool),
    /// The first directory's entry as the act found it, ahead of its rename. `Locked` shows that `acquire` held
    /// the lock when the directory moved.
    at_act: Entry,
    outcome: Result<(), io::ErrorKind>,
    /// Whether the returned lock's directory has the first directory's device and inode.
    holds_first: Option<bool>,
    /// The returned lock's `state_dir`.
    label: Option<PathBuf>,
    /// The first directory's entry while the caller holds the result of `acquire`.
    first: Entry,
    /// The entry of a directory that stands at the first directory's former path, probed at the same time.
    /// `None` when that path holds a link or nothing.
    stand_in: Option<Entry>,
    /// A second `acquire` of the same path once the first result is dropped.
    later: Result<(), io::ErrorKind>,
}

/// What the act leaves at the first directory's former path.
#[derive(Clone, Copy)]
enum StandIn {
    Directory,
    /// A symbolic link to the first directory at its new path.
    LinkToFirst,
    Nothing,
}

/// A scratch directory that holds the first directory at `state`. `anchor` holds the first directory open, so
/// [`Scene::anchored`] names it wherever a rename puts it, on the thread that made the scene and with procfs
/// mounted at `/proc`. The scene is a [`Live`] member for its whole life: a child that another test started
/// while the scene had a lock file open would keep that lock past the scene's release of it.
struct Scene {
    dir: PathBuf,
    state: PathBuf,
    aside: PathBuf,
    anchor: HeldDirectory,
    _live: Live,
}

impl Scene {
    fn new(name: &str) -> Self {
        let live = Live::enter();
        let dir = crate::scratch::own_dir(
            &crate::bind::fixture::temp_base(),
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
            _live: live,
        }
    }

    fn anchored(&self) -> PathBuf {
        self.anchor.anchored().join(".")
    }

    /// During `acquire(given)`, the act moves `state` to `aside` and leaves `stand_in` at `state` before
    /// `phase`. `replaced_ahead_of` removes the scratch directory before returning.
    fn replaced_ahead_of(self, phase: &'static str, given: &Path, stand_in: StandIn) -> Observed {
        let identity = self.anchor.metadata().unwrap();
        let acted = Rc::new(Cell::new((0_usize, false, Entry::Absent)));
        let (ran, state, aside) = (Rc::clone(&acted), self.state.clone(), self.aside.clone());
        let ahead = ahead_of(phase, move || {
            let (runs, ..) = ran.get();
            let found = probed(&state);
            let moved = fs::rename(&state, &aside).is_ok();
            let left = match stand_in {
                StandIn::Directory => fs::create_dir(&state).is_ok(),
                StandIn::LinkToFirst => symlink(&aside, &state).is_ok(),
                StandIn::Nothing => true,
            };
            ran.set((runs + 1, moved && left, found));
        });
        let held = OwnerLock::acquire(given);
        drop(ahead);
        let lock = held.as_ref().ok();
        let (runs, done, at_act) = acted.get();
        let outcome = held.as_ref().map(drop).map_err(io::Error::kind);
        let holds_first = lock.map(|lock| lock.directory().is(&identity).unwrap());
        let label = lock.map(|lock| lock.state_dir().to_owned());
        let first = probed(&self.aside);
        let stands = fs::symlink_metadata(&self.state).is_ok_and(|entry| entry.is_dir());
        let stand_in = stands.then(|| probed(&self.state));
        drop(held);
        let later = super::fixture::acquired_once_free(given)
            .map(drop)
            .map_err(|error| error.kind());
        fs::remove_dir_all(&self.dir).unwrap();
        Observed {
            acted: (runs, done),
            at_act,
            outcome,
            holds_first,
            label,
            first,
            stand_in,
            later,
        }
    }
}

/// The lock `acquire` returns on the first directory, with the path the rename gave that directory as its
/// `state_dir`. `at_act` is the first directory's entry as the act found it.
fn locked_first(at_act: Entry, aside: PathBuf) -> Observed {
    Observed {
        acted: (1, true),
        at_act,
        outcome: Ok(()),
        holds_first: Some(true),
        label: Some(aside),
        first: Entry::Locked,
        stand_in: Some(Entry::Absent),
        later: Ok(()),
    }
}

/// The refusal where the given path or `state_dir` names a directory other than the opened one. `acquire`
/// returns `Other` once it held the first directory's lock, so the entry it made stays there with its lock
/// free, the stand-in directory gains no entry, and a second `acquire` succeeds.
fn refused(at_act: Entry) -> Observed {
    Observed {
        acted: (1, true),
        at_act,
        outcome: Err(io::ErrorKind::Other),
        holds_first: None,
        label: None,
        first: Entry::Free,
        stand_in: Some(Entry::Absent),
        later: Ok(()),
    }
}

/// `sigchld` returns the previous `SIGCHLD` action. `Some(action)` also installs `action`.
pub(super) fn sigchld(action: Option<&libc::sigaction>) -> io::Result<libc::sigaction> {
    let new = action.map_or(std::ptr::null(), std::ptr::from_ref);
    // SAFETY: all-zero bytes are a valid `sigaction`. `new` is null or points to an action that outlives the
    // call, and the call stores the previous action in `found`.
    unsafe {
        let mut found: libc::sigaction = std::mem::zeroed();
        if libc::sigaction(libc::SIGCHLD, new, &raw mut found) != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(found)
    }
}

/// Returns an action with `handler`, an empty mask and no flags.
pub(super) fn disposition(handler: libc::sighandler_t) -> libc::sigaction {
    // SAFETY: all-zero bytes are a valid `sigaction`.
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    action.sa_sigaction = handler;
    action
}

/// Returns `true` for an action that is neither `SIG_IGN` nor set with `SA_NOCLDWAIT`. Under such an
/// action the kernel keeps an ended child, with its process ID, until a wait reaps it.
pub(super) fn keeps_ended_children(action: &libc::sigaction) -> bool {
    action.sa_sigaction != libc::SIG_IGN && action.sa_flags & libc::SA_NOCLDWAIT == 0
}

/// A forked copy of the test process, for a case that runs alone in its process. The copy keeps every file
/// the process had open at the fork.
///
/// `forked` gives `SIGCHLD` its default action, so an ended copy keeps its process ID until the guard reaps
/// it. Dropping the guard kills and reaps the copy and restores the earlier action.
///
/// At most one `Sleeper` lives in the process at a time, and while it lives nothing else changes the action
/// of `SIGCHLD` or reaps the copy: each guard restores the action it found, and a guard that finds `SIGCHLD`
/// ignored at its end kills no copy.
pub(super) struct Sleeper {
    copy: libc::pid_t,
    earlier: libc::sigaction,
}

impl Sleeper {
    /// `forked` returns `Some` after it reads the byte the copy writes once its `prctl` call has succeeded.
    /// `forked` returns `None` if PID conversion, pipe creation, `sigchld`, `fork`, or the readiness read
    /// fails.
    pub(super) fn forked() -> Option<Self> {
        Self::forked_behind(|| ())
    }

    /// [`forked`](Self::forked) with a copy that runs `act` ahead of the byte it writes. The case runs alone in
    /// its process, whose other thread waits for the case and holds no lock that `act` takes.
    pub(super) fn forked_behind(act: impl FnOnce()) -> Option<Self> {
        crate::exact_child::child_only();
        let parent = libc::pid_t::try_from(std::process::id()).ok()?;
        let (mut ready, set) = io::pipe().ok()?;
        let earlier = sigchld(Some(&disposition(libc::SIG_DFL))).ok()?;
        // SAFETY: but for `act`, the child stays on the syscall path through `_exit`, so it cannot acquire a
        // test-harness lock held across `fork`.
        let copy = unsafe { libc::fork() };
        if copy == 0 {
            // SAFETY: `prctl` reads its signal argument as an `unsigned long`, which the cast supplies.
            // `write` reads one byte of an array that lives through the call, and `_exit` ends the copy
            // before the harness's exit handlers run.
            unsafe {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong) == 0 {
                    act();
                    libc::write(set.as_raw_fd(), [1_u8].as_ptr().cast(), 1);
                    if libc::getppid() == parent {
                        libc::sleep(SLEEP_SECONDS);
                    }
                }
                libc::_exit(0);
            }
        }
        if copy < 0 {
            let _ = sigchld(Some(&earlier));
            return None;
        }
        let sleeper = Self { copy, earlier };
        drop(set);
        ready.read_exact(&mut [0]).is_ok().then_some(sleeper)
    }

    /// Returns `true` when a descriptor of the copy has the device and inode of `file`.
    pub(super) fn holds(&self, file: &Path) -> bool {
        let Ok(wanted) = fs::metadata(file) else {
            return false;
        };
        let Ok(open) = fs::read_dir(format!("/proc/{}/fd", self.copy)) else {
            return false;
        };
        open.flatten().any(|entry| {
            fs::metadata(entry.path())
                .is_ok_and(|found| (found.dev(), found.ino()) == (wanted.dev(), wanted.ino()))
        })
    }

    /// `within` sets the polling deadline. `ended` returns `true` once `/proc/<pid>/stat` shows the copy in
    /// state `Z`, ended and unreaped, whatever the clock read. It returns `false` once a read gives no state,
    /// as when that file is gone, or once a read behind a clock reading at or past the deadline shows another
    /// state.
    fn ended(&self, within: Duration) -> bool {
        let until = Instant::now() + within;
        loop {
            // The clock reading precedes the read of the state, so a copy that ended ahead of `until` is found
            // before a late reading can end the wait.
            let late = Instant::now() >= until;
            let stat = fs::read_to_string(format!("/proc/{}/stat", self.copy)).unwrap_or_default();
            // The state is the first field behind the command name, which ends at the last `)`.
            let state =
                (stat.rsplit_once(')')).and_then(|(_, rest)| rest.trim_start().chars().next());
            match state {
                Some('Z') => return true,
                Some(_) if !late => std::thread::sleep(Duration::from_millis(10)),
                _ => return false,
            }
        }
    }

    /// Kills and reaps the copy and restores the earlier action of `SIGCHLD`. Returns `true` when each call
    /// succeeds and `waitpid` reports that `SIGKILL` ended the copy.
    pub(super) fn killed(self) -> bool {
        let ended = self.end();
        std::mem::forget(self);
        ended
    }

    fn end(&self) -> bool {
        if !sigchld(None).is_ok_and(|action| keeps_ended_children(&action)) {
            return false;
        }
        let (copy, mut status) = (self.copy, 0);
        // SAFETY: under the action read above, the copy keeps its process ID until the `waitpid` here, the
        // one wait that reaps it. `status` is a writable `c_int`.
        let reaped = unsafe {
            libc::kill(copy, libc::SIGKILL) == 0 && libc::waitpid(copy, &mut status, 0) == copy
        };
        let restored = sigchld(Some(&self.earlier)).is_ok();
        reaped && restored && libc::WIFSIGNALED(status) && libc::WTERMSIG(status) == libc::SIGKILL
    }
}

impl Drop for Sleeper {
    fn drop(&mut self) {
        self.end();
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
    assert_eq!(observed, locked_first(Entry::Absent, aside));
}

/// If the given path names the stand-in at open time, `acquire` locks the stand-in and returns its path in
/// `state_dir`. The first directory gains no entry.
#[test]
fn a_path_re_pointed_ahead_of_the_open_locks_the_directory_it_names_at_the_open() {
    let scene = Scene::new("named-at-open");
    let state = scene.state.clone();
    let observed = scene.replaced_ahead_of("ownerLockOpen", &state, StandIn::Directory);
    assert_eq!(
        observed,
        Observed {
            acted: (1, true),
            at_act: Entry::Absent,
            outcome: Ok(()),
            holds_first: Some(false),
            label: Some(state),
            first: Entry::Absent,
            stand_in: Some(Entry::Locked),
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
    assert_eq!(observed, locked_first(Entry::Absent, aside));
}

/// Once `acquire` holds the first directory's lock, the given path names the stand-in.
#[test]
fn a_path_re_pointed_while_the_lock_is_taken_refuses_the_lock() {
    let scene = Scene::new("re-pointed");
    let state = scene.state.clone();
    let observed = scene.replaced_ahead_of("ownerLockFile", &state, StandIn::Directory);
    assert_eq!(observed, refused(Entry::Absent));
}

/// The rename runs while `acquire` holds the entry's lock and ahead of its resolution of `state_dir`, which
/// the act's probe shows as `Locked`. A `state_dir` resolved ahead of the lock would name the stand-in.
#[test]
fn a_held_directory_renamed_behind_its_lock_is_labelled_with_its_new_path() {
    let scene = Scene::new("renamed-locked");
    let (given, aside) = (scene.anchored(), scene.aside.clone());
    let observed = scene.replaced_ahead_of("ownerLockHeld", &given, StandIn::Directory);
    assert_eq!(observed, locked_first(Entry::Locked, aside));
}

/// The same rename under a plain path: the path names the stand-in when `acquire` resolves it, and the entry
/// `acquire` locked stays in the first directory with its lock free.
#[test]
fn a_path_re_pointed_behind_the_lock_refuses_the_lock_and_frees_its_entry() {
    let scene = Scene::new("re-pointed-locked");
    let state = scene.state.clone();
    let observed = scene.replaced_ahead_of("ownerLockHeld", &state, StandIn::Directory);
    assert_eq!(observed, refused(Entry::Locked));
}

/// The rename follows the resolution of `state_dir`, so that path names the stand-in when `acquire` compares
/// it with the held directory. The given path still names the first directory.
#[test]
fn a_state_dir_that_names_a_stand_in_refuses_the_lock() {
    let scene = Scene::new("label-stand-in");
    let given = scene.anchored();
    let observed = scene.replaced_ahead_of("ownerLockNames", &given, StandIn::Directory);
    assert_eq!(observed, refused(Entry::Locked));
}

/// `acquire` compares the final `state_dir` entry itself with the held directory. If that entry is a link to
/// the held directory, `acquire` returns an error.
#[test]
fn a_state_dir_that_names_a_link_to_the_held_directory_refuses_the_lock() {
    let scene = Scene::new("label-link");
    let given = scene.anchored();
    let observed = scene.replaced_ahead_of("ownerLockNames", &given, StandIn::LinkToFirst);
    let expected = Observed {
        stand_in: None,
        ..refused(Entry::Locked)
    };
    assert_eq!(observed, expected);
}

/// A plain path re-pointed behind the resolution of `state_dir`: `state_dir` and the given path then name
/// one directory, the stand-in, and the lock holds another. A comparison of the two names with each other
/// would return the lock.
#[test]
fn a_path_and_a_state_dir_that_both_name_a_stand_in_refuse_the_lock() {
    let scene = Scene::new("both-stand-in");
    let state = scene.state.clone();
    let observed = scene.replaced_ahead_of("ownerLockNames", &state, StandIn::Directory);
    assert_eq!(observed, refused(Entry::Locked));
}

/// A plain path whose directory is renamed away behind the lock names no entry when `acquire` resolves it:
/// `acquire` returns that resolution's `NotFound`, and a second `acquire` of the path fails at its open.
#[test]
fn a_path_that_names_no_entry_behind_the_lock_fails_with_not_found() {
    let scene = Scene::new("path-absent");
    let state = scene.state.clone();
    let observed = scene.replaced_ahead_of("ownerLockHeld", &state, StandIn::Nothing);
    let expected = Observed {
        outcome: Err(io::ErrorKind::NotFound),
        stand_in: None,
        later: Err(io::ErrorKind::NotFound),
        ..refused(Entry::Locked)
    };
    assert_eq!(observed, expected);
}

/// A `state_dir` whose directory is renamed away behind its resolution names no entry at `acquire`'s lookup
/// of it: `acquire` returns that lookup's `NotFound`. The descriptor-relative path still opens the directory,
/// so a second `acquire` succeeds.
#[test]
fn a_state_dir_that_names_no_entry_fails_with_not_found() {
    let scene = Scene::new("label-absent");
    let given = scene.anchored();
    let observed = scene.replaced_ahead_of("ownerLockNames", &given, StandIn::Nothing);
    let expected = Observed {
        outcome: Err(io::ErrorKind::NotFound),
        stand_in: None,
        ..refused(Entry::Locked)
    };
    assert_eq!(observed, expected);
}

/// The configured path is a link that is removed behind the resolution of `state_dir`. `state_dir` still
/// names the held directory, and `acquire` returns the `NotFound` of its lookup of the given path, with the
/// entry it locked left free.
#[test]
fn a_configured_link_removed_behind_the_resolution_fails_with_not_found() {
    let scene = Scene::new("link-removed");
    let configured = scene.dir.join("configured");
    symlink(&scene.state, &configured).unwrap();
    let acted = Rc::new(Cell::new((0_usize, false)));
    let (ran, link) = (Rc::clone(&acted), configured.clone());
    let ahead = ahead_of("ownerLockNames", move || {
        let (runs, _) = ran.get();
        ran.set((runs + 1, fs::remove_file(&link).is_ok()));
    });
    let outcome = OwnerLock::acquire(&configured)
        .map(drop)
        .map_err(|error| error.kind());
    drop(ahead);
    let entry = probed(&scene.state);
    let later = OwnerLock::acquire(&configured)
        .map(drop)
        .map_err(|error| error.kind());
    fs::remove_dir_all(&scene.dir).unwrap();
    let absent = Err(io::ErrorKind::NotFound);
    assert_eq!(
        (acted.get(), outcome, entry, later),
        ((1, true), absent, Entry::Free, absent),
        "((act runs, the link removed), acquire, the held directory's entry, a later acquire)"
    );
}

#[test]
fn a_configured_link_re_pointed_behind_the_resolution_refuses_the_lock() {
    let scene = Scene::new("link-re-pointed");
    let (configured, other) = (scene.dir.join("configured"), scene.dir.join("other"));
    symlink(&scene.state, &configured).unwrap();
    fs::create_dir(&other).unwrap();
    let acted = Rc::new(Cell::new((0_usize, false)));
    let (ran, link, target) = (Rc::clone(&acted), configured.clone(), other.clone());
    let ahead = ahead_of("ownerLockNames", move || {
        let (runs, _) = ran.get();
        let re_pointed = fs::remove_file(&link).is_ok() && symlink(&target, &link).is_ok();
        ran.set((runs + 1, re_pointed));
    });
    let outcome = OwnerLock::acquire(&configured)
        .map(drop)
        .map_err(|error| error.kind());
    drop(ahead);
    let entries = (probed(&scene.state), probed(&other));
    fs::remove_dir_all(&scene.dir).unwrap();
    assert_eq!(
        (acted.get(), outcome, entries),
        (
            (1, true),
            Err(io::ErrorKind::Other),
            (Entry::Free, Entry::Absent)
        ),
        "((act runs, the link re-pointed), acquire, (the held directory's entry, the other directory's entry))"
    );
}

/// `acquire` unlocks the lock file on an error exit that follows the lock. The test forks a copy of the
/// process while `acquire` holds the lock and removes the configured link. `acquire` returns `NotFound`,
/// and a probe takes the file's lock while the copy keeps the file open.
#[test]
fn a_refused_acquire_unlocks_the_lock_file_a_forked_copy_holds_open() {
    exact_child::run(
        "bind::lock_state_path_tests::a_refused_acquire_unlocks_the_lock_file_a_forked_copy_holds_open",
        CHILD_DEADLINE,
        || {
            let scene = Scene::new("forked");
            let configured = scene.dir.join("configured");
            symlink(&scene.state, &configured).unwrap();
            let acted = Rc::new(RefCell::new((None, false)));
            let (ran, link) = (Rc::clone(&acted), configured.clone());
            let ahead = ahead_of("ownerLockHeld", move || {
                let copy = Sleeper::forked();
                *ran.borrow_mut() = (copy, fs::remove_file(&link).is_ok());
            });
            let outcome = OwnerLock::acquire(&configured)
                .map(drop)
                .map_err(|error| error.kind());
            drop(ahead);
            let (copy, removed) = acted.take();
            let entry = probed(&scene.state);
            let lock_file = scene.state.join("bind.lock");
            let holds = copy.as_ref().is_some_and(|copy| copy.holds(&lock_file));
            let killed = copy.is_some_and(Sleeper::killed);
            fs::remove_dir_all(&scene.dir).unwrap();
            assert_eq!(
                (removed, outcome, entry, holds, killed),
                (true, Err(io::ErrorKind::NotFound), Entry::Free, true, true),
                "(the link removed, acquire, the entry, the copy has the lock file open after the entry's probe, \
                 the kill ended the copy)"
            );
        },
    );
}

#[test]
fn a_refused_directory_lock_unlocks_the_lock_file_a_forked_copy_holds_open() {
    exact_child::run(
        "bind::lock_state_path_tests::a_refused_directory_lock_unlocks_the_lock_file_a_forked_copy_holds_open",
        CHILD_DEADLINE,
        || {
            let scene = Scene::new("forked-directory");
            let acted = Rc::new(RefCell::new((None, None)));
            let (ran, state) = (Rc::clone(&acted), scene.state.clone());
            let ahead = ahead_of("ownerLockDirectory", move || {
                let copy = Sleeper::forked();
                let reader = fs::File::open(&state).ok();
                let reader = reader
                    .filter(|reader| alone_on(reader, DIRECTORY_BYTE).is_ok_and(|alone| alone));
                *ran.borrow_mut() = (copy, reader);
            });
            let outcome = OwnerLock::acquire(&scene.state)
                .map(drop)
                .map_err(|error| error.kind());
            drop(ahead);
            let (copy, reader) = acted.take();
            let entry = probed(&scene.state);
            let lock_file = scene.state.join("bind.lock");
            let holds = copy.as_ref().is_some_and(|copy| copy.holds(&lock_file));
            let killed = copy.is_some_and(Sleeper::killed);
            fs::remove_dir_all(&scene.dir).unwrap();
            assert_eq!(
                (reader.is_some(), outcome, entry, holds, killed),
                (
                    true,
                    Err(io::ErrorKind::WouldBlock),
                    Entry::Free,
                    true,
                    true
                ),
                "(another descriptor took the directory's byte alone, acquire, the entry, the copy has the lock \
                 file open after the entry's probe, the kill ended the copy)"
            );
        },
    );
}

/// LOCK-END: the lock file's lock stays while the owner lock or one of its shares lives, whichever of them drops
/// first: behind a share's drop beside the owner lock, behind the owner lock's drop beside two shares and behind
/// a share's drop beside the last one. Behind the last share's drop a forked copy of the process, which holds
/// the lock file open, keeps no lock of the file and none of the directory: one acquisition takes the directory
/// beside the copy. Rejects a share or an owner lock that unlocks at its own drop beside another, an owner lock
/// whose lock of the file ends at the last close of that open file, and one whose lock of the directory does.
#[test]
fn a_forked_copy_keeps_no_lock_of_the_lock_file_or_of_the_directory_behind_its_parent_s_last_drop()
{
    exact_child::run(
        "bind::lock_state_path_tests::a_forked_copy_keeps_no_lock_of_the_lock_file_or_of_the_directory_behind_its_parent_s_last_drop",
        CHILD_DEADLINE,
        || {
            let scene = Scene::new("forked-share");
            let lock = OwnerLock::acquire(&scene.state).unwrap();
            let shares = [(); 3].map(|()| lock.share());
            let copy = Sleeper::forked();
            let [first, second, last] = shares;
            drop(first);
            let beside_the_owner = probed(&scene.state);
            drop(lock);
            let beside_two_shares = probed(&scene.state);
            drop(second);
            let beside_the_last_share = probed(&scene.state);
            drop(last);
            let file = probed(&scene.state);
            let lock_file = scene.state.join("bind.lock");
            let holds = copy.as_ref().is_some_and(|copy| copy.holds(&lock_file));
            let beside = OwnerLock::acquire(&scene.state)
                .map(drop)
                .map_err(|error| error.kind());
            let killed = copy.is_some_and(Sleeper::killed);
            fs::remove_dir_all(&scene.dir).unwrap();
            let shared = [beside_the_owner, beside_two_shares, beside_the_last_share];
            assert_eq!(
                (shared, file, holds, beside, killed),
                ([Entry::Locked; 3], Entry::Free, true, Ok(()), true),
                "(the lock file behind a share's drop beside the owner lock, behind the owner lock's drop and \
                 behind a second share's drop beside the last; the lock file behind the last share's drop, the \
                 copy has the lock file open, one acquire beside the copy, the kill ended the copy)"
            );
        },
    );
}

/// LOCK-END: a forked copy of the process that drops its own image of the guard closes its descriptors and
/// unlocks nothing, so both locks stay with the parent, whose guard lives: a probe finds the lock file's lock
/// held, an open file of its own is not alone on the directory's byte, a second acquisition is refused at the
/// lock file, and one behind a lock file moved aside, which makes and locks its own, is refused at the byte.
/// Both are free behind the parent's drop. Rejects a hold of the lock file, and one of the directory's byte,
/// that unlocks at its drop in whatever process runs it.
#[test]
fn a_forked_copy_that_drops_its_image_of_the_guard_leaves_both_locks_to_its_parent() {
    exact_child::run(
        "bind::lock_state_path_tests::a_forked_copy_that_drops_its_image_of_the_guard_leaves_both_locks_to_its_parent",
        CHILD_DEADLINE,
        || {
            let scene = Scene::new("forked-drop");
            let lock = OwnerLock::acquire(&scene.state).unwrap();
            // SAFETY: the read runs in the copy alone, on the copy's image of `lock`, which the copy uses in no
            // other way: it drops the value read and ends through `_exit`.
            let copy = Sleeper::forked_behind(|| drop(unsafe { std::ptr::read(&raw const lock) }));
            let file = probed(&scene.state);
            let byte = alone_on_the_byte(&scene.state);
            let beside = OwnerLock::acquire(&scene.state)
                .map(drop)
                .map_err(|error| error.kind());
            let lock_file = scene.state.join("bind.lock");
            let aside = fs::rename(&lock_file, scene.state.join("bind.lock.aside")).is_ok();
            let at_the_byte = OwnerLock::acquire(&scene.state)
                .map(drop)
                .map_err(|error| DirectoryLockRefusal::of(&error).is_some());
            let killed = copy.is_some_and(Sleeper::killed);
            drop(lock);
            let behind = OwnerLock::acquire(&scene.state)
                .map(drop)
                .map_err(|error| error.kind());
            fs::remove_dir_all(&scene.dir).unwrap();
            assert_eq!(
                (file, byte, beside, aside, at_the_byte, killed, behind),
                (
                    Entry::Locked,
                    Some(false),
                    Err(io::ErrorKind::WouldBlock),
                    true,
                    Err(true),
                    true,
                    Ok(())
                ),
                "(the lock file behind the copy's drop, an open file of the probe's is alone on the directory's \
                 byte, an acquire beside the parent's guard, the lock file moved aside, an acquire behind that is \
                 refused at the directory's byte, the kill ended the copy, an acquire behind the parent's drop)"
            );
        },
    );
}

/// LOCK-END: a copy of the process that is forked inside an acquisition, behind the lock file's lock, goes on
/// with the acquisition on the open file it shares with its parent, ends it with a guard and drops that guard.
/// The guard's holds name the process that asked, which was read ahead of the fork, so the drop unlocks
/// nothing: the parent ends its own acquisition with a guard under which a probe finds the lock file's lock
/// held and a second acquisition is refused. Rejects an acquisition that reads its process behind the lock
/// file's lock.
#[test]
fn a_copy_forked_inside_an_acquisition_leaves_the_lock_to_its_parent_behind_the_drop_of_its_own_guard()
 {
    exact_child::run(
        "bind::lock_state_path_tests::a_copy_forked_inside_an_acquisition_leaves_the_lock_to_its_parent_behind_the_drop_of_its_own_guard",
        CHILD_DEADLINE,
        || {
            let scene = Scene::new("forked-inside");
            let (mut dropped, done) = io::pipe().unwrap();
            let earlier = sigchld(Some(&disposition(libc::SIG_DFL))).unwrap();
            let done = Rc::new(RefCell::new(Some(done)));
            let forked = Rc::new(Cell::new((-1, None)));
            let (at, ends) = (Rc::clone(&forked), Rc::clone(&done));
            let ahead = ahead_of("ownerLockDirectory", move || {
                // SAFETY: the copy has this one thread, on which it goes on with the acquisition, and it ends
                // through `_exit`, so it never returns into this process's test harness.
                let copy = unsafe { libc::fork() };
                if copy == 0 {
                    // SAFETY: `prctl` reads its signal argument as an `unsigned long`, which the cast supplies.
                    unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong) };
                    at.set((copy, None));
                    return;
                }
                // The parent keeps no writing end, so its read ends where the copy ends with no byte written.
                drop(ends.borrow_mut().take());
                let mut guard = [0];
                let answered = dropped.read_exact(&mut guard).is_ok().then_some(guard[0]);
                at.set((copy, answered));
            });
            let taken = OwnerLock::acquire(&scene.state);
            drop(ahead);
            let (copy, answered) = forked.get();
            if copy == 0 {
                let guard = [u8::from(taken.is_ok())];
                drop(taken);
                let done = done.borrow_mut().take();
                // SAFETY: `write` reads one byte of an array that lives through the call, and `_exit` ends the
                // copy before the harness's exit handlers run.
                unsafe {
                    if let Some(done) = done {
                        libc::write(done.as_raw_fd(), guard.as_ptr().cast(), 1);
                    }
                    libc::_exit(0);
                }
            }
            let file = probed(&scene.state);
            let beside = OwnerLock::acquire(&scene.state)
                .map(drop)
                .map_err(|error| error.kind());
            let mut status = 0;
            // SAFETY: `status` is a valid, writable `c_int`, and `copy` is this process's child where it is
            // above 0.
            let reaped = copy > 0 && unsafe { libc::waitpid(copy, &mut status, 0) } == copy;
            let ended = reaped && libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0;
            let restored = sigchld(Some(&earlier)).is_ok();
            let parent = taken.map(drop).map_err(|error| error.kind());
            let behind = OwnerLock::acquire(&scene.state)
                .map(drop)
                .map_err(|error| error.kind());
            fs::remove_dir_all(&scene.dir).unwrap();
            assert_eq!(
                (answered, parent, file, beside, ended, restored, behind),
                (
                    Some(1),
                    Ok(()),
                    Entry::Locked,
                    Err(io::ErrorKind::WouldBlock),
                    true,
                    true,
                    Ok(())
                ),
                "(the copy ended its acquisition with a guard and dropped it, the parent's acquire, the lock file \
                 under the parent's guard, an acquire beside that guard, the copy ended by its exit, SIGCHLD \
                 restored, an acquire behind the parent's drop)"
            );
        },
    );
}

/// The exit code of a forked copy that the host refuses a user namespace or a PID namespace.
const NO_NAMESPACE: i32 = 3;
/// The exit code of a taker that is not the first process of its PID namespace.
const NOT_FIRST: i32 = 4;
/// The exit code of a taker whose acquisition is refused.
const NO_LOCK: i32 = 5;
/// The exit code of a taker whose copy reported no drop.
const NO_COPY: i32 = 6;
/// The exit code of a taker whose copy read another process ID than the taker's.
const OTHER_ID: i32 = 7;
/// The exit code of a taker that found one of its two locks free under its guard.
const UNLOCKED: i32 = 8;
/// The exit code of a taker that found one of its two locks held behind its drop.
const KEPT: i32 = 9;

/// The exit code of the forked copy: enters a user namespace and a PID namespace of its own and runs `body` in
/// a child, the PID namespace's first process, whose exit code it returns.
fn as_first_of_a_pid_namespace(body: impl FnOnce() -> i32) -> i32 {
    crate::exact_child::child_only();
    // SAFETY: both calls read this process's credentials.
    let (user, group) = unsafe { (libc::geteuid(), libc::getegid()) };
    // SAFETY: `unshare` takes no memory arguments, and this forked copy has one thread.
    if unsafe { libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWPID) } != 0 {
        return NO_NAMESPACE;
    }
    // The copy's user and group keep their numbers in the namespace, so the scene's directory keeps the owner
    // that an acquisition reads.
    let mapped = fs::write("/proc/self/setgroups", "deny").is_ok()
        && fs::write("/proc/self/uid_map", format!("{user} {user} 1")).is_ok()
        && fs::write("/proc/self/gid_map", format!("{group} {group} 1")).is_ok();
    if !mapped {
        return NO_NAMESPACE;
    }
    // SAFETY: the child runs only `body` and leaves through `_exit`.
    let first = unsafe { libc::fork() };
    if first == 0 {
        let code = std::panic::catch_unwind(std::panic::AssertUnwindSafe(body));
        // SAFETY: `_exit` ends the child without running exit handlers.
        unsafe { libc::_exit(code.unwrap_or(101)) };
    }
    let mut status = 0;
    // SAFETY: `status` is a valid, writable `c_int`.
    if first < 0 || unsafe { libc::waitpid(first, &mut status, 0) } != first {
        return NO_NAMESPACE;
    }
    if libc::WIFEXITED(status) {
        libc::WEXITSTATUS(status)
    } else {
        102
    }
}

/// The exit code of a taker of `state`'s lock that is the first process of its PID namespace. It forks a copy
/// as the first process of a nested PID namespace, which drops its image of the guard and writes the process
/// ID it reads. The taker then reads its two locks under its guard and behind its drop.
fn taken_beside_a_copy_in_a_nested_pid_namespace(state: &Path) -> i32 {
    crate::exact_child::child_only();
    if std::process::id() != 1 {
        return NOT_FIRST;
    }
    let Ok(lock) = OwnerLock::acquire(state) else {
        return NO_LOCK;
    };
    let Ok((mut dropped, done)) = io::pipe() else {
        return NO_COPY;
    };
    // SAFETY: `unshare` takes no memory arguments, and this process has one thread. The process's next child
    // is the first process of the nested namespace.
    if unsafe { libc::unshare(libc::CLONE_NEWPID) } != 0 {
        return NO_NAMESPACE;
    }
    // SAFETY: the copy stays on the syscall path through `_exit`, but for the drop below.
    let copy = unsafe { libc::fork() };
    if copy == 0 {
        // SAFETY: the copy reads its image of `lock`, which it uses in no other way, and drops the value read.
        // `write` reads the four bytes of an array that lives through the call, and `_exit` ends the copy
        // without running exit handlers.
        unsafe {
            drop(std::ptr::read(&raw const lock));
            let id = std::process::id().to_ne_bytes();
            libc::write(done.as_raw_fd(), id.as_ptr().cast(), id.len());
            libc::_exit(0);
        }
    }
    drop(done);
    let mut id = [0; 4];
    if copy < 0 || dropped.read_exact(&mut id).is_err() {
        return NO_COPY;
    }
    if u32::from_ne_bytes(id) != std::process::id() {
        return OTHER_ID;
    }
    let held = probed(state) == Entry::Locked && alone_on_the_byte(state) == Some(false);
    let mut status = 0;
    // SAFETY: `status` is a valid, writable `c_int`, and `copy` is this process's child.
    let _ = unsafe { libc::waitpid(copy, &mut status, 0) };
    drop(lock);
    let freed = probed(state) == Entry::Free && alone_on_the_byte(state) == Some(true);
    match (held, freed) {
        (false, _) => UNLOCKED,
        (true, false) => KEPT,
        (true, true) => 0,
    }
}

/// LOCK-END: a process ID tells two processes apart within one PID namespace alone. The taker is the first
/// process of a PID namespace and its forked copy the first process of one nested in it, so both read process
/// ID 1. The copy drops its image of the guard, and the taker then finds the lock file's lock and the
/// directory's byte held under its guard and free behind its own drop. Rejects a hold that knows its taker by
/// the process ID alone. Not run on a host that refuses the namespaces.
#[test]
fn a_forked_copy_that_reads_its_parent_s_process_id_in_a_nested_namespace_leaves_both_locks_to_its_parent()
 {
    run_body(
        "bind::lock_state_path_tests::a_forked_copy_that_reads_its_parent_s_process_id_in_a_nested_namespace_leaves_both_locks_to_its_parent",
        CHILD_DEADLINE,
        || {
            crate::exact_child::child_only();
            let scene = Scene::new("forked-nested");
            let earlier = sigchld(Some(&disposition(libc::SIG_DFL))).unwrap();
            // SAFETY: the copy runs only `as_first_of_a_pid_namespace` and leaves through `_exit`, so it never
            // returns into this process's test harness.
            let outer = unsafe { libc::fork() };
            assert!(outer >= 0, "fork failed");
            if outer == 0 {
                let code = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    as_first_of_a_pid_namespace(|| {
                        taken_beside_a_copy_in_a_nested_pid_namespace(&scene.state)
                    })
                }));
                // SAFETY: `_exit` ends the copy without running the harness's exit handlers.
                unsafe { libc::_exit(code.unwrap_or(101)) };
            }
            let mut status = 0;
            // SAFETY: `status` is a valid, writable `c_int`, and `outer` is this process's child.
            let reaped = unsafe { libc::waitpid(outer, &mut status, 0) } == outer;
            let restored = sigchld(Some(&earlier)).is_ok();
            fs::remove_dir_all(&scene.dir).unwrap();
            assert!(
                reaped && restored,
                "the copy was reaped and SIGCHLD restored"
            );
            assert!(libc::WIFEXITED(status), "the copy ended by a signal");
            match libc::WEXITSTATUS(status) {
                0 => {}
                NO_NAMESPACE => not_run("this host refuses the namespaces"),
                NOT_FIRST => {
                    panic!("premise: the taker is not the first process of its PID namespace")
                }
                NO_LOCK => panic!("premise: the taker's acquisition was refused"),
                NO_COPY => panic!("premise: the copy reported no drop"),
                OTHER_ID => panic!("premise: the copy read another process ID than the taker's"),
                UNLOCKED => panic!("the copy's drop freed a lock under the taker's guard"),
                KEPT => panic!("a lock stayed held behind the taker's drop"),
                code => panic!("the copy ended with code {code}"),
            }
        },
    );
}

/// `Sleeper::forked` sets `SIGCHLD` to its default action, so the copy keeps its process ID after it ends
/// until the guard reaps it.
#[test]
fn a_sleeper_forked_under_an_ignored_sigchld_stays_unreaped_until_its_guard_reaps_it() {
    exact_child::run(
        "bind::lock_state_path_tests::a_sleeper_forked_under_an_ignored_sigchld_stays_unreaped_until_its_guard_reaps_it",
        CHILD_DEADLINE,
        || {
            let ignored = sigchld(Some(&disposition(libc::SIG_IGN))).is_ok();
            let sleeper = Sleeper::forked();
            let signalled = sleeper.as_ref().is_some_and(|sleeper| {
                // SAFETY: `forked` gave `SIGCHLD` its default action, so the copy keeps its process ID.
                unsafe { libc::kill(sleeper.copy, libc::SIGKILL) == 0 }
            });
            let unreaped = sleeper
                .as_ref()
                .is_some_and(|sleeper| sleeper.ended(WITHIN));
            let killed = sleeper.is_some_and(Sleeper::killed);
            let restored = sigchld(None).is_ok_and(|action| action.sa_sigaction == libc::SIG_IGN);
            assert_eq!(
                (ignored, signalled, unreaped, killed, restored),
                (true, true, true, true, true),
                "(SIGCHLD ignored ahead of the fork, the test's signal sent, the ended copy unreaped, the guard \
                 reaped a copy that SIGKILL ended, SIGCHLD ignored again)"
            );
        },
    );
}

/// The forking thread's exit terminates the copy even if the test process keeps running.
#[test]
fn a_sleeper_ends_when_the_thread_that_forked_it_exits() {
    exact_child::run(
        "bind::lock_state_path_tests::a_sleeper_ends_when_the_thread_that_forked_it_exits",
        CHILD_DEADLINE,
        || {
            let sleeper = std::thread::spawn(Sleeper::forked).join().unwrap();
            let ended = sleeper
                .as_ref()
                .is_some_and(|sleeper| sleeper.ended(WITHIN));
            let killed = sleeper.is_some_and(Sleeper::killed);
            assert_eq!(
                (ended, killed),
                (true, true),
                "(the copy ended once its thread had exited, SIGKILL ended it)"
            );
        },
    );
}

/// `acquire` opens the path it is given and no name derived from it. The scene removes the held directory
/// and makes a directory under the text the kernel then reports for the descriptor, `<path> (deleted)`. A
/// descriptor-relative path still opens the removed directory, where the entry's creation fails with
/// `NotFound`; an open of the path's canonical name would take the lock in the other directory.
#[test]
fn a_removed_directory_given_by_descriptor_takes_no_lock_in_the_directory_its_reported_text_names()
{
    let scene = Scene::new("deleted");
    let given = scene.anchored();
    fs::remove_dir(&scene.state).unwrap();
    let reported = fs::read_link(scene.anchor.anchored()).unwrap();
    let literal = scene.dir.join("owner (deleted)");
    fs::create_dir(&literal).unwrap();
    let outcome = OwnerLock::acquire(&given)
        .map(drop)
        .map_err(|error| error.kind());
    let entry = probed(&literal);
    fs::remove_dir_all(&scene.dir).unwrap();
    assert_eq!(
        reported, literal,
        "premise: the kernel reports the removed directory under the other directory's name"
    );
    assert_eq!(
        (outcome, entry),
        (Err(io::ErrorKind::NotFound), Entry::Absent),
        "(acquire, the entry of the directory the reported text names)"
    );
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
    fs::remove_dir_all(&scene.dir).unwrap();
    assert_eq!(
        (acted.get(), taken, canonical),
        ((true, true), Ok((true, state.clone())), Ok(state)),
        "((the directory left its name, it returned), (the lock holds the first directory, state_dir), the canonical path of the configured link)"
    );
}
