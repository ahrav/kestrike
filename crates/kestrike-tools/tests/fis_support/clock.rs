//! [`Clock`], a monotonic clock that a case moves: by a sleep, by the time a reply or a case's wait
//! takes, and by a step at each reading, which is zero until the case sets one.
//!
//! A patient clock's sleep also passes on the system's clock while a lock of an observer log may be
//! taken, as [`contended`] finds it. A reading returns the clock's time and
//! then moves it by the step. With no step, a reading at a
//! deadline stays at that deadline, so a loop that leaves only on a reading past its deadline needs a
//! step to end. A sleep, a call and a wait each move the clock through [`Clock::pass`], which reads
//! the signal record before and after the time passes. A signal the case set for a time is delivered
//! once the clock reaches that time, by a reading's step, inside a pass, where the record is read
//! at that time, or at once where the clock stands past it when the signal is set.
//!
//! A post a case sets for a time changes one file once the clock reaches that time, in the same
//! places: it appends bytes, making the file and its directories where absent, replaces the file's
//! bytes, or removes the file, as another process writing beside the run does. Posts take effect in
//! the order of their times, and posts due at one moment in the order they were set. A pass that a
//! signal interrupts first makes the posts due up to the signal's time, that moment included, so
//! they stand when the record is read there; later posts stay pending.

use std::cell::{Cell, RefCell};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use kestrike_tools::hardware_host::Clocks;
use kestrike_tools::host_stop::{Delivered, Interrupted, Record, Signal};

/// The wall clock's reading, which the observer log records.
pub(crate) const WALL: f64 = 1_700_000_000.25;

#[derive(Default)]
struct State {
    now: Cell<u64>,
    step: Cell<u64>,
    readings: Cell<usize>,
    failing: Cell<bool>,
    failing_at: Cell<Option<usize>>,
    sleeps: RefCell<Vec<Duration>>,
    signal: Cell<Option<(u64, Signal, &'static Delivered)>>,
    still: Cell<(u64, u32)>,
    ceiling: Cell<Option<u64>>,
    patient: RefCell<Option<PathBuf>>,
    posts: RefCell<Vec<(u64, PathBuf, Post)>>,
}

/// What a post does to its file.
#[derive(Clone, Debug)]
pub(crate) enum Post {
    Append(Vec<u8>),
    Replace(Vec<u8>),
    Remove,
}

/// A shared clock: each clone reads and moves the same time.
#[derive(Clone, Default)]
pub(crate) struct Clock(Rc<State>);

impl Clock {
    /// A clock at `seconds`.
    pub(crate) fn at(seconds: f64) -> Self {
        let clock = Self::default();
        clock.0.now.set(nanoseconds(seconds));
        clock
    }

    /// The clock, whose sleeps from now on also pass on the system's clock while [`contended`] finds
    /// a lock of a log in the observer's directory `logs` taken, so a wait for a lock that a child
    /// forked by another case holds for a moment gets the time the real wait gets. A patient sleep
    /// reads the record first, then, where a lock may be taken, sleeps on the system's clock for its
    /// length or the observer's retry pause, whichever is shorter; the fake time passes by the whole
    /// length. A sleep that finds every log free passes on the fake clock alone: the controller's
    /// polls toward a deadline wait on no lock.
    pub(crate) fn patient(self, logs: &Path) -> Self {
        *self.0.patient.borrow_mut() = Some(logs.to_path_buf());
        self
    }

    /// Sets the step each later reading moves the clock by.
    pub(crate) fn step(&self, step: Duration) {
        self.0
            .step
            .set(u64::try_from(step.as_nanos()).expect("a step fits"));
    }

    /// `held` runs `body` with the clock's ceiling set to `until` and then restores the previous
    /// ceiling. While a ceiling stands, `capped` limits each move of the clock to the later of the
    /// ceiling and the current reading.
    pub(crate) fn held<T>(&self, until: u64, body: impl FnOnce() -> T) -> T {
        let outer = self.0.ceiling.replace(Some(until));
        let made = body();
        self.0.ceiling.set(outer);
        made
    }

    fn capped(&self, to: u64) -> u64 {
        let ceiling = self.0.ceiling.get();
        ceiling.map_or(to, |ceiling| to.min(ceiling.max(self.now())))
    }

    /// Moves the clock by `length` with no read of a record, making the posts due by then and
    /// delivering a signal set for a time it reaches, as a step a reading takes does.
    pub(crate) fn advance(&self, length: Duration) {
        let length = u64::try_from(length.as_nanos()).unwrap_or(u64::MAX);
        self.0
            .now
            .set(self.capped(self.now().saturating_add(length)));
        self.deliver_due();
        self.post_due(self.now());
    }

    /// Makes each later reading fail with `EIO`.
    pub(crate) fn fail(&self) {
        self.0.failing.set(true);
    }

    /// `fail_once` makes the next reading fail with `EIO`.
    pub(crate) fn fail_once(&self) {
        self.fail_behind(0);
    }

