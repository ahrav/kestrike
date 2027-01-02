//! These tests bound tick duration across disk counts when every store read fails, and hold the wait between two
//! ticks to its deadline and to a stop that comes inside a sleep.

use std::cell::Cell;

use super::*;

const TICK_US: u64 = 1_000_000;
/// `store-unread` fires on the sixth consecutive unread status.
const STATUSES: usize = 6;

/// Each `Fault::Transport` from `get` costs the second field, in microseconds, on the service clock.
struct Silent(Rc<Cell<u64>>, u64);

impl Exchange for Silent {
    fn get(&mut self, _: &str) -> Result<Option<Item>, Fault> {
        self.0.set(self.0.get() + self.1);
        Err(Fault::Transport)
    }

    fn write(&mut self, _: &str, _: &Write) -> Result<Version, Fault> {
        Err(Fault::Transport)
    }

    fn namespace(&self) -> Namespace {
        NAMESPACE
    }

    fn request_us(&self) -> Option<u64> {
        None
    }
}

/// Runs the service over the configuration under `scratch`, the store `table`, which answers no read, and the
/// listings of a zone with no instance and no volume, and ends the process with the run's exit code.
fn serve(
    scratch: &Path,
    table: Silent,
    clock: impl FnMut() -> std::io::Result<u64>,
    wall: impl FnMut() -> u64,
    sleep: impl FnMut(Duration),
) -> ! {
    let service = config::load(&scratch.join("config.json")).unwrap();
    let log = Log::default();
    let volumes = FakeVolumes {
        log: log.clone(),
        scratch: scratch.to_owned(),
        pause: None,
        block: None,
        relist: false,
        unlisted: false,
        uncaused: false,
    };
    let instances = FakeInstances(log, false);
    let none = || None::<CallFaults>;
    let opener = || Ok((table, none));
    let exit = run::serve(&service, opener, instances, volumes, clock, wall, sleep);
    std::process::exit(i32::from(exit.code()));
}

/// `CHILD` identifies the parent test's scratch directory.
///
/// The loop's clock is the boot clock plus two counts that this child steps. Each failed store read adds one
/// tenth of a tick ([`Silent`]). Each sleep the service asks for behind one of its first five ticks adds the
/// length asked, at the call that asks, and puts no thread to sleep: on this clock a wait between two of the six
/// ticks takes what the service asks for. All other time is the boot clock's: the service's computing, a sleep
/// or a blocked call of its own, and a thread's wait for a processor.
///
/// The run reads its wall clock once a tick, ahead of the tick's reads, so those readings count the ticks begun.
/// A sleep the service asks for once its sixth tick has begun, where it asks for any, is the thread's own, as in
/// the binary. The parent's SIGTERM comes when the host delivers it: ahead of such a sleep, inside one, or inside
/// a later tick.
#[test]
fn child() {
    let Some(scratch) = child_of("listed_disks::child") else {
        return;
    };
    let charged = Rc::new(Cell::new(0));
    let (slept_us, ticks) = (Cell::new(0), Cell::new(0));
    let clock = || {
        keep_by_tick(&scratch);
        signal::boot_us().map(|now_us| now_us + charged.get() + slept_us.get())
    };
    let wall = || {
        ticks.set(ticks.get() + 1);
        run::wall_us()
    };
    let sleep = |asked: Duration| {
        if ticks.get() < STATUSES {
            slept_us.set(slept_us.get() + u64::try_from(asked.as_micros()).unwrap());
        } else {
            std::thread::sleep(asked);
        }
    };
    let table = Silent(Rc::clone(&charged), TICK_US / 10);
    serve(&scratch, table, clock, wall, sleep);
}

