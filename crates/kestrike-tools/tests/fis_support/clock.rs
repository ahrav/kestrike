//! [`Clock`], a monotonic clock that a case moves: by a sleep, by the time a reply or a case's wait
//! takes, and by a step at each reading, which is zero until the case sets one.
//!
//! A patient clock's sleeps also pass on the system's clock while a lock that this process took
//! stands in a forked child's copy alone. A reading returns the clock's time and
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
use std::path::PathBuf;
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
    patient: Cell<bool>,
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

    /// The clock, whose sleeps from now on also pass on the system's clock while [`copied`] finds a
    /// lock that this process took and that none of its descriptors holds, so a wait for a lock that
    /// a child forked by another case holds for a moment gets the time the real wait gets. A patient
    /// sleep reads the record first, then, at such a lock, sleeps on the system's clock for its
    /// length or the observer's retry pause, whichever is shorter; the fake time passes by the whole
    /// length. Every other sleep waits on no other process and takes no time on the system's clock.
    pub(crate) fn patient(self) -> Self {
        self.0.patient.set(true);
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
        if self.0.patient.get() {
            record.read()?;
            if a_copy_holds_a_lock() {
                std::thread::sleep(length.min(kestrike_tools::hardware_host::POLL));
            }
        }
        self.pass(record, length)
    }
}

/// Whether a lock that this process took stands in no descriptor of this process, by `/proc/locks`
/// and the `fdinfo` of each open descriptor: [`copied`] over them. A listing that cannot be read
/// counts as such a lock, so the answer errs toward a sleep; a descriptor closed since the listing
/// holds no lock.
fn a_copy_holds_a_lock() -> bool {
    let Ok(listing) = fs::read_to_string("/proc/locks") else {
        return true;
    };
    let process = std::process::id().to_string();
    if taken(&listing, &process).next().is_none() {
        return false;
    }
    let Ok(descriptors) = fs::read_dir("/proc/self/fdinfo") else {
        return true;
    };
    let descriptors: Vec<String> = descriptors
        .flatten()
        .filter_map(|descriptor| fs::read_to_string(descriptor.path()).ok())
        .collect();
    let descriptors: Vec<&str> = descriptors.iter().map(String::as_str).collect();
    copied(&listing, &descriptors, &process)
}

/// Whether `listing`, a text in the form of `/proc/locks`, holds a lock under the ID `process` that
/// no text of `descriptors`, each in the form of a descriptor's `fdinfo`, holds: a lock that the
/// process took through a description it has since closed, which stands on in the copy a forked
/// child holds until its exec. The kernel lists a lock under the ID of the process that took it,
/// and a descriptor's `fdinfo` holds a `lock:` line for each lock of its description. Each such
/// line answers for one listed lock of its file, so of two locks on one file with one held here
/// the other counts.
pub(crate) fn copied(listing: &str, descriptors: &[&str], process: &str) -> bool {
    let mut taken: Vec<&str> = taken(listing, process).collect();
    let held = descriptors
        .iter()
        .flat_map(|text| text.lines())
        .filter_map(|line| line.strip_prefix("lock:"))
        .flat_map(|line| self::taken(line, process));
    for file in held {
        if let Some(at) = taken.iter().position(|other| *other == file) {
            taken.swap_remove(at);
        }
    }
    !taken.is_empty()
}

/// The file, `MAJOR:MINOR:INODE`, of each lock that a line of `listing` states under the ID
/// `process`: a line of the form `1: FLOCK  ADVISORY  WRITE 4242 103:01:77 0 EOF`. A waiter's line,
/// which holds `->` ahead of the lock's kind, states no lock.
fn taken<'a>(listing: &'a str, process: &'a str) -> impl Iterator<Item = &'a str> {
    listing.lines().filter_map(move |line| {
        let mut words = line.split_ascii_whitespace().skip(4);
        (words.next()? == process).then(|| words.next())?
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
