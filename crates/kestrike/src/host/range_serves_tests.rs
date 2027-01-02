use std::cell::{Cell, RefCell};
use std::num::{NonZeroU16, NonZeroU32};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{Clocks, Given, RangeServes};
use crate::bind::authority_tests::{Placement, Setup, private};
use crate::bind::{DEVICE_LOCKS, DeviceKind, HeldStart, Mappings, Marks, OwnerLock, Seating};
use crate::failover::assignment::{Assignment, AuthenticatedAssignment, Content};
use crate::failover::assignment_tests::{HOST_KEY, sample};
use crate::failover::attachments::{ControlPlane, InstanceId, Unlisted};
use crate::failover::identity::Incarnation;
use crate::failover::reconcile::{Reconciler, StandbyGate};
use crate::failover::records::{Ancestry, ERA, Reach, ShardRecord, VolumeId};
use crate::failover::report::Ended;
use crate::failover::report::Phase;
use crate::host::HostGate;
use crate::host::config::{Client as Peer, Config};
use crate::host::keys::EPOCH;
use crate::host::lane::Plane;
use crate::host::link::{Status, StatusCell};
use crate::host::owner_body::Tenure;
use crate::host::owners::{Over, Owned};
use crate::host::plan::INTERVALS;
use crate::host::plan::tests::{cpus, shared_by};
use crate::host::provision::tests::{init, reset};
use crate::host::range_process::{Finished, Pace, Process, Way, driven};
use crate::host::several::tests::UNCONTAINED;
use crate::host::several::{
    Frame, Frames, Ground, Lends, Road, Serves, Several, road, stays, unstarted,
};
use crate::host::several_start::{Readied, Site, Unreadied, readied};
use crate::host::supervise::{BACKOFF_CAP_US, BACKOFF_US, PUBLISH_TRIES, Policy, Terms, Wait};
use crate::host::time_namespace::Source;
use crate::native::bringup_tests::PEERS;
use crate::native::bringup_tests::owner_ports::{Calls, Rigged, cards, record, registered};
use crate::native::bringup_tests::several::{Raise, raised};
use crate::native::{
    ArenaRegistration, DmaObserved, DmaPolicy, Handoff, Registrations, Stage, StartupReport,
    Watchdog, registration_tests,
};
use crate::net::owner_tests::{CROWD, OWNER, crowd_entries};
use crate::net::ownership::ShardGeneration;
use crate::net::{Keys, Outcome, UploadOutcome};
use crate::soak::STORE_DIR;
use crate::soak::store::RangesStore;
use crate::storage::device::held::HeldDrive;
use crate::storage::device::held::tests::{DRIVE, NVME, rig};
use crate::storage::device::{
    Medium, Scripted, assume_supplies, scripted_drive, scripted_loss, scripted_range,
    scripted_written,
};
use crate::storage::page_coverage::page_len;
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::object_key;
use crate::storage::{
    BootClock, BufferArena, EngineBudget, PacketLayout, ServingClock, ValidatedBufferConfig,
};
use caller::Errand;

#[path = "range_serves_caller_tests.rs"]
mod caller;

const OWNERS: u8 = 2;
pub(crate) const DEADLINE: Duration = Duration::from_secs(600);
/// The first wait of a refused owner, a fifth of the shipped one, and the cap at the shipped ratio to it. A refused start
/// takes a few milliseconds here, so a start behind no wait stands far under it.
const WAIT_US: u64 = BACKOFF_US / 5;

struct Listing(String);

impl ControlPlane for Listing {
    fn attachments(&mut self, _: &VolumeId) -> Result<Vec<String>, Unlisted> {
        Ok(vec![self.0.clone()])
    }
}

struct Heap<'e>(&'e Registrations);

impl<'e> Frames for Heap<'e> {
    type Platform = TestPlatform;
    type Env = &'e Registrations;

    fn platform(&self) -> TestPlatform {
        let platform = TestPlatform::heap(4096);
        platform.ticks(&[Some(1_000_000_000)]);
        platform
    }

    fn env(&self) -> &'e Registrations {
        self.0
    }

    fn arena(
        &self,
        config: &ValidatedBufferConfig,
        _: Option<&HeldStart>,
        budget: &mut EngineBudget,
    ) -> Result<BufferArena<TestPlatform>, String> {
        let arena = BufferArena::initialize(config, TestPlatform::heap(4096), budget);
        arena.map_err(|failure| format!("{failure:?}"))
    }

    fn register<'a>(
        &self,
        env: &'a &'e Registrations,
        arena: &'a BufferArena<TestPlatform>,
        _: DmaPolicy,
        _: Duration,
    ) -> Result<ArenaRegistration<'a>, String> {
        Ok(registered(env, arena))
    }

    fn watchdog(&self, _: Duration) -> Result<Watchdog, String> {
        Ok(registration_tests::watchdog())
    }
}

struct Threaded<'w, S> {
    inner: S,
    leaks: Option<usize>,
    medium: &'w Medium,
    sector: usize,
    wrote: &'w [Mutex<Vec<(u64, u32)>>],
}

impl<'e, S, Q> Serves<TestPlatform, Scripted, Q> for Threaded<'_, S>
where
    Q: Lends<'e, TestPlatform>,
    S: Serves<TestPlatform, Scripted, Q>,
{
    type Client = S::Client;
    type Returned<'l> = S::Returned<'l>;

    fn serve<'l, 't>(
        &self,
        ports: &Q,
        frame: Frame<'l, '_, 't, TestPlatform, Scripted, Q::Up<'t>>,
    ) -> Tenure<S::Client, S::Returned<'l>> {
        let _assumed = assume_supplies(DeviceKind::Nvme);
        let owner = frame.owner;
        scripted_range(Arc::clone(self.medium), self.sector);
        if self.leaks == Some(frame.owner) {
            std::mem::forget(frame.storage.register().expect("a reader of the storage"));
        }
        let tenure = self.inner.serve(ports, frame);
        *self.wrote[owner].lock().unwrap() = scripted_written();
        tenure
    }
}

