use std::io;
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::sync::PoisonError;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use kept_threads::child::{self, ExactChild};
use kestrike::bind::{DeviceKind, Host, NvmeBinding, OwnerBudgets, OwnerLock, Seating};
use kestrike::failover::report::Ended;
use kestrike::host::BuiltHere;
use kestrike::host::config::Config;
use kestrike::host::keys::PrincipalKeys;
use kestrike::host::link::StatusCell;
use kestrike::host::owners::Over;
use kestrike::host::range_process::{Finished, Way};
use kestrike::host::several::{Road, road};
use kestrike::host::time_namespace::Source;
use kestrike::native::{DmaObserved, ReleaseReport, SeveralEnded};
use kestrike::storage::CpuSet;

use super::super::exits::End;
use super::super::hold::Unproven;
use super::super::lines::Lines;
use super::super::start::{Start, Words, finished};
use super::super::tests::{
    Kept, RUNS, UNCONTAINED, Unread, alone, changed, keyed_host, line, one_case_child, patient,
    words,
};
use super::{Composed, closed, contained, undone};
use crate::lab_tests::{
    BOOT, INSTANCE, identity_host, locking, mapping, record, simulated, snapshot,
};

const HELD_CASE: &str = "run::ranges::tests::a_process_whose_devices_are_not_shown_stopped_ends_by_the_held_status_and_runs_no_exit_handler";

fn proven(way: Way) -> Finished {
    Finished::Proven {
        way,
        line: "the owners of the drive ended".to_owned(),
    }
}

#[test]
fn each_way_that_a_process_of_two_owners_ends_has_its_own_status_and_its_line_is_the_run_s_last() {
    for (way, end, status) in [
        (Way::Asked, End::Stopped, 0),
        (Way::Refused, End::Failed, 1),
        (Way::Spent, End::Rerun, 3),
        (Way::Faulted, End::Fault, 6),
        (Way::Reset, End::Cycle, 9),
    ] {
        let err = Kept::default();
        let lines = patient(io::sink(), err.clone()).expect("the handoffs");
        let (ended, line) = closed(proven(way), &Unproven::Parks);
        assert_eq!(ended, end, "{way:?}");
        assert_eq!(finished(ended, line, lines), status, "{way:?}");
        assert_eq!(
            err.text(),
            "kestrike-owner: run: the owners of the drive ended\n",
            "{way:?}"
        );
    }
}

#[test]
fn a_start_that_a_stop_gave_back_ends_with_status_0_where_nothing_stays_and_1_where_a_mark_or_a_directory_does()
 {
    let stays = "the start's directories in the pool stay: permission denied".to_owned();
    for (left, end, line) in [
        (vec![], End::Stopped, "a stop was asked".to_owned()),
        (
            vec![stays.clone()],
            End::Failed,
            format!("a stop was asked; {stays}"),
        ),
    ] {
        let ended = undone(End::Stopped, "a stop was asked".to_owned(), &left);
        assert_eq!(ended, (end, line));
    }
}

extern "C" fn handler() {
    if let Some(mark) = std::env::var_os("HELD_MARK") {
        let _ = std::fs::write(mark, "an exit handler ran");
    }
}

fn held() {
    one_case_child();
    let row = std::env::var("HELD_ROW").expect("the case's row");
    // SAFETY: `handler` is a function of this executable, which stays loaded until the process ends.
    assert_eq!(unsafe { libc::atexit(handler) }, 0);
    let err = io::stderr().as_fd().try_clone_to_owned();
    let err = std::fs::File::from(err.expect("standard error"));
    let lines = Lines::over(io::sink(), err, 3).expect("the handoffs");
    let unproven = Unproven::of(true, &lines.err);
    let unshown = |reset| Finished::Unproven {
        reset,
        line: "owners [1] ended with a device not proven stopped".to_owned(),
    };
    lines.say("owner 0: the library's line");
    let finished = match row.as_str() {
        "unshown" => unshown(false),
        "reset" => unshown(true),
        "cycle-short" => cycle_left("the pool is read-only".to_owned()),
        "cycle-long" => cycle_left("the pool is read-only ".repeat(400)),
        "unwound" => contained(&unproven, || {
            std::panic::resume_unwind(Box::new("the loop's panic"))
        }),
        _ => proven(Way::Spent),
    };
    let (end, _) = closed(finished, &unproven);
    std::process::exit(end.status().into());
}

