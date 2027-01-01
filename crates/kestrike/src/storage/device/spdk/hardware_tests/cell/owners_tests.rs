super::binding::head_form! {
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use super::cap::Capped;
use super::counted::{
    Seated, Several, asked as asked_of, late_ns, load_of, standing, unattended, unmarked,
};
use super::lent::entered;
use super::loads::{Answer, Ask, End, Load, Pace, Planned, Stated, Tenure};
use super::ops::{BLOCK, BLOCKS, Class, Compare, Op, Pool, Request};
use super::owner::{CellRig, Cut};
use super::owner_tests::Scratch;
use super::owners::{
    Laid, Lease, Member, Offered, Ranges, Served, judged, lived, phase, record, run, seated,
};
use super::peer::{Prepares, Form, LaidLines, TTL_MS, Watch};
use super::shipped::{Behind, Device, KILLED, Plan, Report, Seats, Sizes};
use super::sim::Sim;
use super::timed::Row;
use crate::bind::authority_tests::{Setup, owner_records, owner_setup};
use crate::bind::{DeviceKind, FreshRecords, Mappings, NvmeBinding, OwnerLock, identity_reach};
use crate::failover::admission::AdmissionError;
use crate::failover::attachments::InstanceId;
use crate::failover::identity::Split;
use crate::failover::record::LocalRecord;
use crate::failover::records::Reach;
use crate::failover::restart::LocalSource;
use crate::host::fencer::Kept;
use crate::host::owners::Holding;
use crate::host::plan::tests::{SharedMemory, holding_mib};
use crate::native::{ArenaRegistration, DeviceStopped, Environment, Watchdog, registration_tests};
use crate::net::{HOLD_VERDICTS, LEAVES_HITS, VERDICT_HELD};
use crate::storage::device::connect::{Compared, ConnectError, FreshAdmission, SingleConnected};
use crate::storage::device::sim::{SimDisk, media};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::test_platform::Log;
use crate::storage::volume_fixture::facts_for;
use crate::storage::{
    AttachFacts, AttachShape, BufferArena, CpuSet, FormatId, HeadSlots, IO_UNIT, QueueGrant,
    SpdkAttachError, SpdkConfig, Turn,
};

const DRIVE: &str = "vol-0123456789abcd";
const SIZES: Sizes = Sizes {
    volume_bytes: 1 << 30,
    keys_max: 1024,
    object_bytes: 253_888,
    engine_bytes: crate::host::config::ENGINE_BYTES,
    rates: None,
};
const KEYS: u64 = 8;
const THEIRS: u64 = 256;
const CLASS: Class = Class {
    metadata: 64,
    body: 4_096,
};
const WAIT_NS: u64 = 600_000_000_000;

fn facts(capacity: u64) -> Option<AttachFacts> {
    let (kind, shape) = crate::host::plan::planned_shape("nvme");
    let mut facts = facts_for(capacity, shape.buffer_bytes);
    facts.kind = kind;
    facts.identify.grant(QueueGrant {
        entries: 1024,
        commands: 1023,
        pairs: AttachShape::queue_pairs(kind),
        part: 262_144,
    });
    Some(facts)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Check {
    Body,
    Hit,
}

/// One planted fault of a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plant {
    Nothing,
    /// The attach of this owner's range is refused.
    Refused(usize),
    /// This owner ends its life with a fault in the phase of this number.
    Killed(usize, u32),
    /// Each turn of this owner unwinds from the phase of this number on, so its teardown unwinds as well.
    Unwinds(usize, u32),
    UnwindsOut(usize, Check),
    /// The first undo's watchdog panics, outside every tenure.
    Outside,
    /// Every owner's commands go to the first range from the phase of this number on: the range's offset is dropped.
    OffsetDropped(u32),
    LateUntilAsked(Duration),
}

/// A simulated drive: a medium for each range, under the loop's own holder.
struct Simulated {
    drive: NvmeBinding,
    setups: Vec<Mutex<Setup>>,
    media: Vec<Mutex<Vec<u8>>>,
    head: Arc<Mutex<Option<HeadSlots>>>,
    seats: Arc<Held>,
    plant: Plant,
    hit_waits: Arc<AtomicBool>,
    logs: Mutex<Vec<Log>>,
    /// Who hands over the finished datagrams of each owner's lanes.
    watch: Watch,
}

/// The seats that the holder has out, and the events of the run in their order.
#[derive(Default)]
struct Held {
    out: AtomicU32,
    lent: AtomicU32,
    struck: AtomicBool,
    events: Mutex<Vec<String>>,
}

impl Held {
    fn say(&self, event: String) {
        (self.events.lock().unwrap_or_else(PoisonError::into_inner)).push(event);
    }
}

struct Seat {
    head: Option<HeadSlots>,
    held: Arc<Held>,
}

impl Drop for Seat {
    fn drop(&mut self) {
        self.held.out.fetch_sub(1, Ordering::AcqRel);
    }
}

struct Lender {
    head: Arc<Mutex<Option<HeadSlots>>>,
    held: Arc<Held>,
    closing: bool,
}

impl Holding for Lender {
    type Seat = Seat;

    fn lend(&mut self, range: usize) -> Option<Seat> {
        if self.closing {
            return None;
        }
        self.held.out.fetch_add(1, Ordering::AcqRel);
        self.held.lent.fetch_add(1, Ordering::AcqRel);
        let head = *self.head.lock().unwrap();
        Some(Seat {
            head: head.filter(|_| range > 0),
            held: Arc::clone(&self.held),
        })
    }

    fn waits(&self, range: usize) -> bool {
        range > 0 && self.head.lock().unwrap().is_none()
    }

    fn turn(&mut self, _: u64) -> Turn {
        match (self.closing, self.held.out.load(Ordering::Acquire)) {
            (false, _) => Turn::Lending,
            (true, 0) => Turn::Stopped,
            (true, _) => Turn::Closing,
        }
    }

    fn turn_beside(&mut self, now_us: u64) -> Turn {
        self.turn(now_us)
    }

    fn close(&mut self, _: u64) {
        if !std::mem::replace(&mut self.closing, true) {
            self.held.say("close".to_owned());
        }
    }

    fn ended_proof(&mut self, _: usize) -> Option<DeviceStopped> {
        None
    }
}

struct Range<'x> {
    at: usize,
    place: usize,
    sim: Sim<'x>,
    ranges: &'x Simulated,
    lock: &'x OwnerLock,
    mapped: NvmeBinding,
    config: SpdkConfig,
    platform: &'x TestPlatform,
    control: &'x super::shipped::Control,
    seat: Seat,
    asked: bool,
}

impl<'a> Device<'a, TestPlatform> for Range<'_> {
    type Disk = Capped<SimDisk>;

    fn admit(&mut self, _: Reach) -> Result<FreshAdmission, SpdkAttachError> {
        let record = LocalSource::local(self.lock)
            .map_err(|_| SpdkAttachError::Authority(AdmissionError::Record))?;
        let authority = crate::bind::AttachAuthority::of(record, self.mapped.clone());
        Ok(FreshAdmission::of(authority, self.config))
    }

    fn connect(
        &mut self,
        kept: Kept,
        _: &'a BufferArena<TestPlatform>,
    ) -> SingleConnected<Capped<SimDisk>> {
        let Kept::Admission(admitted) = &kept else {
            panic!("a fresh life of a range connects behind an admission");
        };
        let refused = self.ranges.plant == Plant::Refused(self.at);
        let Some(capped) = (!refused).then(|| self.sim.driver().ok()).flatten() else {
            return Err(ConnectError::Attach(SpdkAttachError::Connect));
        };
        let reach = identity_reach(self.mapped.kind, self.mapped.pci);
        let control = self.sim.control().expect("a started driver's control");
        control.state_single_reach(admitted.pair(), reach);
        Ok((capped, admitted.pair(), Compared::assumed()))
    }

    fn head(&self) -> Option<HeadSlots> {
        self.seat.head
    }

    fn rooted(&mut self, format: FormatId, _: &Capped<SimDisk>) {
        if self.at == 0 {
            *self.ranges.head.lock().unwrap() = Some(HeadSlots::Roots(format, None));
        }
    }

    fn turn(&mut self, ticks_ns: u64) {
        let index = self.control.phase.load(Ordering::Acquire);
        self.asked |= index > 0;
        match self.ranges.plant {
            Plant::Killed(at, phase) if (at, phase) == (self.at, index) => {
                self.control.fault.store(true, Ordering::Release);
            }
            Plant::Unwinds(at, phase) if at == self.at && index >= phase => {
                panic!("planted in a turn of the owner");
            }
            Plant::UnwindsOut(at, check) if at == self.at => {
                let out = match check {
                    Check::Body => {
                        HOLD_VERDICTS.set(true);
                        VERDICT_HELD.get()
                    }
                    Check::Hit => self.ranges.hit_waits.load(Ordering::Acquire),
                };
                assert!(!out, "planted in a turn of the owner with a check out");
            }
            Plant::LateUntilAsked(by) if !self.asked && self.control.live.load(Ordering::Acquire) => {
                std::thread::sleep(by);
            }
            _ => {}
        }
        if matches!(self.ranges.plant, Plant::OffsetDropped(phase) if index >= phase) {
            self.place = 0;
        }
        let mut medium = self.ranges.media[self.place]
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        std::mem::swap(&mut *self.sim.media.borrow_mut(), &mut *medium);
        self.sim.service();
        std::mem::swap(&mut *self.sim.media.borrow_mut(), &mut *medium);
        drop(medium);
        self.platform.ticks(&[Some(ticks_ns)]);
    }

    fn stop(&mut self, disk: Capped<SimDisk>) -> Result<(), Cut> {
        self.seat.held.say(format!("stop {}", self.at));
        self.sim.stop_driver(disk)
    }
}

