use std::fs;
use std::io::{self, ErrorKind, PipeReader, Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread;

use kestrike::storage::store::{Watermark, WatermarkLog};

use super::{LockedState, State, StateError, WATERMARK, linked};
use crate::fixture::Scratch as Fixture;

static SPAWNING: Mutex<()> = Mutex::new(());
static HELD: AtomicUsize = AtomicUsize::new(0);

struct Counted(Fixture);

impl Counted {
    fn new(name: &str) -> Self {
        let _spawning = SPAWNING.lock().unwrap_or_else(PoisonError::into_inner);
        let fixture = Fixture::new(name);
        HELD.fetch_add(1, Ordering::SeqCst);
        Self(fixture)
    }

    fn path(&self) -> &Path {
        self.0.path()
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        HELD.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A spawn copies the descriptor table, and the copy holds each open state directory's `flock` until the child's exec.
/// So the call forks while no [`Counted`] lives. Its caller holds no `Counted` and joins no thread that is inside
/// the call while it holds one, since the call waits for that drop. The call panics where a `Counted` still lives
/// 60 s after it took `SPAWNING`.
pub(crate) fn spawned(command: &mut Command) -> io::Result<Output> {
    spawned_noting(command, || ())
}

pub(crate) struct Unforked;

impl Unforked {
    pub(crate) fn new() -> Self {
        let _spawning = SPAWNING.lock().unwrap_or_else(PoisonError::into_inner);
        HELD.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for Unforked {
    fn drop(&mut self) {
        HELD.fetch_sub(1, Ordering::SeqCst);
    }
}

/// [`spawned`], calling `waiting` once ahead of its first wait: for `SPAWNING`, which another spawn or a
/// `Counted::new` in progress holds, or for a held scratch directory. `waiting` runs with `SPAWNING` not held by
/// this call ahead of the first and held by it ahead of the second, so it returns at once: it takes no
/// [`Counted`], starts no spawn and waits for no thread that does.
fn spawned_noting(command: &mut Command, waiting: impl FnOnce()) -> io::Result<Output> {
    use std::time::{Duration, Instant};
    let mut waiting = Some(waiting);
    let mut note = || {
        if let Some(waiting) = waiting.take() {
            waiting();
        }
    };
    let spawning = match SPAWNING.try_lock() {
        Ok(spawning) => spawning,
        Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => {
            note();
            SPAWNING.lock().unwrap_or_else(PoisonError::into_inner)
        }
    };
    let until = Instant::now() + Duration::from_secs(60);
    while HELD.load(Ordering::SeqCst) > 0 {
        note();
        assert!(
            Instant::now() < until,
            "premise: every case of this process drops its scratch directory within 60 s"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    let piped = std::process::Stdio::piped;
    let child = command.stdout(piped()).stderr(piped()).spawn();
    drop(spawning);
    child?.wait_with_output()
}

/// The byte on the gate that lets a child at its hook go on to its exec. Any other byte ends the child there.
const GO: u8 = b'g';

/// The next byte of the notes pipe, and the pipe's end where each writer has closed it with no byte left.
fn noted(notes: &mut PipeReader) -> Result<char, ErrorKind> {
    let mut note = [0];
    notes.read_exact(&mut note).map_err(|error| error.kind())?;
    Ok(char::from(note[0]))
}

/// The exit status of the child that a thread spawned, from the result `ended` of that thread's join, or a text
/// where no status stands: the spawn's error or a panic of the thread.
fn joined(ended: thread::Result<io::Result<Output>>) -> Result<ExitStatus, String> {
    match ended {
        Ok(output) => output
            .map(|output| output.status)
            .map_err(|error| error.to_string()),
        Err(_) => Err("the spawning thread panicked".to_owned()),
    }
}

/// True in the process that runs the case `id` alone. Any other process runs that case in a process of this test
/// binary, started through [`spawned`] under a time limit, requires its pass there and returns false. No other case
/// takes `SPAWNING` or holds a [`Counted`] in that process, so a note of the case's spawn is a wait of the case's
/// own making, and a wait of the case that never ends fails at the limit.
fn alone(id: &str) -> bool {
    const MARK: &str = "KESTRIKE_RECONCILER_GUARD_CASE";
    if std::env::var(MARK).ok().as_deref() == Some(id) {
        return true;
    }
    crate::fixture_tests::run_alone(
        Command::new("timeout")
            .args(["--kill-after=5s", "90s"])
            .arg(std::env::current_exe().expect("the test executable has a path"))
            .env(MARK, id),
        id,
    );
    false
}

/// A child started beside a hold of a state directory's lock is forked behind the hold and holds no copy of
/// the lock. The case runs in a process of its own ([`alone`]). It holds a [`Counted`], as each case of this
/// file does that takes a lock, takes a state directory's lock, and starts a thread that spawns `true` through
/// [`spawned_noting`]. The spawn writes `w` on the notes pipe ahead of its first wait. The child's hook, which
/// runs behind its fork and ahead of its exec, writes `c` and stands at a read of the gate. The case reads one
/// note under the lock, releases the lock, takes it again, and only then drops its `Counted`.
///
/// The expected values come from the rule. The second take of a released lock succeeds, and the note under
/// the lock is `w`: the spawn began a wait, which in this process is for the case's hold. A spawn that waits
/// for no hold forks at once. The note under the lock is then `c`, the child stands at its hook with a copy of
/// the lock's descriptor, and the second take is refused as busy. A spawn that notes a wait and forks ahead of
/// the hold's end is caught only where its fork lands ahead of the second take.
///
/// Behind the hold the spawn goes on, so the next note is `c`. The child stands at its hook then, between its
/// fork and its exec, and the case reads that its spawn holds `SPAWNING` still: a spawn that released it ahead
/// of the exec would let a hold begin beside the child. That `Counted::new` takes `SPAWNING` the case does not
/// show. The gate's byte then lets the child go, and it runs `true` to its end. A spawn that writes `w` and
/// forks no child fails at that note. The case reads every value ahead of its one assertion, behind the
/// thread's join, so it leaves no child behind where it fails. No wait of the case is a pause: each is a read
/// of a pipe that ends at a note or at the pipe's end.
#[test]
fn a_child_started_beside_a_hold_of_a_state_lock_is_forked_behind_it_and_holds_no_copy_of_it() {
    const ID: &str = "state::tests::a_child_started_beside_a_hold_of_a_state_lock_is_forked_behind_it_and_holds_no_copy_of_it";
    if !alone(ID) {
        return;
    }
    let (mut notes, note) = io::pipe().unwrap();
    let (gate, mut go) = io::pipe().unwrap();
    let (note_fd, gate_fd, go_fd) = (note.as_raw_fd(), gate.as_raw_fd(), go.as_raw_fd());
    let mut command = Command::new("true");
    // SAFETY: the hook runs in the forked child ahead of its `execve`. `close`, `write` and `read` are
    // async-signal-safe. The hook writes from the static byte string `b"c"` and reads into a stack buffer, on
    // descriptors the child inherited; its error carries a raw number and allocates nothing. The spawning
    // thread holds `note` and `gate` open until `spawned_noting` returns, and the case holds `go` open until
    // behind that thread's join, so each number names an open pipe end at the fork. The hook closes its copy
    // of the gate's write end first, so its read ends when this process exits with the gate unwritten.
    unsafe {
        command.pre_exec(move || {
            let mut word = [0_u8];
            let let_go = libc::close(go_fd) == 0
                && libc::write(note_fd, b"c".as_ptr().cast(), 1) == 1
                && libc::read(gate_fd, word.as_mut_ptr().cast(), 1) == 1
                && word[0] == GO;
            if let_go {
                Ok(())
            } else {
                Err(io::Error::from_raw_os_error(libc::ECANCELED))
            }
        });
    }
    let scratch = Counted::new("beside-a-start");
    let path = scratch.path().join("state");
    let first = State::create(&path).unwrap();
    let spawner = thread::spawn(move || {
        let output = spawned_noting(&mut command, || (&note).write_all(b"w").unwrap());
        drop((note, gate));
        output
    });
    let under_the_lock = noted(&mut notes);
    drop(first);
    let again = State::open(&path)
        .map(drop)
        .map_err(|error| format!("{error:?}"));
    drop(scratch);
    // A child forked under the lock has written its note and stands at its hook, so only a spawn that noted
    // a wait is read further: its child's note, and then the mutex with that child at its hook.
    let behind = (under_the_lock == Ok('w')).then(|| {
        let child = noted(&mut notes);
        let spawning = SPAWNING.try_lock();
        (
            child,
            matches!(spawning, Err(std::sync::TryLockError::WouldBlock)),
        )
    });
    let let_go = go.write_all(&[GO]).map_err(|error| error.kind());
    let ran = joined(spawner.join()).map(|status| status.success());
    assert_eq!(
        (under_the_lock, again, behind, let_go, ran),
        (Ok('w'), Ok(()), Some((Ok('c'), true)), Ok(()), Ok(true)),
        "left: the note read under the lock, where `w` is a spawn that began a wait and `c` a child forked \
         under the lock; the second take of the lock behind its release; the note behind the hold, where `c` \
         is the child at its hook, with whether the spawn held `SPAWNING` then; the write of the gate's \
         byte; and whether the child ran `true` to its end"
    );
}

/// A spawn that waits for another spawn's end notes its wait ahead of it. The case runs in a process of its own
/// ([`alone`]). It holds a [`Counted`] and reads, under that hold, the note of a spawn that waits for the hold and
/// then of one that waits for the first. With no second note a cycle stands: the case waits for the note, the
/// second spawn for the first, that for the hold.
#[test]
fn a_spawn_that_waits_for_another_spawn_s_end_notes_its_wait_ahead_of_it() {
    const ID: &str =
        "state::tests::a_spawn_that_waits_for_another_spawn_s_end_notes_its_wait_ahead_of_it";
    if !alone(ID) {
        return;
    }
    // The hold stands inside the scope, so an unwind drops it ahead of the scope's join of a spawn that waits
    // for it.
    let (first_note, second_note, ran) = thread::scope(|scope| {
        let noting = || {
            let (notes, note) = io::pipe().unwrap();
            let spawner = scope.spawn(move || {
                spawned_noting(&mut Command::new("true"), || {
                    (&note).write_all(b"w").unwrap()
                })
            });
            (notes, spawner)
        };
        let scratch = Counted::new("beside-two-spawns");
        let (mut for_the_hold, first) = noting();
        let first_note = noted(&mut for_the_hold);
        let (mut for_the_first, second) = noting();
        let second_note = noted(&mut for_the_first);
        drop(scratch);
        let ran =
            [first, second].map(|spawner| joined(spawner.join()).map(|status| status.success()));
        (first_note, second_note, ran)
    });
    assert_eq!(
        (first_note, second_note, ran),
        (Ok('w'), Ok('w'), [Ok(true), Ok(true)]),
        "left: the notes of the two spawns, each read under the hold, and whether each spawn ran `true` to its \
         end; a first spawn that panicked met its 60 s premise while the second noted nothing"
    );
}

/// Each child of the library's test process starts at the one `Command::spawn` of [`spawned_noting`]. The case
/// reads each file of the crate's `src/` whose name marks it as test code, `fixture.rs` and each `*_tests.rs`,
/// and counts the calls of three names by which a `Command` starts, each as a method with no argument and as a
/// function of `Command`'s path. It counts the name and not the receiver, so a method call of one on another
/// type, as a survey's `status` is, fails the case too, and its writer adds the file, the name and the count to
/// the expected list. A start spelled another way, as through another name for the type or a call of `libc`, a
/// file under another name and a case that takes a lock with no [`Counted`] are not seen.
#[test]
fn the_library_s_test_sources_start_a_child_at_the_guard_s_spawn_alone() {
    let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut starts = Vec::new();
    for entry in fs::read_dir(&sources).unwrap() {
        // An entry whose name is not UTF-8 is passed over, since no module of the crate names such a file.
        let Ok(name) = entry.unwrap().file_name().into_string() else {
            continue;
        };
        if name != "fixture.rs" && !name.ends_with("_tests.rs") {
            continue;
        }
        let text = fs::read_to_string(sources.join(&name)).unwrap();
        for call in ["spawn", "output", "status"] {
            let count = text.matches(&format!(".{call}()")).count()
                + text.matches(&format!("Command::{call}(")).count();
            if count > 0 {
                starts.push((name.clone(), call, count));
            }
        }
    }
    starts.sort();
    assert_eq!(
        starts,
        [("state_tests.rs".to_owned(), "spawn", 1)],
        "left: each test source of the crate that holds a call that starts a `Command`, with the call and its count"
    );
}

/// `State` must name its directory through the calling thread's descriptor table.
#[test]
fn a_thread_with_its_own_descriptor_table_creates_and_initializes_a_state_directory() {
    let scratch = Counted::new("own-table");
    let path = scratch.path().join("state");
    let named = path.clone();
    let opener = std::thread::spawn(move || {
        type Word = libc::c_long;
        let (last, unshare) = (libc::c_uint::MAX as Word, libc::CLOSE_RANGE_UNSHARE as Word);
        // SAFETY: the C library's `syscall` reads six long words behind the call's number, and the kernel reads
        // the first three as integers. On success, `CLOSE_RANGE_UNSHARE` gives the calling thread a private
        // descriptor table that retains only the descriptors open below 3.
        let own = unsafe {
            libc::syscall(
                libc::SYS_close_range,
                3 as Word,
                last,
                unshare,
                0 as Word,
                0 as Word,
                0 as Word,
            )
        };
        assert_eq!(own, 0, "{}", std::io::Error::last_os_error());
        State::create(&named).and_then(|state| state.init())
    });
    opener.join().unwrap().unwrap();
    assert!(path.join(WATERMARK).is_file());
}

#[test]
fn a_look_admits_a_watermark_file_with_one_link_alone() {
    let told = [0, 1, 2].map(|links| linked(links).map_err(|error| error.to_string()));
    let lost = "the watermark file lost its last name while the start read it";
    let second = "the watermark file has more than one hard link";
    assert_eq!(told, [Err(lost.to_owned()), Ok(()), Err(second.to_owned())]);
}

#[test]
fn init_records_the_empty_watermark_once() {
    let scratch = Counted::new("init");
    let path = scratch.path().join("state");
    let state = State::create(&path).unwrap();
    assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o700);
    state.init().unwrap();
    let before = fs::read(path.join(WATERMARK)).unwrap();
    assert!(matches!(state.init(), Err(StateError::Initialized)));
    assert_eq!(fs::read(path.join(WATERMARK)).unwrap(), before);
    assert_eq!(state.log().unwrap().load().unwrap(), Watermark::default());
}

/// After creating the state directory, `State::create` opens its parent for reading to sync it. A mode-0300
/// parent lets its owner create the entry. If the parent open fails with `PermissionDenied`, the create returns
/// that error and leaves the new directory in place. If the test process can read the parent, `State::create`
/// succeeds.
#[test]
fn a_new_state_directory_whose_parent_refuses_the_open_for_its_sync_is_not_opened() {
    let scratch = Counted::new("unsynced-parent");
    let parent = scratch.path().join("parent");
    fs::create_dir(&parent).unwrap();
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o300)).unwrap();
    let reads = fs::read_dir(&parent).is_ok();
    let created = State::create(&parent.join("state"));
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(parent.join("state").is_dir(), "the entry was made");
    match (reads, created) {
        (false, Err(StateError::Io(error))) => {
            assert_eq!(error.kind(), ErrorKind::PermissionDenied, "{error}");
        }
        (true, Ok(_)) => {}
        (reads, created) => panic!(
            "a parent that its user reads: {reads}; the create ended {:?}",
            created.map(|_| ())
        ),
    }
}

#[test]
fn a_second_open_is_refused_while_the_first_holds_the_lock() {
    let scratch = Counted::new("lock");
    let path = scratch.path().join("state");
    let first = State::create(&path).unwrap();
    assert!(matches!(State::open(&path), Err(StateError::Busy)));
    drop(first);
    State::open(&path).unwrap();
}

#[test]
fn the_watermark_log_holds_the_lock_until_it_drops() {
    let scratch = Counted::new("log-lock");
    let path = scratch.path().join("state");
    let state = State::create(&path).unwrap();
    state.init().unwrap();
    let log = state.log().unwrap();
    assert!(matches!(State::open(&path), Err(StateError::Busy)));
    drop(log);
    State::open(&path).unwrap();
}

/// After path rebinding, `init` and the log still target the locked directory, and the replacement keeps its
/// contents.
#[test]
fn state_operations_reach_the_locked_directory_after_its_path_is_rebound() {
    let scratch = Counted::new("rebound");
    let path = scratch.path().join("state");
    let state = State::create(&path).unwrap();
    state.init().unwrap();
    let aside = scratch.path().join("aside");
    fs::rename(&path, &aside).unwrap();
    fs::create_dir(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(path.join("planted"), b"planted").unwrap();
    assert!(matches!(state.init(), Err(StateError::Initialized)));
    let mut log = state.log().unwrap();
    assert_eq!(log.reload().unwrap(), Watermark::default());
    log.record(&Watermark::default()).unwrap();
    assert!(aside.join(WATERMARK).exists());
    assert!(!path.join(WATERMARK).exists());
    assert_eq!(fs::read(path.join("planted")).unwrap(), b"planted");
}

#[test]
fn a_directory_without_a_watermark_is_uninitialized() {
    let scratch = Counted::new("uninitialized");
    let path = scratch.path().join("state");
    let state = State::create(&path).unwrap();
    assert!(matches!(state.log(), Err(StateError::Uninitialized)));
    let missing = scratch.path().join("missing");
    assert!(matches!(State::open(&missing), Err(StateError::Io(_))));
    fs::create_dir(path.join("lost+found")).unwrap();
    let used = State::open(&path).unwrap().log().err().unwrap();
    assert!(matches!(used, StateError::Used), "{used}");
    let refused = State::open(&path).unwrap().init().unwrap_err();
    assert_eq!(used.to_string(), refused.to_string());
}

#[test]
fn a_busy_open_leaves_a_staged_watermark_as_it_stands() {
    let scratch = Counted::new("busy-staged");
    let path = scratch.path().join("state");
    let first = State::create(&path).unwrap();
    fs::write(path.join("watermark.tmp"), b"").unwrap();
    assert!(matches!(State::open(&path), Err(StateError::Busy)));
    assert_eq!(fs::read(path.join("watermark.tmp")).unwrap(), b"");
    drop(first);
}

#[test]
fn init_refuses_a_used_directory_without_a_watermark() {
    let scratch = Counted::new("used");
    let path = scratch.path().join("state");
    drop(State::create(&path).unwrap());
    fs::write(path.join("watermark.tmp"), b"partial").unwrap();
    let refused = State::open(&path).unwrap_err();
    assert!(matches!(refused, StateError::Staging(..)), "{refused}");
    assert!(
        refused.to_string().contains("\"watermark.tmp\""),
        "{refused}"
    );
    assert_eq!(fs::read(path.join("watermark.tmp")).unwrap(), b"partial");
    fs::remove_file(path.join("watermark.tmp")).unwrap();
    let state = State::open(&path).unwrap();
    state.init().unwrap();
    fs::remove_file(path.join(WATERMARK)).unwrap();
    fs::write(path.join("status.json"), b"{}").unwrap();
    assert!(matches!(state.init(), Err(StateError::Used)));
    assert!(!path.join(WATERMARK).exists());
    assert_eq!(fs::read(path.join("status.json")).unwrap(), b"{}");
}

#[test]
fn init_counts_a_staging_entry_made_after_the_open_as_used() {
    let scratch = Counted::new("used-staged");
    let path = scratch.path().join("state");
    let state = State::create(&path).unwrap();
    fs::write(path.join("watermark.tmp"), b"partial").unwrap();
    assert!(matches!(state.init(), Err(StateError::Used)));
    assert!(!path.join(WATERMARK).exists());
    assert_eq!(fs::read(path.join("watermark.tmp")).unwrap(), b"partial");
}

/// An interrupted `init` can leave `watermark.tmp` in the state directory.
#[test]
fn the_open_removes_a_whole_or_empty_staged_watermark_and_init_then_records() {
    use std::os::unix::fs::OpenOptionsExt;
    for staged in [Watermark::default().encode().unwrap(), Vec::new()] {
        let scratch = Counted::new("staged-watermark");
        let path = scratch.path().join("state");
        drop(State::create(&path).unwrap());
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path.join("watermark.tmp"))
            .and_then(|mut file| std::io::Write::write_all(&mut file, &staged))
            .unwrap();
        let state = State::open(&path).unwrap();
        assert!(
            !path.join("watermark.tmp").exists(),
            "{} bytes",
            staged.len()
        );
        state.init().unwrap();
        assert_eq!(state.log().unwrap().load().unwrap(), Watermark::default());
    }
}

/// What `path` names against `held`, a descriptor a case opened on the file it laid there and keeps open across
/// the open it tests: whether the name links that file, by device and inode, and the file's link count. A file
/// system can give a freed inode number to the next file made, so a case that compares a number it read
/// earlier takes a file laid in the removed one's place for the one it laid; while the descriptor is open the
/// laid file's number is given to no other file. `None` where the name links no entry or a look fails.
fn laid(path: &Path, held: &fs::File) -> Option<(bool, u64)> {
    let (named, held) = (fs::symlink_metadata(path).ok()?, held.metadata().ok()?);
    let same = (named.dev(), named.ino()) == (held.dev(), held.ino());
    Some((same, held.nlink()))
}

#[test]
fn a_reload_refuses_by_name_over_a_log_at_watermark_displaced_whose_marks_the_watermark_lacks() {
    use std::os::unix::fs::OpenOptionsExt;
    const THIRD: &[u8] =
        include_bytes!("../../kestrike/src/storage/store/fixtures/watermark-v3.marks");
    let scratch = Counted::new("displaced");
    let path = scratch.path().join("state");
    State::create(&path).unwrap().init().unwrap();
    let put = |name: &str| {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path.join(name))
            .and_then(|mut file| std::io::Write::write_all(&mut file, THIRD))
            .unwrap();
    };
    put("watermark.displaced");
    let displaced = path.join("watermark.displaced");
    // A descriptor of the laid file, held across the reloads: a file laid in a removed one's place can take
    // the inode number a look ahead of them read, and cannot take the number of a file that stands open.
    let held = fs::File::open(&displaced).unwrap();
    let opened = State::open(&path);
    let refusal = opened
        .as_ref()
        .map(drop)
        .map_err(|error| format!("{error:?}"));
    assert_eq!(
        refusal,
        Ok(()),
        "the open beside the entry at the displaced name"
    );
    let mut log = opened.unwrap().log().unwrap();
    let refused = log.reload().map(drop).map_err(|error| error.kind());
    assert_eq!(
        refused,
        Err(ErrorKind::AlreadyExists),
        "beside an empty watermark"
    );
    let left = (
        fs::read(&displaced).ok().map(|read| read == THIRD),
        laid(&displaced, &held),
    );
    assert_eq!(
        left,
        (Some(true), Some((true, 1))),
        "the displaced name's file behind the open: its bytes, and whether its name links the file laid \
         there with its one name"
    );
    drop(log);

    let mut log = State::open(&path).unwrap().log().unwrap();
    let refused = log.reload().unwrap_err();
    let text = crate::run::Exit::State(StateError::Io(refused)).to_string();
    let named = "the displaced name \"watermark.displaced\" holds an entry, and this write \
                 changed nothing";
    assert!(text.starts_with(named), "{text}");
    drop(log);
    let left = (
        fs::read(&displaced).ok().map(|read| read == THIRD),
        laid(&displaced, &held),
    );
    assert_eq!(
        left,
        (Some(true), Some((true, 1))),
        "the entry behind the refusals: its bytes, and whether its name links the file laid there with \
         its one name"
    );
    fs::remove_file(path.join(WATERMARK)).unwrap();
    put(WATERMARK);
    let mut log = State::open(&path).unwrap().log().unwrap();
    let converted = log.reload().map(drop).map_err(|error| error.kind());
    assert_eq!(converted, Ok(()), "beside a watermark of the same marks");
    assert!(!displaced.exists(), "the reload removed its second copy");
    assert!(!path.join("watermark.tmp").exists());
}

/// An empty watermark under a header of format version 4, a version this build does not read.
fn version_4_watermark() -> Vec<u8> {
    // `sha256sum` prints this digest for the 32 header bytes of an empty watermark under version 4.
    let digest = "23e922103897cf5e4d46eebadbbbb7305370013ddb553a9828dc9d6c4c8c15d6";
    let mut later = Watermark::default().encode().unwrap();
    later[5] = 4;
    for (byte, pair) in later[32..64].iter_mut().zip(digest.as_bytes().chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap();
    }
    later
}

/// A watermark of a format version this build does not read stands beside a whole watermark file of the
/// service's user at `watermark.displaced`. The run's steps on the state directory, the open with its sweep,
/// the log and the load, end at the version's line with exit 4. A reload, the one step that converts a
/// watermark, refuses with the same line, so no conversion starts and none refuses over the entry. A watch on
/// the displaced name's file, read ahead of the case's own read, shows that none of those steps opens it for
/// data. Both files keep their bytes, each name links the file laid there, by a descriptor the case holds
/// across the steps, with its one name, and the directory holds no third entry: this build cannot show what
/// such a watermark holds, so the entry stays for the build that wrote it.
#[test]
fn a_watermark_of_an_unread_version_beside_an_entry_at_watermark_displaced_refuses_by_its_version_and_both_files_stand()
 {
    use std::os::unix::fs::OpenOptionsExt;

    use crate::file::tests::data_opened;
    const THIRD: &[u8] =
        include_bytes!("../../kestrike/src/storage/store/fixtures/watermark-v3.marks");
    let scratch = Counted::new("unread-displaced");
    let path = scratch.path().join("state");
    State::create(&path).unwrap().init().unwrap();
    let later = version_4_watermark();
    fs::write(path.join(WATERMARK), &later).unwrap();
    let displaced = path.join("watermark.displaced");
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&displaced)
        .and_then(|mut file| file.write_all(THIRD))
        .unwrap();
    let files = [(WATERMARK, &later[..]), ("watermark.displaced", THIRD)];
    let held = files.map(|(name, _)| fs::File::open(path.join(name)).unwrap());
    let exit = |error: StateError| {
        let exit = crate::run::Exit::State(error);
        (exit.to_string(), exit.code())
    };
    let mut ended = None;
    let opened = data_opened(&displaced, || {
        let loaded = State::open(&path)
            .and_then(State::log)
            .and_then(|log| log.load().map(drop).map_err(StateError::log))
            .map_err(exit);
        let reloaded = State::open(&path)
            .and_then(State::log)
            .and_then(|mut log| log.reload().map(drop).map_err(StateError::log))
            .map_err(exit);
        ended = Some((loaded, reloaded));
    });
    let version = "the file `watermark`: format version 4, this build reads versions 2 and 3; run the binary \
                   that wrote it; the file stands as it was written";
    let refused = Err((version.to_owned(), 4));
    assert_eq!(
        ended,
        Some((refused.clone(), refused)),
        "(the run's open and load, an open and a reload): the exit's line and its code"
    );
    let left = std::array::from_fn::<_, 2, _>(|at| {
        let (name, bytes) = files[at];
        let kept = fs::read(path.join(name)).ok().map(|kept| kept == bytes);
        (kept, laid(&path.join(name), &held[at]))
    });
    assert_eq!(
        left,
        [(Some(true), Some((true, 1))); 2],
        "the watermark and the displaced name's file: each one's bytes, and whether its name links the \
         file laid there with its one name"
    );
    let control = data_opened(&displaced, || drop(fs::read(&displaced)));
    assert_eq!(
        (opened, control),
        (false, true),
        "(whether the opens, the load and the reload opened the displaced name's file for data, control: \
         whether the watch reports a read of the file)"
    );
    let mut names: Vec<_> = fs::read_dir(&path)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    assert_eq!(names, [WATERMARK, "watermark.displaced"]);
}

/// A watermark that its load or its reload refuses names the file and the condition the read met: bytes that do
/// not decode, a mode other than 0600, a file longer than the longest log file and an entry that is no regular
/// file. Each condition is made by hand on the file under its one name.
#[test]
fn the_exit_text_of_a_watermark_with_a_second_hard_link_names_the_link() {
    let scratch = Counted::new("linked");
    let path = scratch.path().join("state");
    let state = State::create(&path).unwrap();
    state.init().unwrap();
    let mut log = state.log().unwrap();
    let text = |error| crate::run::Exit::State(StateError::log(error)).to_string();
    let file = |met: &str| format!("the file `watermark` {met}");
    let second = scratch.path().join("second");
    fs::hard_link(path.join(WATERMARK), &second).unwrap();
    assert_eq!(
        text(log.reload().unwrap_err()),
        "the watermark file has more than one hard link"
    );
    fs::remove_file(&second).unwrap();
    assert_eq!(
        log.reload().unwrap(),
        Watermark::default(),
        "control: the watermark under one name reloads"
    );
    fs::write(path.join(WATERMARK), b"no watermark\n").unwrap();
    assert_eq!(
        text(log.reload().unwrap_err()),
        file("does not decode as a watermark"),
        "control: a watermark under one name that does not decode"
    );
    let later = version_4_watermark();
    fs::write(path.join(WATERMARK), &later).unwrap();
    assert_eq!(
        text(log.reload().unwrap_err()),
        "the file `watermark`: format version 4, this build reads versions 2 and 3; run the binary that wrote \
         it; the file stands as it was written",
        "the reload of a watermark under a header of version 4"
    );
    assert!(
        fs::read(path.join(WATERMARK)).unwrap() == later,
        "the refused reload leaves the watermark's bytes"
    );
    fs::write(path.join(WATERMARK), b"no watermark\n").unwrap();
    assert_eq!(
        text(log.load().unwrap_err()),
        file("does not decode as a watermark")
    );
    fs::write(path.join(WATERMARK), Watermark::default().encode().unwrap()).unwrap();
    fs::set_permissions(path.join(WATERMARK), fs::Permissions::from_mode(0o640)).unwrap();
    let shared = "the watermark file is not a regular file of this user with mode 0600";
    assert_eq!(text(log.load().unwrap_err()), shared);
    assert_eq!(text(log.reload().unwrap_err()), shared);
    fs::set_permissions(path.join(WATERMARK), fs::Permissions::from_mode(0o600)).unwrap();
    // One byte more than the longest watermark file, 128 MiB, as a hole.
    let longer = fs::File::create(path.join(WATERMARK)).unwrap();
    longer.set_len((128 << 20) + 1).unwrap();
    let long =
        file("is longer than a watermark file can be, or its read ended short of its length");
    assert_eq!(text(log.load().unwrap_err()), long);
    fs::remove_file(path.join(WATERMARK)).unwrap();
    fs::create_dir(path.join(WATERMARK)).unwrap();
    assert_eq!(text(log.load().unwrap_err()), file("is no regular file"));
}

#[test]
fn the_start_s_look_refuses_a_watermark_with_a_second_hard_link_and_passes_it_under_one_name() {
    let scratch = Counted::new("linked-log");
    let path = scratch.path().join("state");
    State::create(&path).unwrap().init().unwrap();
    let second = scratch.path().join("second");
    fs::hard_link(path.join(WATERMARK), &second).unwrap();
    let log = State::open(&path).unwrap().log().unwrap();
    assert_eq!(
        (log.looked().err()).map(|error| crate::run::Exit::State(error).to_string()),
        Some("the watermark file has more than one hard link".to_owned())
    );
    fs::remove_file(&second).unwrap();
    assert!(
        log.looked().is_ok(),
        "control: the watermark under one name"
    );
}

#[test]
fn the_start_s_look_returns_the_error_of_a_pin_that_finds_no_watermark_behind_the_load() {
    let scratch = Counted::new("unpinned-log");
    let path = scratch.path().join("state");
    State::create(&path).unwrap().init().unwrap();
    let log = State::open(&path).unwrap().log().unwrap();
    log.load().unwrap();
    fs::remove_file(path.join(WATERMARK)).unwrap();
    assert_eq!(
        (log.looked().err()).map(|error| crate::run::Exit::State(error).to_string()),
        Some("the file `watermark`: No such file or directory (os error 2)".to_owned())
    );
}

/// `mkfs.ext4` creates `lost+found` in the file system's root, so a fresh ext4 mount point fails `init`'s
/// empty-directory check.
#[test]
fn init_refuses_a_first_directory_that_holds_another_entry_and_names_both_remedies() {
    let scratch = Counted::new("lost-found");
    let path = scratch.path().join("state");
    let state = State::create(&path).unwrap();
    fs::create_dir(path.join("lost+found")).unwrap();
    let error = state.init().unwrap_err();
    assert!(matches!(error, StateError::Used), "{error:?}");
    let message = error.to_string();
    assert!(message.contains("restore the watermark"), "{message}");
    assert!(message.contains("empty directory"), "{message}");
    assert!(!path.join(WATERMARK).exists());
}

/// `O_NOFOLLOW` applies only to the final path component. On Linux, a trailing `/` or `/.` makes path resolution
/// follow the preceding symlink.
#[test]
fn a_symlink_at_the_state_path_is_refused_however_its_name_ends() {
    let scratch = Counted::new("link-endings");
    let target = scratch.path().join("target");
    drop(State::create(&target).unwrap());
    let link = scratch.path().join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let ended = |path: &Path, ending: &str| {
        let mut name = path.as_os_str().to_owned();
        name.push(ending);
        PathBuf::from(name)
    };
    for ending in ["", "/", "//", "/.", "/./"] {
        let path = ended(&link, ending);
        assert!(
            matches!(State::open(&path), Err(StateError::Io(_))),
            "open {ending:?}"
        );
        let created = State::create(&path).and_then(|state| state.init());
        assert!(
            matches!(created, Err(StateError::Io(_))),
            "create {ending:?}: {created:?}"
        );
        assert!(!target.join(WATERMARK).exists(), "{ending:?}");
        State::open(&ended(&target, ending)).unwrap();
    }
}

#[test]
fn a_directory_open_to_its_group_is_refused() {
    let scratch = Counted::new("shared");
    let path = scratch.path().join("state");
    fs::create_dir(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o750)).unwrap();
    assert!(matches!(State::create(&path), Err(StateError::Shared)));
    let link = scratch.path().join("link");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert!(matches!(State::open(&link), Err(StateError::Io(_))));
}

/// Under `ProtectSystem=strict`, the shipped unit's `ReadWritePaths=` permits writes to the state directory while
/// preserving the owner and mode that [`State::open`] checks. The two settings are read as the service manager
/// reads them, in the `[Service]` section and over joined lines (`setting` of the command line's cases): the
/// unit's text with `ProtectSystem=strict` behind a line that ends in a backslash states no such setting. No
/// line of the file, in any section, sets `StateDirectory` or `StateDirectoryMode`.
#[test]
fn the_unit_leaves_the_state_directory_owner_and_mode_to_the_open_check() {
    const UNIT: &str = include_str!("../kestrike-reconciler.service");
    let repaired: Vec<_> = UNIT
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .filter(|(name, _)| matches!(*name, "StateDirectory" | "StateDirectoryMode"))
        .collect();
    assert!(repaired.is_empty(), "{repaired:?}");
    let read = |unit: &str| {
        ["ProtectSystem", "ReadWritePaths"].map(|name| crate::cli::tests::setting(unit, name))
    };
    let stated = [
        Ok("strict".to_owned()),
        Ok("-/var/lib/kestrike-reconciler".to_owned()),
    ];
    assert_eq!(read(UNIT), stated);
    let line = "\nProtectSystem=strict\n";
    let continued = UNIT.replace(line, "\nEnvironment=A=1 \\\nProtectSystem=strict\n");
    assert_ne!(continued, UNIT, "premise: the unit holds the line");
    assert_eq!(
        read(&continued)[0],
        Err("the unit's [Service] section holds no ProtectSystem".to_owned()),
        "a line behind a line that ends in a backslash is part of that line's value"
    );
}

pub(crate) fn not_run(reason: &str) {
    assert!(
        std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
        "not run where KESTRIKE_REQUIRE_BODY requires the case's body: {reason}"
    );
    println!("not run: {reason}");
}

const MARK: &str = "KESTRIKE_RECONCILER_MOUNT_CASE";

/// `unshare --user --map-root-user` maps the caller's UID to UID 0 in the child.
fn maps_one_id() -> bool {
    let map = fs::read_to_string("/proc/self/uid_map").unwrap_or_default();
    matches!(
        map.split_whitespace().collect::<Vec<_>>()[..],
        ["0", _, "1"]
    )
}

/// The namespace child returns `true` to run case `id`. If the probe exits with status 1, the parent returns
/// `false`; if the probe succeeds, the parent starts the child under `unshare --user --map-root-user --mount`,
/// requires its one case to pass and returns `false`.
///
/// # Panics
///
/// When `MARK` names `id`, `in_a_mount_namespace` requires `/proc/self/uid_map` to be readable and contain
/// exactly three whitespace-separated fields matching `0 <outer-uid> 1`. A read error or mismatch triggers a
/// panic.
pub(crate) fn in_a_mount_namespace(id: &str) -> bool {
    use std::process::{Command, Stdio};
    if std::env::var(MARK).ok().as_deref() == Some(id) {
        assert!(
            maps_one_id(),
            "{MARK} names {id} outside the namespace the case makes"
        );
        return true;
    }
    let bounded = |seconds: &str| {
        let mut command = Command::new("timeout");
        command.args(["--kill-after=5s", seconds, "unshare"]);
        command.args(["--user", "--map-root-user", "--mount"]);
        command.stdin(Stdio::null());
        command
    };
    let probe = spawned(bounded("20s").arg("true"));
    match probe.as_ref().map(|probe| probe.status.code()) {
        Ok(Some(0)) => {}
        Ok(Some(1)) => {
            not_run(&format!(
                "`unshare --user --map-root-user --mount` makes no namespace on this host: {probe:?}"
            ));
            return false;
        }
        _ => panic!("the namespace probe broke: {probe:?}"),
    }
    let exe = std::env::current_exe().expect("the test executable has a path");
    let temporary = crate::scratch::own_dir(
        &std::env::temp_dir(),
        "kestrike-reconciler-mount-case",
        0o700,
    );
    let mut child = bounded("60s");
    child
        .arg(exe)
        .args(["--exact", id, "--nocapture", "--test-threads=1"])
        .env("TMPDIR", &temporary)
        .env(MARK, id);
    let output = spawned(&mut child).expect("premise: the test executable starts in the namespace");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("test result: ok. 1 passed;"),
        "{output:?}"
    );
    let left: Vec<_> = fs::read_dir(&temporary).unwrap().collect();
    assert!(
        left.is_empty(),
        "the case's child left entries in its temporary directory: {left:?}"
    );
    fs::remove_dir(&temporary).unwrap();
    let ran = format!("body ran {id}");
    match stdout.contains(&ran) {
        true => println!("{ran}"),
        false => {
            let at = stdout.find("not run: ").unwrap_or(stdout.len());
            let said = stdout[at..].lines().next().unwrap_or_default();
            not_run(&format!("the case's child took a `not run` path: {said}"));
        }
    }
    false
}