/// The child of [`ticks_that_start_on_time_start_one_tick_period_apart`].
///
/// The loop's clock is a count that starts at 7 s and that this child alone steps: by 33 ms at each failed store
/// read ([`Silent`]) and, at each sleep the service asks for, by the length asked. No clock of the host stands
/// in it and no thread sleeps, so each start of the case reads the same clock. What a tick's failed reads leave
/// of its period is no whole number of sleeps of 100 ms.
///
/// Each sleep the service asks for behind its third tick raises SIGTERM on this thread. `raise` returns behind
/// the handler, so the stop flag stands when the first such sleep returns, and the run ends there or at the end
/// of that wait. A run that begins a fourth tick fails at that tick's reading of the wall clock.
#[test]
fn stepped_child() {
    let Some(scratch) = child_of("listed_disks::stepped_child") else {
        return;
    };
    let charged = Rc::new(Cell::new(0));
    let (slept_us, ticks) = (Cell::new(0), Cell::new(0));
    let clock = || {
        keep_by_tick(&scratch);
        Ok(7_000_000 + charged.get() + slept_us.get())
    };
    let wall = || {
        ticks.set(ticks.get() + 1);
        assert!(ticks.get() <= 3, "a fourth tick began behind the stop");
        run::wall_us()
    };
    let sleep = |asked: Duration| {
        slept_us.set(slept_us.get() + u64::try_from(asked.as_micros()).unwrap());
        if ticks.get() == 3 {
            // SAFETY: `serve` installs the stop handler ahead of its first tick, and the handler only stores to
            // an atomic.
            assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
        }
    };
    let table = Silent(Rc::clone(&charged), 33_000);
    serve(&scratch, table, clock, wall, sleep);
}

/// The child of [`a_stop_that_comes_inside_a_sleep_ends_the_wait`]: one call of `signal::wait_until`, 250 ms
/// ahead of its deadline, whose first sleep raises SIGTERM on this thread. `raise` returns behind the handler,
/// so the stop flag stands when that sleep returns. A second reading of the clock fails the case, and so does a
/// second sleep.
#[test]
fn stopped_child() {
    if child_of("listed_disks::stopped_child").is_none() {
        return;
    }
    signal::install().unwrap();
    let (read, slept) = (Cell::new(false), Cell::new(false));
    let clock = || {
        assert!(!read.replace(true), "the wait read its clock a second time");
        Ok(7_000_000)
    };
    let sleep = |_: Duration| {
        assert!(!slept.replace(true), "the wait asked for a second sleep");
        // SAFETY: `install` put the stop handler in place, and the handler only stores to an atomic.
        assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
    };
    let stopped = signal::wait_until(7_250_000, clock, sleep).unwrap();
    assert!(slept.get(), "the wait asked for no sleep, so no stop came");
    assert!(stopped, "the wait answered as at its deadline");
}

/// Starts the child case `child` of this module over a scratch directory whose directory file lists `disks`
/// disks, with a tick period of `TICK_US`.
fn start(child: &str, disks: usize) -> (Scratch, ServiceChild) {
    let scratch = Scratch::new(&format!("listed-disks-{disks}"));
    let config = scratch.config(|config| {
        config["tick_us"] = json!(TICK_US);
    });
    scratch.directory(|directory| {
        let disk = |at: usize| {
            let volume = format!("vol-{at:08x}");
            json!({ "host": 11 + at % 2, "volume": volume, "reach": "instance", "units": 66 })
        };
        directory["format"] = json!(3);
        directory["disks"] = (0..disks).map(disk).collect();
    });
    let init = command("init", &config);
    assert_eq!(init.status.code(), Some(0), "{}", stderr(&init));
    let stdout = fs::File::create(scratch.path().join("stdout")).unwrap();
    let stderr = fs::File::create(scratch.path().join("stderr")).unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .arg(format!("listed_disks::{child}"))
        .args(["--exact", "--nocapture", "--test-threads", "1"])
        .env(CHILD, scratch.path())
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr));
    let child = ServiceChild(command.spawn().unwrap());
    (scratch, child)
}