/// The end of two owners whose store cycle ended and whose release left a device in reach, as the loop's
/// caller makes it: a stop was asked, and the start's directories stay in the pool for `why`.
fn cycle_left(why: String) -> Finished {
    let ended = SeveralEnded::<Over, &'static str> {
        body: Ok(Over::Requested),
        release: Ok(ReleaseReport::default()),
        stopped: false,
        unlifted: None,
        unreturned: Some(io::Error::other(why)),
    };
    Finished::of(ended, true)
}

/// What the line of an end by status 9 tells its operator, once, and the instruction it stands ahead of.
const RESET_WORDS: &str = "no start follows until an operator has made the reset";
const LEFT_WORDS: &str = "this process ends and removes nothing more: this owner's next start proves the devices \
                          quiet or asks for a reboot of the host where it finds the mark of this boot, and goes on \
                          where it finds none";

/// A process whose devices are not shown stopped ends by its hold: with the status of its end, its line
/// behind the library's, and no exit handler run. An end whose store cycle ended leaves with 9, and its
/// line holds the reset's sentence once and whole, ahead of its instruction: for a reason that the caller
/// made by hand, for a short reason of the loop's own end, and for one that fills the line's room.
///
/// The case rejects an end that leaves the reset's sentence in the part of its line which a long reason
/// cuts away, and a line that states the sentence twice.
#[test]
fn a_process_whose_devices_are_not_shown_stopped_ends_by_the_held_status_and_runs_no_exit_handler()
{
    if child::is_child(HELD_CASE) {
        return held();
    }
    let unwound = "the start of the owners, their loop or its release unwound, and no whole release is proven";
    let mut wrong = Vec::new();
    for (row, status, why) in [
        (
            "unshown",
            13,
            Some("owners [1] ended with a device not proven stopped"),
        ),
        (
            "reset",
            9,
            Some("owners [1] ended with a device not proven stopped"),
        ),
        (
            "cycle-short",
            9,
            Some("the start's directories in the pool stay: the pool is read-only; "),
        ),
        (
            "cycle-long",
            9,
            Some("the start's directories in the pool stay: the pool is read-only the pool"),
        ),
        ("unwound", 13, Some(unwound)),
        ("control", 3, None),
    ] {
        let (files, state, _) = keyed_host(&format!("run-ranges-{row}"));
        let mark = files.join("handler");
        let env = [
            ("HELD_ROW", std::ffi::OsStr::new(row)),
            ("HELD_MARK", mark.as_os_str()),
        ];
        let started = ExactChild::spawn_through(alone, HELD_CASE, &env).expect("the child");
        let outcome = started.finish(Instant::now() + Duration::from_secs(60));
        let child::Outcome::Failed {
            status: ended,
            stderr,
            ..
        } = &outcome
        else {
            panic!("{row}: {outcome:?}");
        };
        assert_eq!(ended.code(), Some(status), "{row}: {outcome:?}");
        assert_eq!(
            mark.exists(),
            why.is_none(),
            "{row}: an exit handler runs behind a proven end alone"
        );
        if let Some(why) = why {
            let at = stderr
                .iter()
                .position(|line| line.contains("owner 0: the library's line"));
            let last = stderr.iter().position(|line| line.contains(why));
            assert!(at.is_some() && at < last, "{row}: {stderr:#?}");
            let line = last.map_or("", |last| stderr[last].as_str());
            // An end by status 9 sets the reset ahead of what the next start does, once and whole, whatever
            // the length of the reason ahead of it. The line keeps inside its bound of 4,096 bytes with its
            // line feed, which a long reason fills.
            let resets = line.ends_with(&format!("; {RESET_WORDS}; {LEFT_WORDS}"));
            let said = line.matches(RESET_WORDS).count();
            let whole = line.len() + 1;
            let held = resets == (status == 9)
                && said == usize::from(status == 9)
                && line.ends_with(LEFT_WORDS)
                && whole <= 4096
                && (whole == 4096) == (row == "cycle-long");
            if !held {
                let (head, tail) = (
                    &line[..line.len().min(60)],
                    &line[line.len().max(330) - 330..],
                );
                wrong.push(format!(
                    "{row}: the sentence stands {said} times in a line of {whole} bytes, {head} ... {tail}"
                ));
            }
        }
        for dir in [files, state] {
            std::fs::remove_dir_all(dir).expect("the directory's removal");
        }
    }
    assert!(
        wrong.is_empty(),
        "an end by status 9 holds the reset's sentence once, whole and ahead of its instruction, and no \
         other end holds it: {wrong:#?}"
    );
}

