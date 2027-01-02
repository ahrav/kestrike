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

/// `CHILD` identifies the parent test's scratch directory.
///
/// The loop's clock is the boot clock plus two counts that this child steps. Each failed store read adds one
/// tenth of a tick ([`Silent`]). Each sleep the service asks for behind one of its first five ticks adds the
/// length asked, at the call that asks, and puts no thread to sleep: on this clock a wait between two of the six
/// ticks takes what the service asks for. All other time is the boot clock's: the service's computing, a sleep
/// or a blocked call of its own, and a thread's wait for a processor.
///
/// The run reads its wall clock once a tick, ahead of the tick's reads, so those readings count the ticks begun.
/// From the sixth tick on the sleep is the thread's own, as in the binary: behind its sixth status the service
/// waits in real time for each further tick, for what the tick's computing and the charge of its failed reads
/// leave of a tick period, and the parent's SIGTERM ends that wait.
#[test]
fn child() {
    let Some(scratch) = child_of("listed_disks::child") else {
        return;
    };
    let service = config::load(&scratch.join("config.json")).unwrap();
    let charged = Rc::new(Cell::new(0));
    let table = Silent(Rc::clone(&charged));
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
    let none = || None::<CallFaults>;
    let opener = || Ok((table, none));
    let exit = run::serve(&service, opener, instances, volumes, clock, wall, sleep);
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

/// Each of a run's first six ticks ends within `TICK_US` on the loop's clock for 0, 64 and 4,096 listed
/// disks, and the sixth status ends within six tick periods of the start.
///
/// The loop's clock is the one [`child`] reads. Two things on it are stepped and take no real time: the charge
/// of each failed store read, a tenth of a tick, and each sleep the service asks for between two of the six
/// ticks, by the length asked. No thread sleeps in those waits, so a
/// wake that the host delivers late lengthens none of them. Nothing else is stepped, and all the service does
/// counts: a tick has its period, less the charge of its store reads, for its computing, and time that passes
/// between two ticks behind a tick's deadline delays each later status. A thread's wait for a processor still
/// counts against the tick and against the run, so a host that takes more than that room from the service turns
/// the case red with no fault of the service.
///
/// The tick's own bound turns away a service whose tick reads the store once for each listed disk, or computes,
/// sleeps or stays blocked past the end of its period. The bound on the sixth status turns away a service whose
/// ticks each stay inside their period and start late: its wait asks for more than is left to the deadline, or it
/// works or sleeps between two ticks past the end of the period, and the late starts of the run add up to more
/// than a period less the sixth tick's span. A service whose wait never ends, or whose run ends ahead of its sixth
/// status, prints too few statuses, and the poll names what it saw ([`await_line_of`]).
#[test]
fn a_tick_under_a_store_that_answers_no_read_stays_inside_its_period_whatever_the_list_holds() {
    let runs = [0, 64, 4096].map(|disks| (disks, start(disks)));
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
            "{disks} listed disks: the sixth status stands {ended_us} us behind the run's start"
        );
    }
}
