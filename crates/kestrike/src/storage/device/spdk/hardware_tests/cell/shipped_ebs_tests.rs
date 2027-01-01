//! The shipped owner of kind `ebs` over a simulated volume that takes reservations and holds itself to two rates.

super::binding::head_form! {
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::super::super::attach_tests::CONFIG;
use super::super::super::disk::attached;
use super::super::super::disk_tests::{Call, SCRIPT, Scripted, ScriptedAdmin, calls};
use super::super::super::statistics::{
    StatisticsFailure, StatisticsHandle, StatisticsReceipt, parse,
};
use super::super::super::statistics_tests;
use super::super::super::withheld_tests;
use super::cap::Capped;
use super::counted::sealed;
use super::counted::{ahead, asked, late_ns, logged, played, said, unattended};
use super::loads::{Ask, Beside, Load, Pace, Stated, Tenure};
use super::ops::{BLOCK, BLOCKS, Class, Compare, Op, Pool, Request};
use super::owner::{CellRig, Cut};
use super::shipped::{
    Behind, Card, Control, Device, Drive, HeldBack, Marks, Parts, Plan, Report, STORE_MS, Seats,
    Sizes, life, states_seconds,
};
use super::shipped_tests::{BOOT, bound, entry, words};
use super::sim::Sim;
use super::timed::Row;
use crate::bind::authority_tests::{Placement, Setup, owner_records};
use crate::bind::{DeviceKind, NvmeBinding, OwnerLock};
use crate::failover::admission::AdmissionError;
use crate::failover::attachments::InstanceId;
use crate::failover::evidence::Registrant;
use crate::failover::records::Reach;
use crate::failover::restart::LocalSource;
use crate::host::fencer::{Connected, Kept};
use crate::host::recover::Role;
use crate::native::{ArenaRegistration, registration_tests};
use crate::storage::device::connect::{ConnectError, FreshAdmission, SingleConnected};
use crate::storage::device::sim::{Media, SimControl};
use crate::storage::gate_fixture::{self, Reserving, foreign, reserving_as};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::volume_fixture::facts_for;
use crate::storage::{
    AttachFacts, AttachShape, BootClock, BufferArena, CpuSet, Disk, LinuxPlatform, QueueGrant,
    ReservationLimits, ServingClock, SpdkAttachError,
};

const KIND: DeviceKind = DeviceKind::Ebs;
const OPERATIONS: u64 = 64_000;
const BYTES_PER_SEC: u64 = 4_194_304_000;
const LATENCY_NS: u64 = 500_000;
const SECOND_NS: u64 = 1_000_000_000;

/// 98,240 keys keep 96 slots free, which back the most large puts that a plan holds.
const SIZES: Sizes = Sizes {
    volume_bytes: 1 << 30,
    keys_max: 98_240,
    object_bytes: 253_888,
    engine_bytes: crate::host::config::ENGINE_BYTES,
    rates: Some((OPERATIONS, BYTES_PER_SEC)),
};

/// What one phase of the load meets at the volume.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Meets {
    /// Another registrant preempts the owner and holds the reservation.
    Preempt,
    /// The volume answers no reservation command for this many nanoseconds.
    Silence(u64),
}

/// A volume that ends no more commands and no more bytes a second than its two rates.
#[derive(Default)]
struct Volume {
    free: u64,
    met: Option<(u32, Meets)>,
    silent_until: Option<u64>,
}

impl Volume {
    fn turn(
        &mut self,
        control: &SimControl,
        registry: &gate_fixture::Control,
        (phase, now): (u32, u64),
    ) {
        if let Some((_, meets)) = self.met.take_if(|(at, _)| *at == phase) {
            let mut registry = registry.borrow_mut();
            match meets {
                Meets::Preempt => {
                    registry.entries = vec![Registrant {
                        cntlid: 2,
                        holder: true,
                        pair: foreign(),
                    }];
                }
                Meets::Silence(span) => {
                    registry.budget = Some(0);
                    self.silent_until = Some(now + span);
                }
            }
        }
        if self.silent_until.take_if(|until| now >= *until).is_some() {
            registry.borrow_mut().budget = None;
        }
        for held in control.held() {
            if held.posted || held.moved {
                continue;
            }
            let bytes = u64::from(held.len) * SECOND_NS / BYTES_PER_SEC;
            let free = self.free.max(now) + bytes.max(SECOND_NS / OPERATIONS);
            if control.try_delay(held.token, free + LATENCY_NS).is_ok() {
                self.free = free;
            }
        }
        control.advance_to(now);
        control.tick(64);
    }
}