/// A host with the memory and the pages of two owners, and a drive's root with two owners' records below it.
struct World {
    host: Host,
    trees: PathBuf,
    files: PathBuf,
    state: PathBuf,
    config: PathBuf,
    table: PathBuf,
    drive: NvmeBinding,
    standing: u32,
    observed: DmaObserved,
    asked: bool,
}

impl World {
    fn new(row: &str) -> Self {
        let (files, state, one) = keyed_host(row);
        let config = changed(&one, "two.conf", "port=4000\n", "port=4000\nowners=2\n");
        let drive = NvmeBinding {
            volume: "vol-0123456789abcd".into(),
            capacity: 5_625_000_000_000,
            ..mapping(DeviceKind::Nvme, 0xcd01)
        };
        record(&state, Some(&drive));
        for owner in ["owner.0", "owner.1"] {
            let mut made = std::fs::DirBuilder::new();
            std::os::unix::fs::DirBuilderExt::mode(&mut made, 0o700);
            made.create(state.join(owner))
                .expect("the owner's directory");
            record(&state.join(owner), None);
        }
        drop(OwnerLock::acquire(&state).expect("the lock's entry is made"));
        let (host, trees) = identity_host(Some((INSTANCE, BOOT)));
        std::fs::write(host.proc.join("meminfo"), "MemTotal: 64000000 kB\n").expect("the memory");
        let pool = "devices/system/node/node0/hugepages/hugepages-2048kB";
        let pool = host.sys.join(pool);
        std::fs::create_dir_all(&pool).expect("the tree");
        std::fs::write(pool.join("free_hugepages"), "1000\n").expect("the pages");
        let standing = CpuSet::current().expect("the thread's processors");
        let standing = standing.cpus().next().expect("a processor");
        Self {
            standing: standing as u32,
            observed: UNCONTAINED,
            asked: false,
            table: files.join("table"),
            host,
            trees,
            files,
            state,
            config,
            drive,
        }
    }

    /// The status, the lines and the processors of the calling thread behind one run, on a processor of this
    /// host beside ten that no thread of the run comes to.
    fn ran(&self, lines: bool) -> (u8, String, CpuSet) {
        let _one = RUNS.lock().unwrap_or_else(PoisonError::into_inner);
        let run = || {
            let standing = self.standing;
            let others: Vec<usize> = (0..11).filter(|cpu| *cpu != standing as usize).collect();
            let others = CpuSet::from_cpus(&others[..10]).expect("the owners' processors");
            let (mut direct, err) = (Vec::new(), Kept::default());
            let handoffs = |_: usize| match lines {
                true => patient(io::sink(), err.clone()),
                false => Err(io::Error::other("no thread starts")),
            };
            let start = Start {
                host: &self.host,
                built: &simulated,
                identity: &|| Some((INSTANCE.to_owned(), BOOT.to_owned())),
                metadata: &Unread,
                cpus: &|| Ok((others, standing)),
                mapped: &|_| Ok(self.drive.clone()),
                memory: &|| unreachable!("the table asks for the memory of several owners"),
                entered: &|_, _, _, _| unreachable!("the road of one owner"),
                posture: &|| {
                    if self.asked {
                        assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
                    }
                    self.observed
                },
                locks: &self.table,
                err: &mut direct,
                lines: &handoffs,
                rings: &|| Ok(()),
                gate: &|_| Ok(()),
            };
            let status = start.run(&words(&line(&self.config, "1", "none")));
            let direct = String::from_utf8(direct).expect("the lines are text");
            let behind = CpuSet::current().expect("the thread's affinity mask");
            (status, format!("{direct}{}", err.text()), behind)
        };
        std::thread::scope(|scope| scope.spawn(run).join().expect("the run's thread"))
    }

    /// The next start of the root meets no lock and no mark.
    fn given_back(&self) {
        drop(OwnerLock::acquire(&self.state).expect("the ended run's lock"));
        let marked = snapshot([&self.state, &self.state]);
        let marked = marked
            .iter()
            .any(|(path, ..)| path.ends_with("cell-unstopped"));
        assert!(!marked, "no mark of the boot stands");
    }

    fn removed(self) {
        for dir in [self.trees, self.files, self.state] {
            std::fs::remove_dir_all(dir).expect("the directory's removal");
        }
    }
}

