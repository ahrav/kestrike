//! The watch poll schedule: one fetch at a time, each followed by a pause
//! of at least the interval and at least four times the fetch. The poller
//! thread owns the history and derives every snapshot it fetches, so the
//! terminal loop only swaps results in.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender};
use std::time::{Duration, Instant, SystemTime};

use crate::history::History;
use crate::snapshot::Snapshot;
use crate::state::derived::Derived;

/// One poller result: the derived snapshot or the fetch error, how long
/// the fetch took, and the host's clocks when it returned.
pub struct Fetch {
    pub result: Result<Arc<Derived>, String>,
    /// How long the fetch took by [`Clocks::since`], time the machine slept
    /// during it included. The age of its snapshot counts it.
    pub elapsed: Duration,
    /// How long the fetch took on the monotonic clock. The next wait is
    /// sized by it: a machine that slept asked nothing of the source.
    pub awake: Duration,
    pub completed: Clocks,
}

impl Fetch {
    /// A result whose fetch returned now and took `elapsed` awake.
    pub fn now(result: Result<Arc<Derived>, String>, elapsed: Duration) -> Self {
        Self {
            result,
            elapsed,
            awake: elapsed,
            completed: Clocks::now(),
        }
    }
}

/// The pause after a fetch that took `elapsed`: at least `interval`, and at
/// least four times the fetch so a slow source is polled less often.
pub fn poll_wait(interval: Duration, elapsed: Duration) -> Duration {
    interval.max(elapsed.saturating_mul(4))
}

/// The host's clocks at one moment.
#[derive(Clone, Copy)]
pub struct Clocks {
    /// Stands still while the host sleeps, on Linux and Apple targets.
    pub awake: Instant,
    /// The time since the host started: goes on while the host sleeps, and
    /// nobody sets it. `None` where the system has no such clock known here, or
    /// the read of it failed.
    pub boot: Option<Duration>,
    /// The wall clock: goes on while the host sleeps, and can be set.
    pub wall: SystemTime,
}

impl Clocks {
    pub fn now() -> Self {
        Self {
            awake: Instant::now(),
            boot: since_boot(),
            wall: SystemTime::now(),
        }
    }

    /// The time from `then` to this reading. Where both have the boot clock it
    /// is the time by that one, so a sleep of the host counts and a step of the
    /// wall clock does not. Else it is the larger of the time awake and the time
    /// by the wall clock, and a forward step of that one counts as time.
    pub fn since(&self, then: &Self) -> Duration {
        match (then.boot, self.boot) {
            (Some(then), Some(now)) => now.saturating_sub(then),
            _ => (self.awake.saturating_duration_since(then.awake))
                .max(self.wall.duration_since(then.wall).unwrap_or_default()),
        }
    }
}

/// The time since the host started, its sleep included: `CLOCK_BOOTTIME` on
/// Linux, and `CLOCK_MONOTONIC_RAW` on Apple's systems, where that clock goes on
/// during a sleep and `Instant` does not. `None` where the clock cannot be read.
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
fn since_boot() -> Option<Duration> {
    #[cfg(target_os = "linux")]
    const BOOT: libc::clockid_t = libc::CLOCK_BOOTTIME;
    #[cfg(target_vendor = "apple")]
    const BOOT: libc::clockid_t = libc::CLOCK_MONOTONIC_RAW;
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `time` is a valid `timespec` that the call writes.
    if unsafe { libc::clock_gettime(BOOT, &raw mut time) } != 0 {
        return None;
    }
    let seconds = u64::try_from(time.tv_sec).ok()?;
    let nanos = u32::try_from(time.tv_nsec).ok()?;
    Some(Duration::new(seconds, nanos))
}

/// `None`: no clock of this system is known here to go on during a sleep and to
/// be set by nobody.
#[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
fn since_boot() -> Option<Duration> {
    None
}

/// What is left at `now` of the pause that began at `began`, after a fetch that
/// took `elapsed`; `None` once it is over. The pause is [`poll_wait`] of
/// `interval`, or four times the fetch alone once a refresh is `asked`. The
/// four-fetch floor counts the time awake, and the interval [`Clocks::since`]:
/// where there is no boot clock, a forward step of the wall clock ends it early.
fn left(
    interval: Duration,
    elapsed: Duration,
    asked: bool,
    began: &Clocks,
    now: &Clocks,
) -> Option<Duration> {
    let awake = now.awake.saturating_duration_since(began.awake);
    let floor = poll_wait(Duration::ZERO, elapsed).checked_sub(awake);
    let left = if asked {
        floor
    } else {
        floor.max(poll_wait(interval, elapsed).checked_sub(now.since(began)))
    };
    left.filter(|left| !left.is_zero())
}

