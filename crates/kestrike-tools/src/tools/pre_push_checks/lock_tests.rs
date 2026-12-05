use std::cell::{Cell, RefCell};
use std::fs::{self, File};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink};
use std::path::Path;
use std::time::Duration;

use super::super::clock::{Clock, Monotonic};
use super::{FIRST_PAUSE, Held, LIMIT, LONGEST_PAUSE, Unheld, attempt, exposed, open, waited};
use crate::paths::tests::Scratch;

struct Stepped<'a> {
    now: Duration,
    pauses: Vec<Duration>,
    at_pause: Box<dyn FnMut(usize) + 'a>,
}

impl<'a> Stepped<'a> {
    fn new(at_pause: impl FnMut(usize) + 'a) -> Self {
        Self {
            now: Duration::ZERO,
            pauses: Vec::new(),
            at_pause: Box::new(at_pause),
        }
    }
}

impl Clock for Stepped<'_> {
    fn elapsed(&self) -> Duration {
        self.now
    }

    fn pause(&mut self, span: Duration) {
        (self.at_pause)(self.pauses.len());
        self.pauses.push(span);
        self.now += span;
    }
}

const OPEN: &str = "is open to its group or to other users; clear those bits of its mode, which keeps \
                    the file that a waiting push has open";
const OWNED: &str = "is owned by another user; remove it with no push of this checkout running, nor \
                     of another checkout that builds into its directory, and with no process of an \
                     earlier push holding it, and the next push makes it";

fn holder(path: &Path) -> File {
    let file = open(path).expect("the lock file opens");
    assert_eq!(attempt(&file).ok(), Some(true), "the lock is free");
    file
}

fn running() -> Result<(), u8> {
    Ok(())
}

fn unlock(file: &File) {
    file.unlock().expect("the lock is released");
}

