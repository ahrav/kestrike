use std::fs;
use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::custody::{Lock, private, trusted};

pub(crate) struct Scratch(pub(crate) PathBuf);

pub(crate) fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

impl Scratch {
    pub(crate) fn new(case: &str) -> Self {
        let base = std::env::temp_dir();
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
    let started = Instant::now();
    assert!(Lock::take(&path, Duration::from_secs(5)).is_err());
    assert!(started.elapsed() < Duration::from_secs(2));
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
