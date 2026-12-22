//! Test state directories under the build's target directory, a recursive
//! snapshot of their contents, a socket bound in one, and the fault-script
//! runners. Store tests run on the target directory's filesystem, which
//! must meet the [store's durability contract](super#durability).
//!
//! A child process holds a copy of every descriptor of the test process
//! from its fork until its exec, the store's locked directory handles
//! included, so a test that drops a store and opens it again could find a
//! sibling test's child holding its lock. A test that starts child
//! processes therefore runs alone in a fresh child of the test executable,
//! which [`processes`] starts from a thread whose descriptor table holds no
//! descriptor of another test: the fresh child copies none, and the
//! children the test starts there copy that one test's. A spawn whose exec
//! fails forks a child too, which holds the copies until it exits, so its
//! test takes [`processes`] as well.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs::{self, DirBuilder, File};
use std::marker::PhantomData;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::os::unix::net::UnixListener;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{MutexGuard, PoisonError, RwLock, RwLockReadGuard};
use std::time::{Duration, Instant};

use kept_threads::child::{self, ExactChild, Launch};

use super::Name;
use crate::step::{self, Killed, Outcome, Script, Step};

/// A directory tree by relative path: a file's bytes, or `None` for a
/// directory.
pub(crate) type Snapshot = BTreeMap<PathBuf, Option<Vec<u8>>>;

/// `text` as a name.
pub(crate) fn name(text: &str) -> Name {
    Name::new(text).expect("the test name is valid")
}

/// Whether `error` is the host fault `opened_host` returns for a status
/// query that reports `ENOENT`: kind `Other`, with that `ENOENT` as its
/// source.
pub(crate) fn vanished(error: &super::Unreadable) -> bool {
    let super::Unreadable::Io(io) = error else {
        return false;
    };
    let source = io
        .get_ref()
        .and_then(|source| source.downcast_ref::<std::io::Error>());
    io.kind() == std::io::ErrorKind::Other
        && source.and_then(std::io::Error::raw_os_error) == Some(libc::ENOENT)
        && error.faulted()
}

/// Runs `op` with a script that applies each outcome of `at` at its step
/// index, returning its result, or `None` when the script killed it, and
/// every step it reached.
pub(crate) fn scripted<T>(
    at: impl IntoIterator<Item = (usize, Outcome)>,
    op: impl FnOnce() -> T,
) -> (Option<T>, Vec<Step>) {
    let script = Script {
        at: at.into_iter().collect(),
        ..Script::default()
    };
    match caught(script, op) {
        (Ok(value), reached) => (Some(value), reached),
        (Err(payload), reached) => {
            assert!(payload.is::<Killed>(), "the operation panicked");
            (None, reached)
        }
    }
}

/// Runs `op` under the scan bound `bound`, returning its result and trace.
/// The prior script is restored before a panic propagates.
pub(crate) fn bounded<T>(bound: usize, op: impl FnOnce() -> T) -> (T, Vec<Step>) {
    under(
        Script {
            scan_bound: Some(bound),
            ..Script::default()
        },
        op,
    )
}

/// `stamped` runs `op` with `changed` as this thread's status-change time
/// override. A fixture runner called inside `op` installs its own script
/// and restores `changed` when the runner exits.
pub(crate) fn stamped<T>(changed: (i64, i64), op: impl FnOnce() -> T) -> T {
    under(
        Script {
            changed: Some(changed),
            ..Script::default()
        },
        op,
    )
    .0
}

fn under<T>(script: Script, op: impl FnOnce() -> T) -> (T, Vec<Step>) {
    match caught(script, op) {
        (Ok(value), reached) => (value, reached),
        (Err(payload), _) => std::panic::resume_unwind(payload),
    }
}

fn caught<T>(script: Script, op: impl FnOnce() -> T) -> (std::thread::Result<T>, Vec<Step>) {
    let prior = step::install(Some(script));
    let result = catch_unwind(AssertUnwindSafe(op));
    let script = step::install(prior).expect("the script stays installed");
    (result, script.reached)
}

static CASES: AtomicUsize = AtomicUsize::new(0);

/// Held shared by each [`Case`], and exclusively across the run of a
/// test's fresh child on a kernel that gives the starting thread no
/// descriptor table of its own.
static PROCESSES: RwLock<()> = RwLock::new(());