impl Simulated {
    fn new(owners: u8, plant: Plant) -> Self {
        let sample = crate::bind::mappings_tests::sample(None);
        let drive = NvmeBinding {
            volume: DRIVE.to_owned(),
            kind: DeviceKind::Nvme,
            pci: (0x1d0f, 0xcd01),
            capacity: u64::from(owners) * (2 << 30),
            ..sample.nvme.clone().expect("the sample's entry")
        };
        let setup = |index: u8| {
            let split = Split::new(owners, index).expect("the split");
            let name = split.name(DRIVE).expect("the range's name");
            let setup = owner_setup();
            let entry = NvmeBinding {
                volume: name.clone(),
                ..drive.clone()
            };
            let mappings = Mappings {
                nvme: Some(entry),
                ..sample.clone()
            };
            mappings.write(&setup.state.join("mappings")).unwrap();
            let issued = crate::failover::fresh::tests::local_record();
            let binding = crate::failover::record::Binding {
                volume: name,
                ..issued.binding().clone()
            };
            let exhid = issued.pair().exhid.bytes();
            let record = LocalRecord::fresh(binding, issued.pair().key, || Some(exhid)).unwrap();
            std::fs::remove_file(setup.state.join("authority")).unwrap();
            let mut setup = setup;
            setup.lock.persist_local(&record).unwrap();
            // The process takes the lock of the state directory, so the fixture's own moves aside.
            let beside = setup.state.parent().expect("a parent").join("beside");
            let owner = std::fs::metadata(&setup.state).unwrap();
            let uid = std::os::unix::fs::MetadataExt::uid(&owner);
            crate::bind::prepare_state_dir(&beside, uid).unwrap();
            setup.lock = OwnerLock::acquire(&beside).unwrap();
            Mutex::new(setup)
        };
        let bytes = SIZES.volume_bytes as usize + IO_UNIT;
        let setups = (0..owners).map(setup).collect();
        Self {
            drive,
            setups,
            media: (0..owners).map(|_| Mutex::new(vec![0; bytes])).collect(),
            head: Arc::default(),
            seats: Arc::default(),
            plant,
            hit_waits: Arc::default(),
            logs: Mutex::default(),
            watch: Watch::None,
        }
    }

    fn lender(&self) -> Lender {
        Lender {
            head: Arc::clone(&self.head),
            held: Arc::clone(&self.seats),
            closing: false,
        }
    }

    fn plan(&self, at: usize, seats: Seats) -> Plan {
        let setup = self.setups[at].lock().unwrap();
        let instance = InstanceId::new(&owner_records(&setup).binding.instance).unwrap();
        let of = (self.setups.len() as u8, at as u8);
        let placed = (setup.state.as_path(), instance);
        Plan::of_owner(&SIZES, &self.drive, placed, seats, 0, of).unwrap()
    }

    fn owners(&self) -> (Vec<Member>, Vec<Laid>) {
        let store = Behind::new(0);
        let owner = |at: usize| {
            let seats = Seats {
                recovery: crate::host::plan::recovery_cpus().unwrap().0,
                watch: self.watch,
                ..Seats::unplaced()
            };
            let state = self.setups[at].lock().unwrap().state.clone();
            Member::laid(self.plan(at, seats), state, store.clone()).unwrap()
        };
        (0..self.setups.len()).map(owner).unzip()
    }
}

impl Ranges for Simulated {
    type Platform = TestPlatform;
    type Seat = Seat;
    type Env = Environment;

    fn platform(&self) -> TestPlatform {
        let platform = TestPlatform::heap(4096);
        self.logs.lock().unwrap().push(platform.log());
        platform
    }

    fn env(&self) -> Environment {
        Environment::detached()
    }

    fn register<'a>(
        &self,
        _: &Plan,
        env: &'a Environment,
        arena: &'a BufferArena<TestPlatform>,
    ) -> Result<ArenaRegistration<'a>, String> {
        Ok(registration_tests::ready(env, arena))
    }

    fn watchdog(&self) -> Result<Watchdog, String> {
        if self.plant == Plant::Outside && !self.seats.struck.swap(true, Ordering::AcqRel) {
            panic!("planted outside a tenure");
        }
        Ok(registration_tests::watchdog())
    }

    fn life(
        &self,
        at: usize,
        owner: &Member,
        lease: Lease<'_, '_, '_, TestPlatform, Seat>,
    ) -> (Result<Report, String>, Option<DeviceStopped>) {
        let setup = self.setups[at]
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if self.plant == Plant::UnwindsOut(at, Check::Hit) {
            LEAVES_HITS.set(Some(Arc::clone(&self.hit_waits)));
        }
        let mapped = owner.plan.mapped().clone();
        let mut local = FreshRecords {
            lock: lease.lock,
            ..owner_records(&setup)
        };
        local.binding.volume.clone_from(&mapped.volume);
        let mut sim = Sim::new(lease.arena, SIZES.volume_bytes);
        sim.facts = Some(facts);
        sim.depth = owner.plan.product().depth();
        let range = Range {
            at,
            place: at,
            sim,
            ranges: self,
            lock: lease.lock,
            mapped,
            config: owner.plan.product().spdk(),
            platform: &lease.storage.platform,
            control: &owner.control,
            seat: lease.seat,
            asked: false,
        };
        let mut clocks = || Ok(ScriptedClock::trusted());
        let (lived, _) = lived(
            owner,
            (lease.storage, lease.arena, lease.budget),
            range,
            (local, &mut clocks, TestPlatform::heap(4096)),
            lease.incarnation,
        );
        (lived, None)
    }
}

fn row(op: Op, key: u64) -> Row {
    Row {
        offset_us: None,
        request: Request {
            op,
            key,
            version: 1,
            class: 0,
        },
    }
}

fn load(at: u64, class: Class) -> Load {
    let rows = |op| (0..KEYS).map(move |key| row(op, key)).collect::<Vec<_>>();
    let pool = Pool::drawn(7 + at, class.staged(), BLOCKS * BLOCK * 64).expect("a pool");
    let (laid, asked) = (rows(Op::Fill), rows(Op::Get));
    let late = late_ns(DeviceKind::Nvme);
    Load::new(&laid, &asked, vec![class], pool, Compare::Whole, late).expect("a load")
}

struct Told {
    simulated: Simulated,
    stands: bool,
    record: serde_json::Value,
    /// Held until the simulated owners' memory is freed.
    _memory: SharedMemory,
}

/// `told` runs the command with `owners` simulated owners and pairs each owner's termination details with the command-generated tenure record.
fn told(owners: u8, plant: Plant) -> Told {
    let memory = holding_mib(170 * u32::from(owners));
    told_of(memory, Simulated::new(owners, plant))
}

fn told_of(memory: SharedMemory, simulated: Simulated) -> Told {
    let (owners, plant) = (simulated.setups.len() as u64, simulated.plant);
    let (run_of, laid) = simulated.owners();
    let class = match plant {
        Plant::UnwindsOut(_, Check::Body) => Class {
            body: 16_000,
            ..CLASS
        },
        _ => CLASS,
    };
    let mut loads: Vec<Load> = (0..owners).map(|at| load(at, class)).collect();
    let pace = Pace::Closed;
    let asks = [Ask::Standing, Ask::Own, Ask::Hits { pace, sends: KEYS }];
    let how = (&asks[..], WAIT_NS, unattended());
    let ran = run(
        &simulated,
        simulated.lender(),
        &run_of,
        (&mut loads, laid),
        how,
    );
    let (_, served): (_, Served) = ran.expect("the process's loop returns");
    let words = [
        ("OWNER", "product".to_owned()),
        ("SINCE_TRIM_BYTES", "0".to_owned()),
    ];
    let turned = asked_of(&super::shipped_tests::words(&words)).expect("the words read");
    let turned = turned.expect("the product's owner is named");
    let mut part = |_: usize, tenure: Tenure<Report>| {
        let failed: Vec<_> = tenure
            .phases
            .iter()
            .filter_map(|phase| phase.failed.clone())
            .collect();
        let report = tenure.report.as_ref();
        let clean = report.is_ok_and(|report| report.closed_cleanly);
        let stands = clean && failed.is_empty() && tenure.cut.is_none();
        let ended = report.map_or_else(Clone::clone, |report| report.ended_by.clone());
        let cut = tenure.cut.clone();
        let said = super::counted::said(&turned, (1, None, super::shipped_tests::BOOT), tenure);
        let life = serde_json::json!({"clean": clean, "ended": ended, "cut": cut, "failed": failed, "record": said});
        (stands, life)
    };
    let made = (
        &serde_json::Value::Null,
        &mut part as &mut dyn FnMut(usize, Tenure<Report>) -> _,
    );
    let (stands, record) = record(served, &run_of, made, ("apart", &Ok(())));
    println!(
        "{plant:?}: {record:#}\n{:?}",
        simulated.seats.events.lock().unwrap()
    );
    Told {
        simulated,
        stands,
        record,
        _memory: memory,
    }
}