struct Shared<'x, 'c> {
    sim: Sim<'x>,
    lock: &'x OwnerLock,
    registry: gate_fixture::Control,
    limits: ReservationLimits,
    platform: &'x TestPlatform,
    volume: Volume,
    control: &'c Control,
    installed: Vec<Option<Role>>,
    /// The handle that the owner asks through as well.
    page: StatisticsHandle,
    /// The pages that the volume has ended.
    ended: u64,
}

/// What the first page adds to the counters: the volume's operations and bytes, the instance's, and the commands that the
/// volume ended. Page `n` adds `n` times as much, so a second tells which two pages bound it.
const ADDED: [u64; 5] = [400, 10, 300, 5, 611];

/// The counters behind the `ended`th page.
fn counters(ended: u64) -> [u64; 5] {
    ADDED.map(|added| added * ended * (ended + 1) / 2)
}

/// The bytes of a page with the counters `held`.
fn bytes(held: [u64; 5]) -> [u8; 4096] {
    let mut page = statistics_tests::page(1, &[]);
    let places = [0, 1, 6, 7, 8, 9];
    let [volume_ops, volume_bytes, instance_ops, instance_bytes, ended] = held;
    let counts = [ended / 4, ended - ended / 4, volume_ops, volume_bytes, instance_ops, instance_bytes];
    for (place, count) in places.into_iter().zip(counts) {
        page[8 + 8 * place..][..8].copy_from_slice(&count.to_le_bytes());
    }
    page
}

/// Answers the request `asked` with `counters`, or with a failed command.
fn answer(page: &StatisticsHandle, asked: StatisticsReceipt, counters: Option<[u64; 5]>) {
    let outcome = counters.ok_or(StatisticsFailure::Status(1)).map(|held| {
        let mut read = parse(&statistics_tests::page(1, &[])).expect("a page");
        read.volume_exceeded_iops_us = held[0];
        read.volume_exceeded_throughput_us = held[1];
        read.instance_exceeded_iops_us = held[2];
        read.instance_exceeded_throughput_us = held[3];
        (read.read_ops, read.write_ops) = (held[4] / 4, held[4] - held[4] / 4);
        read
    });
    page.0.publish(asked, outcome);
}

const HELD: [&str; 5] = [
    "volume_iops_us",
    "volume_bytes_us",
    "instance_iops_us",
    "instance_bytes_us",
    "commands",
];

fn unauthorized<D>(refused: AdmissionError) -> ConnectError<D> {
    ConnectError::Attach(SpdkAttachError::Authority(refused))
}

impl<'a, 'x, 'c> Device<'a, TestPlatform> for Shared<'x, 'c> {
    type Disk = Capped<Reserving>;

    fn admit(&mut self, _: Reach) -> Result<FreshAdmission, SpdkAttachError> {
        Err(SpdkAttachError::Authority(AdmissionError::Binding))
    }

    fn connect(
        &mut self,
        _: Kept,
        _: &'a BufferArena<TestPlatform>,
    ) -> SingleConnected<Capped<Reserving>> {
        Err(unauthorized(AdmissionError::Binding))
    }

    fn install(&mut self, role: Option<Role>) -> Connected<Capped<Reserving>> {
        self.installed.push(role);
        let record = LocalSource::local(self.lock);
        let pair = record
            .map_err(|_| unauthorized(AdmissionError::Record))?
            .pair();
        let disk = self.sim.driver().expect("the simulated volume starts");
        let disk = reserving_as(disk.into_inner(), &self.registry, pair, 1);
        let capped = Capped::new(disk.with_limits(self.limits), self.sim.bytes);
        let (disk, pair) = (capped.map_err(|(cap, _)| cap).expect("the cap"), pair);
        Ok((disk, pair))
    }

    fn turn(&mut self, ticks_ns: u64) {
        if self.control.live.load(Ordering::Acquire) {
            super::loads::clock();
        }
        let phase = self.control.phase.load(Ordering::Acquire);
        if let Some(control) = self.sim.control() {
            let at = (phase, ticks_ns);
            self.volume.turn(control, &self.registry, at);
        }
        let ended = self.page.latest().map_or(0, |read| read.sequence);
        if ended != self.ended {
            self.ended = ended;
            let next = Box::new(bytes(counters(ended + 1)));
            SCRIPT.with_borrow_mut(|script| script.page = Some(next));
        }
        self.platform.ticks(&[Some(ticks_ns)]);
    }

    fn statistics(&self, _: &Capped<Reserving>) -> Option<StatisticsHandle> {
        Some(self.page.clone())
    }

    fn stop(&mut self, disk: Capped<Reserving>) -> Result<(), Cut> {
        let disk = disk.into_inner().into_disk();
        let disk = Capped::new(disk, self.sim.bytes).map_err(|(cap, _)| cap);
        self.sim.stop_driver(disk.expect("the cap"))
    }
}