    /// `fail_behind` lets the next `passed` readings return the clock's time and makes the reading
    /// behind them fail with `EIO` once. The clock holds one chosen reading: a later call replaces
    /// the reading an earlier call chose.
    pub(crate) fn fail_behind(&self, passed: usize) {
        self.0.failing_at.set(Some(self.readings() + passed + 1));
    }

    /// Delivers `signal` to `delivered` once the clock passes `seconds`.
    ///
    /// # Panics
    ///
    /// Where a signal is set and not yet delivered: one signal at a time.
    pub(crate) fn signal_at(&self, seconds: f64, signal: Signal, delivered: &'static Delivered) {
        assert!(self.0.signal.get().is_none(), "one signal at a time");
        self.0
            .signal
            .set(Some((nanoseconds(seconds), signal, delivered)));
        self.deliver_due();
    }

    /// Makes `post` to the file at `path` once the clock reaches `seconds`.
    pub(crate) fn post_at(&self, seconds: f64, path: PathBuf, post: Post) {
        self.0
            .posts
            .borrow_mut()
            .push((nanoseconds(seconds), path, post));
        self.post_due(self.now());
    }

    /// Makes each post set for a time at or before `until`, in the order of their times, those of
    /// one time in the order they were set.
    fn post_due(&self, until: u64) {
        let mut due: Vec<(u64, PathBuf, Post)> = self
            .0
            .posts
            .borrow_mut()
            .extract_if(.., |(at, ..)| *at <= until)
            .collect();
        due.sort_by_key(|(at, ..)| *at);
        for (_, path, post) in due {
            let made = match post {
                Post::Append(bytes) => append(&path, &bytes),
                Post::Replace(bytes) => fs::write(&path, bytes),
                Post::Remove => fs::remove_file(&path),
            };
            made.unwrap_or_else(|error| panic!("the post to {} is made: {error}", path.display()));
        }
    }

    pub(crate) fn now(&self) -> u64 {
        self.0.now.get()
    }

    /// The count of readings so far.
    pub(crate) fn readings(&self) -> usize {
        self.0.readings.get()
    }

    /// The length of each sleep so far.
    pub(crate) fn sleeps(&self) -> Vec<Duration> {
        self.0.sleeps.borrow().clone()
    }

    /// Delivers the signal set for a time the clock has reached.
    fn deliver_due(&self) {
        if let Some((at, signal, delivered)) = self.0.signal.get()
            && at <= self.now()
        {
            self.0.signal.set(None);
            delivered.deliver(signal);
        }
    }

    /// Whether `other` reads and moves this clock's time.
    pub(crate) fn same(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    /// Moves the clock by `length`: reads the record, delivers a signal set inside the span when the
    /// clock reaches its time and reads the record there, then moves the rest and reads it again.
    ///
    /// # Errors
    ///
    /// The signal the record raised; the clock stands where the read raised it.
    pub(crate) fn pass(
        &self,
        record: &mut Record<'_>,
        length: Duration,
    ) -> Result<(), Interrupted> {
        record.read()?;
        let length = u64::try_from(length.as_nanos()).unwrap_or(u64::MAX);
        let end = self.capped(self.now().saturating_add(length));
        if let Some((at, signal, delivered)) = self.0.signal.get().filter(|(at, ..)| *at <= end) {
            self.0.signal.set(None);
            self.0.now.set(at.max(self.now()));
            self.post_due(self.now());
            delivered.deliver(signal);
            record.read()?;
        }
        self.post_due(end);
        self.0.now.set(end);
        record.read()
    }
}

impl Clocks for Clock {
    fn monotonic_ns(&self) -> io::Result<u64> {
        let reading = self.0.readings.get() + 1;
        self.0.readings.set(reading);
        let chosen = self.0.failing_at.get() == Some(reading);
        if chosen {
            self.0.failing_at.set(None);
        }
        if chosen || self.0.failing.get() {
            return Err(io::Error::from_raw_os_error(libc::EIO));
        }
        let now = self.now();
        self.0
            .now
            .set(self.capped(now.saturating_add(self.0.step.get())));
        self.deliver_due();
        self.post_due(self.now());
        Ok(now)
    }

    fn wall(&self) -> f64 {
        WALL
    }

