//! Replacing `leaf` preserves the bytes and mode of the symlink target or previously open file.
//! On a timeout, `install_with` stops and reaps the writer and preserves `leaf`'s inode, bytes, and mode.

use std::cell::Cell;
use std::fs::{self, DirBuilder, File, Permissions};
use std::io::{self, Read};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use super::{executable, executable_private, install, install_with, sampled};

const SCRIPT: &str = "#!/bin/sh\nexit 7\n";

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        for _ in 0..128 {
            let index = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "kestrike-stand-in-case-{}-{index}",
                std::process::id()
            ));
            match DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("the case directory could not be made: {error}"),
            }
        }
        panic!("the case names are occupied");
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn replacing_a_leaf_link_keeps_the_target_and_installs_a_regular_executable() {
    let scratch = Scratch::new();
    let target = scratch.0.join("target");
    let leaf = scratch.0.join("executable");
    fs::write(&target, b"held bytes").unwrap();
    fs::set_permissions(&target, Permissions::from_mode(0o640)).unwrap();
    for (install, mode) in [(executable as fn(_, _), 0o755), (executable_private, 0o700)] {
        symlink("target", &leaf).unwrap();
        assert_eq!(fs::read(&leaf).unwrap(), b"held bytes");
        install(&leaf, SCRIPT);
        assert_eq!(fs::read(&target).unwrap(), b"held bytes");
        assert_eq!(fs::metadata(&target).unwrap().mode() & 0o7777, 0o640);
        let published = fs::symlink_metadata(&leaf).unwrap();
        assert!(published.is_file());
        assert_eq!(published.mode() & 0o7777, mode);
        assert_eq!(fs::read(&leaf).unwrap(), SCRIPT.as_bytes());
        fs::remove_file(&leaf).unwrap();
    }
    assert_eq!(fs::read_dir(&scratch.0).unwrap().count(), 1);
}

#[test]
fn an_open_file_keeps_its_bytes_and_mode_when_the_same_name_is_written_again() {
    let scratch = Scratch::new();
    let leaf = scratch.0.join("executable");
    executable(&leaf, SCRIPT);
    let mut first = File::open(&leaf).unwrap();
    let second = b"#!/bin/sh\nexit 8\n\0";
    install(&leaf, second, 0o711, |_| {}).unwrap();
    let published = fs::metadata(&leaf).unwrap();
    let old = first.metadata().unwrap();
    assert_ne!(published.ino(), old.ino());
    assert_eq!(published.mode() & 0o7777, 0o711);
    assert_eq!(old.mode() & 0o7777, 0o755);
    let mut old_bytes = Vec::new();
    first.read_to_end(&mut old_bytes).unwrap();
    assert_eq!(old_bytes, SCRIPT.as_bytes());
    assert_eq!(fs::read(&leaf).unwrap(), second);
    assert_eq!(fs::read_dir(&scratch.0).unwrap().count(), 1);
}

#[test]
fn a_moved_stage_keeps_its_output_and_cleanup_keeps_the_directory_at_its_old_name() {
    let scratch = Scratch::new();
    let leaf = scratch.0.join("published");
    let moved = scratch.0.join("moved");
    let mut old_name = None;
    install(&leaf, SCRIPT.as_bytes(), 0o755, |_| {
        let mut entries = fs::read_dir(&scratch.0).unwrap();
        let stage = entries.next().unwrap().unwrap().path();
        assert!(entries.next().is_none());
        fs::rename(&stage, &moved).unwrap();
        DirBuilder::new().mode(0o700).create(&stage).unwrap();
        old_name = Some(stage);
    })
    .unwrap();
    assert_eq!(fs::read(&leaf).unwrap(), SCRIPT.as_bytes());
    assert_eq!(fs::read_dir(&moved).unwrap().count(), 0);
    assert!(fs::symlink_metadata(old_name.unwrap()).unwrap().is_dir());
}