/// `Bound` stores the mount target path.
pub(crate) struct Bound(std::ffi::CString);

impl Drop for Bound {
    fn drop(&mut self) {
        // SAFETY: the path is NUL-terminated and outlives the call.
        let _ = unsafe { libc::umount2(self.0.as_ptr(), libc::MNT_DETACH) };
    }
}

fn bound(source: &Path, over: &Path) -> Option<Bound> {
    mounted(source, over, c"", libc::MS_BIND)
}

fn mounted(
    source: &Path,
    over: &Path,
    kind: &std::ffi::CStr,
    flags: libc::c_ulong,
) -> Option<Bound> {
    match mount(source, over, kind, flags) {
        Ok(bound) => Some(bound),
        Err(refused) if refused.kind() == std::io::ErrorKind::PermissionDenied => {
            not_run(&format!(
                "this host refuses a mount in a user and mount namespace: {refused}"
            ));
            None
        }
        Err(failed) => panic!("premise: the source mounts at the name: {failed}"),
    }
}

fn mount(
    source: &Path,
    over: &Path,
    kind: &std::ffi::CStr,
    flags: libc::c_ulong,
) -> std::io::Result<Bound> {
    use std::os::unix::ffi::OsStrExt;
    let [source, over] =
        [source, over].map(|path| std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap());
    // SAFETY: the three strings are NUL-terminated and outlive the call, and the data pointer is null.
    let bound = unsafe {
        libc::mount(
            source.as_ptr(),
            over.as_ptr(),
            kind.as_ptr(),
            flags,
            std::ptr::null(),
        )
    };
    match bound {
        0 => Ok(Bound(over)),
        _ => Err(std::io::Error::last_os_error()),
    }
}