fn owners_are_served(owners: u8, plant: Plant) {
    owners_are_served_by(owners, plant, Watch::None);
}

fn owners_are_served_by(owners: u8, plant: Plant, watch: Watch) {
    let memory = holding_mib(170 * u32::from(owners));
    let simulated = Simulated {
        watch,
        ..Simulated::new(owners, plant)
    };
    let Told {
        _memory,
        simulated,
        stands,
        record,
    } = told_of(memory, simulated);
    assert!(
        stands && record["exit"] == 0 && record["closed_cleanly"] == true,
        "{record:#}"
    );
    assert_eq!(record["owners_count"], owners);
    assert_eq!(record["ended_early"], serde_json::Value::Null);
    assert_eq!(record["said"], serde_json::json!([]));
    assert_eq!(record["controller_off_ahead_of_each_arena"], true);
    let phases = record["phases"].as_array().unwrap();
    assert_eq!(
        phases.len(),
        2,
        "the phases of gets alone are summed: {record:#}"
    );
    for phase in phases {
        // On a busy host one owner can end its few gets ahead of another's first.
        let Some(first) = phase["first_ns"].as_array() else {
            let why = phase["unsummed"].as_str().unwrap();
            assert!(why.ends_with("the owners share no window"), "{why}");
            continue;
        };
        let first: Vec<u64> = first.iter().map(|ns| ns.as_u64().unwrap()).collect();
        assert_eq!(
            first,
            vec![first[0]; usize::from(owners)],
            "closed: {phase:#}"
        );
    }
    let whole = u64::from(owners) * THEIRS;
    for (at, (foreign, part)) in (record["foreign"].as_array().unwrap().iter())
        .zip(record["owners"].as_array().unwrap())
        .enumerate()
    {
        let stated = serde_json::json!({
            "siblings_keys_asked": whole - THEIRS,
            "siblings_keys_hit": 0,
            "own_keys_asked": KEYS,
            "own_keys_whole": KEYS,
            "own_keys_of_other_bytes": 0,
        });
        assert_eq!(foreign, &stated, "owner {at}");
        assert_eq!(part["base"], at as u64 * (2 << 30), "owner {at}");
        assert_eq!(part["range"], format!("{DRIVE}{owners}{at}"));
        let life = &part["life"]["record"];
        let phases = life["phases"].as_array();
        let phases = phases.unwrap_or_else(|| panic!("owner {at}: {life:#}"));
        let names: Vec<_> = phases.iter().map(|phase| phase["phase"].as_str()).collect();
        let played = ["lay", "own", "hits", "new", "absent"].map(Some);
        assert_eq!(names, played, "owner {at}: {life:#}");
        for phase in phases {
            assert!(phase["record_waits"]["fills"].is_u64(), "{phase:#}");
            assert!(phase["command_waits"].is_u64(), "{phase:#}");
            assert!(phase["journal_least_room"].is_u64(), "{phase:#}");
            let laid = &phase["laid_ahead"];
            let ahead = ["headers", "counts", "commands"].map(|count| &laid[count]);
            assert_eq!(ahead, [&serde_json::json!(0); 3], "owner {at}: {phase:#}");
        }
        let words = [&life["seats"]["laid_lines"], &life["seats"]["changed_byte"]];
        let said = [serde_json::json!("cache"), serde_json::json!(false)];
        assert_eq!(words, said.each_ref(), "owner {at}: {life:#}");
    }
    let seats = &simulated.seats;
    let counts = (
        seats.lent.load(Ordering::Acquire),
        seats.out.load(Ordering::Acquire),
    );
    assert_eq!(
        counts,
        (u32::from(owners), 0),
        "one life an owner, and each seat came back"
    );
    let events = seats.events.lock().unwrap();
    let close = events.iter().position(|event| event == "close");
    assert_eq!(
        close,
        Some(usize::from(owners)),
        "the drive closes behind the last stop: {events:?}"
    );
}

#[test]
fn two_owners_of_a_drive_serve_their_own_keys_and_miss_the_sibling_s_and_stop_in_order() {
    owners_are_served(2, Plant::Nothing);
}

#[test]
fn eight_owners_of_a_drive_serve_their_own_keys_and_miss_the_siblings_and_stop_in_order() {
    owners_are_served(8, Plant::Nothing);
}

#[test]
fn owners_whose_turns_each_end_40_ms_late_open_every_session_and_serve_their_own_keys() {
    owners_are_served(2, Plant::LateUntilAsked(Duration::from_millis(40)));
}

/// One thread hands the datagrams of both owners' lanes over and leaves each owner's at that owner's own stop. A
/// thread that served the first owner alone, or left both at the first stop, would leave gets unanswered.
#[test]
fn one_watching_thread_serves_the_lanes_of_two_owners_and_leaves_each_at_its_own_stop() {
    let cpus = crate::host::plan::recovery_cpus().unwrap().0;
    let cpus: Vec<usize> = cpus.cpus().collect();
    let own = std::process::id() as usize % (cpus.len() - 1).max(1);
    owners_are_served_by(2, Plant::Nothing, Watch::At(cpus[own]));
}

/// A process that waited for the refused owner, or served on without it, fails here: the sibling's seat is back, and
/// the record names the refused owner.
#[test]
fn a_start_in_which_one_owner_s_attach_is_refused_gives_the_sibling_s_seat_back_and_ends_by_name() {
    let told = told(2, Plant::Refused(1));
    assert!(!told.stands && told.record["exit"] == 1);
    assert_eq!(told.record["ended_early"]["owner"], 1, "{:#}", told.record);
    let owners = &told.record["owners"];
    assert_eq!(owners[0]["life"]["clean"], true, "{:#}", told.record);
    assert_eq!(told.record["controller_off_ahead_of_each_arena"], true);
    assert_eq!(told.simulated.seats.out.load(Ordering::Acquire), 0);
    let cut = owners[0]["life"]["cut"].as_str().unwrap();
    assert!(
        cut.starts_with("owner 1 ended ahead of the load's stop: "),
        "{cut}"
    );
}

/// An owner that is refused ahead of its registration lent no page to the drive. A word that asked its arena's return
/// behind the controller's disable would owe a boot for a lock that another process holds.
#[test]
fn an_owner_refused_ahead_of_its_registration_ends_the_run_by_name_and_owes_no_boot() {
    let memory = holding_mib(340);
    let simulated = Simulated::new(2, Plant::Nothing);
    let state = simulated.setups[1].lock().unwrap().state.clone();
    let _held = OwnerLock::acquire(&state).unwrap();
    let told = told_of(memory, simulated);
    assert!(!told.stands && told.record["closed_cleanly"] == false);
    assert_eq!(told.record["ended_early"]["owner"], 1, "{:#}", told.record);
    let why = told.record["ended_early"]["why"].as_str().unwrap();
    assert!(why.starts_with("its start is refused at Lock: "), "{why}");
    assert_eq!(told.record["controller_off_ahead_of_each_arena"], true);
    assert_eq!(
        told.record["owners"][0]["life"]["clean"], true,
        "{:#}",
        told.record
    );
}

/// A process whose loop started the killed owner again, or let the sibling serve on, fails here.
#[test]
fn an_owner_that_ends_early_stops_its_sibling_and_the_record_says_which_and_when() {
    let told = told(2, Plant::Killed(0, 2));
    assert!(!told.stands && told.record["exit"] == 1);
    let early = &told.record["ended_early"];
    assert_eq!(early["owner"], 0, "{:#}", told.record);
    let why = early["why"].as_str().unwrap();
    assert!(why.contains(KILLED), "{why}");
    let at = early["at_ns"].as_u64().unwrap();
    assert!(at > 0 && told.record["controller_off_ns"].as_u64().unwrap() > at);
    assert_eq!(
        told.record["owners"][1]["life"]["clean"], true,
        "{:#}",
        told.record
    );
    assert_eq!(
        told.simulated.seats.lent.load(Ordering::Acquire),
        2,
        "no second life"
    );
}