/// Waits after a fetch that took `elapsed` until nothing is [`left`] of the
/// pause. A request that arrives on `requested` counts as `asked`. The clocks
/// are read at least once a second, since the wait itself can stand still while
/// the host sleeps. Returns `false` when every request sender is gone.
pub fn pause(
    requested: &Receiver<Instant>,
    interval: Duration,
    elapsed: Duration,
    asked: bool,
) -> bool {
    let began = Clocks::now();
    let mut asked = asked;
    loop {
        let Some(left) = left(interval, elapsed, asked, &began, &Clocks::now()) else {
            return true;
        };
        match requested.recv_timeout(left.min(Duration::from_secs(1))) {
            Ok(_) => asked = true,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return false,
        }
    }
}

/// Runs the watch poller until either channel closes: fetches with
/// `fetch`, derives each snapshot against `history` with
/// [`Derived::observe`], sends each result through `wrap` on `results`,
/// and pauses with [`pause`]. A result's completion time is when its fetch
/// returned, before the derivation. A refresh request on `requested` made
/// before a fetch returned is answered by it and leaves the channel before
/// the derivation; a later one, including one made during the derivation
/// or while the send waits for room, shortens the next pause. A result's
/// fetch time is the one of [`Clocks::since`], so time the machine slept
/// during it counts there; the pause behind it is sized by the monotonic
/// reading alone.
pub fn poll<E>(
    fetch: impl FnMut() -> Result<Snapshot, String>,
    history: History,
    results: &SyncSender<E>,
    wrap: impl Fn(Fetch) -> E,
    requested: &Receiver<Instant>,
    interval: Duration,
) {
    poll_on(
        Clocks::now,
        fetch,
        history,
        results,
        wrap,
        requested,
        interval,
    );
}