#[test]
fn the_word_of_the_process_s_last_end_and_its_number_reach_the_owners_loop_and_each_range_s_relay()
{
    let _locks = locking();
    let world = World::new("run-ranges-word");
    let config = Config::load(&world.config).expect("the configuration");
    let others = CpuSet::from_cpus(&(0..10).collect::<Vec<usize>>()).expect("the processors");
    let Ok(Road::Ranges(several)) = road(&config, others, &world.drive) else {
        panic!("two owners take the road of ranges");
    };
    let principals = [11, 12];
    let keys = PrincipalKeys::load(&config.keys, &principals, &config.put).expect("the keys");
    let lines = patient(io::sink(), Kept::default()).expect("the handoffs");
    let stop = AtomicBool::new(false);
    for (number, word, ended) in [("7", "fault", Some(Ended::Fault)), ("1", "none", None)] {
        let given = words(&line(&world.config, number, word));
        let given = Words::read(&given).expect("the words of a run");
        let composed = Composed {
            here: BuiltHere::no_device(),
            host: &world.host,
            metadata: &Unread,
            locks: &world.table,
            keys: &keys,
            several: &several,
            controller: &world.drive.bdf,
            permitted: &[],
            standing: world.standing,
            stop: &stop,
            status: None,
            words: &given,
            lines: &lines,
        };
        let (time, mut now_us, mut park) = (Source::host(), || 0, || {});
        let pace = composed.pace(&time, &mut now_us, &mut park);
        assert_eq!(pace.ended, ended, "{word}");
        let cells = [StatusCell::default(), StatusCell::default()];
        let relays = composed.relays(&cells).expect("the ranges' names");
        let named: Vec<(u32, &str, u64)> = (relays.iter())
            .map(|relay| {
                let named = &relay.named;
                (
                    named.shard.get(),
                    named.volume.as_str(),
                    named.process.get(),
                )
            })
            .collect();
        let process = number.parse().expect("a number");
        assert_eq!(
            named,
            [
                (1, "vol-0123456789abcd20", process),
                (2, "vol-0123456789abcd21", process)
            ]
        );
    }
    lines.finish();
    world.removed();
}

#[test]
fn a_start_of_two_owners_holds_the_drive_on_a_processor_of_its_own_and_ends_with_status_1_at_a_refused_bring_up()
 {
    let _locks = locking();
    let world = World::new("run-ranges-start");
    let (status, lines, behind) = world.ran(true);
    let standing = world.standing;
    let told: Vec<&str> = lines.lines().collect();
    let seat = format!(
        "kestrike-owner: run: the thread that holds the drive takes processor {standing}, and the threads of \
         this run's lines share it"
    );
    let refused = "kestrike-owner: run: the start of the owners is refused: Inventory(";
    assert!(
        status == 1 && told.len() == 5 && told[1] == seat && told[4].starts_with(refused),
        "{status}: {lines}"
    );
    assert_eq!(
        told[2..4],
        [
            "kestrike-owner: run: store_call_us=0: each request of the file store takes at least that long",
            "kestrike-owner: run: the clock source this start loaded: fixture",
        ]
    );
    let own = CpuSet::from_cpus(&[standing as usize]);
    assert_eq!(
        Some(behind),
        own,
        "the run's thread stands on its processor alone"
    );
    world.given_back();
    let (status, lines, ..) = world.ran(false);
    let refused = "kestrike-owner: run: the output streams: no thread starts";
    assert!(
        status == 1 && lines.lines().last() == Some(refused),
        "{status}: {lines}"
    );
    world.given_back();
    world.removed();
}

#[test]
fn a_start_behind_no_record_makes_each_range_s_first_records_ahead_of_the_drive_and_a_store_of_another_split_is_refused()
 {
    let _locks = locking();
    let mut world = World::new("run-ranges-records");
    let store = world.state.join("soak-store");
    let raised = "kestrike-owner: run: the start of the owners is refused: Inventory(";
    let made = |world: &World| {
        let (status, lines, ..) = world.ran(true);
        let last = lines.lines().last().unwrap_or_default().to_owned();
        world.given_back();
        assert_eq!(status, 1, "{lines}");
        last
    };
    let first = made(&world);
    assert!(first.starts_with(raised), "{first}");
    let records = || {
        let read = |name: &str| std::fs::read(store.join(name)).ok();
        let volume = |index| format!("volume-vol-0123456789abcd2{index}");
        [
            read("shard-1"),
            read("shard-2"),
            read(&volume(0)),
            read(&volume(1)),
        ]
    };
    let stands = records();
    assert!(stands.iter().all(Option::is_some), "{stands:?}");
    let second = made(&world);
    assert!(second.starts_with(raised), "{second}");
    assert_eq!(records(), stands, "the second start writes no record");
    world.drive.volume = "vol-0123456789abce".into();
    record(&world.state, Some(&world.drive));
    let other = made(&world);
    let named = "kestrike-owner: run: soak store: shard 1 names vol-0123456789abcd20, not vol-0123456789abce20; ";
    assert!(other.starts_with(named), "{other}");
    world.drive.volume = "vol-0123456789abcd".into();
    record(&world.state, Some(&world.drive));
    std::fs::remove_file(store.join("shard-2")).expect("the lost record");
    let lost = made(&world);
    let named =
        "kestrike-owner: run: soak store: shard 2 is absent while the watermark holds its mark; ";
    assert!(lost.starts_with(named), "{lost}");
    assert!(
        !store.join("shard-2").exists(),
        "no start makes a lost record again"
    );
    world.removed();
}