fn freed(file: &File) -> bool {
    let start = std::time::Instant::now();
    loop {
        if attempt(file).ok() == Some(true) {
            return true;
        }
        if start.elapsed() >= Duration::from_secs(10) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_lock_that_stays_held_is_refused_once_the_limit_has_passed_since_the_first_attempt() {
    let scratch = Scratch::new("lock-limit");
    let path = scratch.0.join("lock");
    let _held = holder(&path);
    let waiter = open(&path).expect("the lock file opens again");
    let limit = Duration::from_millis(1_000);
    let notes = Cell::new(0);
    let reads = Cell::new(0);
    let mut clock = Stepped::new(|_| {});
    let counted = || {
        reads.set(reads.get() + 1);
        Ok(())
    };
    let refused = waited(&waiter, &path, limit, &mut clock, counted, || {
        notes.set(notes.get() + 1);
        Ok(())
    });
    assert_eq!(
        refused,
        Err(Unheld::Refused(format!(
            "another push held the lock {} for 1 seconds",
            path.display()
        )))
    );
    assert_eq!(notes.get(), 1);
    assert_eq!(
        reads.get(),
        clock.pauses.len() + 2,
        "one attempt before each pause and one behind the limit, with the note's read"
    );
    assert_eq!(clock.pauses.iter().sum::<Duration>(), limit);
    assert_eq!(clock.pauses[0], FIRST_PAUSE);
    assert_eq!(clock.pauses[1], FIRST_PAUSE * 2);
    assert!(clock.pauses.contains(&LONGEST_PAUSE), "{:?}", clock.pauses);
    assert!(
        clock.pauses.iter().all(|pause| *pause <= LONGEST_PAUSE),
        "{:?}",
        clock.pauses
    );
}

#[test]
fn a_lock_released_during_the_wait_is_taken_and_held_until_its_descriptor_closes() {
    let scratch = Scratch::new("lock-release");
    let path = scratch.0.join("lock");
    let held = RefCell::new(Some(holder(&path)));
    let waiter = open(&path).expect("the lock file opens again");
    let mut clock = Stepped::new(|index| {
        if index == 3 {
            unlock(
                &held
                    .borrow_mut()
                    .take()
                    .expect("the holder is released once"),
            );
        }
    });
    let limit = Duration::from_secs(600);
    let taken = waited(&waiter, &path, limit, &mut clock, running, running);
    assert_eq!(taken, Ok(()));
    assert_eq!(clock.pauses.len(), 4, "{:?}", clock.pauses);
    let third = open(&path).expect("the lock file opens a third time");
    assert_eq!(
        attempt(&third).ok(),
        Some(false),
        "the waiter holds the lock"
    );
    drop(waiter);
    assert!(freed(&third), "the close released it");
    unlock(&third);
    let free = open(&path).expect("the lock file opens");
    let mut clock = Stepped::new(|_| {});
    let noted = Cell::new(false);
    let taken = waited(&free, &path, limit, &mut clock, running, || {
        noted.set(true);
        Ok(())
    });
    assert_eq!(taken, Ok(()));
    assert!(clock.pauses.is_empty() && !noted.get());
}

#[test]
fn a_recorded_signal_or_a_failed_note_ends_the_wait_before_any_pause() {
    let scratch = Scratch::new("lock-cancel");
    let path = scratch.0.join("lock");
    let _held = holder(&path);
    let waiter = open(&path).expect("the lock file opens again");
    let limit = Duration::from_secs(600);
    let mut clock = Stepped::new(|_| {});
    let noted = Cell::new(false);
    let cancelled = waited(
        &waiter,
        &path,
        limit,
        &mut clock,
        || Err(143),
        || {
            noted.set(true);
            Ok(())
        },
    );
    assert_eq!(cancelled, Err(Unheld::Cancelled(143)));
    assert!(!noted.get() && clock.pauses.is_empty());
    let signal = Cell::new(0);
    let during = waited(
        &waiter,
        &path,
        limit,
        &mut clock,
        || match signal.get() {
            0 => Ok(()),
            code => Err(code),
        },
        || {
            signal.set(130);
            Err(120)
        },
    );
    assert_eq!(during, Err(Unheld::Cancelled(130)));
    let unsaid = waited(&waiter, &path, limit, &mut clock, running, || Err(120));
    assert_eq!(unsaid, Err(Unheld::Unsaid(120)));
    assert!(clock.pauses.is_empty());
}

#[test]
fn the_open_uses_a_regular_file_as_it_stands_and_refuses_a_link_and_any_other_entry() {
    let scratch = Scratch::new("lock-open");
    let path = scratch.0.join("lock");
    let made = open(&path).expect("an absent lock file is made");
    let mode = made.metadata().expect("the status reads").permissions();
    assert_eq!(mode.mode() & 0o7177, 0, "{:o}", mode.mode());
    // SAFETY: `fcntl` with `F_GETFD` reads the flags of an open descriptor.
    let flags = unsafe { libc::fcntl(made.as_raw_fd(), libc::F_GETFD) };
    assert_ne!(flags & libc::FD_CLOEXEC, 0, "the descriptor closes on exec");
    drop(made);
    fs::write(&path, "kept\n").expect("the file is written");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("the mode is set");
    drop(open(&path).expect("a standing lock file opens"));
    assert_eq!(fs::read(&path).expect("the file reads"), b"kept\n");
    for mode in [0o644, 0o660, 0o604] {
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("the mode is set");
        assert_eq!(
            open(&path).err(),
            Some(Unheld::Refused(format!(
                "the lock {} is open to its group or to other users; clear those bits of its \
                 mode, which keeps the file that a waiting push has open",
                path.display()
            ))),
            "{mode:o}"
        );
    }
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("the mode is set");
    assert_eq!(fs::read(&path).expect("the file reads"), b"kept\n");
    let shown = |name: &str| scratch.0.join(name).display().to_string();
    symlink(&path, scratch.0.join("link")).expect("the link is made");
    symlink("absent", scratch.0.join("dangling")).expect("the link is made");
    fs::create_dir(scratch.0.join("directory")).expect("the directory is made");
    let fifo = std::ffi::CString::new(shown("fifo")).expect("the path holds no NUL");
    // SAFETY: `mkfifo` reads the NUL-terminated path, which outlives the call.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let refused = |name: &str, state: &str| {
        assert_eq!(
            open(&scratch.0.join(name)).err(),
            Some(Unheld::Refused(format!("the lock {} {state}", shown(name)))),
            "{name}"
        );
    };
    for (name, state) in [
        ("link", "is a link"),
        ("dangling", "is a link"),
        ("directory", "is no regular file"),
        ("fifo", "is no regular file"),
    ] {
        refused(name, state);
    }
    let reader = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(scratch.0.join("fifo"))
        .expect("the FIFO opens for reading");
    refused("fifo", "is no regular file");
    drop(reader);
    assert!(
        !scratch.0.join("absent").exists(),
        "a dangling link's target is not made"
    );
    fs::set_permissions(&scratch.0, fs::Permissions::from_mode(0o500)).expect("the mode is set");
    let sealed = open(&scratch.0.join("new"));
    fs::set_permissions(&scratch.0, fs::Permissions::from_mode(0o700)).expect("the mode is set");
    if crate::ownership::real_uid() != 0 {
        assert!(
            matches!(&sealed, Err(Unheld::Fault(text)) if text.starts_with(&shown("new"))),
            "{sealed:?}"
        );
    }
}

#[test]
fn a_signal_recorded_while_the_lock_comes_free_ends_the_wait_as_cancelled() {
    let scratch = Scratch::new("lock-cancel-free");
    let path = scratch.0.join("lock");
    let held = RefCell::new(Some(holder(&path)));
    let waiter = open(&path).expect("the lock file opens again");
    let signal = Cell::new(0);
    let mut clock = Stepped::new(|index| {
        if index == 2 {
            unlock(
                &held
                    .borrow_mut()
                    .take()
                    .expect("the holder is released once"),
            );
            signal.set(143);
        }
    });
    let limit = Duration::from_secs(600);
    let cancelled = waited(
        &waiter,
        &path,
        limit,
        &mut clock,
        || match signal.get() {
            0 => Ok(()),
            code => Err(code),
        },
        running,
    );
    assert_eq!(cancelled, Err(Unheld::Cancelled(143)));
    assert_eq!(clock.pauses.len(), 3, "{:?}", clock.pauses);
    drop(waiter);
    let free = open(&path).expect("the lock file opens");
    assert!(
        freed(&free),
        "the cancelled waiter's close released the lock"
    );
    unlock(&free);
    let mut clock = Stepped::new(|_| {});
    let recorded = waited(&free, &path, limit, &mut clock, || Err(130), running);
    assert_eq!(recorded, Err(Unheld::Cancelled(130)));
}

#[test]
fn the_monotonic_clock_ends_a_wait_on_a_held_lock_at_its_limit() {
    let scratch = Scratch::new("lock-monotonic");
    let path = scratch.0.join("lock");
    let _held = holder(&path);
    let waiter = open(&path).expect("the lock file opens again");
    let limit = Duration::from_millis(30);
    let start = std::time::Instant::now();
    let mut clock = Monotonic(start);
    let refused = waited(&waiter, &path, limit, &mut clock, running, running);
    assert!(matches!(refused, Err(Unheld::Refused(_))), "{refused:?}");
    assert!(start.elapsed() >= limit, "{:?}", start.elapsed());
    assert!(
        start.elapsed() < Duration::from_secs(10),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(LIMIT, Duration::from_secs(600));
}

#[test]
fn a_standing_lock_is_used_only_as_the_user_s_own_private_file() {
    for (owner, mode, user, state) in [
        (1000, 0o100_600, 1000, None),
        (1000, 0o100_400, 1000, None),
        (1000, 0o100_644, 1000, Some(OPEN)),
        (1000, 0o100_660, 1000, Some(OPEN)),
        (1000, 0o100_602, 1000, Some(OPEN)),
        (1001, 0o100_600, 1000, Some(OWNED)),
        (0, 0o100_600, 1000, Some(OWNED)),
        (0, 0o100_600, 0, None),
        (1001, 0o100_666, 1000, Some(OWNED)),
    ] {
        assert_eq!(exposed(owner, mode, user), state, "{owner} {mode:o} {user}");
    }
}

struct Moved<'a>(&'a Cell<Duration>);

impl Clock for Moved<'_> {
    fn elapsed(&self) -> Duration {
        self.0.get()
    }

    fn pause(&mut self, span: Duration) {
        self.0.set(self.0.get() + span);
    }
}

