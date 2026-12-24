//! What both cases of the pair stand on and print through.
//!
//! A run is a function generic over the native layer, so the scripted layer holds each line's form and the ignored
//! cases run the same function over the library. It takes its time from a clock the caller gives and hands each
//! line, whole, to the caller's sink: the ignored cases write each line as it is formed, so a run that is killed
//! or stalls has printed everything up to there, and count each line whose write failed, which fails the case.

use std::time::Duration;

use super::super::super::disk::SpdkConfig;
use crate::bind::{Host, OwnerLock};
use crate::native::ArenaRegistration;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{BufferArena, ReservationLimits};

/// The host, its owner lock over the bound volume, the arena and the registration a run's controller is leased
/// from.
pub(super) struct Station<'r, 'a, 'l> {
    pub(super) host: &'r Host,
    pub(super) lock: &'l OwnerLock,
    pub(super) arena: &'a BufferArena<TestPlatform>,
    pub(super) registration: ArenaRegistration<'a>,
    pub(super) config: SpdkConfig,
    pub(super) limits: ReservationLimits,
}

/// What a run prints through and reads its time from.
pub(super) struct Console<'c> {
    /// The wall clock at the run's start, in milliseconds since the Unix epoch: the run's first line carries it,
    /// and each later line that carries a time gives the milliseconds since the start. Their sum places the lines
    /// of two hosts on one axis to within the difference of the hosts' wall clocks, which no line bounds.
    pub(super) unix_ms: u128,
    /// The time since the run's start.
    pub(super) clock: &'c mut dyn FnMut() -> Duration,
    pub(super) say: &'c mut dyn FnMut(String),
}

impl Console<'_> {
    /// The milliseconds since the run's start.
    pub(super) fn ms(&mut self) -> u128 {
        (self.clock)().as_millis()
    }

    pub(super) fn say(&mut self, line: String) {
        (self.say)(line);
    }
}

/// The reservation limits both cases attach under: room for eight registrant rows in a Report, so the rows of
/// both hosts and of earlier runs on the volume print, and the two reservation commands a table keeps.
pub(super) fn limits() -> ReservationLimits {
    ReservationLimits::new(8, 2, 10, 10).expect("limits within the validated ranges")
}

/// A run's start on a device, read once on both of the process's clocks: the monotonic one each later line's time
/// counts from, and the wall clock the run's first line carries.
pub(super) struct Started {
    at: std::time::Instant,
    unix_ms: u128,
}

impl Started {
    /// Reads both clocks. An ignored case reads them ahead of the environment's initialization, which opens the
    /// bound function, so the times of its lines count from ahead of that step.
    pub(super) fn now() -> Self {
        let unix_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis());
        Self {
            at: std::time::Instant::now(),
            unix_ms,
        }
    }
}

/// Runs `run` with a console over the clocks of `started` that writes each line, whole, to `out` as it is formed,
/// and returns what `run` gave with the number of lines whose write failed. Such a line is dropped, so a closed
/// or full stream never unwinds a run that holds a controller, and it is counted, so its caller fails the case
/// behind the detach: a run whose lines did not all reach the stream has not printed its observation.
pub(super) fn written<T>(
    started: &Started,
    mut out: impl std::io::Write,
    run: impl FnOnce(&mut Console<'_>) -> T,
) -> (T, u64) {
    let mut clock = || started.at.elapsed();
    let mut dropped = 0;
    let mut say = |mut line: String| {
        line.push('\n');
        dropped += u64::from(out.write_all(line.as_bytes()).is_err());
    };
    let ran = run(&mut Console {
        unix_ms: started.unix_ms,
        clock: &mut clock,
        say: &mut say,
    });
    (ran, dropped)
}

/// [`written`] over a duplicate of this process's descriptor 2, taken here, ahead of `run`, with SIGXFSZ blocked on
/// the calling thread from here to the thread's end. A write through the duplicate returns the kernel's error, so
/// a descriptor that takes no line is counted; standard error's own handle returns success for a descriptor that
/// is not open for writing, and a line said through it would be dropped uncounted. A write that starts at the
/// process's file-size limit fails as a write as well, which the count takes, where the signal's default would
/// end the process with its controller attached. The signal such a write raised stays pending on the thread, so
/// nothing unblocks it.
///
/// # Panics
///
/// Where descriptor 2 cannot be duplicated, because it is closed or the process has no descriptor left, or the
/// thread's mask does not take the signal: both ahead of `run`, so with nothing a run attaches.
pub(super) fn on_stderr<T>(started: &Started, run: impl FnOnce(&mut Console<'_>) -> T) -> (T, u64) {
    use std::os::fd::AsFd;
    let duplicate = (std::io::stderr().as_fd().try_clone_to_owned())
        .expect("descriptor 2 is duplicated ahead of the run");
    // SAFETY: the set is this frame's own and `sigemptyset` initializes it before it is read; the call changes
    // the calling thread's signal mask and nothing else.
    let blocked = unsafe {
        let mut set = std::mem::zeroed::<libc::sigset_t>();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGXFSZ);
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut())
    };
    assert_eq!(blocked, 0, "the thread's signal mask takes SIGXFSZ");
    written(started, std::fs::File::from(duplicate), run)
}