fn other_mount(directory: &Path, name: &str) -> String {
    let id = |path: &Path| {
        let mut pin = fs::OpenOptions::new();
        std::os::unix::fs::OpenOptionsExt::custom_flags(pin.read(true), libc::O_PATH);
        let held = pin.open(path).unwrap();
        let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", held.as_raw_fd())).unwrap();
        let id = info.lines().find_map(|line| line.strip_prefix("mnt_id:"));
        let id = id.expect("premise: the kernel lists the descriptor's mount ID");
        id.trim().to_owned()
    };
    format!(
        "the file {name} stands on another mount (mount ID {}) than its directory (mount ID {})",
        id(&directory.join(name)),
        id(directory)
    )
}

/// `covered` redirects descriptor-path lookups for descriptors 0 through 255 to `decoy`; `held` still refers to
/// the open file.
pub(crate) fn covered(held: std::os::fd::BorrowedFd<'_>, decoy: &Path) -> Option<Bound> {
    let descriptors = Path::new("/proc/thread-self/fd");
    let cover = mounted(Path::new("none"), descriptors, c"tmpfs", 0)?;
    for descriptor in 0..256 {
        std::os::unix::fs::symlink(decoy, descriptors.join(descriptor.to_string())).unwrap();
    }
    let named = descriptors.join(held.as_raw_fd().to_string());
    assert_eq!(
        fs::canonicalize(named).unwrap(),
        fs::canonicalize(decoy).unwrap(),
        "premise: under the cover the held descriptor's path names the decoy"
    );
    Some(cover)
}