#[test]
fn a_lock_that_comes_free_while_the_note_outlasts_the_limit_is_taken() {
    let scratch = Scratch::new("lock-late-note");
    let path = scratch.0.join("lock");
    let limit = Duration::from_secs(600);
    for freed_meanwhile in [true, false] {
        let held = RefCell::new(Some(holder(&path)));
        let waiter = open(&path).expect("the lock file opens again");
        let now = Cell::new(Duration::ZERO);
        let mut clock = Moved(&now);
        let taken = waited(&waiter, &path, limit, &mut clock, running, || {
            now.set(limit + Duration::from_secs(1));
            if freed_meanwhile {
                unlock(
                    &held
                        .borrow_mut()
                        .take()
                        .expect("the holder is released once"),
                );
            }
            Ok(())
        });
        if freed_meanwhile {
            assert_eq!(taken, Ok(()));
            unlock(&waiter);
        } else {
            assert_eq!(
                taken,
                Err(Unheld::Refused(format!(
                    "another push held the lock {} for 600 seconds",
                    path.display()
                )))
            );
        }
        assert_eq!(
            now.get(),
            limit + Duration::from_secs(1),
            "no pause follows the limit"
        );
    }
}

#[test]
fn a_signal_recorded_once_the_lock_is_taken_ends_the_wait_as_cancelled() {
    let scratch = Scratch::new("lock-cancel-behind");
    let path = scratch.0.join("lock");
    let waiter = open(&path).expect("the lock file opens");
    let probe = open(&path).expect("the lock file opens again");
    let reads = Cell::new(0);
    let mut clock = Stepped::new(|_| {});
    let cancelled = waited(
        &waiter,
        &path,
        Duration::from_secs(600),
        &mut clock,
        || {
            reads.set(reads.get() + 1);
            match attempt(&probe) {
                Ok(true) => {
                    unlock(&probe);
                    Ok(())
                }
                _ => Err(143),
            }
        },
        running,
    );
    assert_eq!(cancelled, Err(Unheld::Cancelled(143)));
    assert_eq!(reads.get(), 1);
    assert!(clock.pauses.is_empty());
}