#[test]
fn an_owner_whose_life_unwinds_is_named_and_its_sibling_ends_clean_behind_it() {
    let told = told(2, Plant::Unwinds(1, 2));
    assert!(!told.stands && told.record["closed_cleanly"] == false);
    assert_eq!(told.record["ended_early"]["owner"], 1, "{:#}", told.record);
    assert_eq!(
        told.record["owners"][0]["life"]["clean"], true,
        "{:#}",
        told.record
    );
}

fn arena_stays_mapped(check: Check) {
    let told = told(2, Plant::UnwindsOut(1, check));
    let logs = told.simulated.logs.lock().unwrap();
    let standing: Vec<_> = (logs.iter().map(Log::live_bytes))
        .filter(|&bytes| bytes > 0)
        .collect();
    let said = told.record["said"].to_string();
    let [arena] = standing[..] else {
        panic!("{check:?}: the arena of the forgotten owner alone stays mapped: {standing:?}, {said}");
    };
    assert!(
        said.contains(&format!("arena: {arena} ")),
        "{check:?}: the owner's end counts what stays mapped: {arena}, {said}"
    );
    assert_eq!(told.record["ended_early"]["owner"], 1, "{:#}", told.record);
    assert_eq!(
        told.record["owners"][0]["life"]["clean"], true,
        "{:#}",
        told.record
    );
}

#[test]
fn an_owner_that_unwinds_with_a_body_s_check_out_leaves_its_arena_mapped_beside_a_clean_sibling() {
    arena_stays_mapped(Check::Body);
}

#[test]
fn an_owner_that_unwinds_with_a_hit_s_check_out_leaves_its_arena_mapped_beside_a_clean_sibling() {
    arena_stays_mapped(Check::Hit);
}

/// A panic of an owner's body outside its tenure is held by the process's loop: the owner is named as held, its arena
/// gives no word, and its sibling ends clean. A loop that let the panic out would end this case's own thread.
#[test]
fn a_panic_outside_a_tenure_is_held_and_the_run_gives_no_word_of_its_arena() {
    let told = told(2, Plant::Outside);
    assert!(!told.stands && told.record["closed_cleanly"] == false);
    let held = told.record["held"].as_array().unwrap();
    assert_eq!(held.len(), 1, "{:#}", told.record);
    let at = held[0].as_u64().unwrap() as usize;
    let said = told.record["said"].to_string();
    assert!(
        said.contains(&format!("owner {at} unwound outside its tenure")),
        "{said}"
    );
    assert!(
        told.record["controller_off_ns"].is_u64(),
        "{:#}",
        told.record
    );
    assert_eq!(told.record["controller_off_ahead_of_each_arena"], false);
    assert_eq!(
        told.record["owners"][1 - at]["life"]["clean"],
        true,
        "{:#}",
        told.record
    );
    assert_eq!(
        told.simulated.seats.lent.load(Ordering::Acquire),
        2,
        "no second life"
    );
}

/// With the range's offset dropped behind the lay, the second owner reads the first range at the places of its own
/// objects. A record names its key, its slot, its session and its version and no range. So where both owners laid a
/// key at one place, the owner serves the sibling's object, and the comparison of the bytes alone tells it.
#[test]
fn a_dropped_range_offset_fails_the_run_and_no_sibling_s_object_counts_as_whole() {
    let told = told(2, Plant::OffsetDropped(2));
    assert!(
        !told.stands && told.record["exit"] == 1,
        "{:#}",
        told.record
    );
    let whole = |at: usize| told.record["foreign"][at]["own_keys_whole"].as_u64();
    assert_eq!(
        (whole(0), whole(1)),
        (Some(KEYS), Some(0)),
        "{:#}",
        told.record
    );
    let failed = told.record["owners"][1]["life"]["failed"].to_string();
    let named = [
        "IntegrityError",
        "gets of keys that the owner laid missed",
        "came back with other bytes",
    ];
    assert!(named.iter().any(|why| failed.contains(why)), "{failed}");
}

/// A judge that read only the phases' own refusals passes both of these.
#[test]
fn a_sibling_s_key_that_comes_back_as_a_hit_and_an_own_key_that_misses_each_fail_their_phase() {
    let phase = |name, ended, unlike, missed| {
        let mut phase = Stated::new(name, Pace::Closed, 1, 1_000);
        (phase.offered, phase.ended, phase.unlike, phase.missed) = (4, ended, unlike, missed);
        phase
    };
    let mut phases = [
        phase("absent", 0, 0, 4),
        phase("absent", 1, 0, 3),
        phase("absent", 0, 1, 3),
        phase("own", 4, 0, 0),
        phase("own", 3, 0, 1),
        phase("hits", 3, 0, 1),
    ];
    judged(&mut phases);
    let failed = phases.map(|phase| phase.failed);
    let hit = Some("1 gets of keys that a sibling alone holds came back as hits".to_owned());
    let missed = Some("1 gets of keys that the owner laid missed".to_owned());
    assert_eq!(failed, [None, hit.clone(), hit, None, missed, None]);
}

#[test]
fn an_owner_that_writes_over_its_sibling_s_range_from_the_start_is_refused_as_on_another_device() {
    let told = told(2, Plant::OffsetDropped(0));
    assert_eq!(told.record["ended_early"]["owner"], 1, "{:#}", told.record);
    let why = told.record["ended_early"]["why"].as_str().unwrap();
    assert!(why.contains("OtherDevice"), "{why}");
}

const TURN_PARTS: [&str; 14] = [
    "poll",
    "poll_storage",
    "poll_terminals",
    "maintain",
    "service_disk",
    "service_fills",
    "receive_fill",
    "publish_fill",
    "begin_fill",
    "flush_writes",
    "ring",
    "begin_write_turn",
    "certify",
    "step",
];

fn turned(source: &str) -> Vec<String> {
    let mut found: Vec<String> = (TURN_PARTS.iter())
        .filter(|name| source.contains(&format!(".{name}(")))
        .map(|name| (*name).to_owned())
        .collect();
    let duties = ["Duties", "step"].join("::");
    if source.contains(&duties) {
        found.push(duties);
    }
    found
}

#[test]
fn the_cell_s_files_of_several_owners_call_no_part_of_an_owner_s_turn() {
    for source in [
        include_str!("lent.rs"),
        include_str!("owners.rs"),
        include_str!("owners_tests.rs"),
    ] {
        assert_eq!(turned(source), Vec::<String>::new());
    }
    let planted = ["owner", "poll(now);\nduties", "step(now)"].join(".");
    assert_eq!(turned(&planted), ["poll", "step"]);
}

fn asked(op: Op, at: u64) -> Planned {
    Planned {
        at,
        class: 0,
        op,
        key: [0; 32],
        body: (0, 0),
        compare: Compare::Whole,
        behind: false,
        laid: false,
    }
}

fn answered(sent: u64, end: u64, end_kind: End) -> Answer {
    Answer {
        sent,
        wrote: 0,
        first_data: 0,
        end,
        own: 0,
        copied: false,
        waited: false,
        end_kind,
        again: 0,
        asked_again: 0,
        written_ahead: 0,
        ahead: [0; 3],
        changed: None,
        with_prepare: false,
        with_data: false,
    }
}

fn offered<'p>(begin: u64, sends: &'p [Planned], answers: &'p [Answer]) -> Offered<'p> {
    Offered {
        begin,
        late_ns: 1_000,
        lead: 0,
        sends,
        answers,
    }
}

#[test]
fn a_phase_s_sum_counts_each_owner_s_ends_inside_the_window_that_all_share() {
    let gets = [asked(Op::Get, 0); 4];
    let hit = |sent, end| answered(sent, end, End::Hit);
    let first = [
        hit(1_000, 2_000),
        hit(2_000, 4_000),
        hit(4_000, 7_000),
        hit(7_000, 11_000),
    ];
    let second = [
        hit(3_000, 5_000),
        hit(5_000, 6_000),
        hit(6_000, 9_000),
        hit(9_000, 10_000),
    ];
    let owners = [offered(0, &gets, &first), offered(0, &gets, &second)];
    let stated = phase("hits", false, &owners).unwrap();
    assert_eq!(
        stated["window"],
        serde_json::json!({"begin_ns": 3_000, "end_ns": 10_000})
    );
    let figure = |count: u64, per_second: u64, p50: u64| {
        serde_json::json!({
            "count": count, "per_second": per_second,
            "p50_ns": p50, "p90_ns": 3_000, "p99_ns": 3_000, "refused": 0, "late": 0,
            "waited_for_a_place": 0,
        })
    };
    let hits = &stated["hits"];
    assert_eq!(hits["owners"][0], figure(2, 285_714, 2_000));
    assert_eq!(hits["owners"][1], figure(4, 571_428, 1_000));
    assert_eq!(
        hits["sum"],
        figure(6, 857_142, 2_000),
        "eight ends, six of them inside the window"
    );
    let least = serde_json::json!({"owner": 0, "per_second": 285_714, "p99_ns": 3_000});
    assert_eq!(hits["least"], least);
    assert_eq!(stated["fills"]["sum"]["count"], 0);
}