    /// # Panics
    ///
    /// At the 10,000th sleep of zero in a row at one time: a loop that polls toward a deadline the
    /// clock stands at needs [`Clock::step`] to end.
    fn sleep(&mut self, record: &mut Record<'_>, length: Duration) -> Result<(), Interrupted> {
        let still = if length.is_zero() && self.0.still.get().0 == self.now() {
            self.0.still.get().1 + 1
        } else {
            u32::from(length.is_zero())
        };
        self.0.still.set((self.now(), still));
        assert!(
            still < 10_000,
            "10,000 sleeps of zero at one time: set Clock::step so readings move the clock"
        );
        self.0.sleeps.borrow_mut().push(length);
        if let Some(logs) = self.0.patient.borrow().as_deref() {
            record.read()?;
            if contended(logs) {
                std::thread::sleep(length.min(kestrike_tools::hardware_host::POLL));
            }
        }
        self.pass(record, length)
    }
}

/// Whether a wait for the lock of a log in the directory `logs` may need the system's time: `false`
/// where `logs` is absent or each of its entries is a regular file whose exclusive `flock` this call
/// took through a description of its own and released, and `true` for every other finding, a
/// directory that cannot be listed and an entry that is no regular file or cannot be opened among
/// them. An exclusive lock is refused while any other description holds the log's lock, shared or
/// exclusive, so a `false` says that an attempt at either lock made at that moment is granted.
///
/// # Panics
///
/// Where the lock this call took cannot be released.
fn contended(logs: &Path) -> bool {
    let mut entries = match fs::read_dir(logs) {
        Ok(entries) => entries,
        Err(error) => return error.kind() != io::ErrorKind::NotFound,
    };
    entries.any(|entry| {
        let Ok(entry) = entry else { return true };
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            return true;
        }
        let opened = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(entry.path());
        let Ok(log) = opened else { return true };
        if log.try_lock().is_err() {
            return true;
        }
        log.unlock().expect("the probe releases the log's lock");
        false
    })
}

/// Appends `bytes` to the file at `path`, making the file and its directories where absent.
pub(crate) fn append(path: &std::path::Path, bytes: &[u8]) -> io::Result<()> {
    path.parent().map_or(Ok(()), fs::create_dir_all)?;
    OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)?
        .write_all(bytes)
}

/// `seconds` on the clock, to the nearest nanosecond.
pub(crate) fn nanoseconds(seconds: f64) -> u64 {
    (seconds * 1e9).round() as u64
}

/// A probe through a shared lock would read a log free under a shared holder, whose lock refuses an
/// append's exclusive attempt, and a probe that passed over an entry it cannot lock would read a
/// link or a directory free.
#[test]
fn a_log_reads_contended_under_either_lock_of_another_description_and_where_no_probe_can_tell() {
    let scratch = super::Scratch::new("clock-contended");
    let logs = scratch.path().join("obs");
    assert!(!contended(&logs), "an absent directory holds no log");
    fs::create_dir(&logs).expect("the directory is made");
    assert!(!contended(&logs), "an empty directory holds no log");
    let log = logs.join("e1.jsonl");
    let holder = fs::File::create(&log).expect("the log is made");
    assert!(!contended(&logs), "the log's lock is free");
    holder.lock_shared().expect("the shared lock is taken");
    assert!(contended(&logs), "a shared lock stands");
    holder.unlock().expect("the shared lock is released");
    holder.lock().expect("the exclusive lock is taken");
    assert!(contended(&logs), "an exclusive lock stands");
    holder.unlock().expect("the exclusive lock is released");
    assert!(!contended(&logs), "the lock is free again");
    let second = fs::File::open(&log).expect("the log opens");
    second
        .try_lock()
        .expect("the probes left no lock of their own");
    second.unlock().expect("the second lock is released");
    for entry in ["link.jsonl", "deeper"] {
        let other = logs.join(entry);
        if entry == "deeper" {
            fs::create_dir(&other).expect("the directory is made");
        } else {
            std::os::unix::fs::symlink(&log, &other).expect("the link is made");
        }
        assert!(contended(&logs), "{entry} is no regular file");
        if entry == "deeper" {
            fs::remove_dir(&other).expect("the directory is removed");
        } else {
            fs::remove_file(&other).expect("the link is removed");
        }
        assert!(!contended(&logs), "{entry} is gone");
    }
    assert!(
        contended(&log),
        "a file where the directory stands lists nothing"
    );
}

/// The fake time passes by the sleep's whole length under a held lock and under a free one; the
/// system's clock passes by the observer's retry pause under the held lock.
#[test]
fn a_patient_sleep_passes_on_the_system_s_clock_while_the_log_s_lock_is_held() {
    let scratch = super::Scratch::new("clock-patient");
    let logs = scratch.path().join("obs");
    fs::create_dir(&logs).expect("the directory is made");
    let holder = fs::File::create(logs.join("e1.jsonl")).expect("the log is made");
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let mut clock = Clock::at(100.0).patient(&logs);
    for (held, end) in [(true, 101.0), (false, 102.0)] {
        if held {
            holder.lock().expect("the lock is taken");
        }
        let began = std::time::Instant::now();
        clock
            .sleep(&mut record, Duration::from_secs(1))
            .expect("no signal interrupts the sleep");
        if held {
            assert!(began.elapsed() >= kestrike_tools::hardware_host::POLL);
            holder.unlock().expect("the lock is released");
        }
        assert_eq!(clock.now(), nanoseconds(end), "held {held}");
    }
}