#[test]
fn a_mount_case_refuses_a_marker_it_inherits_outside_the_namespace_it_makes() {
    const CASE: &str =
        "state::tests::the_link_check_under_a_mount_of_a_file_with_two_names_answers_the_placement";
    if maps_one_id() {
        return not_run("this process stands in a user namespace of one mapped ID");
    }
    let mut child = Command::new("timeout");
    child.args(["--kill-after=5s", "60s"]);
    child.arg(std::env::current_exe().expect("the test executable has a path"));
    child.args(["--exact", CASE, "--test-threads=1"]);
    child.stdin(std::process::Stdio::null());
    let output = spawned(child.env(MARK, CASE)).unwrap();
    let printed = String::from_utf8_lossy(&output.stdout);
    assert!(
        !output.status.success() && printed.contains("outside the namespace the case makes"),
        "a mount case whose marker an outer process set ran outside a namespace: {output:?}"
    );
}

#[test]
fn an_open_under_a_covered_descriptor_directory_is_refused_for_a_path_that_reaches_another_directory()
 {
    const ID: &str = "state::tests::an_open_under_a_covered_descriptor_directory_is_refused_for_a_path_that_reaches_another_directory";
    if !in_a_mount_namespace(ID) {
        return;
    }
    let scratch = Counted::new("covered-open");
    let [state, decoy] = ["state", "decoy"].map(|name| scratch.path().join(name));
    drop(State::create(&state).unwrap());
    fs::create_dir(&decoy).unwrap();
    let above = fs::File::open(scratch.path()).unwrap();
    let Some(_cover) = covered(above.as_fd(), &decoy) else {
        return;
    };
    let refused = State::open(&state).map(drop).unwrap_err().to_string();
    let named = refused.strip_prefix("the mount of the file /proc/thread-self/fd/");
    let cause =
        named.and_then(|rest| rest.split_once("/. or of its directory could not be read: "));
    assert_eq!(
        cause.map(|(number, cause)| (number.parse::<u32>().is_ok(), cause)),
        Some((true, "the path reached another directory than the held one")),
        "the open of a state directory whose descriptor's path leads to another directory: {refused}"
    );
    println!("body ran {ID}");
}