/// The clock of the fencer's steps. The fencer waits for each of its commands in a loop over this clock and the
/// driver, so a reading serves the simulated volume.
struct Stepping<'d, 'x, 'c> {
    device: &'d RefCell<Shared<'x, 'c>>,
    clock: BootClock,
}

impl ServingClock for Stepping<'_, '_, '_> {
    fn now_us(&self) -> Option<u64> {
        let now = self.clock.now_us()?;
        let mut device = self.device.borrow_mut();
        Device::<TestPlatform>::turn(&mut *device, now * 1_000);
        Some(now)
    }
}

fn facts(capacity: u64) -> Option<AttachFacts> {
    let (kind, shape) = crate::host::plan::planned_shape("ebs");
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

pub(super) struct Ground {
    setup: Setup,
    pub(super) plan: Plan,
    pub(super) store: Behind,
    pub(super) marks: Marks,
    registry: gate_fixture::Control,
    media: Option<Media>,
    lives: u64,
}

pub(super) fn ground() -> Ground {
    let recovery = crate::host::plan::recovery_cpus().expect("recovery processors");
    ground_on(recovery.0)
}

pub(super) fn ground_on(recovery: CpuSet) -> Ground {
    let mapped = entry(KIND);
    let setup = bound(&mapped);
    let instance = owner_records(&setup).binding.instance.clone();
    let instance = InstanceId::new(&instance).expect("the fixture's instance");
    let seats = Seats {
        recovery,
        ..Seats::unplaced()
    };
    let plan = Plan::of(&SIZES, &mapped, (&setup.state, instance), seats, STORE_MS);
    let marks = Marks::laid(&setup.state).expect("the watermark file");
    Ground {
        setup,
        plan: plan.expect("the product plans the volume at its two rates"),
        store: Behind::new(STORE_MS),
        marks,
        registry: gate_fixture::registry(),
        media: None,
        lives: 0,
    }
}

/// The scripted drivers attached so far: two that live at once need two addresses, and the lives of other cases run
/// beside this one's.
static ATTACHED: AtomicU64 = AtomicU64::new(0);

pub(super) struct Lived {
    pub(super) report: Report,
    pub(super) phases: Vec<Stated>,
    pub(super) cut: Option<String>,
    installed: Vec<Option<Role>>,
    /// The Reports that the volume was sent during the life.
    reports: u64,
}

fn lived(
    ground: &mut Ground,
    load: &mut Load,
    asks: &[Ask<'_>],
    met: Option<(u32, Meets)>,
) -> Lived {
    lived_beside(ground, (load, asks, unattended()), met)
}

pub(super) fn lived_beside(
    ground: &mut Ground,
    loaded: (&mut Load, &[Ask<'_>], Beside<'_>),
    met: Option<(u32, Meets)>,
) -> Lived {
    let ahead = ground.registry.borrow().reports();
    let (lived, installed) = lived_keeping(ground, loaded, met, false);
    let Tenure {
        report,
        phases,
        cut,
    } = lived.tenure;
    Lived {
        report: report.expect("the owner's report"),
        phases,
        cut,
        installed,
        reports: (ground.registry.borrow().reports() - ahead) as u64,
    }
}

pub(super) fn lived_keeping(
    ground: &mut Ground,
    loaded: (&mut Load, &[Ask<'_>], Beside<'_>),
    met: Option<(u32, Meets)>,
    keeps: bool,
) -> (sealed::Lived, Vec<Option<Role>>) {
    let ahead = super::loads::clock().expect("a reading");
    ground.lives += 1;
    let plan = &ground.plan;
    let storage = plan.storage(TestPlatform::heap(4096)).expect("storage");
    let mut budget = plan.budget();
    let arena = plan.arena(TestPlatform::heap(4096), &mut budget);
    let arena = arena.expect("arena");
    let view = plan.view(&arena).expect("the receive view");
    let mut sim = Sim::new(&arena, SIZES.volume_bytes);
    sim.facts = Some(facts);
    sim.depth = plan.product().depth();
    if let Some(media) = &ground.media {
        sim.media = Rc::clone(media);
    }
    ground.media = Some(Rc::clone(&sim.media));
    let control = Control::default();
    sealed::readied(&mut *loaded.0, &control, loaded.1).expect("the load plans the life");
    ground.registry.borrow_mut().admin = None;
    let address = format!("scripted:seconds-{}", ATTACHED.fetch_add(1, Ordering::Relaxed));
    let admin = ScriptedAdmin::attached(&address, Some(bytes(counters(1))));
    let page = admin.handle().expect("a volume's statistics handle");
    ground.registry.borrow_mut().admin = Some(admin);
    let device = RefCell::new(Shared {
        sim,
        lock: &ground.setup.lock,
        registry: Rc::clone(&ground.registry),
        limits: plan.limits(),
        platform: &storage.platform,
        volume: Volume {
            met,
            ..Volume::default()
        },
        control: &control,
        installed: Vec::new(),
        page,
        ended: 0,
    });
    let fencing = Stepping {
        device: &device,
        clock: BootClock::default(),
    };
    let (card, far, wires) = Card::laid(plan);
    let moved = || card.moved();
    let mut clocks = || Ok(ScriptedClock::trusted());
    let owner = || {
        let lived = life(Parts {
            plan,
            storage: &storage,
            arena: &arena,
            view: &view,
            fencing: &fencing,
            budget: &mut budget,
            device: &device,
            transport: card.open(plan.wire(&storage)?)?,
            moved: &moved,
            store: ground.store.clone(),
            marks: ground.marks.clone(),
            local: owner_records(&ground.setup),
            clocks: &mut clocks,
            platform: TestPlatform::heap(4096),
            control: &control,
            incarnation: ground.lives,
        })?;
        Card::close(lived.transport)?;
        Ok(lived.report)
    };
    let ran = played(&control, (far, wires), loaded, plan.seats(), owner, keeps);
    let (mut tenure, rounds) = ran.expect("the load's thread returns");
    if let Ok(report) = &tenure.report {
        logged(report, &mut tenure.phases);
    }
    let lived = sealed::Lived {
        tenure,
        rounds,
        ahead,
        command: super::loads::Flags::command(&control),
    };
    (lived, device.into_inner().installed)
}

pub(super) const KEYS: u64 = 64;

fn load() -> Load {
    load_drawn(13)
}

pub(super) fn load_drawn(seed: u64) -> Load {
    let row = |op, key| Row {
        offset_us: None,
        request: Request {
            op,
            key,
            version: 1,
            class: (key % 2) as usize,
        },
    };
    let rows = |op| (0..KEYS).map(|key| row(op, key)).collect::<Vec<_>>();
    let classes = [16_000, 253_824].map(|body| Class { metadata: 64, body });
    let pool = Pool::drawn(seed, 253_888, 4 * BLOCKS * BLOCK).expect("a pool");
    let (laid, asked) = (rows(Op::Fill), rows(Op::Get));
    Load::new(
        &laid,
        &asked,
        classes.to_vec(),
        pool,
        Compare::Whole,
        late_ns(KIND),
    )
    .expect("a load")
}

pub(super) const HITS: Ask<'static> = Ask::Hits {
    pace: Pace::Closed,
    sends: 4 * KEYS,
};

/// Hits for three seconds, so that three Reports fall due under them.
const LONG: Ask<'static> = Ask::Hits {
    pace: Pace::Half(200),
    sends: 300,
};

fn served(phase: &Stated, sends: u64) {
    let read = (phase.offered, phase.ended, phase.missed, phase.unlike);
    assert_eq!(read, (sends, sends, 0, 0), "{phase:?}");
    assert!(phase.refused.is_empty(), "{:?}", phase.refused);
}

/// The figures are those that docs/sizing.md states for 98,304 slots at 64,000 operations a second.
#[test]
fn a_volume_at_two_rates_is_planned_with_48_large_puts_and_64_huge_pages() {
    let ground = ground();
    let product = ground.plan.product();
    let shaped = product.shaped();
    assert_eq!((shaped.puts, shaped.write_commands), (48, 48));
    let table = (shaped.shape.table_depth, shaped.shape.read_commands);
    assert_eq!((product.depth(), table), (179, (179, 128)));
    assert!(u64::from(product.layout().entries) >= SIZES.keys_max + 64);
    assert_eq!(product.backing(), Ok(64 << 21));
}

#[test]
fn a_life_at_two_rates_stores_serves_stops_clean_and_serves_warm_under_the_reservation() {
    let (mut ground, mut load) = (ground(), load());
    let lives = [
        ("fresh", Role::Fresh, &[Ask::Standing, HITS][..]),
        ("warm", Role::Restart, &[HITS][..]),
    ];
    for (start, role, asks) in lives {
        let lived = lived(&mut ground, &mut load, asks, None);
        let report = &lived.report;
        assert_eq!(lived.cut, None, "{start}: {report:?}");
        let ended = (report.start, report.closed_cleanly, report.selected);
        assert_eq!(ended, (start, true, true), "{report:?}");
        assert_eq!(lived.installed, [Some(role)]);
        if let [laid, _] = &lived.phases[..] {
            served(laid, KEYS);
        }
        served(lived.phases.last().expect("the hits"), 4 * KEYS);
        let rates = serde_json::json!({"operations": 64_000, "bytes_per_s": 4_194_304_000_u64});
        assert_eq!(report.volume_rates, rates);
        let slots = ground.plan.product().layout().entries;
        assert_eq!((report.slots, report.depth), (slots, 179));
        assert_eq!(
            (&report.plan["puts"], &report.ran["puts"]),
            (&48.into(), &48.into())
        );
        let pages = serde_json::json!({"page_bytes": 1 << 21, "pages": 64});
        assert_eq!(report.hugepages, pages);
    }
    let holders: Vec<bool> = (ground.registry.borrow().entries.iter())
        .map(|entry| entry.holder)
        .collect();
    assert_eq!(holders, [true], "the owner holds the volume alone");
}

/// A fresh start takes one Report of its own to its fencing boundary. Every other Report that reached the volume is
/// one of the serving owner's.
#[test]
fn the_record_counts_the_reports_that_ran_beside_the_load_and_names_the_late_one() {
    for silent in [false, true] {
        let (mut ground, mut load) = (ground(), load());
        let met = silent.then_some((2, Meets::Silence(1_500_000_000)));
        let lived = lived(&mut ground, &mut load, &[Ask::Standing, LONG], met);
        assert!(lived.report.closed_cleanly, "{:?}", lived.report);
        let reports = &lived.report.reservation_reports;
        let of = |name: &str| reports[name].as_u64().expect("a count");
        assert_eq!((of("period_us"), of("deadline_us")), (1_000_000, 100_000));
        assert_eq!(of("sent") + 1, lived.reports, "{reports}");
        assert!(
            of("sent") >= 3 && of("longest_age_us") >= 1_000_000,
            "{reports}"
        );
        let failed = reports["failed"].as_array().expect("a list");
        assert_eq!(failed.len() as u64, of("failures"), "{reports}");
        assert_eq!(of("failures"), of("past_deadline"), "{reports}");
        assert_eq!(silent, of("failures") > 0, "{reports}");
        if silent {
            assert_eq!(failed[0]["why"], "it passed its deadline");
            assert!(of("longest_age_us") >= 1_100_000, "{reports}");
        }
    }
}

/// The owner asks for a page 1.005 s behind the end of the last, so three pages at the least end in the three and a half
/// seconds of the hits, and each page bounds a second with the one before it.
#[test]
fn the_record_states_for_each_second_how_long_the_limits_held_commands_back() {
    let (mut ground, mut load) = (ground(), load());
    let hits = Ask::Hits {
        pace: Pace::Half(200),
        sends: 350,
    };
    let lived = lived(&mut ground, &mut load, &[Ask::Standing, hits], None);
    let pairs = called(&[]);
    let turned = asked(&words(&pairs)).expect("the words read");
    let turned = turned.expect("the product's owner is named");
    let name = lived.phases[1].name;
    let idle = &lived.report.phase_work[1]["left_out"]["turns"];
    assert!(idle.as_u64() > Some(0), "a turn between two pages is idle");
    let tenure = Tenure {
        report: Ok(lived.report),
        phases: lived.phases,
        cut: lived.cut,
    };
    let record = said(&turned, (1, None, BOOT), tenure);
    let held_back = &record["held_back"];
    assert_eq!(
        (&held_back["every_ms"], &held_back["failed"]),
        (&1_000.into(), &0.into()),
        "{held_back}"
    );
    let seconds = held_back["seconds"].as_array().expect("a list");
    let seconds: Vec<_> = seconds.iter().filter(|held| held["index"] == 2).collect();
    let read = |second: &&serde_json::Value| HELD.map(|name| second[name].as_u64());
    let held: Vec<_> = seconds.iter().map(read).collect();
    assert!(held.len() >= 2, "{held_back}");
    let first = held[0][0].expect("a count") / ADDED[0];
    let pages = (first..).map(|page| ADDED.map(|added| Some(added * page)));
    assert!(first >= 2 && held.iter().copied().eq(pages.take(held.len())), "{held_back}");
    let asked = held_back["asked"].as_u64().expect("a count");
    assert!(asked > held.len() as u64, "{held_back}");
    assert_eq!(held_back["turns"], asked, "{held_back}");
    for (at, second) in seconds.iter().enumerate() {
        assert_eq!(second["phase"], name, "{second}");
        let span = second["span_us"].as_u64().expect("a count");
        assert!((900_000..1_500_000).contains(&span), "{second}");
        let instant = |at: usize| seconds[at]["at_us"].as_u64().expect("an instant");
        assert!(at == 0 || instant(at) == instant(at - 1) + span, "{second}");
    }
}

#[test]
fn an_ebs_and_an_st1_volume_state_their_seconds_and_a_local_drive_states_none() {
    let stated = [DeviceKind::Ebs, DeviceKind::Hdd, DeviceKind::Nvme].map(states_seconds);
    assert_eq!(stated, [true, true, false]);
}

/// Each step is one look, 1.01 s behind the last one: the page that ended ahead of it, if any, and the seconds stated.
#[test]
fn a_second_whose_page_failed_or_came_late_gives_no_number() {
    let page = StatisticsHandle(Arc::default());
    let mut held_back = HeldBack::over(page.clone());
    let mut next = 5_000_000;
    let mut looked = |held_back: &mut HeldBack, counters: Option<Option<[u64; 5]>>| {
        let now = next;
        next += 1_010_000;
        if let Some(counters) = counters {
            page.request();
            let asked = page.0.take_request().expect("the owner asked");
            answer(&page, asked, counters);
        }
        let took = held_back.look(now);
        assert!(!held_back.look(now + 2_000), "a page is taken once");
        took
    };
    let whole = |volume: u64| Some(Some([volume, 0, 0, 0, 0]));
    held_back.begins(1);
    let steps = [
        whole(100),
        whole(107),
        Some(None),
        whole(200),
        whole(211),
        None,
        whole(300),
        whole(313),
    ];
    for step in steps {
        assert_eq!(looked(&mut held_back, step), step.is_some());
    }
    held_back.begins(2);
    assert!(looked(&mut held_back, whole(400)) && looked(&mut held_back, whole(417)));
    held_back.begins(0);
    assert!(!looked(&mut held_back, whole(500)), "no phase runs");
    held_back.begins(3);
    assert!(!looked(&mut held_back, None), "the last page ended ahead of the phase");
    assert!(looked(&mut held_back, whole(600)));
    let stated = held_back.stated();
    let counts = ["asked", "failed", "turns"].map(|name| stated[name].as_u64());
    assert_eq!(counts, [Some(10), Some(2), Some(10)], "{stated}");
    let seconds = stated["seconds"].as_array().expect("a list").iter();
    let read = |second: &serde_json::Value| {
        ["index", "at_us", "span_us", "volume_iops_us"].map(|name| second[name].as_u64())
    };
    let seconds: Vec<_> = seconds.map(read).collect();
    let expected = [
        [1, 6_010_000, 1_010_000, 7],
        [1, 9_040_000, 1_010_000, 11],
        [1, 12_070_000, 1_010_000, 13],
        [2, 14_090_000, 1_010_000, 17],
    ];
    assert_eq!(seconds, expected.map(|second| second.map(Some)));
}

/// The volume ends a page at the later of its ask and 990 ms behind the last page's end, as an `io2` volume does, and the
/// owner asks 1.005 s behind that end. An ask of the reading's own would be held and would take a page of the owner's.
#[test]
fn each_page_that_the_owner_asks_for_bounds_a_second() {
    let page = StatisticsHandle(Arc::default());
    let mut held_back = HeldBack::over(page.clone());
    let (mut asked, mut ended, mut due) = (None, None::<u64>, Some(0));
    let mut held = 0;
    for now in (0..12_000_000).step_by(1_000) {
        match now {
            0 => held_back.begins(1),
            1_400_000 => held_back.begins(2),
            _ => {}
        }
        if due.take_if(|due| now >= *due).is_some() {
            page.request();
        }
        asked = asked.or_else(|| page.0.take_request());
        if ended.is_none_or(|end| now >= end + 990_000)
            && let Some(asked) = asked.take()
        {
            held += 1_000;
            answer(&page, asked, Some([held, 0, 0, 0, 0]));
            (ended, due) = (Some(now), Some(now + 1_005_000));
        }
        held_back.look(now);
    }
    let stated = held_back.stated();
    assert_eq!((&stated["failed"], &stated["asked"]), (&0.into(), &12.into()), "{stated}");
    let seconds = stated["seconds"].as_array().expect("a list");
    let of = |index: u64| {
        seconds
            .iter()
            .filter(move |second| second["index"] == index)
    };
    assert_eq!((of(1).count(), of(2).count()), (1, 9), "{stated}");
    for second in seconds {
        assert_eq!(second["volume_iops_us"], 1_000, "{second}");
        assert_eq!(second["span_us"], 1_005_000, "{second}");
    }
}

#[test]
fn a_second_registrant_s_preempt_ends_the_run_by_name() {
    let (mut ground, mut load) = (ground(), load());
    let met = Some((2, Meets::Preempt));
    let lived = lived(&mut ground, &mut load, &[Ask::Standing, LONG], met);
    let report = &lived.report;
    assert!(!report.closed_cleanly, "{report:?}");
    assert!(
        report.ended_by.starts_with("Retire("),
        "{}",
        report.ended_by
    );
    let reports = &report.reservation_reports["failed"];
    let refusals: Vec<_> = (reports.as_array().expect("a list").iter())
        .map(|failed| failed["refusal"].clone())
        .collect();
    assert_eq!(refusals, ["ForeignHigher"]);
    let pairs = called(&[]);
    let turned = asked(&words(&pairs)).expect("the words read");
    let turned = turned.expect("the product's owner is named");
    let tenure = Tenure {
        report: Ok(lived.report),
        phases: lived.phases,
        cut: lived.cut,
    };
    let record = said(&turned, (1, None, BOOT), tenure);
    assert_eq!(record["exit"], 1, "{record}");
    assert_eq!(
        (&record["attached_hosts"], &record["boot_id"]),
        (&2.into(), &BOOT.into())
    );
    let ended = record["ended_by"].as_str().expect("the end is named");
    assert!(ended.starts_with("Retire("), "{record}");
}

/// The words of a call for the fixture's volume, with `other` in the place of the words it names. An empty word is
/// left unset.
fn called(other: &[(&'static str, &str)]) -> Vec<(&'static str, String)> {
    let volume = entry(KIND);
    let mut pairs = vec![
        ("OWNER", "product".to_owned()),
        ("SINCE_TRIM_BYTES", "0".to_owned()),
        ("ADMITTED_SERIAL", volume.serial),
        ("CAPACITY_BYTES", volume.capacity.to_string()),
        ("ATTACHED_HOSTS", "2".to_owned()),
        ("VOLUME_IOPS", OPERATIONS.to_string()),
        ("VOLUME_BYTES_PER_SEC", BYTES_PER_SEC.to_string()),
    ];
    for (name, word) in other {
        pairs.retain(|(named, _)| named != name);
        if !word.is_empty() {
            pairs.push((name, (*word).to_owned()));
        }
    }
    pairs
}

#[test]
fn a_call_that_leaves_out_one_rate_or_a_word_of_the_volume_is_refused_by_name() {
    let refused = |other: &[(&'static str, &str)]| ahead(&words(&called(other))).err();
    assert_eq!(refused(&[]), None);
    let both = [("VOLUME_IOPS", ""), ("VOLUME_BYTES_PER_SEC", "")];
    assert_eq!(refused(&both), None, "an owner may state neither rate");
    for (unset, set) in [(both[0], "VOLUME_BYTES_PER_SEC"), (both[1], "VOLUME_IOPS")] {
        let why = refused(&[unset]).expect("one rate alone is refused");
        let alone = format!("KESTRIKE_CELL_{set} alone is set");
        assert!(why.contains(&alone), "{why}");
    }
    for word in ["ADMITTED_SERIAL", "CAPACITY_BYTES", "ATTACHED_HOSTS"] {
        let why = format!("KESTRIKE_CELL_{word}: unset: a run of kind ebs states it");
        assert_eq!(refused(&[(word, "")]), Some(why));
    }
    let none = "KESTRIKE_CELL_ATTACHED_HOSTS: 0: 1 to 18446744073709551615";
    assert_eq!(refused(&[("ATTACHED_HOSTS", "0")]), Some(none.to_owned()));
}

#[test]
fn a_volume_of_another_serial_size_or_kind_than_the_call_states_is_refused_by_name() {
    let held = |other: &[(&'static str, &str)], volume: NvmeBinding| {
        let turned = asked(&words(&called(other))).expect("the words read");
        let turned = turned.expect("the product's owner is named");
        turned.called.held(Some(volume), "ebs")
    };
    let volume = entry(KIND);
    assert_eq!(held(&[], volume.clone()), Ok(volume.clone()));
    let serial = "KESTRIKE_CELL_ADMITTED_SERIAL: vol0fedcba9876543210: the bound volume reads vol0123456789abcdef0";
    let other = [("ADMITTED_SERIAL", "vol0fedcba9876543210")];
    assert_eq!(held(&other, volume.clone()), Err(serial.to_owned()));
    let size = "KESTRIKE_CELL_CAPACITY_BYTES: 1073741824: the bound volume reads 68719476736";
    let other = [("CAPACITY_BYTES", "1073741824")];
    assert_eq!(held(&other, volume), Err(size.to_owned()));
    let kind = "the workload's kind is ebs, and the bound volume's hdd";
    assert_eq!(held(&[], entry(DeviceKind::Hdd)), Err(kind.to_owned()));
}

/// The drive of one life over the scripted controller that `rig` readies, attached under `registration` ahead of the
/// owner's records.
fn attached_drive<'r>(
    rig: &'r withheld_tests::Rig,
    registration: ArenaRegistration<'r>,
) -> Drive<'r, 'r, 'r, Scripted> {
    let mut drive = Drive::<Scripted> {
        host: rig.setup.host(),
        lock: &rig.setup.lock,
        metadata: &Placement,
        registration: Some(registration),
        config: CONFIG,
        limits: gate_fixture::limits(),
        bytes: 1 << 29,
        started: Vec::new(),
        refused: None,
        unstopped: false,
        withheld: None,
    };
    let mappings = rig.setup.lock.mappings().expect("the mappings");
    assert_eq!(drive.attach(&mappings), Ok(()));
    drive
}

/// The drive of one life over the scripted controller at `bdf`. `connected` says whether a connect takes the
/// controller. The address is no other case's.
fn driven(bdf: &str, connected: bool) {
    let rig = withheld_tests::rig(bdf);
    let registration = registration_tests::registered(&rig.env, &rig.arena);
    let mut drive = attached_drive(&rig, registration);
    assert!(attached().contains(bdf));
    assert!(!calls().contains(&Call::SetFeature), "no authority yet");
    if connected {
        let installed = Device::<LinuxPlatform>::install(&mut drive, Some(Role::Fresh));
        let (mut disk, pair) = installed.unwrap_or_else(|error| panic!("the install: {error:?}"));
        assert_eq!(pair, owner_records_pair(&rig.setup));
        assert_eq!(disk.geometry().capacity, 1 << 29);
        let page = Device::<LinuxPlatform>::statistics(&drive, &disk).expect("a handle");
        let asked = page.request();
        for _ in 0..4 {
            disk.service();
        }
        assert!(page.ended(asked) && calls().contains(&Call::LogPage));
        let stopped = Device::<LinuxPlatform>::stop(&mut drive, disk);
        assert!(stopped.is_ok(), "{:?}", stopped.err().map(|cut| cut.what));
    }
    assert_eq!((drive.finish(), drive.unstopped), (Ok(()), false));
    assert!(!attached().contains(bdf), "the controller is detached");
    let connects = calls()
        .iter()
        .filter(|call| **call == Call::Connect)
        .count();
    assert_eq!(connects, 1);
}

fn owner_records_pair(setup: &Setup) -> crate::failover::evidence::Pair {
    LocalSource::local(&setup.lock).expect("the record").pair()
}

#[test]
fn the_drive_attaches_ahead_of_the_records_and_detaches_a_controller_that_no_connect_took() {
    driven("0000:e7:01.0", true);
    driven("0000:e7:02.0", false);
}

/// A release that unwound drops the driver with its controller attached and its stop unproven, and leaves the drive the
/// arena's registration alone. The caller of a life reads the drive's mark and no error: behind the mark it keeps the
/// arena, and the command gives no binding back. The mark comes from the life's end, or, where the end set none, from a
/// watchdog that does not start for the registration's undo. The registration holds the arena in both. One that dropped
/// would hold it too, so the row whose watchdog does not start reads a witness that drops with the registration.
#[test]
fn a_drive_that_lost_its_driver_ends_unproven_with_the_arena_held_also_where_no_watchdog_starts() {
    for (bdf, unwound, why) in [
        ("0000:e7:03.0", true, "a driver's stop is unproven"),
        ("0000:e7:04.0", false, "watchdog WouldBlock"),
    ] {
        let rig = withheld_tests::rig(bdf);
        let held = Rc::new(());
        let witness = Rc::downgrade(&held);
        let registration = registration_tests::unregister_refused_behind(
            &rig.env,
            &rig.arena,
            Box::new(move || drop(held)),
        );
        let mut drive = attached_drive(&rig, registration);
        let installed = Device::<LinuxPlatform>::install(&mut drive, Some(Role::Fresh));
        drop(installed.unwrap_or_else(|error| panic!("the install: {error:?}")));
        if unwound {
            Device::<LinuxPlatform>::contain(&mut drive, ());
        }
        let ended = drive.finish_by(|| Err(std::io::ErrorKind::WouldBlock.into()));
        assert_eq!((ended, drive.unstopped), (Err(why.to_owned()), true));
        assert!(attached().contains(bdf), "the controller stands attached");
        drop(drive);
        assert!(rig.arena.release().is_err(), "{why}: the arena went back");
        let kept = unwound || witness.upgrade().is_some();
        assert!(kept, "{why}: the registration dropped");
    }
}
}