pub(crate) struct World {
    setup: Setup,
    config: Config,
    files: PathBuf,
    several: Several,
    locks: PathBuf,
    medium: Medium,
    sector: usize,
    wrote: [Mutex<Vec<(u64, u32)>>; 2],
    drive: Mappings,
    cards: [Mappings; 2],
    errands: Option<Arc<[Errand]>>,
    pub(crate) deaf: Option<usize>,
    pub(crate) fails: Option<Stage>,
    pub(crate) loses: Option<usize>,
    pub(crate) leaks: Option<usize>,
    pub(crate) shuts: Option<usize>,
    backoff_us: u64,
    clockless: AtomicBool,
    observed: DmaObserved,
}

fn made(dir: &Path) {
    let mut made = std::fs::DirBuilder::new();
    std::os::unix::fs::DirBuilderExt::mode(&mut made, 0o700);
    made.create(dir).expect("the owner's state directory");
}

impl World {
    pub(crate) fn new(slot: u8) -> Self {
        Self::over(slot, [Content::Format; 2])
    }

    fn over(slot: u8, contents: [Content; 2]) -> Self {
        Self::stated(slot, Some(contents), false)
    }

    fn stated(slot: u8, contents: Option<[Content; 2]>, no_iommu: bool) -> Self {
        let mut setup = rig(NVME, &format!("0000:e8:{slot:02x}.0"), DRIVE);
        let drive = setup.lock.mappings().unwrap();
        let entry = drive.nvme.clone().unwrap();
        let (address, port) = PEERS[0];
        let client = Peer {
            principal: CROWD[0],
            address: std::net::SocketAddrV4::new(address, port),
        };
        let files = setup.state.with_file_name("files");
        made(&files);
        let config = Config {
            state: setup.state.clone(),
            clients: vec![client],
            put: vec![CROWD[0]],
            endpoint: OWNER.endpoint,
            keys: files.join("principals.1"),
            no_iommu,
            ..shared_by(OWNERS)
        };
        let cards = [0, 1].map(|owner| record(0x70 + slot, owner));
        let signed = contents.map_or([None; 2], |contents| contents.map(Some));
        let several = match road(&config, cpus(), &entry) {
            Ok(Road::Ranges(several)) => several,
            other => panic!("two owners plan the ranges of the scripted drive: {other:?}"),
        };
        for ((card, planned), content) in cards.iter().zip(several.owners()).zip(signed) {
            let state = &planned.config.state;
            made(state);
            let own = Mappings {
                nvme: None,
                eni: card.eni.clone(),
                marks: Marks::default(),
                ..drive.clone()
            };
            own.write(&state.join("mappings")).unwrap();
            let Some(content) = content else { continue };
            let assignment = Assignment {
                volume: planned.range.clone(),
                content,
                incarnation: Incarnation::new(1).unwrap(),
                ..sample()
            };
            private(&state.join("host.key"), &HOST_KEY);
            let signed = assignment.sign(&HOST_KEY).unwrap();
            private(&state.join("assignment"), &signed);
        }
        let host = setup.host();
        if contents.is_none() {
            for name in ["host.key", "assignment"] {
                std::fs::remove_file(setup.state.join(name)).unwrap();
            }
            init(&config, &files, host, &setup.lock);
        }
        std::fs::write(host.proc.join("meminfo"), "MemTotal: 64000000 kB\n").unwrap();
        let pool = "devices/system/node/node0/hugepages/hugepages-2048kB";
        let pool = host.sys.join(pool);
        std::fs::create_dir_all(&pool).unwrap();
        std::fs::write(pool.join("free_hugepages"), "1000").unwrap();
        let locks = host.under_root(Path::new(DEVICE_LOCKS));
        let aside = setup.state.with_file_name("aside");
        made(&aside);
        setup.lock = OwnerLock::acquire(&aside).unwrap();
        Self {
            config,
            files,
            several,
            locks,
            medium: Medium::default(),
            sector: entry.sector_size as usize,
            wrote: Default::default(),
            drive,
            cards,
            errands: None,
            deaf: None,
            fails: None,
            loses: None,
            leaks: None,
            shuts: None,
            backoff_us: WAIT_US,
            clockless: AtomicBool::new(false),
            observed: UNCONTAINED,
            setup,
        }
    }
}

fn unreadable(record: &Path) {
    use std::os::unix::fs::PermissionsExt;

    std::fs::set_permissions(record, std::fs::Permissions::from_mode(0o0)).unwrap();
}

impl World {
    fn called(self) -> (Self, Arc<[Errand]>) {
        let errand = |(owner, card): (usize, &Mappings)| {
            Errand::new(card.clone(), object_key(1), object(owner))
        };
        let errands: Arc<[Errand]> = self.cards.iter().enumerate().map(errand).collect();
        let called = Self {
            errands: Some(Arc::clone(&errands)),
            ..self
        };
        (called, errands)
    }

    pub(crate) fn holds_two_budgets_alone(&self) {
        let bytes = self.several.cost().unwrap().memory();
        let text = format!("MemTotal: {} kB\n", bytes.div_ceil(1024));
        std::fs::write(self.setup.host().proc.join("meminfo"), text).unwrap();
    }

    pub(crate) fn state(&self) -> &Path {
        &self.setup.state
    }

    fn record(&self, owner: usize) -> PathBuf {
        self.setup
            .state
            .join(STORE_DIR)
            .join(format!("shard-{}", owner + 1))
    }

    fn reset(&self) {
        let mut lock = OwnerLock::acquire(&self.setup.state).unwrap();
        reset(&self.config, &self.files, self.setup.host(), &mut lock);
    }

    fn cut_behind_the_first_range(&self) {
        let lock = OwnerLock::acquire(&self.setup.state).unwrap();
        let store = RangesStore::open(&lock, 1).unwrap();
        let first = &self.several.ranges()[..1];
        store.first_records(first, &self.drive).unwrap();
    }

    pub(crate) fn relocked(&self) {
        let free = OwnerLock::acquire(&self.setup.state);
        free.expect("the ended start gave the drive's lock back");
    }
}