#[test]
fn a_recorded_watermark_is_found_in_the_held_directory_under_a_covered_descriptor_directory() {
    const ID: &str = "state::tests::a_recorded_watermark_is_found_in_the_held_directory_under_a_covered_descriptor_directory";
    if !in_a_mount_namespace(ID) {
        return;
    }
    let scratch = Counted::new("covered-entry");
    let [state, decoy] = ["state", "decoy"].map(|name| scratch.path().join(name));
    State::create(&state).unwrap().init().unwrap();
    fs::create_dir_all(decoy.join("lost+found")).unwrap();
    let held = State::open(&state).unwrap();
    let Some(_cover) = covered(held.handle.as_fd(), &decoy) else {
        return;
    };
    let seen = [
        format!("{:?}", held.init()),
        format!("{:?}", held.log().map(drop)),
    ];
    assert_eq!(
        seen,
        ["Err(Initialized)", "Ok(())"],
        "(`init`, `log`) of a state whose held directory records a watermark and whose descriptor's path \
         leads to a directory with another entry and none"
    );
    println!("body ran {ID}");
}

#[test]
fn an_empty_state_directory_lists_no_entry_under_a_covered_descriptor_directory() {
    const ID: &str = "state::tests::an_empty_state_directory_lists_no_entry_under_a_covered_descriptor_directory";
    if !in_a_mount_namespace(ID) {
        return;
    }
    let scratch = Counted::new("covered-listing");
    let [state, decoy] = ["state", "decoy"].map(|name| scratch.path().join(name));
    fs::create_dir_all(decoy.join("lost+found")).unwrap();
    let held = State::create(&state).unwrap();
    let Some(_cover) = covered(held.handle.as_fd(), &decoy) else {
        return;
    };
    assert_eq!(
        format!("{:?}", held.log().map(drop)),
        "Err(Uninitialized)",
        "`log` of a state whose held directory is empty and whose descriptor's path leads to a directory \
         with an entry"
    );
    println!("body ran {ID}");
}