fn sleeper() -> std::process::Command {
    let mut command = std::process::Command::new("sleep");
    command
        .arg("600")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    command
}

#[test]
fn a_child_started_through_the_lock_holds_it_beside_the_tool_and_any_other_child_does_not() {
    let scratch = Scratch::new("lock-inherit");
    let path = scratch.0.join("lock");
    let probe = open(&path).expect("the lock file opens");
    let held = Held {
        file: holder(&path),
    };
    let mut plain = sleeper().spawn().expect("the child starts");
    drop(held);
    let free = freed(&probe);
    plain.kill().expect("the child is killed");
    plain.wait().expect("the child is reaped");
    assert!(free, "a child of the command's own spawn holds no lock");
    unlock(&probe);
    let held = Held {
        file: holder(&path),
    };
    let mut child = held
        .spawn(sleeper(), crate::process::Environment::Inherited)
        .expect("the child starts");
    drop(held);
    let taken = attempt(&probe).ok();
    child.kill().expect("the child is killed");
    child.wait().expect("the child is reaped");
    assert_eq!(taken, Some(false), "the child holds the lock");
    assert!(freed(&probe), "the lock is free once the child has ended");
    unlock(&probe);
}

#[test]
fn a_child_that_has_ended_and_waits_for_its_reap_holds_the_lock_no_longer() {
    let scratch = Scratch::new("lock-unreaped");
    let path = scratch.0.join("lock");
    let probe = open(&path).expect("the lock file opens");
    let held = Held {
        file: holder(&path),
    };
    let mut child = held
        .spawn(sleeper(), crate::process::Environment::Inherited)
        .expect("the child starts");
    drop(held);
    let taken = attempt(&probe).ok();
    child.kill().expect("the child is killed");
    let free = freed(&probe);
    child.wait().expect("the child is reaped");
    assert_eq!(taken, Some(false), "the running child holds the lock");
    assert!(
        free,
        "the lock is free once the child has ended, ahead of its reap and with no unlock"
    );
    unlock(&probe);
}