pub(crate) struct Seen {
    pub(crate) over: Over,
    pub(crate) held: Vec<usize>,
    pub(crate) said: Vec<String>,
    statuses: [Vec<Status>; 2],
    pub(crate) finished: Finished,
}

impl Seen {
    fn served(&self, owner: usize) -> bool {
        self.statuses[owner].iter().any(Status::served)
    }

    fn stopped(&self, owner: usize, range: &str) -> bool {
        let own = format!("owner {owner}: ");
        let ends = format!("on range {range} ended Stopped, as planned");
        let last = self.said.iter().rfind(|line| line.starts_with(&own));
        last.is_some_and(|line| line.ends_with(&ends))
    }

    fn proven(&self) -> Option<Way> {
        match &self.finished {
            Finished::Proven { way, .. } => Some(*way),
            Finished::Unproven { .. } => None,
        }
    }
}

pub(crate) struct Now<'n> {
    statuses: &'n [Vec<Status>; 2],
    said: &'n [String],
    words: &'n [AtomicBool],
}

impl Now<'_> {
    pub(crate) fn says(&self, opening: &str) -> bool {
        self.said.iter().any(|line| line.starts_with(opening))
    }

    pub(crate) fn stops(&self, owner: usize) {
        self.words[owner].store(true, Ordering::Release);
    }

    pub(crate) fn served(&self, owner: usize) -> usize {
        let served = self.statuses[owner].iter().filter(|status| status.served());
        served.count()
    }

    fn starts(&self, owner: usize) -> usize {
        let own = format!("owner {owner}: incarnation ");
        let starts = |line: &&String| line.starts_with(&own) && line.contains(" starts on range ");
        self.said.iter().filter(starts).count()
    }
}

pub(crate) fn readying(
    world: &World,
    root: &Path,
    permitted: &[u32],
) -> Result<Readied, Unreadied> {
    let site = Site {
        host: world.setup.host(),
        root,
        mapped: world.drive.nvme.as_ref().unwrap(),
        locks: &world.locks,
        seating: Seating {
            permitted,
            standing: 64,
            controller: None,
            arena: 0,
            checks: 0,
            bind: &|_| Ok(None),
        },
        pool: Path::new("/dev/hugepages"),
        shown: Some((&*world.drive.instance, &*world.drive.boot)),
        observed: world.observed,
        rings: Ok(()),
        gate: Ok(()),
    };
    readied(&world.several, site, |_| Ok(()))
}