#[test]
fn the_names_the_service_writes_are_compared_in_the_held_directory_under_a_covered_descriptor_directory()
 {
    use crate::status::{JSON, SEALED};
    const ID: &str = "state::tests::the_names_the_service_writes_are_compared_in_the_held_directory_under_a_covered_descriptor_directory";
    if !in_a_mount_namespace(ID) {
        return;
    }
    let scratch = Counted::new("covered-writes");
    let [state, decoy] = ["state", "decoy"].map(|name| scratch.path().join(name));
    let locked = LockedState::create(&state).unwrap();
    fs::create_dir(&decoy).unwrap();
    let outside = scratch.0.write("outside", "");
    let link = state.join(SEALED);
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    for file in [state.join(JSON), decoy.join(JSON)] {
        fs::write(file, b"").unwrap();
    }
    let place = |path: &Path| {
        let meta = fs::symlink_metadata(path).unwrap();
        (meta.dev(), meta.ino())
    };
    let files = [&state.join(JSON), &link, &outside, &decoy.join(JSON)].map(|path| place(path));
    let Some(_cover) = covered(locked.state.handle.as_fd(), &decoy) else {
        return;
    };
    assert_eq!(
        files.map(|file| locked.writes(file).map_err(|error| error.to_string())),
        [Ok(true), Ok(true), Ok(true), Ok(false)],
        "(the held directory's file, its link whose identity the lookup that follows no link gives, the \
         link's target, the decoy's file) as a file the service writes"
    );
    println!("body ran {ID}");
}