/// Each of a run's first six ticks ends within `TICK_US` of its start on the loop's clock for 0, 64 and 4,096
/// listed disks, and the sixth tick's `ended_us` stands within six tick periods of the loop's own start, the
/// first reading of its clock. The loop reads `ended_us` ahead of the tick's publication, so neither bound reads
/// the time a publication takes: a publication of one of the first five ticks that runs past the tick's
/// deadline delays each later tick, and the sixth publication stands behind both readings.
///
/// The loop's clock is the one [`child`] reads. Two things on it are stepped and take no real time: the charge
/// of each failed store read, a tenth of a tick, and each sleep the service asks for between two of the six
/// ticks, by the length asked. No thread sleeps in those waits, so a wake that the host delivers late lengthens
/// none of them. Nothing else is stepped, and all the service does counts: a tick has its period, less the
/// charge of its store reads, for its computing, and time that passes between two ticks behind a tick's deadline
/// delays each later status. A thread's wait for a processor still counts against the tick and against the run,
/// so a host that takes more than that room from the service turns the case red with no fault of the service.
///
/// The tick's own bound turns away a service whose tick reads the store once for each listed disk, or computes,
/// sleeps or stays blocked past the end of its period ahead of its reading of `ended_us`. The bound on the sixth
/// tick turns away a service whose ticks each stay inside their period and start late: its wait asks for more
/// than is left to the deadline, or it works or sleeps between two ticks past the end of the period, and the
/// late starts of the run add up to more than a period less the sixth tick's span. A deadline that stands
/// further out by less than that room passes here, and [`ticks_that_start_on_time_start_one_tick_period_apart`]
/// turns it away. A service whose wait never ends, or whose run ends ahead of its sixth status, prints too few
/// statuses, and the poll names what it saw ([`await_line_of`]).
#[test]
fn a_tick_under_a_store_that_answers_no_read_stays_inside_its_period_whatever_the_list_holds() {
    let runs = [0, 64, 4096].map(|disks| (disks, start("child", disks)));
    for (disks, (scratch, mut child)) in runs {
        await_line_of(&scratch, Some(&mut child), STATUSES - 1, |_| true);
        child.signal(libc::SIGTERM);
        let code = exit_code(&mut child);
        let log = fs::read_to_string(scratch.path().join("stderr")).unwrap();
        assert_eq!(code, Some(0), "{disks} listed disks: {log}");
        for at in 0..STATUSES {
            let document = document_at(&scratch, at);
            let micros = |field: &str| document[field].as_u64().unwrap();
            let took_us = micros("ended_us") - micros("observed_us");
            assert!(
                took_us <= TICK_US,
                "{disks} listed disks: the tick took {took_us} us on the loop's clock, longer than tick_us \
                 ({TICK_US} us)"
            );
            assert_eq!(
                document["part"]["blockers"]["store-unavailable"],
                json!(2),
                "{disks} listed disks: {document}"
            );
        }
        let sixth = document_at(&scratch, STATUSES - 1);
        let ended_us = sixth["ended_us"].as_u64().unwrap();
        assert!(
            ended_us <= STATUSES as u64 * TICK_US,
            "{disks} listed disks: the sixth tick ended {ended_us} us behind the loop's start"
        );
    }
}

/// Two ticks that start on time start one tick period apart, to the microsecond: the deadline of the wait
/// behind a tick is that tick's start plus the period, on a clock whose first reading is not 0.
///
/// The clock is the one [`stepped_child`] steps, so the three starts are the same at every run: each tick ends
/// two failed store reads into its period, and the wait behind it asks for the rest, which ends in a sleep
/// shorter than 100 ms. A run whose deadline stands 80 ms further out behind each tick whose census read failed
/// starts its second tick 80 ms late here, and a run whose wait asks for 100 ms each time starts it late by what
/// its last sleep asks too much. The run exits 0 behind three statuses: its stop comes inside a sleep of the
/// wait behind the third tick.
#[test]
fn ticks_that_start_on_time_start_one_tick_period_apart() {
    let (scratch, mut child) = start("stepped_child", 0);
    let code = exit_code(&mut child);
    let log = fs::read_to_string(scratch.path().join("stderr")).unwrap();
    assert_eq!(code, Some(0), "{log}");
    let starts: Vec<u64> = (0..status_lines(&scratch).len())
        .map(|at| document_at(&scratch, at)["observed_us"].as_u64().unwrap())
        .collect();
    assert_eq!(starts, [0, TICK_US, 2 * TICK_US], "{log}");
}

/// A stop that comes inside a sleep ends the wait: `signal::wait_until` answers `Ok(true)` behind that sleep,
/// with no further reading of its clock and no further sleep. The stop flag is the process's and stays set, so
/// the wait runs in a process of its own ([`stopped_child`]), where the sleep it is given raises the stop, and
/// no signal is timed against a run. A wait that asks for the stop at its entry alone reads its clock again
/// behind that sleep.
#[test]
fn a_stop_that_comes_inside_a_sleep_ends_the_wait() {
    let scratch = Scratch::new("stopped-wait");
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "listed_disks::stopped_child",
            "--exact",
            "--nocapture",
            "--test-threads",
            "1",
        ])
        .env(CHILD, scratch.path())
        .output()
        .unwrap();
    let printed = String::from_utf8_lossy(&output.stdout);
    let code = output.status.code();
    assert_eq!(code, Some(0), "{printed}{}", stderr(&output));
    assert!(printed.contains("test result: ok. 1 passed;"), "{printed}");
}