/// [`poll`] with the clocks around each fetch read by `clock`.
fn poll_on<E>(
    clock: impl Fn() -> Clocks,
    mut fetch: impl FnMut() -> Result<Snapshot, String>,
    mut history: History,
    results: &SyncSender<E>,
    wrap: impl Fn(Fetch) -> E,
    requested: &Receiver<Instant>,
    interval: Duration,
) {
    loop {
        let started = clock();
        let fetched = fetch();
        let returned = clock();
        let awake = (returned.awake).saturating_duration_since(started.awake);
        let mut asked = false;
        while let Ok(at) = requested.try_recv() {
            asked |= at > returned.awake;
        }
        let result = fetched.map(|snapshot| Arc::new(Derived::observe(snapshot, &mut history)));
        let done = Fetch {
            result,
            elapsed: returned.since(&started),
            awake,
            completed: returned,
        };
        if results.send(wrap(done)).is_err() || !pause(requested, interval, awake, asked) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reading `passed` later, on a host that stays awake and whose clocks
    /// nobody sets.
    impl std::ops::Add<Duration> for Clocks {
        type Output = Self;

        fn add(self, passed: Duration) -> Self {
            Self {
                awake: self.awake + passed,
                boot: self.boot.map(|boot| boot + passed),
                wall: self.wall + passed,
            }
        }
    }

    /// The reading `passed` earlier, on such a host. A host that started later
    /// than that has no time of its boot clock to give, and the two others stand
    /// for it.
    impl std::ops::Sub<Duration> for Clocks {
        type Output = Self;

        fn sub(self, passed: Duration) -> Self {
            Self {
                awake: self.awake - passed,
                boot: self.boot.and_then(|boot| boot.checked_sub(passed)),
                wall: self.wall - passed,
            }
        }
    }

    #[test]
    fn the_poll_waits_for_the_interval_or_four_fetches_whichever_is_longer() {
        let second = Duration::from_secs(1);
        assert_eq!(poll_wait(15 * second, 2 * second), 15 * second);
        assert_eq!(poll_wait(15 * second, 10 * second), 40 * second);
        assert_eq!(poll_wait(second, Duration::MAX), Duration::MAX);
    }

    #[test]
    fn a_refresh_request_cuts_the_pause_to_four_fetches_and_a_closed_channel_ends_it() {
        let (refresh, requested) = std::sync::mpsc::sync_channel(1);
        refresh.send(Instant::now()).unwrap();
        let started = Instant::now();
        assert!(pause(
            &requested,
            Duration::from_secs(600),
            Duration::from_millis(10),
            false
        ));
        let waited = started.elapsed();
        assert!(waited >= Duration::from_millis(40), "{waited:?}");
        assert!(waited < Duration::from_secs(5), "{waited:?}");
        let started = Instant::now();
        assert!(pause(
            &requested,
            Duration::from_millis(10),
            Duration::from_millis(15),
            false
        ));
        assert!(started.elapsed() >= Duration::from_millis(60));
        drop(refresh);
        assert!(!pause(
            &requested,
            Duration::from_secs(600),
            Duration::ZERO,
            false
        ));
    }

    /// What happens to a host 10 s into a pause, in seconds.
    #[derive(Clone, Copy, Debug, Default)]
    struct Event {
        sleeps: u64,
        /// The wall clock is set forward, or back where this is negative.
        set: i64,
    }

    /// The seconds that the host is awake in a pause of `interval` behind a
    /// fetch of `fetch` seconds, read each second, where `event` happens to it.
    /// `boot` says whether the first reading has the boot clock, and whether each
    /// later one has. `None` for a pause that an hour does not end.
    fn awake_in_pause(
        interval: u64,
        fetch: u64,
        asked: bool,
        boot: [bool; 2],
        event: Event,
    ) -> Option<u64> {
        let (interval, fetch) = (Duration::from_secs(interval), Duration::from_secs(fetch));
        let start = Clocks::now();
        let at = |awake: u64| {
            let (slept, set) = if awake < 10 {
                (0, 0)
            } else {
                (event.sleeps, event.set)
            };
            let passed = Duration::from_secs(awake + slept);
            let wall = start.wall + Duration::from_secs(10_000) + passed;
            Clocks {
                awake: start.awake + Duration::from_secs(awake),
                boot: boot[usize::from(awake > 0)].then_some(Duration::from_secs(50_000) + passed),
                wall: if set < 0 {
                    wall - Duration::from_secs(set.unsigned_abs())
                } else {
                    wall + Duration::from_secs(set.unsigned_abs())
                },
            }
        };
        let left = |awake| left(interval, fetch, asked, &at(0), &at(awake));
        (0..3_600).find(|&awake| left(awake).is_none())
    }

    /// A pause of 300 s behind a fetch of 1 s, in which the wall clock is set or
    /// the host sleeps, or both. Rejects an interval that ends with a forward step
    /// of the wall clock, one that does not count the time asleep or loses it with
    /// a step back, and a floor of four fetches that counts a step or a sleep.
    /// Without a boot clock the larger of the two other readings counts, so a sleep
    /// still does, and a forward step ends the pause. So it is where one of the two
    /// readings has that clock and the other has not: rejects a time of none there,
    /// with which a pause never ends, and the one reading taken for the time.
    #[test]
    fn a_step_of_the_wall_clock_leaves_the_pause_whole_and_a_sleep_counts() {
        let event = |sleeps, set| Event { sleeps, set };
        let (both, none) = ([true; 2], [false; 2]);
        let (first, later) = ([true, false], [false, true]);
        for (fetch, asked, boot, event, awake) in [
            (1, false, both, event(0, 0), 300),
            (1, false, both, event(0, 300), 300),
            (1, false, both, event(0, 86_400), 300),
            (1, false, both, event(0, -300), 300),
            (1, false, both, event(200, 0), 100),
            (1, false, both, event(200, 50), 100),
            (1, false, both, event(200, -86_400), 100),
            (1, false, both, event(3_600, 0), 10),
            (100, false, both, event(0, 300), 400),
            (100, false, both, event(3_600, 300), 400),
            (20, true, both, event(3_600, 300), 80),
            (1, false, none, event(0, 0), 300),
            (1, false, none, event(200, 0), 100),
            (1, false, none, event(0, -300), 300),
            (1, false, none, event(0, 300), 10),
            (100, false, none, event(0, 50), 400),
            (1, false, first, event(200, 0), 100),
            (1, false, first, event(0, 300), 10),
            (100, false, first, event(0, 50), 400),
            (100, true, first, event(0, 50), 400),
            (1, false, later, event(200, 0), 100),
            (1, false, later, event(0, 300), 10),
            (100, false, later, event(0, 50), 400),
            (100, true, later, event(0, 50), 400),
        ] {
            assert_eq!(
                awake_in_pause(300, fetch, asked, boot, event),
                Some(awake),
                "fetch {fetch}, asked {asked}, boot clock {boot:?}, {event:?}"
            );
        }
    }

    /// The kernel gives the time since its start, its sleep included, in whole
    /// seconds rounded up through a call of its own. Rejects a reading of the wall
    /// clock, and none where the kernel gives one to the case itself. On a host
    /// that has not slept the monotonic clock reads the same, and the case does not
    /// tell the two apart. Where the kernel refuses that clock there is no reading,
    /// and nothing to hold.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_pause_reads_the_time_since_the_host_started() {
        let uptime = || {
            // SAFETY: the zero of each member of `sysinfo` is a value of its type.
            let mut info: libc::sysinfo = unsafe { std::mem::zeroed() };
            // SAFETY: `info` is a valid `sysinfo` that the call writes.
            assert_eq!(unsafe { libc::sysinfo(&raw mut info) }, 0);
            Duration::from_secs(u64::try_from(info.uptime).unwrap())
        };
        let before = uptime();
        let read = Clocks::now().boot;
        let after = uptime();
        // SAFETY: a null result pointer asks for nothing to be written.
        if unsafe { libc::clock_getres(libc::CLOCK_BOOTTIME, std::ptr::null_mut()) } != 0 {
            assert_eq!(read, None);
            return;
        }
        let read = read.unwrap();
        assert!(
            before <= read + Duration::from_secs(1) && read <= after,
            "{before:?} {read:?} {after:?}"
        );
    }

    /// A request made during the fetch is answered by it and leaves the
    /// one-slot channel before the derivation, so a request made during
    /// the derivation is queued and cuts the next pause.
    #[test]
    fn a_refresh_asked_during_the_derivation_cuts_the_next_pause() {
        use std::os::unix::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!(
            "campaign-monitor-poll-derive-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("history.jsonl");
        let holder = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .mode(0o600)
            .open(dir.join("history.jsonl.lock"))
            .unwrap();
        holder.lock().unwrap();
        let (snapshots, received) = std::sync::mpsc::sync_channel(1);
        let (refresh, requested) = std::sync::mpsc::sync_channel(1);
        let fetches = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = fetches.clone();
        let mut during_fetch = Some(refresh.clone());
        let history = History::open(&path).unwrap();
        let poller = std::thread::spawn(move || {
            poll(
                || {
                    counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    // The sender is dropped after the first fetch, so closing
                    // the test's sender ends the poller.
                    if let Some(sender) = during_fetch.take() {
                        sender.send(Instant::now()).unwrap();
                    }
                    Ok(crate::state::tests::parsed(serde_json::json!({})))
                },
                history,
                &snapshots,
                |fetch| fetch,
                &requested,
                Duration::from_secs(600),
            );
        });
        let count = || fetches.load(std::sync::atomic::Ordering::SeqCst);
        while count() < 1 {
            std::thread::sleep(Duration::from_millis(5));
        }
        // The fetch returned and the derivation waits for the history lock.
        std::thread::sleep(Duration::from_millis(200));
        assert!(
            refresh.try_send(Instant::now()).is_ok(),
            "the request made during the fetch still holds the slot"
        );
        holder.unlock().unwrap();
        received.recv_timeout(Duration::from_secs(5)).unwrap();
        received.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(count(), 2);
        drop(received);
        drop(refresh);
        poller.join().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A fetch of two seconds awake, in which the host sleeps, or its wall clock
    /// is set forward or back. Rejects a fetch time that counts a step of the
    /// wall clock, or that loses a sleep with a step back. The time awake, by
    /// which the next wait is sized, is the same in each.
    #[test]
    fn a_fetch_takes_the_time_asleep_and_no_step_of_the_wall_clock() {
        let seconds = Duration::from_secs;
        for (slept, forward, back, took) in [
            (0, 0, 0, 2),
            (0, 300, 0, 2),
            (0, 0, 300, 2),
            (600, 0, 0, 602),
            (600, 300, 0, 602),
            (600, 0, 86_400, 602),
        ] {
            let (results, received) = std::sync::mpsc::sync_channel(1);
            // Without a sender the poller ends at its first pause.
            let (_, requested) = std::sync::mpsc::sync_channel(1);
            let mut start = Clocks::now();
            start.boot = Some(seconds(50_000));
            let fetched = std::cell::Cell::new(false);
            let clock = || {
                let mut read = start;
                if fetched.get() {
                    read = start + seconds(2 + slept);
                    read.awake = start.awake + seconds(2);
                    read.wall = read.wall + seconds(forward) - seconds(back);
                }
                read
            };
            let fetch = || {
                fetched.set(true);
                Err("no source".into())
            };
            let history = History::in_memory();
            poll_on(
                clock,
                fetch,
                history,
                &results,
                |fetch| fetch,
                &requested,
                Duration::ZERO,
            );
            let fetch: Fetch = received.try_recv().unwrap();
            assert_eq!(
                (fetch.elapsed, fetch.awake),
                (seconds(took), seconds(2)),
                "slept {slept}, set forward {forward}, set back {back}"
            );
        }
    }

    /// The machine sleeps for an hour during a fetch that then fails: the boot
    /// clock and the wall clock go an hour ahead and the monotonic clock stands
    /// still. Rejects a pace that counts the sleep as time of the fetch, which
    /// holds the next fetch and `STALE` back for hours, a refresh included,
    /// and a fetch time without the sleep, which the age needs.
    #[test]
    fn a_refresh_behind_a_fetch_the_machine_slept_through_starts_the_next_one() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let (snapshots, received) = std::sync::mpsc::sync_channel(1);
        let (refresh, requested) = std::sync::mpsc::sync_channel(1);
        let poller = std::thread::spawn(move || {
            let slept = AtomicBool::new(false);
            let hour = Duration::from_secs(3_600);
            poll_on(
                || {
                    let mut read = Clocks::now();
                    if slept.load(Ordering::SeqCst) {
                        let awake = read.awake;
                        read = read + hour;
                        read.awake = awake;
                    }
                    read
                },
                || {
                    slept.store(true, Ordering::SeqCst);
                    Err("the connection is dead".into())
                },
                History::in_memory(),
                &snapshots,
                |fetch| fetch,
                &requested,
                Duration::from_secs(600),
            );
        });
        let patience = Duration::from_secs(10);
        let mut app = crate::state::tests::Monitor::new();
        app.feed(
            crate::state::tests::parsed(serde_json::json!({})),
            Duration::from_millis(3),
        );
        let failed = received.recv_timeout(patience).unwrap();
        let counted = failed.elapsed;
        app.apply(failed);
        let (_, stale) = app.age(Clocks::now() + Duration::from_secs(60)).unwrap();
        refresh.send(Instant::now()).unwrap();
        let fetched_again = received.recv_timeout(patience).is_ok();
        drop(received);
        drop(refresh);
        poller.join().unwrap();
        assert!(
            stale && fetched_again,
            "60 s later at a 15 s interval: stale {stale}; fetched again within 10 s of the \
             refresh: {fetched_again}"
        );
        assert!(
            counted >= Duration::from_secs(3_600),
            "a snapshot's age counts the sleep: {counted:?}"
        );
    }

    #[test]
    fn a_refresh_asked_during_a_blocked_send_cuts_the_next_pause() {
        let (snapshots, received) = std::sync::mpsc::sync_channel(1);
        let (refresh, requested) = std::sync::mpsc::sync_channel(1);
        let fetches = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = fetches.clone();
        let poller = std::thread::spawn(move || {
            poll(
                || {
                    counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    Err("no source".into())
                },
                History::in_memory(),
                &snapshots,
                |fetch| fetch,
                &requested,
                Duration::from_secs(600),
            );
        });
        let count = || fetches.load(std::sync::atomic::Ordering::SeqCst);
        while count() < 1 {
            std::thread::sleep(Duration::from_millis(5));
        }
        // A refresh ends the first pause; the second result then waits on a
        // full buffer, and a refresh asked during that wait must survive it.
        refresh.send(Instant::now()).unwrap();
        while count() < 2 {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(20));
        refresh.send(Instant::now()).unwrap();
        assert!(received.recv().unwrap().result.is_err());
        received.recv_timeout(Duration::from_secs(5)).unwrap();
        received.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(count(), 3);
        drop(received);
        drop(refresh);
        poller.join().unwrap();
    }
}