/// Another state directory's watermark decodes and passes the log's owner, mode and link checks, so the mount ID
/// alone distinguishes the bind-mounted file from the watermark it covers.
#[test]
fn a_watermark_under_a_mount_is_refused_at_the_load_and_at_the_reload_and_keeps_its_bytes() {
    const ID: &str = "state::tests::a_watermark_under_a_mount_is_refused_at_the_load_and_at_the_reload_and_keeps_its_bytes";
    if !in_a_mount_namespace(ID) {
        return;
    }
    let scratch = Counted::new("mounted");
    let [state, other] = ["state", "other"].map(|name| scratch.path().join(name));
    for path in [&state, &other] {
        State::create(path).unwrap().init().unwrap();
    }
    let text = |error| crate::run::Exit::State(StateError::Io(error)).to_string();
    let opened = |path: &Path| State::open(path).unwrap().log().unwrap();
    let source = other.join(WATERMARK);
    let before = fs::read(&source).unwrap();
    let plain = opened(&state).reload();
    let Some(_bound) = bound(&source, &state.join(WATERMARK)) else {
        return;
    };
    let mut log = opened(&state);
    let seen = [log.load().map_err(text), log.reload().map_err(text)];
    drop(log);
    let after = fs::read(&source).unwrap();
    let refusal = other_mount(&state, WATERMARK);
    assert_eq!(
        seen,
        [Err(refusal.clone()), Err(refusal.clone())],
        "(the load, the reload) of a watermark name that a bind mount of another watermark covers"
    );
    assert!(before == after, "the mounted watermark keeps its bytes");
    assert_eq!(
        plain.map_err(text),
        Ok(Watermark::default()),
        "control: the watermark reloads ahead of the mount"
    );
    let staged = state.join("watermark.tmp");
    let mut stage = fs::OpenOptions::new();
    std::os::unix::fs::OpenOptionsExt::mode(stage.write(true).create_new(true), 0o600);
    let mut stage = stage.open(&staged).unwrap();
    stage.write_all(b"a cut watermark").unwrap();
    drop(stage);
    let kept = State::open(&state)
        .map(drop)
        .map_err(|kept| kept.to_string());
    assert_eq!(
        (kept, fs::read(&staged).unwrap(), fs::read(&source).unwrap()),
        (
            Err(format!(
                "kept the staging entry \"watermark.tmp\" in {}: bytes its record's proof refuses; {refusal}",
                state.display()
            )),
            b"a cut watermark".to_vec(),
            before
        ),
        "(the open over a stage kept for its own bytes beside the covered watermark, the stage's bytes, the \
         mounted watermark's bytes)"
    );
    println!("body ran {ID}");
}