#[test]
fn a_release_frees_the_lock_that_a_running_child_still_holds() {
    let scratch = Scratch::new("lock-release-held");
    let path = scratch.0.join("lock");
    let probe = open(&path).expect("the lock file opens");
    let held = Held {
        file: holder(&path),
    };
    let mut child = held
        .spawn(sleeper(), crate::process::Environment::Inherited)
        .expect("the child starts");
    let released = held.release();
    let free = freed(&probe);
    child.kill().expect("the child is killed");
    child.wait().expect("the child is reaped");
    assert!(released.is_ok(), "{released:?}");
    assert!(
        free,
        "the unlock frees the lock beside the child's descriptor"
    );
}

#[test]
fn one_attempt_follows_the_limit_where_a_pause_reaches_it() {
    let scratch = Scratch::new("lock-one-attempt");
    let path = scratch.0.join("lock");
    let held = RefCell::new(Some(holder(&path)));
    let waiter = open(&path).expect("the lock file opens again");
    let limit = FIRST_PAUSE * 3;
    let reads = Cell::new(0);
    let mut clock = Stepped::new(|_| {});
    let refused = waited(
        &waiter,
        &path,
        limit,
        &mut clock,
        || {
            reads.set(reads.get() + 1);
            if reads.get() == 4 {
                unlock(
                    &held
                        .borrow_mut()
                        .take()
                        .expect("the holder is released once"),
                );
            }
            Ok(())
        },
        running,
    );
    assert!(matches!(refused, Err(Unheld::Refused(_))), "{refused:?}");
    assert_eq!(clock.pauses, [FIRST_PAUSE, FIRST_PAUSE * 2]);
    assert_eq!(
        reads.get(),
        4,
        "a read behind each of three attempts and one behind the note"
    );
    assert_eq!(
        attempt(&waiter).ok(),
        Some(true),
        "the lock came free behind the last attempt"
    );
    unlock(&waiter);
}

#[test]
fn a_held_lock_names_its_own_file_and_no_other() {
    let scratch = Scratch::new("lock-names");
    let path = scratch.0.join("lock");
    let held = Held {
        file: holder(&path),
    };
    assert!(held.names(&path));
    let moved = scratch.0.join("moved");
    fs::rename(&path, &moved).expect("the file is renamed");
    assert!(!held.names(&path), "an absent name is not the held file");
    assert!(held.names(&moved));
    fs::write(&path, "").expect("another file is made");
    assert!(!held.names(&path), "another file is not the held file");
    fs::remove_file(&path).expect("the file is removed");
    symlink(&moved, &path).expect("the link is made");
    assert!(
        !held.names(&path),
        "a link to the held file is not the held file"
    );
}