/// The time between two readings of a scripted console's clock.
pub(super) const STEP: Duration = Duration::from_millis(100);
/// The wall clock a scripted console starts at.
pub(super) const UNIX_MS: u128 = 1_700_000_000_000;

/// Runs `run` with a console for a scripted case and returns the lines it said. The clock reads [`STEP`] later at
/// each reading and first calls `at` with the reading's number, from 1, so a case changes its script at a reading
/// it names and a run says the same lines every time. Each line also goes to standard error, which the test
/// harness shows under `--nocapture`.
pub(super) fn scripted<T>(
    mut at: impl FnMut(u32),
    run: impl FnOnce(&mut Console<'_>) -> T,
) -> (Vec<String>, T) {
    let mut lines = Vec::new();
    let mut readings = 0;
    let mut clock = || {
        readings += 1;
        at(readings);
        STEP * readings
    };
    let mut say = |line: String| {
        eprintln!("{line}");
        lines.push(line);
    };
    let unparked = Unparked::new();
    let ran = run(&mut Console {
        unix_ms: UNIX_MS,
        clock: &mut clock,
        say: &mut say,
    });
    drop(unparked);
    (lines, ran)
}

/// While an `Unparked` lives, a park of its thread in the connect module's hold unwinds with the park's notice,
/// unless the thread had set a hold hook of its own.
pub(super) struct Unparked(bool);

impl Unparked {
    pub(super) fn new() -> Self {
        Self(super::super::super::connect::HELD.with_borrow_mut(|held| {
            let unset = held.is_none();
            if unset {
                *held = Some(Box::new(|why: &str| panic!("a scripted run parked: {why}")));
            }
            unset
        }))
    }
}

impl Drop for Unparked {
    fn drop(&mut self) {
        if self.0 {
            super::super::super::connect::HELD.take();
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Ended<T> {
    /// The thread entered the connect module's hold with the notice `why` after `detaches` scripted detach calls.
    Parked {
        why: String,
        detaches: usize,
    },
    Returned(T),
    Panicked(String),
}

/// `ended` reports the worker's first hold notification, return, or unwind.
pub(super) fn ended<T: Send + 'static>(run: impl FnOnce() -> T + Send + 'static) -> Ended<T> {
    use super::super::super::disk_tests::{Call, calls};
    let (ending, ended) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let parking = ending.clone();
        super::super::super::connect::HELD.set(Some(Box::new(move |why: &str| {
            let detaches = calls().iter().filter(|&&call| call == Call::Detach).count();
            let why = why.to_owned();
            parking.send(Ended::Parked { why, detaches }).unwrap();
        })));
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
        let ran = ran.map_or_else(
            |payload| {
                let message = payload.downcast_ref::<String>().cloned();
                let message =
                    message.or_else(|| payload.downcast_ref::<&str>().map(|&text| text.to_owned()));
                Ended::Panicked(message.unwrap_or_default())
            },
            Ended::Returned,
        );
        ending.send(ran).unwrap();
    });
    ended
        .recv_timeout(Duration::from_secs(60))
        .expect("the run parks, returns or unwinds within a minute")
}

/// A stream that takes whole lines until it is full and then fails each write as a write at the file-size limit
/// fails once SIGXFSZ is blocked.
struct Full<'k> {
    room: usize,
    kept: &'k mut Vec<u8>,
}