#[test]
fn the_link_check_under_a_mount_of_a_file_with_two_names_answers_the_placement() {
    const ID: &str =
        "state::tests::the_link_check_under_a_mount_of_a_file_with_two_names_answers_the_placement";
    if !in_a_mount_namespace(ID) {
        return;
    }
    let scratch = Counted::new("mounted-linked");
    let [state, other] = ["state", "other"].map(|name| scratch.path().join(name));
    for path in [&state, &other] {
        State::create(path).unwrap().init().unwrap();
    }
    let source = other.join(WATERMARK);
    fs::hard_link(&source, other.join("second")).unwrap();
    let log = State::open(&state).unwrap().log().unwrap();
    let plain = log.looked().map(drop).map_err(|error| error.to_string());
    let Some(_bound) = bound(&source, &state.join(WATERMARK)) else {
        return;
    };
    let covered = log.looked().map(drop).map_err(|error| error.to_string());
    assert_eq!(
        (plain, covered),
        (Ok(()), Err(other_mount(&state, WATERMARK))),
        "(the link check ahead of the mount, the link check under a mount of a file with two names)"
    );
    println!("body ran {ID}");
}

#[test]
fn a_marked_stage_beside_a_watermark_under_a_mount_is_kept_for_the_placement_with_no_step() {
    const ID: &str = "state::tests::a_marked_stage_beside_a_watermark_under_a_mount_is_kept_for_the_placement_with_no_step";
    if !in_a_mount_namespace(ID) {
        return;
    }
    let scratch = Counted::new("mounted-staged");
    let [state, other] = ["state", "other"].map(|name| scratch.path().join(name));
    for path in [&state, &other] {
        State::create(path).unwrap().init().unwrap();
    }
    let marked = include_bytes!("../../kestrike/src/storage/store/fixtures/watermark-v2.marks");
    let staged = state.join("watermark.tmp");
    fs::write(&staged, marked).unwrap();
    fs::set_permissions(&staged, fs::Permissions::from_mode(0o600)).unwrap();
    let Some(_bound) = bound(&other.join(WATERMARK), &state.join(WATERMARK)) else {
        return;
    };
    let refused = State::open(&state)
        .map(drop)
        .map_err(|error| error.to_string());
    let kept = format!(
        "kept the staging entry \"watermark.tmp\" in {}: its read failed: {}",
        state.display(),
        other_mount(&state, WATERMARK)
    );
    assert_eq!(
        refused,
        Err(kept),
        "the open of a state directory whose marked stage stands beside a covered watermark"
    );
    println!("body ran {ID}");
}

#[test]
fn a_stage_under_a_mount_is_kept_for_its_placement_with_no_step_and_keeps_its_bytes() {
    const ID: &str = "state::tests::a_stage_under_a_mount_is_kept_for_its_placement_with_no_step_and_keeps_its_bytes";
    if !in_a_mount_namespace(ID) {
        return;
    }
    let scratch = Counted::new("mounted-stage");
    let [state, other] = ["state", "other"].map(|name| scratch.path().join(name));
    for path in [&state, &other] {
        State::create(path).unwrap().init().unwrap();
    }
    let (source, staged) = (other.join(WATERMARK), state.join("watermark.tmp"));
    fs::write(&staged, b"").unwrap();
    let files = || [&source, &state.join(WATERMARK)].map(|path| fs::read(path).unwrap());
    let before = files();
    let Some(_bound) = bound(&source, &staged) else {
        return;
    };
    let refused = State::open(&state)
        .map(drop)
        .map_err(|error| error.to_string());
    let kept = format!(
        "kept the staging entry \"watermark.tmp\" in {}: its open failed: {}",
        state.display(),
        other_mount(&state, "watermark.tmp")
    );
    assert_eq!(
        (refused, files()),
        (Err(kept), before),
        "(the open of a state directory whose staging name a bind mount of another watermark covers, the \
         mounted watermark's bytes and the directory's own watermark's)"
    );
    println!("body ran {ID}");
}
