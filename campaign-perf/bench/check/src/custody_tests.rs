use std::fs;
use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::custody::{Lock, owned, private, trusted, user};

pub(crate) struct Scratch(pub(crate) PathBuf);

pub(crate) fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

impl Scratch {
    pub(crate) fn new(case: &str) -> Self {
        Self::under(&std::env::temp_dir(), case)
    }

    /// `Scratch::private` requires a base directory that only its owner can write.
    pub(crate) fn private(case: &str) -> Self {
        let exe = std::env::current_exe().expect("the test executable");
        let bases = [
            std::env::temp_dir(),
            exe.parent().expect("a directory").to_owned(),
        ];
        let base = (bases.iter().find(|base| private(base).is_ok())).unwrap_or_else(|| {
            panic!(
                "no directory of {bases:?} is one that its owner alone writes: name one in TMPDIR"
            )
        });
        Self::under(base, case)
    }

    fn under(base: &Path, case: &str) -> Self {
        for attempt in 0..100u32 {
            let path = base.join(format!("check-{case}-{}-{attempt}", std::process::id()));
            if fs::DirBuilder::new().mode(0o700).create(&path).is_ok() {
                return Self(path);
            }
        }
        panic!(
            "no scratch directory could be made under {}",
            base.display()
        );
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Only the child writer opens the executable for writing, and it closes the descriptor before
/// `script` returns.
pub(crate) fn script(path: &Path, text: &str) {
    let mut writer = Command::new("/bin/sh")
        .args(["-c", "cat > \"$0\" && chmod 755 \"$0\""])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("the writer starts");
    let mut input = writer.stdin.take().expect("a pipe");
    input.write_all(text.as_bytes()).expect("written");
    drop(input);
    assert!(writer.wait().expect("the writer ends").success());
}

pub(crate) fn opened(path: &Path) -> usize {
    let descriptors = fs::read_dir("/proc/self/fd").expect("the descriptors list");
    descriptors
        .filter_map(|entry| fs::read_link(entry.ok()?.path()).ok())
        .filter(|target| target == path)
        .count()
}

pub(crate) fn until(what: &str, mut holds: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !holds() {
        assert!(Instant::now() < deadline, "{what} within 30 seconds");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_directory_others_may_write_or_a_linked_one_is_refused() {
    let scratch = Scratch::new("trust");
    assert_eq!(trusted(&scratch.0), Ok(()));
    let shared = scratch.0.join("shared");
    fs::create_dir(&shared).expect("made");
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o775)).expect("its mode is set");
    assert!(trusted(&shared).is_err());
    let inner = shared.join("inner");
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&inner)
        .expect("made");
    assert!(trusted(&inner).is_err());
    let sticky = scratch.0.join("sticky");
    fs::create_dir(&sticky).expect("made");
    fs::set_permissions(&sticky, fs::Permissions::from_mode(0o1777)).expect("its mode is set");
    let kept = sticky.join("kept");
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&kept)
        .expect("made");
    assert_eq!(trusted(&kept), Ok(()));
    assert!(private(&kept).is_err());
    assert!(trusted(&sticky).is_err());
    let linked = scratch.0.join("linked");
    std::os::unix::fs::symlink(&kept, &linked).expect("linked");
    assert!(trusted(&linked).is_err());
    let stranger = stranger(&kept);
    assert!(owned(&kept, true, stranger).is_err());
}

/// For a caller-owned `directory`, `stranger` returns a nonzero UID distinct from the directory
/// owner's UID. As root it first hands `directory` to UID 65534.
pub(crate) fn stranger(directory: &Path) -> u32 {
    let own = user().expect("this process's user reads");
    if own == 0 {
        std::os::unix::fs::chown(directory, Some(65534), None).expect("root hands it over");
    }
    own + 1
}