pub(crate) fn run(world: &World, asks: impl Fn(&Now<'_>) -> bool) -> Seen {
    run_behind(world, None, asks)
}

fn run_behind(world: &World, ended: Option<Ended>, asks: impl Fn(&Now<'_>) -> bool) -> Seen {
    let several = &world.several;
    let host = world.setup.host();
    let lines: Mutex<Vec<String>> = Mutex::default();
    let clockless = &world.clockless;
    let loses = world.loses;
    let shuts = world.shuts;
    let shuts = shuts.map(|owner| (format!("owner {owner}: serves range "), world.record(owner)));
    let said = |line: String| {
        eprintln!("{line}");
        if loses.is_some_and(|at| line == format!("owner {at}: phase Serving")) {
            scripted_loss();
        }
        if let Some((opening, record)) = &shuts
            && line.starts_with(opening)
        {
            unreadable(record);
        }
        lines.lock().unwrap().push(line);
    };
    let bind = |_: u32| Ok(None);
    let permitted: Vec<u32> = (0..12).collect();
    let ready = readying(world, &world.setup.state, &permitted);
    let ready = ready.unwrap_or_else(|refused| panic!("the start is readied: {refused:?}"));
    let store = RangesStore::open(ready.lock(), OWNERS).unwrap();
    let made = store.first_records(&several.ranges(), ready.drive());
    made.unwrap_or_else(|refused| panic!("the first records: {refused}"));
    let first = &several.owners()[0].plan;
    let cells: Vec<StatusCell> = (0..OWNERS).map(|_| StatusCell::default()).collect();
    let words: Vec<AtomicBool> = (0..OWNERS).map(|_| AtomicBool::new(false)).collect();
    let entries = crowd_entries();
    let keys = Keys {
        principals: &CROWD[..1],
        entries: &entries[..1],
        epoch: EPOCH,
        put: &CROWD[..1],
    };
    let handoff = |name| Handoff::over(std::io::stderr(), name, 256, 4096).unwrap();
    let (out, err) = (handoff("opens"), handoff("lines"));
    let instance = world.drive.instance.clone();
    let gates = |_: &AuthenticatedAssignment| (HostGate::serving(), StandbyGate::qualified());
    let plane = |_: &Config, _: VolumeId| Plane(Box::new(Listing(instance.clone())));
    let platform = || TestPlatform::heap(4096);
    let clocks = |_: &AtomicBool| match clockless.swap(false, Ordering::AcqRel) {
        true => Err("the clock's reader is refused".to_owned()),
        false => Ok(Clocks {
            restart: ScriptedClock::trusted(),
            attachment: ScriptedClock::trusted(),
        }),
    };
    let serves = Threaded {
        inner: RangeServes::new(Given {
            host,
            metadata: &Placement,
            keys,
            gates: &gates,
            client: |owner: usize| {
                let (client, (shard, host, _)) = store.client(owner as u8)?;
                Ok((client, shard, host))
            },
            plane: &plane,
            clocks: &clocks,
            platform: &platform,
            cells: &cells,
            out: &out,
            registrants: None,
            err: &err,
            said: &said,
            pause: &std::thread::sleep,
        }),
        leaks: world.leaks,
        medium: &world.medium,
        sector: world.sector,
        wrote: &world.wrote,
    };
    let ranges: Vec<Owned<'_>> = (words.iter().zip(&cells))
        .map(|(stop, cell)| Owned { stop, cell })
        .collect();
    let terms = Terms {
        backoff_us: world.backoff_us,
        cap_us: (BACKOFF_CAP_US / 5).max(world.backoff_us),
        run_behind_us: 42_000_000,
        start_us: 10_000_000,
        tries: PUBLISH_TRIES,
    };
    let longer = Wait {
        name: "the backoff of the case",
        effect: "the owner stands in it until the case ends",
    };
    let (stop, clock) = (AtomicBool::new(false), BootClock::default());
    let (statuses, last) = (RefCell::new([Vec::new(), Vec::new()]), Cell::new(0));
    let mut now_us = || {
        last.set(clock.now_us().unwrap_or(last.get()).max(last.get()));
        last.get()
    };
    let took = || {
        for (cell, seen) in cells.iter().zip(statuses.borrow_mut().iter_mut()) {
            seen.extend(std::iter::from_fn(|| cell.take()).take(2));
        }
    };
    let mut park = || {
        took();
        let asked = asks(&Now {
            statuses: &statuses.borrow(),
            said: &lines.lock().unwrap(),
            words: &words,
        });
        stop.fetch_or(asked, Ordering::AcqRel);
        std::thread::sleep(Duration::from_micros(200));
    };
    let units = first.layout().units;
    scripted_drive(Arc::clone(&world.medium));
    let mut stage = HeldDrive::<Scripted>::of(host, &ready, first.spdk(), OWNERS, units);
    let raise = Raise {
        host,
        ready: &ready,
        lines: &err,
        fails: world.fails,
    };
    let held = Cell::new(None);
    let records = ready.cards().records();
    let (errands, port) = (world.errands.as_ref(), first.dataplane().port);
    let calls = errands.map(|errands| {
        move |owner: usize, report: &StartupReport, layout: PacketLayout| {
            caller::far(Arc::clone(errands), (owner, port), report, layout)
        }
    });
    let calls = calls.as_ref().map(|calls| calls as Calls<'_>);
    let ended = raised(&raise, &mut stage, |lent| {
        let ports: Rigged<'_> = cards(lent.registrations, &records, first.dataplane(), calls);
        if let Some(deaf) = world.deaf {
            ports.deafen(deaf);
        }
        let frames = Heap(lent.registrations);
        let process = Process {
            several,
            ready: &ready,
            host,
            locks: &world.locks,
            permitted: &permitted,
            standing: 64,
            controller: None,
            bind: &bind,
            ports: &ports,
            serves: &serves,
            ranges: &ranges,
            stop: &stop,
            said: &said,
        };
        let pace = Pace {
            policy: Policy::new(terms, Some(longer)).unwrap(),
            ended,
            time: &Source::INITIAL,
            now_us: &mut now_us,
            park: &mut park,
        };
        let ran = driven(&process, &frames, pace, lent.drive);
        let (ran, over) = ran.unwrap_or_else(|refused| panic!("the counts agree: {refused:?}"));
        held.set(Some((over, ran.held.clone())));
        (ran, over)
    });
    took();
    let finished = Finished::of(ended, serves.inner.cycle_ended());
    if matches!(finished, Finished::Unproven { .. }) {
        std::mem::forget(stage);
    }
    let (over, held) = held.take().unwrap_or((Over::Closed, Vec::new()));
    Seen {
        over,
        held,
        said: lines.lock().unwrap().clone(),
        statuses: statuses.into_inner(),
        finished,
    }
}

const WORDS: u64 = 5_000;
const RANGE: u64 = 32 << 30;

fn tag(owner: usize) -> u32 {
    0x6F77_6E30 + owner as u32
}

fn object(owner: usize) -> Vec<u8> {
    let word = |at: u64| (u64::from(tag(owner)) << 32 | at).to_le_bytes();
    (0..WORDS).flat_map(word).collect()
}

fn until(done: impl Fn(&Now<'_>) -> bool) -> impl Fn(&Now<'_>) -> bool {
    let began = Instant::now();
    move |now| done(now) || began.elapsed() > Duration::from_secs(300)
}

fn in_a_child(name: &str, case: fn()) {
    crate::exact_child::run(
        &format!("host::range_serves::tests::{name}"),
        DEADLINE,
        case,
    );
}

#[test]
fn two_owners_of_one_drive_each_come_to_live_and_a_stop_of_all_ends_both_clean() {
    let name = "two_owners_of_one_drive_each_come_to_live_and_a_stop_of_all_ends_both_clean";
    in_a_child(name, || {
        let world = World::new(1);
        let seen = run(&world, |now| now.served(0) > 0 && now.served(1) > 0);
        assert_eq!(
            (seen.over, &seen.held[..], seen.proven()),
            (Over::Requested, &[][..], Some(Way::Asked)),
            "{:#?}",
            seen.said
        );
        for (owner, planned) in world.several.owners().iter().enumerate() {
            assert!(seen.served(owner), "owner {owner} serves: {:#?}", seen.said);
            let named = |status: &Status| {
                (status.volume.as_str(), status.shard.get()) == (&*planned.range, owner as u32 + 1)
            };
            assert!(seen.statuses[owner].iter().all(named), "owner {owner}");
            let last = seen.statuses[owner].last().expect("a status");
            assert_eq!(
                (last.phase, last.ended, last.tenure.is_some()),
                (Phase::Serving, None, true),
                "owner {owner}: the relay's cell takes the status of the turn that read the stop"
            );
            assert!(seen.stopped(owner, &planned.range), "{:#?}", seen.said);
        }
    });
}

#[test]
fn a_range_that_may_not_be_formatted_is_refused_and_asked_again_behind_its_backoff_while_the_other_serves()
 {
    let name = "a_range_that_may_not_be_formatted_is_refused_and_asked_again_behind_its_backoff_while_the_other_serves";
    in_a_child(name, || {
        let world = World::over(2, [Content::Format, Content::Incarnation(9)]);
        let beside = Cell::new(None);
        let seen = run(&world, |now| {
            if now.starts(1) == 3 && beside.get().is_none() {
                beside.set(Some(now.served(0)));
            }
            beside.get().is_some_and(|at| now.served(0) >= at + 2)
        });
        assert_eq!(
            (seen.over, &seen.held[..], seen.proven()),
            (Over::Requested, &[][..], Some(Way::Asked)),
            "{:#?}",
            seen.said
        );
        let refusal = "owner 1: its start is refused: the assignment: it expects the content of incarnation 9 \
                       and gives no permission to format; this build brings a range up to no expected content";
        let refused = seen.said.iter().filter(|line| *line == refusal).count();
        assert!((3..=4).contains(&refused), "{:#?}", seen.said);
        assert!(seen.statuses[1].is_empty(), "a refused start says no phase");
        let own = |line: &&String| line.starts_with("owner 0: incarnation ");
        let own = seen.said.iter().filter(own).count();
        assert_eq!(
            own, 2,
            "owner 0 starts once and ends once: {:#?}",
            seen.said
        );
        let at: Vec<u64> = (seen.said.iter())
            .filter_map(|line| {
                line.strip_prefix("owner 1: incarnation ")?
                    .split_once(" starts")
            })
            .map(|(number, _)| number.parse().unwrap())
            .collect();
        let gaps: Vec<u64> = at.windows(2).map(|pair| pair[1] - pair[0]).collect();
        assert!(
            gaps[0] >= WAIT_US && gaps[1] >= 2 * WAIT_US,
            "each next start waits longer: {gaps:?}"
        );
    });
}

#[test]
fn an_owner_whose_card_shows_no_reset_ends_held_and_its_neighbour_serves_on() {
    let name = "an_owner_whose_card_shows_no_reset_ends_held_and_its_neighbour_serves_on";
    in_a_child(name, || {
        let world = World {
            deaf: Some(1),
            ..World::new(3)
        };
        let beside = Cell::new(None);
        let seen = run(&world, |now| {
            if now.served(0) > 0 && now.served(1) > 0 {
                now.words[1].store(true, Ordering::Release);
            }
            let ended = now
                .said
                .iter()
                .any(|line| *line == stays(1, 2, true, Ground::Iommu));
            if ended && beside.get().is_none() {
                beside.set(Some(now.served(0)));
            }
            beside.get().is_some_and(|at| now.served(0) >= at + 2)
        });
        assert_eq!(
            (seen.over, &seen.held[..], seen.proven()),
            (Over::Requested, &[1][..], None),
            "{:#?}",
            seen.said
        );
        let own = |owner: usize| {
            let named = format!("owner {owner}: incarnation ");
            let ends = |line: &&String| line.starts_with(&named) && line.contains(" ended ");
            seen.said.iter().filter(ends).cloned().collect::<Vec<_>>()
        };
        let (kept, whole) = (own(1), own(0));
        assert!(
            kept.len() == 1 && kept[0].contains("its port is not proven stopped"),
            "{kept:#?}"
        );
        assert!(
            whole.len() == 1 && whole[0].ends_with(" ended Stopped, as planned"),
            "{whole:#?}"
        );
        let last = seen.said.last().unwrap();
        assert!(
            last.starts_with("every owner of this process has ended, and owner 1, range 1 of the drive's 2, still holds "),
            "{last}"
        );
    });
}

#[test]
fn an_owner_whose_store_cycle_is_not_whole_starts_no_more_and_its_neighbour_serves_on() {
    let name = "an_owner_whose_store_cycle_is_not_whole_starts_no_more_and_its_neighbour_serves_on";
    in_a_child(name, || {
        let world = World::new(4);
        let shut = Cell::new(false);
        let beside = Cell::new(None);
        let seen = run(&world, |now| {
            if now.served(0) > 0 && now.served(1) > 0 && !shut.replace(true) {
                unreadable(&world.record(1));
            }
            let ended = |line: &String| line.starts_with("owner 1: ended ");
            if now.said.iter().any(ended) && beside.get().is_none() {
                beside.set(Some(now.served(0)));
            }
            beside.get().is_some_and(|at| now.served(0) >= at + 3)
        });
        assert_eq!(
            (seen.over, &seen.held[..], seen.proven()),
            (Over::Requested, &[][..], Some(Way::Reset)),
            "{:#?}",
            seen.said
        );
        let own = |line: &&String| line.starts_with("owner 1: ended ");
        let ended: Vec<&String> = seen.said.iter().filter(own).collect();
        assert!(
            ended.len() == 1
                && ended[0].contains("cycle: a store request failed as unavailable")
                && ended[0].ends_with(
                    "the owner starts no more in this process, and its next start follows a reset"
                ),
            "{ended:#?}"
        );
        let starts = |line: &&String| {
            line.starts_with("owner 1: incarnation ") && line.contains(" starts on range ")
        };
        assert_eq!(
            seen.said.iter().filter(starts).count(),
            1,
            "{:#?}",
            seen.said
        );
    });
}

#[test]
fn an_owner_in_its_backoff_when_a_neighbour_s_port_is_lost_is_named_once_as_starting_no_more() {
    let name =
        "an_owner_in_its_backoff_when_a_neighbour_s_port_is_lost_is_named_once_as_starting_no_more";
    in_a_child(name, || {
        let world = World {
            deaf: Some(0),
            backoff_us: 120_000_000,
            ..World::over(5, [Content::Format, Content::Incarnation(9)])
        };
        let seen = run(&world, |now| {
            let refused = |line: &&String| line.starts_with("owner 1: its start is refused: ");
            if now.served(0) > 0 && now.said.iter().any(|line| refused(&line)) {
                now.words[0].store(true, Ordering::Release);
            }
            false
        });
        assert_eq!(
            (seen.over, &seen.held[..], seen.proven()),
            (Over::Done, &[0][..], None),
            "{:#?}",
            seen.said
        );
        let named = unstarted(1, 0);
        let lines = seen.said.iter().filter(|line| **line == named).count();
        assert_eq!(
            (
                lines,
                seen.said
                    .iter()
                    .filter(|line| line.contains(" starts on range "))
                    .count()
            ),
            (1, 2),
            "owner 1 waits for its second start when owner 0 loses its port: {:#?}",
            seen.said
        );
    });
}

#[test]
fn two_owners_of_one_drive_fill_one_key_and_each_reads_its_own_bytes_back_from_its_own_range() {
    let name =
        "two_owners_of_one_drive_fill_one_key_and_each_reads_its_own_bytes_back_from_its_own_range";
    in_a_child(name, || {
        let (world, errands) = World::new(6).called();
        let read = |_: &Now<'_>| errands.iter().all(|errand| errand.got().read.is_some());
        let seen = run(&world, until(read));
        let (medium, sector) = (world.medium.lock().unwrap(), world.sector as u64);
        for (owner, errand) in errands.iter().enumerate() {
            let got = errand.got();
            assert_eq!(
                (got.filled, got.read),
                (Some(UploadOutcome::Published), Some(Outcome::Complete)),
                "owner {owner}: {:#?}",
                seen.said
            );
            assert!(
                got.bytes == errand.object,
                "owner {owner} hits its own bytes"
            );
            let base = owner as u64 * RANGE;
            let within = |lba: u64, count: u32| {
                base <= lba * sector && (lba + u64::from(count)) * sector <= base + RANGE
            };
            let wrote = world.wrote[owner].lock().unwrap();
            let astray: Vec<_> = wrote.iter().filter(|(lba, n)| !within(*lba, *n)).collect();
            assert!(
                !wrote.is_empty() && astray.is_empty(),
                "owner {owner} writes in its own range alone: {astray:?}"
            );
            let own = |half: &&[u8; 4]| **half == tag(owner).to_le_bytes();
            let words = |bytes: &[u8]| bytes.as_chunks().0.iter().filter(own).count();
            let (mut inside, mut outside) = (0, 0);
            for (lba, bytes) in medium.iter() {
                match within(*lba, 1) {
                    true => inside += words(bytes),
                    false => outside += words(bytes),
                }
            }
            assert_eq!(
                (inside as u64, outside),
                (WORDS, 0),
                "owner {owner}: the words of its object on the drive, inside its range and outside"
            );
            let range = &world.several.owners()[owner].range;
            assert!(seen.stopped(owner, range), "{:#?}", seen.said);
        }
        assert_eq!(seen.proven(), Some(Way::Asked), "{:#?}", seen.said);
    });
}

#[test]
fn an_owner_starts_again_in_one_process_where_the_host_s_iommu_contains_the_devices_whatever_the_file_admits()
 {
    let name = "an_owner_starts_again_in_one_process_where_the_host_s_iommu_contains_the_devices_whatever_the_file_admits";
    in_a_child(name, || {
        let world = World {
            observed: DmaObserved {
                guest_iommu: Some(true),
                vfio_no_iommu: Some(false),
                movable: None,
            },
            ..World::stated(11, Some([Content::Format; 2]), true)
        };
        let marked = world.state().join(crate::bind::BOOT_MARK_NAME);
        let asked = Cell::new(false);
        let seen = run(&world, |now| {
            assert!(!marked.exists(), "the start laid no mark of the boot");
            if now.served(1) > 0 && !asked.replace(true) {
                now.stops(1);
            }
            now.starts(1) == 2 && now.served(1) > 0 && now.served(0) > 0
        });
        assert_eq!(
            (seen.over, &seen.held[..], seen.proven()),
            (Over::Requested, &[][..], Some(Way::Asked)),
            "{:#?}",
            seen.said
        );
        let refused = seen.said.iter().any(|line| line.contains(" is refused"));
        assert!(!refused, "{:#?}", seen.said);
    });
}

#[test]
fn each_owner_opens_the_function_of_its_own_record_and_the_shard_of_its_own_number() {
    let name = "each_owner_opens_the_function_of_its_own_record_and_the_shard_of_its_own_number";
    in_a_child(name, || {
        let (world, errands) = World::new(7).called();
        let answered = |_: &Now<'_>| errands.iter().all(|errand| errand.got().session);
        let seen = run(&world, until(answered));
        let own = [
            ("0000:77:00.0", "vol-0123456789abcd20", 1),
            ("0000:77:01.0", "vol-0123456789abcd21", 2),
        ];
        for (owner, (function, volume, shard)) in own.into_iter().enumerate() {
            let got = errands[owner].got();
            assert_eq!(
                (&*got.function, got.session),
                (function, true),
                "owner {owner} opens its own function and answers at that function's address: {:#?}",
                seen.said
            );
            let statuses = &seen.statuses[owner];
            let named =
                |status: &Status| (status.volume.as_str(), status.shard.get()) == (volume, shard);
            assert!(
                !statuses.is_empty() && statuses.iter().all(named),
                "owner {owner} opens the shard of its own number: {statuses:?}"
            );
            assert!(seen.stopped(owner, volume), "{:#?}", seen.said);
        }
    });
}

#[test]
fn a_first_life_of_both_ranges_passes_the_assignments_that_one_init_of_the_drive_wrote() {
    let name =
        "a_first_life_of_both_ranges_passes_the_assignments_that_one_init_of_the_drive_wrote";
    in_a_child(name, || {
        let world = World::stated(14, None, false);
        assert!(!world.record(0).exists() && !world.record(1).exists());
        let seen = run(&world, |now| now.served(0) > 0 && now.served(1) > 0);
        assert_eq!(
            (seen.over, &seen.held[..], seen.proven()),
            (Over::Requested, &[][..], Some(Way::Asked)),
            "{:#?}",
            seen.said
        );
        for (owner, planned) in world.several.owners().iter().enumerate() {
            let function = &world.cards[owner].eni.as_ref().unwrap().eni.bdf;
            let serves = format!(
                "owner {owner}: serves range {} as shard {} through the network function {function}",
                planned.range,
                owner + 1
            );
            assert!(seen.said.contains(&serves), "{:#?}", seen.said);
            let short = format!(
                "owner {owner}: the network function {function} grants a receive ring of 512 frames where the plan asks for 1024"
            );
            assert!(
                seen.said.iter().any(|line| line.starts_with(&short)),
                "{:#?}",
                seen.said
            );
            assert!(seen.served(owner), "owner {owner}: {:#?}", seen.said);
        }
    });
}

#[test]
fn a_start_behind_one_that_was_cut_between_the_first_records_of_two_ranges_serves_both() {
    let name =
        "a_start_behind_one_that_was_cut_between_the_first_records_of_two_ranges_serves_both";
    in_a_child(name, || {
        let world = World::stated(15, None, false);
        world.cut_behind_the_first_range();
        assert!(world.record(0).exists() && !world.record(1).exists());
        let seen = run(&world, |now| now.served(0) > 0 && now.served(1) > 0);
        assert_eq!(
            (seen.over, &seen.held[..], seen.proven()),
            (Over::Requested, &[][..], Some(Way::Asked)),
            "{:#?}",
            seen.said
        );
        assert!(seen.served(0) && seen.served(1), "{:#?}", seen.said);
    });
}

#[test]
fn a_drive_whose_served_ranges_lost_their_shard_records_and_the_log_gets_no_first_record_again() {
    let name = "a_drive_whose_served_ranges_lost_their_shard_records_and_the_log_gets_no_first_record_again";
    in_a_child(name, || {
        let world = World::stated(16, None, false);
        let made = || {
            let lock = OwnerLock::acquire(&world.setup.state).unwrap();
            let store = RangesStore::open(&lock, OWNERS)?;
            store.first_records(&world.several.ranges(), &world.drive)
        };
        let lost = || {
            let log = world.setup.state.join(STORE_DIR).join("watermark");
            for file in [world.record(0), world.record(1), log] {
                std::fs::remove_file(file).unwrap();
            }
        };
        made().unwrap();
        lost();
        assert_eq!(made(), Ok(()), "control: no range has served");
        let seen = run(&world, |now| now.served(0) > 0 && now.served(1) > 0);
        assert!(seen.served(0) && seen.served(1), "{:#?}", seen.said);
        lost();
        let refused = made().expect_err("a lost record");
        let first = &world.several.owners()[0].range;
        let named = format!(
            "soak store: shard 1 is absent and {first} has a record that no first start of its range left; "
        );
        assert!(refused.starts_with(&named), "{refused}");
        assert!(!world.record(0).exists() && !world.record(1).exists());
    });
}

#[test]
fn an_owner_whose_clocks_are_refused_starts_again_behind_its_backoff_beside_a_serving_neighbour() {
    let name = "an_owner_whose_clocks_are_refused_starts_again_behind_its_backoff_beside_a_serving_neighbour";
    in_a_child(name, || {
        let world = World::new(17);
        world.clockless.store(true, Ordering::Release);
        let seen = run(&world, |now| now.served(0) > 0 && now.served(1) > 0);
        assert_eq!(
            (seen.over, &seen.held[..], seen.proven()),
            (Over::Requested, &[][..], Some(Way::Asked)),
            "{:#?}",
            seen.said
        );
        let refused = |line: &&String| {
            line.starts_with("owner ")
                && line[7..] == *": its start is refused: the clock's reader is refused"
        };
        assert_eq!(
            seen.said.iter().filter(refused).count(),
            1,
            "{:#?}",
            seen.said
        );
        assert!(seen.served(0) && seen.served(1), "{:#?}", seen.said);
    });
}

#[test]
fn behind_a_reset_alone_every_owner_parks_and_behind_a_wipe_of_each_range_as_well_every_owner_serves()
 {
    let name = "behind_a_reset_alone_every_owner_parks_and_behind_a_wipe_of_each_range_as_well_every_owner_serves";
    in_a_child(name, || {
        let world = World::stated(18, None, false);
        let both = |now: &Now<'_>| now.served(0) > 0 && now.served(1) > 0;
        let first = run(&world, until(both));
        assert_eq!([0, 1].map(|owner| first.served(owner)), [true; 2]);

        world.reset();
        let stood = world.medium.lock().unwrap().clone();
        let parked = [0, 1].map(|owner| format!("owner {owner}: phase Parked"));
        let parks = |now: &Now<'_>| parked.iter().all(|line| now.says(line));
        let behind = run(&world, until(parks));
        assert!(
            parked.iter().all(|line| behind.said.contains(line)),
            "{:#?}",
            behind.said
        );
        assert_eq!([0, 1].map(|owner| behind.served(owner)), [false; 2]);
        let kept = *world.medium.lock().unwrap() == stood;
        assert!(
            kept,
            "a start over the roots of the earlier cycle writes no sector"
        );

        world.reset();
        let sector = world.sector as u64;
        let mut medium = world.medium.lock().unwrap();
        medium.retain(|lba, _| lba * sector % RANGE >= 32_768);
        drop(medium);
        let served = run(&world, until(both));
        assert_eq!(
            [0, 1].map(|owner| served.served(owner)),
            [true; 2],
            "{:#?}",
            served.said
        );
    });
}

#[test]
fn an_owner_that_waits_behind_the_refused_first_owner_says_so_once_with_that_owner_s_cause() {
    let name =
        "an_owner_that_waits_behind_the_refused_first_owner_says_so_once_with_that_owner_s_cause";
    in_a_child(name, || {
        let world = World::over(19, [Content::Incarnation(9), Content::Format]);
        let seen = run(&world, until(|now| now.starts(0) > 3));
        let waits = |line: &&String| line.starts_with("owner 1 waits to start: ");
        let waits: Vec<&String> = seen.said.iter().filter(waits).collect();
        let cause = "owner 0, whose start gives it one, ended ahead of it: its start is refused: the assignment: it \
                     expects the content of incarnation 9";
        assert!(
            waits.len() == 1 && waits[0].contains(cause),
            "{:#?}",
            seen.said
        );
        assert!(!seen.served(1), "{:#?}", seen.said);
    });
}

#[test]
fn two_owners_behind_the_process_s_word_state_it_and_the_next_start_of_one_states_its_own_end() {
    let name = "two_owners_behind_the_process_s_word_state_it_and_the_next_start_of_one_states_its_own_end";
    in_a_child(name, || {
        let world = World::new(20);
        let asked = Cell::new(false);
        let seen = run_behind(&world, Some(Ended::Fault), |now| {
            if now.served(0) > 0 && now.served(1) > 0 && !asked.replace(true) {
                now.stops(1);
            }
            let labelled = |status: &Status| status.ended != Some(Ended::Fault);
            now.statuses[1].iter().any(labelled)
        });
        let labels = |owner: usize| {
            let mut runs: Vec<(u64, Option<Ended>)> = (seen.statuses[owner].iter())
                .map(|status| (status.incarnation.get(), status.ended))
                .collect();
            runs.dedup();
            runs.into_iter().map(|(_, ended)| ended).collect::<Vec<_>>()
        };
        assert_eq!(labels(0), [Some(Ended::Fault)], "{:#?}", seen.said);
        assert_eq!(
            labels(1),
            [Some(Ended::Fault), Some(Ended::Stopped)],
            "{:#?}",
            seen.said
        );
    });
}

/// The registrant line's offer ([`super::offer_registrant`]). An accepted open that carries its registrants,
/// warm, cold or fresh, offers the handoff one line, the type's text with its line feed, and the sink takes
/// each whole; a refused open, an accepted one with no digests and a caller with no handoff offer nothing. An
/// offer that took a refused open for an accepted one, or that printed a line for an absent set of digests,
/// counts one line more.
///
/// The offer never waits. Over a queue of one place whose drain thread stands inside a write, the second
/// line takes the place and the third is turned down and counted, and each call has returned while the sink
/// still holds its first write: an offer that waited for room would stand until the case's word, which
/// comes only behind the tally's reading.
#[test]
fn an_accepted_open_s_registrant_line_is_offered_once_and_a_full_queue_turns_it_down_with_no_wait()
{
    use super::offer_registrant;
    use crate::failover::evidence::RegistrantDigests;
    use crate::host::cause::Cause;
    use crate::host::incarnation::Opening;
    use crate::native::Tally;
    use crate::net::ownership::ActivatedEpoch;
    use crate::storage::OpenReason;
    use std::io::Write;
    use std::sync::mpsc;

    /// A sink that keeps what it is given and, where it holds a gate, reports each write's start and
    /// waits for the case's word ahead of taking the bytes.
    struct Sink(
        Arc<Mutex<Vec<u8>>>,
        Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>,
    );
    impl Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if let Some((began, word)) = &self.1 {
                let _ = began.send(());
                let _ = word.recv_timeout(DEADLINE);
            }
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    const DEADLINE: Duration = Duration::from_secs(60);
    let tally = |taken, refused, written, failed| Tally {
        taken,
        refused,
        written,
        failed,
    };
    let text =
        |kept: &Arc<Mutex<Vec<u8>>>| String::from_utf8(kept.lock().unwrap().clone()).unwrap();

    let volume = VolumeId::new("vol-0a").expect("a volume name");
    let incarnation = crate::host::link::Incarnation::new(7).expect("an incarnation");
    let digests = RegistrantDigests {
        local: [0x01; 32],
        own: None,
        holder: Some([0xf3; 32]),
    };
    let (g, a) = (
        ShardGeneration::new(5).expect("a generation"),
        ActivatedEpoch::new(4).expect("an even epoch"),
    );
    let accepted = [
        Opening::Warm(g, a, Some(digests)),
        Opening::Cold(g, a, Some(digests)),
        Opening::Fresh(g, a, Some(digests)),
    ];
    let silent = [
        Opening::Warm(g, a, None),
        Opening::Refused(Cause::Open(OpenReason::Unfit)),
    ];
    let line = format!(
        "registrant volume=vol-0a incarnation=7 local={} own=none holder={}\n",
        "01".repeat(32),
        "f3".repeat(32)
    );

    let kept = Arc::new(Mutex::new(Vec::new()));
    let sink = Sink(Arc::clone(&kept), None);
    let handoff = Handoff::over(sink, "registrants", 4, 4096).expect("the handoff");
    for opening in accepted.iter().chain(&silent) {
        offer_registrant(Some(&handoff), volume, incarnation, opening);
    }
    offer_registrant(None, volume, incarnation, &accepted[0]);
    assert_eq!(handoff.finish(DEADLINE), tally(3, 0, 3, 0));
    assert_eq!(text(&kept), line.repeat(3));

    let ((began, begun), (say, word)) = (mpsc::channel(), mpsc::channel());
    let kept = Arc::new(Mutex::new(Vec::new()));
    let sink = Sink(Arc::clone(&kept), Some((began, word)));
    let handoff = Handoff::over(sink, "registrants", 1, 4096).expect("the handoff");
    offer_registrant(Some(&handoff), volume, incarnation, &accepted[0]);
    begun
        .recv_timeout(DEADLINE)
        .expect("the drain thread's first write");
    offer_registrant(Some(&handoff), volume, incarnation, &accepted[1]);
    offer_registrant(Some(&handoff), volume, incarnation, &accepted[2]);
    assert_eq!(
        handoff.tally(),
        tally(2, 1, 0, 0),
        "the queue's one place is taken and the third line is turned down, with the first write still out"
    );
    for _ in 0..2 {
        say.send(()).expect("the sink's word");
    }
    assert_eq!(handoff.finish(DEADLINE), tally(2, 1, 2, 0));
    assert_eq!(text(&kept), line.repeat(2));
}

/// A report that unwinds ends inside [`super::best_effort`]: the call returns and its caller goes on to the
/// statement behind it, with what the report did ahead of its unwind in place. A boundary that let the
/// unwind pass would end the case at the call, as it would end the driver's `opened` and the accepted
/// tenure with it.
#[test]
fn a_report_that_unwinds_ends_inside_best_effort_and_its_caller_goes_on() {
    let (ran, went_on) = (Cell::new(false), Cell::new(false));
    super::best_effort(|| {
        ran.set(true);
        std::panic::resume_unwind(Box::new("the report unwound"));
    });
    went_on.set(true);
    assert!(ran.get() && went_on.get());
    super::best_effort(|| went_on.set(false));
    assert!(!went_on.get(), "a report that returns has run whole");
}
