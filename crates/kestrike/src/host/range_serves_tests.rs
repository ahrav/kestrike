use std::cell::{Cell, RefCell};
use std::num::{NonZeroU16, NonZeroU32};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use super::{Given, RangeServes};
use crate::bind::authority_tests::{Placement, Setup, private};
use crate::bind::mappings_tests::eni;
use crate::bind::{DEVICE_LOCKS, DeviceKind, HeldStart, Mappings, Marks, Seating};
use crate::failover::assignment::{Assignment, AuthenticatedAssignment, Content};
use crate::failover::assignment_tests::{HOST_KEY, sample};
use crate::failover::attachments::{ControlPlane, InstanceId, Unlisted};
use crate::failover::identity::Incarnation;
use crate::failover::reconcile::{Reconciler, StandbyGate};
use crate::failover::records::{Ancestry, ERA, Reach, ShardRecord, VolumeId};
use crate::failover::report::Phase;
use crate::host::HostGate;
use crate::host::config::{Client as Peer, Config};
use crate::host::keys::EPOCH;
use crate::host::lane::Plane;
use crate::host::link::{Status, StatusCell};
use crate::host::owner_body::Tenure;
use crate::host::owners::{Over, Owned, Owners, Ran};
use crate::host::plan::INTERVALS;
use crate::host::plan::tests::{cpus, shared_by};
use crate::host::several::{
    Frame, Frames, Lends, Parts, Places, Ranged, Road, Serves, Several, close, guarded, road,
};
use crate::host::several_start::Cards;
use crate::host::supervise::{BACKOFF_CAP_US, BACKOFF_US, PUBLISH_TRIES, Policy, Terms};
use crate::host::time_namespace::Source;
use crate::native::bringup_tests::PEERS;
use crate::native::bringup_tests::owner_ports::{Rigged, cards, record, registered};
use crate::native::{
    ArenaRegistration, DmaPolicy, DriveStage, Environment, Handoff, Registrations, Watchdog,
    registration_tests,
};
use crate::net::ownership::ShardGeneration;
use crate::net::{KeyEntry, Keys};
use crate::soak::store::RangesStore;
use crate::storage::device::held::HeldDrive;
use crate::storage::device::held::tests::{DRIVE, NVME, rig};
use crate::storage::device::{Scripted, Sectors, assume_supplies, scripted_media, scripted_range};
use crate::storage::page_coverage::page_len;
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::test_platform::TestPlatform;
use crate::storage::{BootClock, BufferArena, EngineBudget, ServingClock, ValidatedBufferConfig};

const OWNERS: u8 = 2;
const DEADLINE: Duration = Duration::from_secs(60);
const KEY: [u8; 32] = [0x5a; 32];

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
        TestPlatform::heap(4096)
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
    media: &'w [Mutex<Sectors>],
    sector: usize,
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
        let medium = &self.media[frame.owner];
        let held = || medium.lock().unwrap_or_else(PoisonError::into_inner);
        scripted_range(std::mem::take(&mut held()), self.sector);
        let tenure = self.inner.serve(ports, frame);
        *held() = scripted_media();
        tenure
    }
}

struct World {
    setup: Setup,
    several: Several,
    locks: PathBuf,
    media: Vec<Mutex<Sectors>>,
    sector: usize,
    slot: u8,
}

fn made(dir: &Path) {
    let mut made = std::fs::DirBuilder::new();
    std::os::unix::fs::DirBuilderExt::mode(&mut made, 0o700);
    made.create(dir).expect("the owner's state directory");
}