#[test]
fn a_paced_phase_times_a_send_from_its_planned_instant_and_a_refused_fill_is_no_end() {
    let sends = [asked(Op::Fill, 0), asked(Op::Fill, 2_000)];
    let stored = |sent, end| answered(sent, end, End::Stored);
    let mut first = [stored(2_400, 2_500), stored(3_000, 6_000)];
    let second = [
        stored(2_000, 3_000),
        answered(4_000, 5_000, End::Refused(9)),
    ];
    let owners = [
        offered(1_000, &sends, &first),
        offered(2_000, &sends, &second),
    ];
    let stated = phase("fills", true, &owners).unwrap();
    assert_eq!(
        stated["window"],
        serde_json::json!({"begin_ns": 2_000, "end_ns": 5_000})
    );
    assert_eq!(stated["first_ns"], serde_json::json!([1_000, 2_000]));
    let fills = &stated["fills"];
    let counts = |of: &serde_json::Value| (of["count"].clone(), of["per_second"].clone());
    assert_eq!(counts(&fills["owners"][0]), (1.into(), 333_333.into()));
    assert_eq!(counts(&fills["owners"][1]), (1.into(), 333_333.into()));
    assert_eq!(
        fills["owners"][0]["p99_ns"], 1_500,
        "2,500 less the planned 1,000"
    );
    assert_eq!(fills["sum"]["count"], 2);
    assert_eq!(fills["sum"]["p99_ns"], 1_500);
    let fell = |of: &serde_json::Value| (of["refused"].clone(), of["late"].clone());
    assert_eq!(
        fell(&fills["owners"][0]),
        (0.into(), 1.into()),
        "handed over 1,400 ns behind its instant"
    );
    assert_eq!(fell(&fills["owners"][1]), (1.into(), 0.into()));
    assert_eq!(fell(&fills["sum"]), (1.into(), 1.into()));
    first[0].waited = true;
    let owners = [
        offered(1_000, &sends, &first),
        offered(2_000, &sends, &second),
    ];
    let sum = &phase("fills", true, &owners).unwrap()["fills"]["sum"];
    assert_eq!(
        (&sum["late"], &sum["waited_for_a_place"]),
        (&0.into(), &1.into()),
        "every place in the owner was taken at its instant"
    );
    first[0].changed = Some(7);
    let owners = [
        offered(1_000, &sends, &first),
        offered(2_000, &sends, &second),
    ];
    let fills = &phase("fills", true, &owners).unwrap()["fills"];
    let counts = [
        &fills["owners"][0]["count"],
        &fills["sum"]["count"],
        &fills["sum"]["waited_for_a_place"],
    ];
    assert_eq!(
        counts,
        [&serde_json::json!(0), &1.into(), &0.into()],
        "a fill whose laid body had a byte changed is no counted send"
    );
}

#[test]
fn a_phase_whose_owners_share_no_window_or_answer_a_part_of_their_sends_gives_no_sum() {
    let gets = [asked(Op::Get, 0); 2];
    let hit = |sent, end| answered(sent, end, End::Hit);
    let early = [hit(1_000, 2_000), hit(2_000, 3_000)];
    let late = [hit(3_000, 4_000), hit(4_000, 5_000)];
    let apart = [offered(0, &gets, &early), offered(0, &gets, &late)];
    let refused = phase("hits", false, &apart).unwrap_err();
    assert_eq!(refused, "hits: the owners share no window");
    let short = [offered(0, &gets, &early), offered(0, &gets, &late[..1])];
    let refused = phase("hits", false, &short).unwrap_err();
    assert_eq!(refused, "hits: owner 1 holds 1 answers to 2 sends");
}

fn placed(
    drive: &Simulated,
    owners: u8,
    index: u8,
    turn: u32,
    threads: (&[usize], &[usize]),
) -> Plan {
    seated_as(drive, (owners, index), turn, threads, Watch::None)
}

/// The plan of the owner `of` on a made host, whose every processor lies on node 0. The plan asks that host for the node of a
/// processor, and reads none of the host that runs the case.
fn seated_as(
    drive: &Simulated,
    of: (u8, u8),
    turn: u32,
    threads: (&[usize], &[usize]),
    watch: Watch,
) -> Plan {
    let setup = drive.setups[0].lock().unwrap();
    let local = owner_records(&setup);
    let instance = InstanceId::new(&local.binding.instance).unwrap();
    let seats = Seats {
        owner: Some(turn),
        recovery: CpuSet::from_cpus(threads.0).unwrap(),
        node: Some(0),
        peers: threads.1.to_vec(),
        form: Form::Laid,
        watch,
        lines: LaidLines::Cache,
        changes: false,
        prepares: Prepares::Authority,
        ttl_ms: TTL_MS,
    };
    let at = (setup.state.as_path(), instance);
    let asked = std::cell::Cell::new(false);
    let node_of = |_| {
        asked.set(true);
        Some(0)
    };
    let plan = Plan::of_owner_on(&SIZES, &drive.drive, at, seats, 0, of, &node_of).unwrap();
    assert!(asked.get(), "the plan read another host's nodes");
    plan
}

#[test]
fn the_seats_of_two_and_of_four_owners_of_a_drive_are_stated_by_role_with_one_processor_for_the_custody()
 {
    let ground = Simulated::new(2, Plant::Nothing);
    let two = [
        placed(&ground, 2, 0, 4, (&[5, 6, 7, 8, 9, 10], &[11, 12])),
        placed(&ground, 2, 1, 13, (&[14, 15, 16, 17, 18, 19], &[20, 21])),
    ];
    let stated = seated(&two.iter().collect::<Vec<_>>(), 22).unwrap();
    let owner = |turn: u32, lane: &[usize], checks: &[usize], peers: &[usize]| serde_json::json!({"turn": turn, "lane": lane, "checks": checks, "peers": peers, "watcher": null, "laid_lines": "cache", "changed_byte": false, "large_prepares": "authority", "ttl_s": 3600, "node": 0});
    let nine = serde_json::json!({
        "custody": 22,
        "processors": 19,
        "owners": [
            owner(4, &[5, 6, 7], &[8, 9, 10], &[11, 12]),
            owner(13, &[14, 15, 16], &[17, 18, 19], &[20, 21]),
        ],
    });
    assert_eq!(stated, nine);
    // The upper three lie past most hosts' processors, and the made host has them as it has every other.
    let far = [0, 1, 2, 1000, 1001, 1002];
    let far = placed(&ground, 2, 0, 4, (&far, &[11, 12]));
    let stated = seated(&[&far, &two[1]], 22).unwrap();
    assert_eq!(
        stated["owners"][0],
        owner(4, &[0, 1, 2], &[1000, 1001, 1002], &[11, 12])
    );
    let four: Vec<Plan> = (0..4_u8)
        .map(|index| {
            let first = 4 + 4 * usize::from(index);
            let recovery = [first + 1, first + 2];
            placed(&ground, 4, index, first as u32, (&recovery, &[first + 3]))
        })
        .collect();
    let stated = seated(&four.iter().collect::<Vec<_>>(), 24).unwrap();
    let four = serde_json::json!({
        "custody": 24,
        "processors": 17,
        "owners": [
            owner(4, &[5], &[6], &[7]),
            owner(8, &[9], &[10], &[11]),
            owner(12, &[13], &[14], &[15]),
            owner(16, &[17], &[18], &[19]),
        ],
    });
    assert_eq!(stated, four);
    let both = two.iter().collect::<Vec<_>>();
    assert_eq!(
        seated(&both, 13).unwrap_err(),
        "processor 13 is named for the custody thread and for the turn of owner 1"
    );
    assert_eq!(
        seated(&both, 128).unwrap_err(),
        "the custody thread stands on processor 128, and the environment's core lies below 128"
    );
    let watched = [
        seated_as(&ground, (2, 0), 4, (&[5, 6, 7], &[8]), Watch::At(9)),
        seated_as(
            &ground,
            (2, 1),
            13,
            (&[14, 15, 16], &[17, 18]),
            Watch::Second,
        ),
    ];
    let watched = watched.iter().collect::<Vec<_>>();
    let stated = seated(&watched, 22).unwrap();
    let watcher = |owner: usize| stated["owners"][owner]["watcher"].clone();
    assert_eq!((watcher(0), watcher(1)), (9.into(), 18.into()));
    assert_eq!(
        stated["processors"], 13,
        "a watcher on the peers' second processor takes no further one"
    );
    assert_eq!(
        seated(&watched, 9).unwrap_err(),
        "processor 9 is named for the custody thread and for the watcher of owner 0"
    );
    let shared = |cpu: usize| {
        let watch = Watch::At(cpu);
        [
            seated_as(&ground, (2, 0), 4, (&[5, 6, 7], &[8]), watch),
            seated_as(&ground, (2, 1), 13, (&[14, 15, 16], &[17]), watch),
        ]
    };
    let stated = seated(&shared(9).iter().collect::<Vec<_>>(), 22).unwrap();
    let watchers = [0, 1].map(|owner| stated["owners"][owner]["watcher"].clone());
    assert_eq!(watchers, [9, 9].map(serde_json::Value::from));
    assert_eq!(stated["processors"], 12, "one processor for both watchers");
    assert_eq!(
        seated(&shared(13).iter().collect::<Vec<_>>(), 22).unwrap_err(),
        "processor 13 is named for the watcher of owner 0 and for the turn of owner 1"
    );
    let high = [placed(&ground, 2, 0, 128, (&[5, 6, 7], &[10]))];
    assert_eq!(
        seated(&high.iter().collect::<Vec<_>>(), 20).unwrap_err(),
        "owner 0 names no turn below processor 128"
    );
}

