//! These tests bound tick duration across disk counts when every store read fails.

use std::cell::Cell;

use super::*;

const TICK_US: u64 = 1_000_000;
/// `store-unread` fires on the sixth consecutive unread status.
const STATUSES: usize = 6;

/// Each `Fault::Transport` from `get` costs one tenth of a tick on the service clock.
struct Silent(Rc<Cell<u64>>);

impl Homed for Silent {
    fn home(&self) -> Option<Home> {
        None
    }
}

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
    let clock = || {
        keep_by_tick(&scratch);
        signal::boot_us().map(|now_us| now_us + charged.get())
    };
    let none = || None::<CallFaults>;
    let opener = || Ok((table, none));
    let exit = run::serve(&service, opener, instances, volumes, clock, run::wall_us);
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
#[test]
fn a_tick_under_a_store_that_answers_no_read_stays_inside_its_period_whatever_the_list_holds() {
    let runs = [0, 64, 4096].map(|disks| (disks, start(disks)));
    for (disks, (scratch, mut child)) in runs {
        await_line(&scratch, STATUSES - 1, |_| true);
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