impl World {
    fn new(slot: u8) -> Self {
        let setup = rig(NVME, &format!("0000:e8:{slot:02x}.0"), DRIVE);
        let drive = setup.lock.mappings().unwrap();
        let entry = drive.nvme.clone().unwrap();
        let (address, port) = PEERS[0];
        let client = Peer {
            principal: 11,
            address: std::net::SocketAddrV4::new(address, port),
        };
        let config = Config {
            state: setup.state.clone(),
            clients: vec![client],
            put: vec![11],
            ..shared_by(OWNERS)
        };
        let several = match road(&config, cpus(), &entry) {
            Ok(Road::Ranges(several)) => several,
            other => panic!("two owners plan the ranges of the scripted drive: {other:?}"),
        };
        for planned in several.owners() {
            let state = &planned.config.state;
            made(state);
            let own = Mappings {
                nvme: None,
                eni: Some(eni(0)),
                marks: Marks::default(),
                ..drive.clone()
            };
            own.write(&state.join("mappings")).unwrap();
            let assignment = Assignment {
                volume: planned.range.clone(),
                content: Content::Format,
                incarnation: Incarnation::new(1).unwrap(),
                ..sample()
            };
            private(&state.join("host.key"), &HOST_KEY);
            let signed = assignment.sign(&HOST_KEY).unwrap();
            private(&state.join("assignment"), &signed);
        }
        let host = setup.host();
        std::fs::write(host.proc.join("meminfo"), "MemTotal: 64000000 kB\n").unwrap();
        let pool = "devices/system/node/node0/hugepages/hugepages-2048kB";
        let pool = host.sys.join(pool);
        std::fs::create_dir_all(&pool).unwrap();
        std::fs::write(pool.join("free_hugepages"), "1000").unwrap();
        Self {
            several,
            locks: host.under_root(Path::new(DEVICE_LOCKS)),
            media: (0..OWNERS).map(|_| Mutex::default()).collect(),
            sector: entry.sector_size as usize,
            slot: 0x70 + slot,
            setup,
        }
    }

    fn provisioned(&self, store: &RangesStore<'_>) {
        for (owner, planned) in (0..OWNERS).zip(self.several.owners()) {
            let (client, (shard, host, namespace)) = store.client(owner).unwrap();
            let page_cap = u32::try_from(page_len(INTERVALS)).unwrap();
            let record = ShardRecord {
                shard,
                generation: ShardGeneration::new(1).unwrap(),
                active: VolumeId::new(&planned.range).unwrap(),
                owner: host,
                attempts: 0,
                spare: None,
                checkpoint: None,
                cut: 0,
                pages: NonZeroU16::MIN,
                page_cap: NonZeroU32::new(page_cap).unwrap(),
                namespace,
                ancestry: Ancestry::default(),
                standby: None,
                reach: Reach::Instance,
                label: None,
                binding: None,
            };
            let (layout, instance) = (planned.plan.layout(), InstanceId::new(&sample().instance));
            let created = Reconciler::new(client).create_first(record, layout, ERA, instance);
            created.unwrap_or_else(|_| panic!("the first records of range {owner}"));
        }
    }
}

struct Seen {
    over: Over,
    held: Vec<usize>,
    said: Vec<String>,
    statuses: [Vec<Status>; 2],
    released: bool,
    cycle: bool,
}

impl Seen {
    fn served(&self, owner: usize) -> bool {
        self.statuses[owner].iter().any(Status::served)
    }
}

