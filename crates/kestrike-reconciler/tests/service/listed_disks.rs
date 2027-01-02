//! These tests bound tick duration across disk counts when every store read fails.

use std::cell::Cell;

use super::*;

const TICK_US: u64 = 1_000_000;
/// `store-unread` fires on the sixth consecutive unread status.
const STATUSES: usize = 6;

/// Each `Fault::Transport` from `get` costs one tenth of a tick on the service clock.
struct Silent(Rc<Cell<u64>>);

impl Exchange for Silent {
    fn get(&mut self, _: &str) -> Result<Option<Item>, Fault> {
        self.0.set(self.0.get() + TICK_US / 10);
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

/// The clock reading at which the service's wait for its next tick ends: one tick period after the start of the
/// tick whose status the state directory under `scratch` holds, since the loop's deadline is that tick's
/// `observed_us` plus the period. `None` before the first status, and from the sixth status on: the child's
/// counter then stands, so the service waits for the parent's SIGTERM.
fn wait_end_us(scratch: &Path) -> Option<u64> {
    let bytes = fs::read(scratch.join("state").join("status.json")).ok()?;
    let document: Value = serde_json::from_slice(&bytes).unwrap();
    let tick = document["tick"].as_u64().unwrap();
    let started_us = document["observed_us"].as_u64().unwrap();
    (tick < STATUSES as u64).then_some(started_us + TICK_US)
}

/// Microseconds of processor time this process has used, on `CLOCK_PROCESS_CPUTIME_ID`: the time of each of its
/// threads on a processor, and none of the time a thread waits for one.
fn cpu_us() -> u64 {
    let mut used = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `used` is a valid `timespec` the call writes.
    let failed = unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut used) };
    assert_eq!(failed, 0, "{}", std::io::Error::last_os_error());
    let seconds = u64::try_from(used.tv_sec).unwrap();
    seconds * 1_000_000 + u64::try_from(used.tv_nsec).unwrap() / 1_000
}

/// `CHILD` identifies the parent test's scratch directory.
///
/// A reading of the loop's clock is a counter this child steps plus the processor time the process has used since
/// the clock's first reading, which therefore reads 0. Each failed store read adds one tenth of a tick to the
/// counter ([`Silent`]). After a published status the counter lifts the reading to the end of the wait for the
/// next tick ([`wait_end_us`]), so a wait that ends at the loop's deadline ends at its first reading. The
/// service's computing counts, on whichever thread of the process it runs: libtest's main thread waits for this
/// case, whose thread runs the service. The time a thread waits for a processor or sleeps counts for nothing.
#[test]
fn child() {
    let Some(scratch) = child_of("listed_disks::child") else {
        return;
    };
    let service = config::load(&scratch.join("config.json")).unwrap();
    let stepped_us = Rc::new(Cell::new(0));
    let table = Silent(Rc::clone(&stepped_us));
    let log = Log::default();
    let volumes = FakeVolumes {
        log: log.clone(),
        scratch: scratch.clone(),
        pause: None,
        block: None,
        relist: false,
        unlisted: false,
        uncaused: false,
    };
    let instances = FakeInstances(log, false);
    let first_us = Cell::new(None);
    let clock = || {
        keep_by_tick(&scratch);
        let used_us = cpu_us();
        let first = first_us.get().unwrap_or(used_us);
        first_us.set(Some(first));
        let computed_us = used_us - first;
        if let Some(end_us) = wait_end_us(&scratch) {
            stepped_us.set(stepped_us.get().max(end_us.saturating_sub(computed_us)));
        }
        Ok(stepped_us.get() + computed_us)
    };
    let none = || None::<CallFaults>;
    let opener = || Ok((table, none));
    let exit = run::serve(
        &service,
        opener,
        instances,
        volumes,
        clock,
        run::wall_us,
        std::thread::sleep,
    );
    std::process::exit(i32::from(exit.code()));
}

fn start(disks: usize) -> (Scratch, ServiceChild) {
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
        .args([
            "listed_disks::child",
            "--exact",
            "--nocapture",
            "--test-threads",
            "1",
        ])
        .env(CHILD, scratch.path())
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr));
    let child = ServiceChild(command.spawn().unwrap());
    (scratch, child)
}

/// Waits up to 60 s for the run's sixth status line. On the child's clock a wait that ends at the loop's deadline
/// takes no time, so a run that prints no further status waits past that deadline or still computes a tick.
fn await_statuses(scratch: &Scratch, disks: usize) {
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        let printed = status_lines(scratch).len();
        if printed >= STATUSES {
            return;
        }
        assert!(
            Instant::now() < until,
            "{disks} listed disks: the service printed {printed} of {STATUSES} statuses and no further one in 60 s: it \
             waits past the deadline of its last tick, or it still computes a tick"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Each of a run's first six ticks ends within `TICK_US` on the loop's clock for 0, 64 and 4,096 listed
/// disks, and the sixth status ends within six tick periods of the start.
///
/// The loop's clock is the one [`child`] reads: the store reads the child charges plus the processor time the
/// service used. A loaded host moves no reading, since a thread that waits for a processor uses none. A host so
/// slow that a tick's computing alone fills a period still fails.
///
/// The tick's own bound turns away a service whose tick reads the store once for each listed disk, or computes for
/// longer than a period. The bound on the sixth status turns away a service whose ticks each stay inside their
/// period and start late: it reads the store or computes between two ticks past the end of the period, and the
/// late starts of the run add up to more than a period less the sixth tick's span. A service that waits past its
/// deadline prints no further status, since its waiting moves the clock by the processor time of its readings
/// alone, and fails the wait for the sixth status ([`await_statuses`]).
#[test]
fn a_tick_under_a_store_that_answers_no_read_stays_inside_its_period_whatever_the_list_holds() {
    let runs = [0, 64, 4096].map(|disks| (disks, start(disks)));
    for (disks, (scratch, mut child)) in runs {
        await_statuses(&scratch, disks);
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
            "{disks} listed disks: the sixth status stands {ended_us} us behind the run's start"
        );
    }
}