impl std::io::Write for Full<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.room == 0 {
            return Err(std::io::Error::from_raw_os_error(libc::EFBIG));
        }
        self.room -= 1;
        self.kept.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A line whose write fails is dropped and counted, each line that is written reaches the stream whole in one
/// write, and the run goes on to its end either way.
#[test]
fn a_line_whose_write_fails_is_dropped_and_counted_and_the_run_goes_on() {
    let mut kept = Vec::new();
    let out = Full {
        room: 2,
        kept: &mut kept,
    };
    let (said, dropped) = written(&Started::now(), out, |console| {
        for line in ["one", "two", "three", "four"] {
            console.say(line.to_owned());
        }
        4
    });
    assert_eq!((said, dropped), (4, 2), "two lines found the stream full");
    assert_eq!(kept, b"one\ntwo\n");
}

/// The console over standard error leaves SIGXFSZ blocked on the thread that ran it, so a write at the file-size
/// limit fails as a write and is counted. The case runs the console on a thread of its own: the mask is that
/// thread's alone and ends with it. A thread starts with its creator's mask, and a runner may hand down one that
/// blocks the signal, so the thread unblocks it ahead of its baseline.
#[test]
fn the_console_over_standard_error_leaves_the_file_size_signal_blocked_on_its_thread() {
    let blocked = || {
        // SAFETY: reads the calling thread's signal mask into a set of this frame and changes nothing.
        unsafe {
            let mut mask = std::mem::zeroed::<libc::sigset_t>();
            let read = libc::pthread_sigmask(libc::SIG_BLOCK, std::ptr::null(), &mut mask);
            assert_eq!(read, 0);
            libc::sigismember(&mask, libc::SIGXFSZ) == 1
        }
    };
    let (before, ((), dropped), after) = std::thread::spawn(move || {
        let signal = crate::net::serving::only(libc::SIGXFSZ);
        // SAFETY: `signal` is an initialized set, a null old mask is valid, and the call changes the mask of this
        // thread alone, which holds no pending signal.
        let unblocked =
            unsafe { libc::pthread_sigmask(libc::SIG_UNBLOCK, &signal, std::ptr::null_mut()) };
        assert_eq!(unblocked, 0);
        let before = blocked();
        (before, on_stderr(&Started::now(), |_| {}), blocked())
    })
    .join()
    .unwrap();
    assert!(
        !before,
        "premise: the thread unblocked SIGXFSZ ahead of the console"
    );
    assert!(after, "the console blocked SIGXFSZ on its thread");
    assert_eq!(dropped, 0, "a run that says nothing drops nothing");
}

/// A line that descriptor 2 does not take is dropped and counted over standard error itself. The descriptor is
/// open for reading alone, which standard error's own handle writes to with no error: only a write through the
/// console's duplicate of it fails. The case runs in a process of its own, since descriptor 2 is the whole
/// process's.
#[test]
fn a_line_that_descriptor_2_does_not_take_is_counted_over_standard_error() {
    let tests = "storage::device::spdk::hardware_tests::pair::station";
    let name = "a_line_that_descriptor_2_does_not_take_is_counted_over_standard_error";
    crate::exact_child::run(
        &format!("{tests}::{name}"),
        Duration::from_secs(120),
        || {
            use std::os::fd::AsFd;
            let reading = std::fs::File::open("/dev/null").unwrap();
            let ran = crate::exact_child::on_standard_error(reading.as_fd(), || {
                on_stderr(&Started::now(), |console| {
                    console.say("one".to_owned());
                    console.say("two".to_owned());
                })
            });
            let ((), dropped) = ran.expect("the console's run returns");
            assert_eq!(dropped, 2, "neither line reached the descriptor");
        },
    );
}

#[test]
fn a_scripted_run_that_parks_with_no_hook_of_its_own_unwinds_with_the_park_s_notice() {
    let parked = std::thread::spawn(|| {
        scripted::<()>(
            |_| {},
            |_| super::super::super::connect::hold("a planted park"),
        );
    })
    .join();
    let unwound = parked.expect_err("a park of a scripted run unwinds");
    assert_eq!(
        unwound.downcast_ref::<String>().map(String::as_str),
        Some("a scripted run parked: a planted park")
    );
    assert!(
        super::super::super::connect::HELD.take().is_none(),
        "the run's own thread keeps no hook of the case's"
    );
}