fn run(world: &World, asks: impl Fn(&[Vec<Status>; 2], &[String]) -> bool) -> Seen {
    let (setup, several) = (&world.setup, &world.several);
    let (host, root) = (setup.host(), &setup.lock);
    let inventory = root.mappings().unwrap();
    let store = RangesStore::open(root, OWNERS).unwrap();
    world.provisioned(&store);
    let env = Environment::detached();
    let first = &several.owners()[0].plan;
    let arena = registration_tests::new_arena();
    let mut registration = registration_tests::registered(&env, &arena);
    let places = (host, root, &inventory);
    let mut stage = HeldDrive::<Scripted>::new(places, first.spdk(), OWNERS, first.layout().units);
    let staged: &mut dyn DriveStage<'_, TestPlatform, Scripted, Error = _> = &mut stage;
    staged.claim().unwrap();
    staged.attach(&mut registration).unwrap();
    registration.map().unwrap();
    registration.verify().unwrap();
    let drive = staged.split(&registration, &arena);
    let drive = drive.unwrap_or_else(|refused| panic!("the drive splits: {refused:?}"));

    let lines: Mutex<Vec<String>> = Mutex::default();
    let said = |line: String| {
        eprintln!("{line}");
        lines.lock().unwrap().push(line);
    };
    let shown = Some((&*inventory.instance, &*inventory.boot));
    let read = Cards::read(several, root, shown).unwrap();
    let records = [0, 1].map(|owner| record(world.slot, owner));
    let ports: Rigged<'_> = cards(env.registrations(), &records, first.dataplane());
    let cells: Vec<StatusCell> = (0..OWNERS).map(|_| StatusCell::default()).collect();
    let words: Vec<AtomicBool> = (0..OWNERS).map(|_| AtomicBool::new(false)).collect();
    let entries = [KeyEntry {
        principal: 11,
        key: &KEY,
    }];
    let principals = [11];
    let keys = Keys {
        principals: &principals,
        entries: &entries,
        epoch: EPOCH,
        put: &principals,
    };
    let handoff = |name| Handoff::over(std::io::stderr(), name, 256, 4096).unwrap();
    let (out, err) = (handoff("opens"), handoff("lines"));
    let instance = inventory.instance.clone();
    let gates = |_: &AuthenticatedAssignment| (HostGate::serving(), StandbyGate::qualified());
    let plane = |_: &Config, _: VolumeId| Plane(Box::new(Listing(instance.clone())));
    let platform = || TestPlatform::heap(4096);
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
            clock: &ScriptedClock::trusted,
            platform: &platform,
            cells: &cells,
            out: &out,
            err: &err,
            said: &said,
            pause: &std::thread::sleep,
        }),
        media: &world.media,
        sector: world.sector,
    };
    let bind = |_: u32| Ok(None);
    let permitted: Vec<u32> = (0..12).collect();
    let seating = Seating {
        permitted: &permitted,
        standing: 64,
        controller: None,
        arena: 0,
        checks: 0,
        bind: &bind,
    };
    let admitted = several.admitted(host, &world.locks, &seating, Ok(()));
    let admitted = admitted.unwrap_or_else(|unfit| panic!("the host holds two owners: {unfit}"));
    let places = Places::new(host, &world.locks, usize::from(OWNERS));
    let frames = Heap(env.registrations());
    let ranged = Ranged::new(Parts {
        several,
        cards: &read,
        places: &places,
        permitted: &permitted,
        standing: 64,
        controller: None,
        bind: &bind,
        frames: &frames,
        held: None,
        ports: &ports,
        serves: &serves,
        said: &said,
    });
    let ranges: Vec<Owned<'_>> = (words.iter().zip(&cells))
        .map(|(stop, cell)| Owned { stop, cell })
        .collect();
    let terms = Terms {
        backoff_us: BACKOFF_US,
        cap_us: BACKOFF_CAP_US,
        run_behind_us: 42_000_000,
        start_us: 10_000_000,
        tries: PUBLISH_TRIES,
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
        let asked = asks(&statuses.borrow(), &lines.lock().unwrap());
        stop.fetch_or(asked, Ordering::AcqRel);
        std::thread::sleep(Duration::from_micros(200));
    };
    let ran = several.run(
        &admitted,
        Owners {
            holder: guarded(drive, ranged.serial(), &said),
            ranges: &ranges,
            policy: Policy::new(terms, None).unwrap(),
            time: &Source::INITIAL,
            stop: &stop,
            now_us: &mut now_us,
            park: &mut park,
        },
        &ranged,
        &said,
    );
    let ran = ran.unwrap_or_else(|unstarted| panic!("the counts agree: {unstarted:?}"));
    took();
    let (over, held) = (ran.over, ran.held.clone());
    let ran = Ran {
        over: ran.over,
        held: ran.held,
        holder: ran.holder.into_inner(),
    };
    let watchdog = registration_tests::watchdog();
    let closed = close(ran, || Ok(()), registration, &watchdog, None);
    let released = closed.released();
    if !released {
        std::mem::forget(closed);
    }
    let cycle = serves.inner.cycle_ended();
    Seen {
        over,
        held,
        said: lines.lock().unwrap().clone(),
        statuses: statuses.into_inner(),
        released,
        cycle,
    }
}

fn in_a_child(name: &str, case: fn()) {
    let id = format!("host::range_serves::tests::{name}");
    crate::exact_child::run(&id, DEADLINE, case);
}

#[test]
fn two_owners_of_one_drive_each_come_to_live_and_a_stop_of_all_ends_both_clean() {
    let name = "two_owners_of_one_drive_each_come_to_live_and_a_stop_of_all_ends_both_clean";
    in_a_child(name, || {
        let world = World::new(1);
        let served = |statuses: &[Vec<Status>; 2]| {
            let served = |seen: &Vec<Status>| seen.iter().any(Status::served);
            statuses.iter().all(served)
        };
        let seen = run(&world, |statuses, said| {
            assert!(said.len() < 200, "the owners go on starting: {said:#?}");
            served(statuses)
        });
        assert_eq!(
            (seen.over, &seen.held[..], seen.released, seen.cycle),
            (Over::Requested, &[][..], true, false),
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
            let own = |line: &&String| line.starts_with(&format!("owner {owner}: "));
            let told: Vec<&String> = seen.said.iter().filter(own).collect();
            let ends = format!("on range {} ended Stopped, as planned", planned.range);
            assert!(
                told.last().is_some_and(|line| line.ends_with(&ends)),
                "{told:#?}"
            );
        }
    });
}