fn turned_by(pairs: &[(&str, &str)]) -> Result<super::counted::Turned, String> {
    let product = [
        ("OWNER", "product"),
        ("SINCE_TRIM_BYTES", "0"),
        ("BESIDE_RELEASE", "{}"),
    ];
    let words: std::collections::HashMap<String, std::ffi::OsString> =
        (product.iter().chain(pairs))
            .map(|(name, word)| (format!("KESTRIKE_CELL_{name}"), (*word).into()))
            .collect();
    let turned = asked_of(&|name| words.get(name).cloned());
    turned.map(|turned| turned.expect("the product's owner is named"))
}

fn worded(pairs: &[(&str, &str)]) -> Result<Option<Several>, String> {
    turned_by(pairs).map(|turned| turned.several)
}

const TWO: [(&str, &str); 4] = [
    ("OWNERS", "2"),
    ("OWNERS_STATE", "/var/lib/owners"),
    ("OWNERS_SEATS", "4/5-10/11,12;13/14-19/20,21"),
    ("OWNERS_RECORD", "/var/tmp/owners.json"),
];

/// Two spinning threads on one processor hold each other back, so a turn, a peer and a watcher keep their own, and an owner's lane never stands on another's checks.
#[test]
fn four_owners_may_stand_their_lanes_and_checks_on_one_set_and_no_other_thread_joins_it() {
    let asked = |owners: &str, seats: &str| {
        let named = [("OWNERS", owners), TWO[1], ("OWNERS_SEATS", seats), TWO[3]];
        worded(&named).map(|several| several.expect("several owners").seats)
    };
    let four = "4/10-13/20/30;5/10-13/21/30;6/10-13/22/31;7/10-13/23/31";
    let seats = asked("4", four).expect("one set for four owners");
    let sets: Vec<&[usize]> = seats.iter().map(|seat| &seat.recovery[..]).collect();
    assert_eq!(sets, [&[10, 11, 12, 13][..]; 4]);
    for (owners, seats, fault) in [
        (
            "5",
            "4/10-13/20;5/10-13/21;6/10-13/22;7/10-13/23;8/10-13/24",
            "a fifth owner",
        ),
        ("2", "4/10-13/20;13/10-13/21", "a turn on the set"),
        ("2", "4/10-13/20;5/10-13/12", "a peer on the set"),
        ("2", "4/10-13/20/11;5/10-13/21/11", "a watcher on the set"),
        ("2", "4/10-13/20;5/13-16/21", "a part of the set"),
        ("2", "4/10-13,10/20;5/10-13,10/21", "a processor twice in it"),
        ("2", "4/10-13/20;4/10-13/21", "one turn for two"),
        ("2", "4/10-13/20;5/10-13/20", "one peer for two"),
    ] {
        let refused = asked(owners, seats).expect_err(fault);
        assert!(
            refused.starts_with("KESTRIKE_CELL_OWNERS_SEATS: "),
            "{fault}: {refused}"
        );
    }

    let ground = Simulated::new(2, Plant::Nothing);
    let on = |index: u8, turn: u32, set: &[usize]| {
        let peer = 20 + usize::from(index);
        placed(&ground, 4, index, turn, (set, &[peer]))
    };
    let four: Vec<Plan> = (0..4_u8)
        .map(|index| on(index, 4 + u32::from(index), &[10, 11, 12, 13]))
        .collect();
    let stated = seated(&four.iter().collect::<Vec<_>>(), 40).unwrap();
    assert_eq!(
        stated["processors"], 13,
        "four turns, four peers, one set of four and the custody"
    );
    for owner in 0..4 {
        let stated = &stated["owners"][owner];
        assert_eq!(
            (&stated["lane"], &stated["checks"]),
            (&serde_json::json!([10]), &serde_json::json!([11, 12, 13])),
            "owner {owner} keeps its three checking threads"
        );
    }
    let beside = |second: Plan| seated(&[&four[0], &second], 40).unwrap_err();
    assert_eq!(
        beside(on(1, 11, &[14, 15, 16, 17])),
        "processor 11 is named for the checks of owner 0 and for the turn of owner 1"
    );
    assert_eq!(
        beside(on(1, 5, &[13, 14, 15, 16])),
        "processor 13 is named for the checks of owner 0 and for the lane of owner 1"
    );
    assert_eq!(
        beside(on(1, 5, &[7, 8, 9, 10])),
        "processor 10 is named for the lane of owner 0 and for the checks of owner 1"
    );
}

/// Rejects a run whose word for the objects' life stays behind in the plan of its peers, and one that names none and lays for another time than an hour.
#[test]
fn the_peers_of_each_owner_put_for_the_life_that_the_run_s_word_states() {
    let lives = |words: &[(&str, &str)]| {
        let turned = turned_by(&[&TWO[..], words].concat()).unwrap();
        let seats = &turned.several.as_ref().unwrap().seats;
        let seats = seats.iter().map(|seat| seat.seats(&turned, DeviceKind::Nvme));
        seats.map(|seats| seats.unwrap().ttl_ms).collect::<Vec<_>>()
    };
    assert_eq!(lives(&[]), [3_600_000; 2]);
    assert_eq!(lives(&[("TTL_S", "21600")]), [21_600_000; 2]);
    assert_eq!(lives(&[("TTL_S", "4294967")]), [4_294_967_000; 2]);
}

/// Rejects a run of several owners whose plans keep the listing that answers at once.
#[test]
fn each_of_two_owners_waits_for_the_listing_that_the_run_s_word_states() {
    let ground = Simulated::new(2, Plant::Nothing);
    let turned = turned_by(&[&TWO[..], &[("LISTING_MS", "50")]].concat()).unwrap();
    let setup = ground.setups[0].lock().unwrap();
    let instance = InstanceId::new(&owner_records(&setup).binding.instance).unwrap();
    let waits = [0, 1].map(|at| {
        let placed = (setup.state.as_path(), instance);
        let seats = Seats {
            recovery: crate::host::plan::recovery_cpus().unwrap().0,
            ..Seats::unplaced()
        };
        let plan = turned.plan(&SIZES, &ground.drive, placed, seats, Some((2, at)));
        plan.unwrap().listing
    });
    assert_eq!(waits, [(50, 60_000_000); 2]);
}

#[test]
fn the_words_of_two_owners_name_their_count_their_seats_their_state_and_the_record() {
    let seat = |turn: u32, recovery: std::ops::RangeInclusive<usize>, peers: [usize; 2]| Seated {
        turn,
        recovery: recovery.collect(),
        peers: peers.to_vec(),
        watcher: None,
    };
    let several = Several {
        state: PathBuf::from("/var/lib/owners"),
        seats: vec![seat(4, 5..=10, [11, 12]), seat(13, 14..=19, [20, 21])],
        record: PathBuf::from("/var/tmp/owners.json"),
    };
    assert_eq!(worded(&TWO), Ok(Some(several)));
    assert_eq!(worded(&[]), Ok(None));
    assert_eq!(worded(&[("OWNERS", "1")]), Ok(None));
    let with = |name: &'static str, word: &'static str| {
        let mut words: Vec<_> = TWO.into_iter().filter(|(kept, _)| *kept != name).collect();
        words.push((name, word));
        worded(&words).expect_err("a refusal")
    };
    for (name, word) in [
        ("OWNERS", "0"),
        ("OWNERS", "9"),
        ("OWNERS", "02"),
        ("OWNERS", "3"),
        ("OWNERS_SEATS", "4/5-10/11,12"),
        ("OWNERS_SEATS", "4/5-10/11;13/10-19/20"),
        ("OWNERS_SEATS", "4/5-10/11;13/14-19"),
        ("OWNERS_SEATS", "4/10-5/11;13/14-19/20"),
        ("OWNERS_SEATS", "4/5-10/11;13/14-19/20;"),
        ("OWNERS_STATE", "owners"),
        ("OWNERS_RECORD", "/"),
    ] {
        let refused = with(name, word);
        let named = if (name, word) == ("OWNERS", "3") {
            "OWNERS_SEATS"
        } else {
            name
        };
        assert!(
            refused.starts_with(&format!("KESTRIKE_CELL_{named}: ")),
            "{word}: {refused}"
        );
    }
    let beside = with("PLAYS", "tape:100");
    assert!(beside.starts_with("KESTRIKE_CELL_OWNERS: "), "{beside}");
    let alone = worded(&[("OWNERS_STATE", "/var/lib/owners")]).expect_err("no count");
    assert_eq!(alone, "KESTRIKE_CELL_OWNERS_STATE: set with no OWNERS");
}