/// The time a test's fresh child has to run the test: no test here bounds
/// itself, so the bound stands far above the longest of them.
const ALONE: Duration = Duration::from_secs(1800);

/// Names, to the fresh child [`processes`] starts, the process that
/// started it.
const STARTED_BY: &str = "CAMPAIGN_STORE_STARTED_BY";

thread_local! {
    /// Whether this thread's test passed in its fresh child.
    static PASSED: Cell<bool> = const { Cell::new(false) };
    /// Whether this thread reported its entry to the parent of its fresh
    /// child.
    static ENTERED: Cell<bool> = const { Cell::new(false) };
    /// This thread's live cases and, while any lives, the one shared guard
    /// they hold; a thread never takes a second read guard, which a waiting
    /// writer would block.
    static SHARED: RefCell<(usize, Option<RwLockReadGuard<'static, ()>>)> =
        const { RefCell::new((0, None)) };
}

/// Whether the calling test goes on in this process: a test that starts
/// child processes calls it as its first step and returns at once where it
/// answers `false`.
///
/// It answers `true` in a process that runs the test alone: the fresh
/// child this function starts ([`stands_in`]), where it reports the entry,
/// and a process whose arguments [`selects_alone`] admits. In a process
/// that runs other tests it gives the calling thread a descriptor table of
/// its own ([`crate::sys::private_descriptors`]), starts the test
/// executable on this test alone from that thread, and answers `false`
/// once that child's one test has passed. The fresh child copies
/// descriptors 0 to 2 and the pipes of its own start, so no [`Case`] of
/// another thread waits for it; where the kernel refuses the table, the
/// start and the child's run hold every other thread's [`Case`] off
/// instead. The child runs an ignored test too, since libtest already
/// chose this one, and it starts without the marker of
/// [`kept_threads::child`], so a test that tells its own child by that
/// marker starts that child from the fresh one. A later call on the thread
/// answers `false` with no second child.
///
/// A fresh child that its start or its end cannot reap goes to the list of
/// unreaped children of [`kept_threads::child`], which is one list for the
/// process, under a descriptor number of the calling thread's table. A
/// later sweep of that list from another thread's table does not reach the
/// child and finds another file, or none, under the number.
///
/// # Panics
///
/// - On a thread that libtest did not name for a test.
/// - Where the marker of [`kept_threads::child`] names the test in a
///   process whose arguments do not select it alone, as [`enters_alone`]
///   refuses it.
/// - Ahead of the fresh child's start, when this thread holds a [`Case`],
///   whose descriptors the thread's own table would not hold.
/// - When the fresh child does not start, or ends other than by its one
///   test's pass within the bound; the message holds what the child wrote.
pub(crate) fn processes() -> bool {
    let thread = std::thread::current();
    let id = thread
        .name()
        .expect("a test takes `processes` on the thread libtest named for it");
    if stands_in() {
        if !ENTERED.replace(true) {
            child::report(&child::entered(id));
        }
        return true;
    }
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if selects_alone(id, &arguments) {
        return true;
    }
    // A marker that names this test in a run of other arguments is refused
    // here as its own case refuses it, ahead of any start.
    alone(id, child::is_child(id));
    if PASSED.get() {
        return false;
    }
    let live = SHARED.with_borrow(|(live, _)| *live);
    assert_eq!(live, 0, "a test takes `processes` before its first `Case`");
    let _exclusive = crate::sys::private_descriptors()
        .is_err()
        .then(|| PROCESSES.write().unwrap_or_else(PoisonError::into_inner));
    let by = std::process::id().to_string();
    let unmarked = ["-u", child::MARKER];
    let outcome =
        ExactChild::spawn_under_through(Launch::spawn, "env", &unmarked, id, &[(STARTED_BY, &by)])
            .unwrap_or_else(|error| panic!("spawn {id}: {error}"))
            .finish(Instant::now() + ALONE);
    assert!(
        child::credited(id, &outcome),
        "{id} in a fresh child: {outcome:?}"
    );
    PASSED.set(true);
    false
}

/// Whether this process is the fresh child that [`processes`] started for
/// the test it runs: the variable names this process's parent, which no
/// process started further down has for its own. The child's arguments
/// select its test alone and are this module's, not its test's: the test
/// ran under other arguments. A case that takes an inherited marker for
/// its own child's only where the arguments select it alone therefore asks
/// this first.
pub(crate) fn stands_in() -> bool {
    let parent = std::os::unix::process::parent_id().to_string();
    std::env::var(STARTED_BY).is_ok_and(|by| by == parent)
}

/// Returns whether the libtest arguments select `id` alone: `id` once,
/// `--exact` and `--test-threads=1` each at least once, and any remaining
/// arguments drawn from `--nocapture` and `--include-ignored`.
pub(crate) fn selects_alone(id: &str, arguments: &[String]) -> bool {
    let own = |word: &str| {
        arguments
            .iter()
            .filter(|argument| *argument == word)
            .count()
    };
    let known = [
        "--exact",
        "--test-threads=1",
        "--nocapture",
        "--include-ignored",
    ];
    own(id) == 1
        && own("--exact") > 0
        && own("--test-threads=1") > 0
        && arguments
            .iter()
            .all(|argument| argument == id || known.contains(&argument.as_str()))
}

/// As [`kept_threads::child::enters`], for a case whose body changes its
/// whole process, such as its descriptor 0 or its seccomp filter.
///
/// # Panics
///
/// [`kept_threads::child::enters`] can propagate a panic. If it returns
/// `true`, [`selects_alone`] must also return `true`.
pub(crate) fn enters_alone(id: &str, deadline: std::time::Duration) -> bool {
    alone(id, kept_threads::child::enters(id, deadline))
}

/// As [`kept_threads::child::is_child`], for a case that branches into
/// a child body that changes or replaces its whole process.
///
/// # Panics
///
/// If the marker names `id`, [`selects_alone`] must return `true`.
pub(crate) fn is_child_alone(id: &str) -> bool {
    alone(id, kept_threads::child::is_child(id))
}

fn alone(id: &str, child: bool) -> bool {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    assert!(
        !child || selects_alone(id, &arguments),
        "the marker names {id} in a process that runs other cases: {arguments:?}"
    );
    child
}

/// A test's own directory, removed on drop, and its mode-0700 `state`
/// directory inside it. A case stays on the thread that made it, whose
/// count of live cases it keeps, and other threads may borrow it.
pub(crate) struct Case {
    pub(crate) root: PathBuf,
    pub(crate) state: PathBuf,
    /// A `MutexGuard` is `!Send` and `Sync`, so a case cannot move off the
    /// thread whose live-case count it changes, and other threads may
    /// still borrow it.
    _thread: PhantomData<MutexGuard<'static, ()>>,
}

impl Case {
    pub(crate) fn new() -> Self {
        SHARED.with_borrow_mut(|(live, guard)| {
            if *live == 0 {
                *guard = Some(PROCESSES.read().unwrap_or_else(PoisonError::into_inner));
            }
            *live += 1;
        });
        let exe = std::env::current_exe().expect("the test executable has a path");
        let target = exe
            .parent()
            .and_then(Path::parent)
            .expect("the executable lies under the target directory");
        let number = CASES.fetch_add(1, Ordering::Relaxed);
        let root = target
            .join("campaign-store-tests")
            .join(format!("{}-{number}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("the case directory is created");
        let state = root.join("state");
        DirBuilder::new()
            .mode(0o700)
            .create(&state)
            .expect("the state directory is created");
        Self {
            root,
            state,
            _thread: PhantomData,
        }
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
        SHARED.with_borrow_mut(|(live, guard)| {
            *live -= 1;
            if *live == 0 {
                *guard = None;
            }
        });
    }
}

/// Binds a Unix socket at `name` in the directory `dir`. A socket address
/// holds a path shorter than 108 bytes, and a case's directory lies under
/// the target directory, whose path alone can be longer. The address
/// therefore names `dir` through a descriptor of it,
/// `/proc/self/fd/<descriptor>/<name>`, and its length follows from the
/// descriptor's digits and `name` wherever `dir` lies.
pub(crate) fn bind(dir: &Path, name: &str) -> UnixListener {
    let handle = File::open(dir).expect("the socket's directory opens");
    UnixListener::bind(format!("/proc/self/fd/{}/{name}", handle.as_raw_fd()))
        .expect("the socket is bound")
}

/// The most reads one [`reread`] call makes.
const REREADS: usize = 16;

/// Calls `read` until `accepted` holds of its value, at most [`REREADS`]
/// times, and returns the last value read. One read of `/proc/locks` can
/// miss a held lock or list it twice while other tests and processes take
/// and release locks, so a test that expects one holder reads again.
pub(crate) fn reread<T>(mut read: impl FnMut() -> T, accepted: impl Fn(&T) -> bool) -> T {
    let mut value = read();
    for _ in 1..REREADS {
        if accepted(&value) {
            break;
        }
        value = read();
    }
    value
}

/// Runs `op` with `observe` called at each step it reaches, as another
/// controller acting at that moment would, and no scripted fault.
pub(crate) fn observed<T>(observe: impl FnMut(Step) + 'static, op: impl FnOnce() -> T) -> T {
    traced(observe, op).0
}

/// `traced` runs `op` as [`observed`] does and returns the result of `op`
/// with every step `op` reached, in order.
pub(crate) fn traced<T>(
    observe: impl FnMut(Step) + 'static,
    op: impl FnOnce() -> T,
) -> (T, Vec<Step>) {
    let script = Script {
        observe: Some(Box::new(observe)),
        ..Script::default()
    };
    under(script, op)
}

/// [`observed`] with `changed` as the status-change time every identity
/// reports, as under [`stamped`].
pub(crate) fn observed_stamped<T>(
    changed: (i64, i64),
    observe: impl FnMut(Step) + 'static,
    op: impl FnOnce() -> T,
) -> T {
    let script = Script {
        changed: Some(changed),
        observe: Some(Box::new(observe)),
        ..Script::default()
    };
    under(script, op).0
}

/// Moves the state directory at `state` to `old` and makes an empty
/// mode-0700 replacement at `state`.
pub(crate) fn replace(state: &Path, old: &Path) {
    fs::rename(state, old).expect("the state directory moves away");
    DirBuilder::new()
        .mode(0o700)
        .create(state)
        .expect("a replacement is made");
}

/// Opens the store at `state` twice, requires the second open to change
/// nothing, and returns the state after them.
pub(crate) fn recovered(state: &Path, context: &str) -> Snapshot {
    drop(super::Store::open(state).expect("recovery opens"));
    let once = snapshot(state);
    drop(super::Store::open(state).expect("a second recovery opens"));
    assert_eq!(snapshot(state), once, "{context}");
    once
}

/// `file` identifies its target by device and inode, so the target's open
/// descriptors still match after a rename or an unlink.
pub(crate) fn descriptors_of(file: (u64, u64)) -> usize {
    let descriptors = fs::read_dir("/proc/self/fd").expect("the descriptors list");
    descriptors
        .filter_map(|entry| fs::metadata(entry.expect("the entry reads").path()).ok())
        .filter(|status| (status.dev(), status.ino()) == file)
        .count()
}

/// Every entry under `path` by relative path: a file's bytes, or `None`
/// for a directory.
pub(crate) fn snapshot(path: &Path) -> Snapshot {
    let mut entries = BTreeMap::new();
    let mut pending = vec![path.to_owned()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir).expect("the directory lists") {
            let entry = entry.expect("the entry reads").path();
            let relative = entry
                .strip_prefix(path)
                .expect("the entry lies under the root")
                .to_owned();
            if entry.is_dir() {
                entries.insert(relative, None);
                pending.push(entry);
            } else {
                entries.insert(relative, Some(fs::read(&entry).expect("the file reads")));
            }
        }
    }
    entries
}

/// [`bind`] makes a socket entry in a directory whose path alone is longer
/// than a socket address holds: one component of 108 bytes passes the
/// limit wherever the case's directory lies.
#[test]
fn a_socket_binds_in_a_directory_whose_path_is_longer_than_a_socket_address() {
    use std::os::unix::fs::FileTypeExt;
    let case = Case::new();
    let long = case.root.join("d".repeat(108));
    fs::create_dir(&long).expect("the long directory is made");
    let _socket = bind(&long, "socket");
    let entry = fs::symlink_metadata(long.join("socket")).expect("the entry exists");
    assert!(entry.file_type().is_socket());
}