#[test]
fn a_fifo_at_the_lock_s_name_is_refused_at_once() {
    let scratch = Scratch::new("fifo");
    let path = scratch.0.join("fifo.lock");
    let made = std::process::Command::new("mkfifo")
        .arg(&path)
        .status()
        .expect("mkfifo starts");
    assert!(made.success());
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || sender.send(Lock::take(&path, Duration::from_secs(5)).is_err()));
    let refused = receiver.recv_timeout(Duration::from_secs(2));
    assert_eq!(refused, Ok(true), "the open of a FIFO returns at once");
}

#[test]
fn a_link_at_the_lock_s_name_is_refused_and_its_target_is_left_absent() {
    let scratch = Scratch::new("dangling");
    let target = scratch.0.join("target");
    let path = scratch.0.join("linked.lock");
    std::os::unix::fs::symlink(&target, &path).expect("linked");
    assert!(Lock::take(&path, Duration::from_secs(1)).is_err());
    assert!(!target.exists());
    fs::write(&target, b"").expect("written");
    assert!(Lock::take(&path, Duration::from_secs(1)).is_err());
}

#[test]
fn a_wait_past_the_clock_s_range_is_refused_without_a_panic() {
    let scratch = Scratch::new("forever");
    let refusal = Lock::take(&scratch.0.join("device.lock"), Duration::MAX)
        .err()
        .expect("refused");
    assert!(refusal.contains("clock's range"), "{refusal}");
}

#[test]
fn a_program_that_is_started_beside_a_held_lock_gets_no_descriptor_of_it() {
    let scratch = Scratch::new("inherited");
    let path = scratch.0.join("lock");
    let _held = Lock::take(&path, Duration::ZERO).expect("taken");
    let listed = std::process::Command::new("ls")
        .args(["-l", "/proc/self/fd"])
        .output()
        .expect("ls starts");
    let listed = String::from_utf8_lossy(&listed.stdout).into_owned();
    assert!(listed.contains(" -> "), "{listed}");
    assert!(!listed.contains(path.to_str().expect("UTF-8")), "{listed}");
}

#[test]
fn a_held_lock_is_waited_on_and_a_recreated_name_is_refused() {
    let scratch = Scratch::new("lock");
    let path = scratch.0.join("device.lock");
    let held = Lock::take(&path, Duration::ZERO).expect("taken");
    let waited = Lock::take(&path, Duration::from_millis(300));
    assert!(waited.is_err_and(|refusal| refusal.contains("another holder held")));
    fs::remove_file(&path).expect("removed");
    fs::write(&path, b"").expect("recreated");
    assert!(held.named().is_err());
    drop(held);
    let again = Lock::take(&path, Duration::from_secs(5)).expect("taken again");
    assert_eq!(again.named(), Ok(()));
}

fn waiter(path: &Path) -> std::thread::JoinHandle<Result<Lock, String>> {
    let before = opened(path);
    let waited = path.to_owned();
    let waiter = std::thread::spawn(move || Lock::take(&waited, Duration::from_secs(60)));
    until("the waiter opens the lock", || opened(path) > before);
    std::thread::sleep(Duration::from_millis(300));
    waiter
}

#[test]
fn a_waiter_takes_the_lock_its_holder_lets_go_and_refuses_a_name_recreated_during_its_wait() {
    let scratch = Scratch::new("handover");
    let path = scratch.0.join("device.lock");
    let held = Lock::take(&path, Duration::ZERO).expect("taken");
    let waiting = waiter(&path);
    drop(held);
    let taken = waiting.join().expect("the waiter ends");
    let taken = taken.expect("the waiter takes the lock once its holder lets go");
    assert_eq!(taken.named(), Ok(()));
    let waiting = waiter(&path);
    fs::remove_file(&path).expect("removed");
    fs::write(&path, b"").expect("recreated");
    drop(taken);
    let refusal = waiting.join().expect("the waiter ends").err();
    let refusal = refusal.expect("the lock taken is no longer the file its name names");
    assert!(refusal.contains("names another file"), "{refusal}");
}