/// A caller who meets a refusal of one of the owners' two paths finds its rule in the same words in that path's row of the usage text and in the guide's row on several owners. Each text says as well that the directory's path may end in a slash or `/.` and that the record's may not. Rejects a row that leaves out a rule of its path, and a rule that the reader words anew while the two texts keep the old words.
#[test]
fn the_usage_and_the_guide_state_the_rules_of_the_owners_two_paths_in_the_words_of_their_refusals() {
    let ruled = |name: &'static str, word: &'static str| {
        let words = TWO.map(|(kept, held)| (kept, if kept == name { word } else { held }));
        let refused = worded(&words).expect_err("a refusal");
        let rule = refused.strip_prefix(&format!("KESTRIKE_CELL_{name}: {word}: "));
        rule.expect("the refusal ends in its rule").to_owned()
    };
    let named = ruled("OWNERS_STATE", "/var/lib/other/../owners");
    assert_eq!(ruled("OWNERS_RECORD", "/var/tmp/../owners.json"), named);
    let apart = ruled("OWNERS_RECORD", "/var/lib/owners/owners.json");
    let usage = super::inputs_tests::usage_words();
    let row = |name: &str, next: &str| {
        let (_, row) = usage.split_once(&format!("KESTRIKE_CELL_{name} ")).expect(name);
        row.split_once(&format!(" KESTRIKE_CELL_{next} ")).expect(next).0
    };
    let (state, record) = (row("OWNERS_STATE", "OWNERS_SEATS"), row("OWNERS_RECORD", "ANSWERS"));
    let directory = format!("{named}, with or without a slash or /. at its end");
    let file = format!("{named}, with neither a slash nor /. at its end, and {apart}");
    assert!(state.contains(&directory), "{state}");
    assert!(record.contains(&file), "{record}");
    let guide = include_str!("shipped-guide.md").replace('`', "");
    let several = |line: &&str| line.starts_with("| 2 to 8 owners ");
    let several = guide.lines().find(several).expect("the guide's row on several owners");
    assert!(several.contains(&directory) && several.contains(&file), "{several}");
}

/// At its end the run replaces a regular file at its record's path in full, so the reader refuses a record at, in or below a state directory that the same start names, and one whose last name the word spells as a directory. Rejects a compare of the two paths as text, which refuses the sibling directory whose name extends the state directory's, a compare by components that reads past a `..`, one that takes an empty `STATE` as the start of every path, and one that takes an equal path for one outside. Rejects a reader that asks the standard library's `file_name` alone whether the record ends in a name.
#[test]
fn the_record_of_two_owners_lies_outside_each_state_directory_that_the_start_names() {
    const STATE: (&str, &str) = ("STATE", "/var/lib/cell");
    let read = |words: &[(&str, &str)]| worded(&[&TWO[..], words].concat());
    for (words, fault) in [
        (
            &[STATE, ("OWNERS_RECORD", "/var/lib/cell/owners.json")][..],
            "in the state directory",
        ),
        (
            &[STATE, ("OWNERS_RECORD", "/var/lib/cell/runs/1/owners.json")],
            "below the state directory",
        ),
        (&[STATE, ("OWNERS_RECORD", "/var/lib/cell")], "the state directory itself"),
        (&[STATE, ("OWNERS_RECORD", "/var/lib/owners")], "the owners' directory itself"),
        (&[STATE, ("OWNERS_RECORD", "/var/tmp/owners.json/")], "a name that a slash spells as a directory"),
        (&[STATE, ("OWNERS_RECORD", "/var/tmp/owners.json/.")], "a name that /. spells as a directory"),
        (
            &[STATE, ("OWNERS_RECORD", "/var/lib/owners/owner.0/owners.json")],
            "in an owner's state directory",
        ),
        (
            &[("OWNERS_RECORD", "/var/lib/owners/owners.json")],
            "in the owners' directory with no STATE set",
        ),
        (
            &[STATE, ("OWNERS_RECORD", "/var/lib/other/../cell/owners.json")],
            "in the state directory through a .. component",
        ),
        (
            &[STATE, ("OWNERS_STATE", "/var/lib/other/../owners")],
            "an owners' directory that no compare by components finds",
        ),
        (&[("STATE", "")], "an empty state directory"),
        (&[("STATE", "cell")], "a relative state directory"),
    ] {
        let (name, path) = words[words.len() - 1];
        let several = read(words);
        let opens = format!("KESTRIKE_CELL_{name}: {path}: ");
        assert!(
            (several.as_ref()).is_err_and(|refused| refused.starts_with(&opens)),
            "{fault}: {several:?}"
        );
    }
    let outside = read(&[]).unwrap().expect("several owners");
    assert_eq!(read(&[STATE]), Ok(Some(outside.clone())));
    for spelled in ["/var/lib/owners/", "/var/lib/owners/."] {
        let read = read(&[STATE, ("OWNERS_STATE", spelled)]);
        assert_eq!(read, Ok(Some(outside.clone())), "{spelled}");
    }
    let record = "/var/lib/cell-records/owners.json";
    let beside = Several {
        record: PathBuf::from(record),
        ..outside
    };
    assert_eq!(
        read(&[STATE, ("OWNERS_RECORD", record)]),
        Ok(Some(beside)),
        "a sibling directory whose name extends the state directory's"
    );
}

/// On a full range the oldest laid keys are evicted, and a get of one is a miss that the drive never answers.
#[test]
fn the_gets_of_each_of_two_owners_ask_its_youngest_laid_keys_alone() {
    let _memory = holding_mib(2_080);
    let product = [
        ("OWNER", "product"),
        ("SINCE_TRIM_BYTES", "0"),
        ("BESIDE_RELEASE", "{}"),
        ("YOUNG_KEYS", "3"),
    ];
    let words: std::collections::HashMap<String, std::ffi::OsString> = (product.into_iter())
        .chain(TWO)
        .map(|(name, word)| (format!("KESTRIKE_CELL_{name}"), word.into()))
        .collect();
    let turned = asked_of(&|name| words.get(name).cloned());
    let turned = turned.expect("two owners take the word").unwrap();
    assert_eq!(turned.several.as_ref().unwrap().seats.len(), 2);
    let rows = |op| (0..8).map(move |key| row(op, key)).collect::<Vec<_>>();
    let (laid, open) = (rows(Op::Fill), rows(Op::Get));
    let keys = |sends: &[Planned]| {
        let keys = sends.iter().map(|send| send.key);
        keys.collect::<std::collections::BTreeSet<_>>()
    };
    let named = |keys: std::ops::Range<u64>| keys.map(super::ops::key_bytes).collect();
    for seed in [7, 8] {
        let of = (DeviceKind::Nvme, seed);
        let mut load = load_of(&turned, (&laid, &open), (&[CLASS], None), of).unwrap();
        load.phase(Ask::Standing).unwrap();
        let hits = Ask::Hits {
            pace: Pace::Closed,
            sends: 64,
        };
        assert_eq!(keys(&load.phase(hits).unwrap().sends), named(5..8));
        let own = load.phase(Ask::Own).unwrap().sends;
        assert_eq!(
            keys(&own),
            named(0..8),
            "the read of an owner's own keys asks each"
        );
    }
}