#[test]
fn directory_form_suffixes_refuse_before_staging() {
    let scratch = Scratch::new();
    let leaf = scratch.0.join("executable");
    executable(&leaf, SCRIPT);
    let before = fs::metadata(&leaf).unwrap();
    for spelling in ["executable/", "executable/."] {
        let error = install(&scratch.0.join(spelling), b"new", 0o700, |_| {}).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        let after = fs::metadata(&leaf).unwrap();
        assert_eq!((after.ino(), after.mode()), (before.ino(), before.mode()));
        assert_eq!(fs::read(&leaf).unwrap(), SCRIPT.as_bytes());
        assert_eq!(fs::read_dir(&scratch.0).unwrap().count(), 1);
    }
}

#[test]
fn a_slow_writer_times_out_without_replacing_the_leaf() {
    let scratch = Scratch::new();
    let leaf = scratch.0.join("executable");
    executable(&leaf, SCRIPT);
    let before = fs::metadata(&leaf).unwrap();
    let began = Instant::now();
    let limit = Duration::from_millis(100);
    let writer = std::cell::Cell::new(0);
    let error = install_with(&leaf, b"", 0o711, "exec /bin/sleep 3", limit, |child| {
        writer.set(child.id());
        Ok(())
    })
    .expect_err("the slow writer needs to be killed");
    assert!(began.elapsed() >= limit);
    assert_eq!(error.kind(), io::ErrorKind::TimedOut, "{error}");
    let pid = libc::pid_t::try_from(writer.get()).expect("a process id fits pid_t");
    // SAFETY: `kill` takes two integers and touches no memory of the caller.
    let signalled = unsafe { libc::kill(pid, 0) };
    assert_eq!(
        (signalled, io::Error::last_os_error().raw_os_error()),
        (-1, Some(libc::ESRCH)),
        "the writer {pid} is stopped and reaped: {error}"
    );
    let after = fs::metadata(&leaf).unwrap();
    assert_eq!((after.ino(), after.mode()), (before.ino(), before.mode()));
    assert_eq!(fs::read(&leaf).unwrap(), SCRIPT.as_bytes());
    assert_eq!(fs::read_dir(&scratch.0).unwrap().count(), 1);
}

/// The limit bounds the wait that follows the writer's start and the callback's return. The writer
/// sleeps far past the limit and the callback returns once it has run for the whole limit, so a
/// limit counted from a moment ahead of the callback has passed when the wait begins and stops the
/// writer at once. The case holds the stop to a lower bound alone, the limit behind the callback's
/// return, which load on the host cannot break.
#[test]
fn a_timeout_comes_no_sooner_than_the_limit_behind_the_callback_s_return() {
    let scratch = Scratch::new();
    let leaf = scratch.0.join("executable");
    let limit = Duration::from_millis(500);
    let mut returned = None;
    let error = install_with(&leaf, b"", 0o711, "exec /bin/sleep 600", limit, |_| {
        std::thread::sleep(limit);
        returned = Some(Instant::now());
        Ok(())
    })
    .expect_err("the writer needs to be killed");
    let waited = returned.expect("the callback ran").elapsed();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut, "{error}");
    assert!(
        waited >= limit,
        "the writer was stopped {waited:?} behind the callback's return, ahead of {limit:?}"
    );
    assert_eq!(fs::read_dir(&scratch.0).unwrap().count(), 0);
}

/// A timeout rests on a sample that began at or behind the cutoff. The scripted child runs at its
/// first sample, taken ahead of the cutoff, and the clock passes the cutoff behind that sample, as
/// it does where the host holds the waiting thread. The poll behind the cutoff is interrupted, and
/// the next one finds the child ended, so the wait reports the child as ended and not as exceeded.
#[test]
fn a_child_that_ends_between_a_sample_and_the_cutoff_is_reported_as_ended() {
    let began = Instant::now();
    let cutoff = began + Duration::from_secs(1);
    let clock = Cell::new(began);
    let mut samples = 0;
    let ended = sampled(
        || {
            samples += 1;
            clock.set(cutoff + Duration::from_secs(1));
            match samples {
                1 => Ok(None),
                2 => Err(io::ErrorKind::Interrupted.into()),
                _ => Ok(Some(samples)),
            }
        },
        || clock.get(),
        cutoff,
    )
    .expect("the scripted poll ends with a state");
    assert_eq!(ended, Some(3));
}