#[test]
fn a_run_that_stands_on_the_processor_of_another_owner_is_refused_by_that_processor_s_number() {
    let _locks = locking();
    let world = World::new("run-ranges-taken");
    let beside = std::thread::scope(|scope| {
        let entered = scope.spawn(|| {
            let standing = world.standing;
            let seating = Seating {
                permitted: &[standing, 700],
                standing,
                controller: None,
                arena: 0,
                checks: 0,
                bind: &|_| Ok(None),
            };
            let name = Path::new("/beside.conf");
            OwnerBudgets::enter(&world.host, &world.table, name, 1, &seating)
        });
        entered.join().expect("the other owner's thread")
    });
    let beside = beside.expect("the other owner's entry");
    let (status, lines, _) = world.ran(true);
    let standing = world.standing;
    let named = "kestrike-owner: run: the thread that holds the drive has no processor of its own: the bind to processor ";
    let held = format!(
        ": a running owner of the host holds processor {standing}, on which this run stands"
    );
    assert_eq!(
        beside.seat().processor(),
        standing,
        "premise: one processor"
    );
    let last = lines.lines().last().unwrap_or_default();
    assert!(
        status == 1 && last.starts_with(named) && last.ends_with(&held),
        "{status}: {lines}"
    );
    world.given_back();
    drop(beside);
    let (status, lines, ..) = world.ran(true);
    let refused = "kestrike-owner: run: the start of the owners is refused: Inventory(";
    let last = lines.lines().last().unwrap_or_default();
    assert!(
        status == 1 && last.starts_with(refused),
        "control: behind the other owner's end: {status}: {lines}"
    );
    world.removed();
}

#[test]
fn a_file_that_admits_no_iommu_on_a_host_whose_iommu_contains_the_devices_lays_no_mark_and_no_directory()
 {
    let _locks = locking();
    let mut world = World::new("run-ranges-contained");
    let listed = changed(&world.config, "listed.conf", "no_iommu=0\n", "no_iommu=1\n");
    world.config = listed;
    let laid = "kestrike-owner: run: the ranges' directories under the hugepage pool ";
    let raised = "kestrike-owner: run: the start of the owners is refused: Inventory(";
    let contained = DmaObserved {
        guest_iommu: Some(true),
        vfio_no_iommu: Some(false),
        ..UNCONTAINED
    };
    for (observed, ends) in [(UNCONTAINED, laid), (contained, raised)] {
        world.observed = observed;
        let (status, lines, _) = world.ran(true);
        let last = lines.lines().last().unwrap_or_default();
        assert!(
            status == 1 && last.starts_with(ends),
            "{observed:?}: {status}: {lines}"
        );
        world.given_back();
    }
    world.removed();
}

const ASKED_CASE: &str = "run::ranges::tests::a_stop_that_is_asked_ahead_of_the_first_device_gives_the_start_back_and_ends_with_status_0";

#[test]
fn a_stop_that_is_asked_ahead_of_the_first_device_gives_the_start_back_and_ends_with_status_0() {
    if child::is_child(ASKED_CASE) {
        one_case_child();
        child::report(&child::entered(ASKED_CASE));
        let mut world = World::new("run-ranges-asked");
        world.asked = true;
        let (status, lines, _) = world.ran(true);
        let last = lines.lines().last().unwrap_or_default();
        let given = "kestrike-owner: run: a stop was asked ahead of the first device";
        assert_eq!((status, last), (0, given), "{lines}");
        world.given_back();
        world.removed();
        return;
    }
    let started = ExactChild::spawn_through(alone, ASKED_CASE, &[]).expect("the child");
    let outcome = started.finish(Instant::now() + Duration::from_secs(60));
    assert!(
        child::credited(ASKED_CASE, &outcome),
        "the stop's signal ended the start: {outcome:?}"
    );
}