/// One thread may hand over the frames of two owners. A third owner would wait behind both, and a second thread on the
/// watcher's processor would hold every hand-over back, so each is refused.
#[test]
fn each_owner_s_watcher_stands_on_the_processor_its_part_names_and_the_run_s_word_holds_where_none_does()
 {
    const PLACED: &str = "4/5-10/11,12/22;13/14-19/20,21/23";
    let watches = |seats: &str, watch: Option<&str>| {
        let product = [
            ("OWNER", "product"),
            ("SINCE_TRIM_BYTES", "0"),
            ("BESIDE_RELEASE", "{}"),
        ];
        let named = (product.into_iter())
            .chain(TWO.into_iter().filter(|(name, _)| *name != "OWNERS_SEATS"));
        let named = named
            .chain([("OWNERS_SEATS", seats)])
            .chain(watch.map(|word| ("WATCH", word)));
        let words: std::collections::HashMap<String, std::ffi::OsString> = named
            .map(|(name, word)| (format!("KESTRIKE_CELL_{name}"), word.into()))
            .collect();
        let turned =
            asked_of(&|name| words.get(name).cloned())?.expect("the product's owner is named");
        let several = turned.several.as_ref().expect("two owners");
        let seats = several
            .seats
            .iter()
            .map(|seated| seated.seats(&turned, DeviceKind::Nvme));
        seats
            .map(|seats| seats.map(|seats| seats.watch))
            .collect::<Result<Vec<_>, String>>()
    };
    let unplaced = TWO[2].1;
    assert_eq!(
        watches(PLACED, None),
        Ok(vec![Watch::At(22), Watch::At(23)])
    );
    assert_eq!(
        watches("4/5-10/11,12/22;13/14-19/20,21/22", None),
        Ok(vec![Watch::At(22); 2])
    );
    let three = [
        ("OWNERS", "3"),
        TWO[1],
        ("OWNERS_SEATS", "4/5-10/11/40;13/14-19/20/40;21/22-27/28/40"),
        TWO[3],
    ];
    let refused = worded(&three).expect_err("one thread for three owners");
    assert!(refused.starts_with("KESTRIKE_CELL_OWNERS_SEATS: "), "{refused}");
    assert_eq!(watches(unplaced, None), Ok(vec![Watch::None; 2]));
    assert_eq!(watches(unplaced, Some("none")), Ok(vec![Watch::None; 2]));
    assert_eq!(
        watches(unplaced, Some("second")),
        Ok(vec![Watch::Second; 2])
    );
    for (seats, watch, named) in [
        (PLACED, Some("second"), "WATCH"),
        (PLACED, Some("none"), "WATCH"),
        (unplaced, Some("22"), "WATCH"),
        ("4/5-10/11,12/22;13/14-19/20,21", None, "OWNERS_SEATS"),
        ("4/5-10/11,12/11;13/14-19/20,21/23", None, "OWNERS_SEATS"),
        ("4/5-10/11,12/22-23;13/14-19/20,21/24", None, "OWNERS_SEATS"),
        ("4/5-10/11,12/;13/14-19/20,21/", None, "OWNERS_SEATS"),
    ] {
        let refused = watches(seats, watch).expect_err(seats);
        assert!(
            refused.starts_with(&format!("KESTRIKE_CELL_{named}: ")),
            "{seats}: {refused}"
        );
    }
}

/// A load of several owners that compared every hit whole, whatever the run's word, spends the peers' processors on it.
#[test]
fn the_load_of_each_owner_takes_the_run_s_compare_and_reads_its_own_keys_whole() {
    let _memory = holding_mib(2_080);
    let compared = |word: Option<&'static str>| {
        let mut words = vec![
            ("OWNER", "product"),
            ("SINCE_TRIM_BYTES", "0"),
            ("BESIDE_RELEASE", "{}"),
        ];
        words.extend(word.map(|word| ("COMPARE", word)));
        let words: std::collections::HashMap<String, std::ffi::OsString> = (words.into_iter())
            .map(|(name, word)| (format!("KESTRIKE_CELL_{name}"), word.into()))
            .collect();
        let turned = asked_of(&|name| words.get(name).cloned()).unwrap().unwrap();
        let rows = |op| (0..256).map(move |key| row(op, key)).collect::<Vec<_>>();
        let (laid, open) = (rows(Op::Fill), rows(Op::Get));
        let of = (DeviceKind::Nvme, 7);
        let mut load = load_of(&turned, (&laid, &open), (&[CLASS], None), of).unwrap();
        load.phase(Ask::Standing).unwrap();
        let mut whole = |ask| {
            let sends = load.phase(ask).unwrap().sends;
            sends
                .iter()
                .filter(|send| send.compare == Compare::Whole)
                .count()
        };
        let hits = Ask::Hits {
            pace: Pace::Closed,
            sends: 256,
        };
        (whole(Ask::Own), whole(hits))
    };
    let (own, hits) = compared(None);
    assert_eq!(own, 256, "every byte of an own key is read");
    assert!(
        hits < 64,
        "{hits} of 256 hits are read whole under the edges"
    );
    assert_eq!(compared(Some("whole")), (256, 256));
}

/// The first whole run on a drive ended with 1, since the judge of samples was handed the empty file of a run that takes
/// none.
#[test]
fn a_run_of_several_owners_asks_no_judge_of_samples() {
    use super::phases::End as Ends;
    let ends = |pairs: &[(&str, &str)]| {
        let product = [
            ("OWNER", "product"),
            ("SINCE_TRIM_BYTES", "0"),
            ("BESIDE_RELEASE", "{}"),
        ];
        let words: std::collections::HashMap<String, std::ffi::OsString> =
            (product.iter().chain(pairs))
                .map(|(name, word)| (format!("KESTRIKE_CELL_{name}"), (*word).into()))
                .collect();
        Ends::named(&|name| words.get(name).cloned())
    };
    assert_eq!(ends(&TWO), Ok(Ends::Saturation));
    assert_eq!(
        ends(&[]),
        Ok(Ends::Refill),
        "one owner's run is judged as before"
    );
    let single = [("OWNERS", "1")];
    assert_eq!(ends(&single), Ok(Ends::Refill));
}

/// The product's admission reads each owner's directory for the entry of that owner's range.
#[test]
fn each_owner_s_state_directory_takes_its_range_s_entry_and_a_record_of_another_range_is_refused() {
    let simulated = Simulated::new(2, Plant::Nothing);
    let state = |at: usize| simulated.setups[at].lock().unwrap().state.clone();
    let (members, _) = simulated.owners();
    let laid = |at: usize| OwnerLock::acquire(&state(at)).unwrap().mappings();
    let drive = Mappings {
        nvme: Some(simulated.drive.clone()),
        ..laid(0).unwrap()
    };
    for at in 0..2 {
        std::fs::remove_file(state(at).join("mappings")).unwrap();
    }
    assert_eq!(entered(&drive, &members), Ok(()));
    for (at, member) in members.iter().enumerate() {
        let read = laid(at).unwrap();
        assert_eq!(read.nvme.as_ref(), Some(member.plan.mapped()), "owner {at}");
        assert_eq!(
            (read.instance, read.boot),
            (drive.instance.clone(), drive.boot.clone())
        );
    }
    let crossed: Vec<Member> = members.into_iter().rev().collect();
    let swapped = [state(0), state(1)];
    let mut crossed = crossed;
    crossed[0].state.clone_from(&swapped[0]);
    let refused = entered(&drive, &crossed).unwrap_err();
    assert!(
        refused.contains("its host-local record names vol-0123456789abcd20"),
        "{refused}"
    );
}

/// A start of several owners that took the route of one owner's proof under a standing mark passes no line here.
#[test]
fn several_owners_start_in_no_boot_whose_mark_of_an_unproven_stop_stands() {
    const BOOT: &str = "01234567-89ab-cdef-0123-456789abcdef";
    const EARLIER: &str = "fedcba98-7654-3210-fedc-ba9876543210";
    let scratch = Scratch::new();
    let state = scratch.path().to_str().unwrap();
    let start = |pairs: &[(&str, &str)]| {
        let words: std::collections::HashMap<String, std::ffi::OsString> = (pairs.iter())
            .chain(&[("STATE", state)])
            .map(|(name, word)| (format!("KESTRIKE_CELL_{name}"), (*word).into()))
            .collect();
        unmarked(&|name| words.get(name).cloned(), &|| Some(BOOT.to_owned()))
    };
    let mark = |boot: &str| std::fs::write(scratch.path().join("cell-unstopped"), boot).unwrap();
    assert_eq!(start(&TWO), Ok(()), "no mark stands");
    mark(EARLIER);
    assert_eq!(start(&TWO), Ok(()), "the mark is an earlier boot's");
    mark(BOOT);
    let refused = start(&TWO).expect_err("the boot of a run without its word");
    assert!(
        refused.contains("a driver's stop was unproven in this boot: reboot the host"),
        "{refused}"
    );
    assert_eq!(
        start(&[]),
        Ok(()),
        "one owner's start reads the mark at its own proof"
    );
}

#[test]
fn a_process_that_fell_behind_whole_owners_cuts_the_last_owner_s_record() {
    let life = |exit: i32| serde_json::json!({"cut": null, "exit": exit});
    let ended = |exits: [i32; 2], stands| standing(exits.map(life).to_vec(), stands);
    assert_eq!(ended([0, 0], true), [life(0), life(0)]);
    let cut = "the process of several owners did not close clean";
    let cut = serde_json::json!({"cut": cut, "exit": 1});
    assert_eq!(ended([0, 0], false), [life(0), cut]);
    assert_eq!(ended([1, 0], false), [life(1), life(0)]);
}
}
