super::binding::head_form! {
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::super::super::statistics::StatisticsHandle;
use super::cap::Capped;
use super::counted::sealed::{Lived, readied};
use super::counted::{asked, form_of, late_ns, logged, played, said, seated, stand, unattended};
use super::inputs_tests::{admitted, given, refusal};
use super::loads::{Ask, Load, Pace, Tenure};
use super::loads_tape::{Road, restarted};
use super::measure::finished;
use super::measure_tests::{inputs, provenance, released, whole};
use super::ops::{BLOCK, BLOCKS, Class, Compare, Op, Pool, Request};
use super::owner::{CellRig, Cut};
use super::owner_tests::Scratch;
use super::peer::{Form, Watch};
use super::phases::Ran;
use super::record::{Attached, Provenance, cell_ended};
use super::shipped::{
    Behind, Card, Control, Device, KILLED, LeftOut, Marks, Parts, Passed, Plan, Report, Room,
    STORE_MS, Seats, Sign, Sizes, counts, life, near,
};
use super::sim::Sim;
use super::timed::Row;
use crate::bind::authority_tests::{Setup, owner_records, owner_setup};
use crate::bind::{DeviceKind, NvmeBinding, OwnerLock, identity_reach};
use crate::failover::admission::AdmissionError;
use crate::failover::attachments::InstanceId;
use crate::failover::records::Reach;
use crate::failover::restart::LocalSource;
use crate::host::config::ENGINE_BYTES;
use crate::host::duties::Passes;
use crate::host::duties::capture_tests::waiting_for_its_write;
use crate::host::fencer::Kept;
use crate::net::put_turn_tests::taking_one_verdict_each;
use crate::storage::device::connect::{Compared, ConnectError, FreshAdmission, SingleConnected};
use crate::storage::device::sim::{Media, SimDisk};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::volume_fixture::facts_for;
use crate::storage::{
    AttachFacts, AttachShape, BootClock, BufferArena, CpuSet, QueueGrant, SpdkAttachError,
    SpdkConfig,
};

const SIZES: Sizes = Sizes {
    volume_bytes: 1 << 30,
    keys_max: 1024,
    object_bytes: 253_888,
    engine_bytes: Some(ENGINE_BYTES),
    rates: None,
};

pub(super) fn entry(kind: DeviceKind) -> NvmeBinding {
    let sample = crate::bind::mappings_tests::sample(None).nvme.unwrap();
    let pci = match kind {
        DeviceKind::Nvme => (0x1d0f, 0xcd01),
        DeviceKind::Ebs | DeviceKind::Hdd => sample.pci,
    };
    NvmeBinding {
        kind,
        pci,
        ..sample
    }
}

fn facts(kind: DeviceKind) -> fn(u64) -> Option<AttachFacts> {
    match kind {
        DeviceKind::Nvme => |capacity| facts_of("nvme", capacity),
        DeviceKind::Hdd => |capacity| facts_of("hdd", capacity),
        DeviceKind::Ebs => |capacity| facts_of("ebs", capacity),
    }
}

fn facts_of(word: &str, capacity: u64) -> Option<AttachFacts> {
    let (kind, shape) = crate::host::plan::planned_shape(word);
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

pub(super) fn bound(mapped: &NvmeBinding) -> Setup {
    let setup = owner_setup();
    let mappings = crate::bind::Mappings {
        nvme: Some(mapped.clone()),
        ..crate::bind::mappings_tests::sample(None)
    };
    mappings.write(&setup.state.join("mappings")).unwrap();
    setup
}

pub(super) struct Simulated<'a> {
    pub(super) sim: Sim<'a>,
    pub(super) lock: &'a OwnerLock,
    pub(super) mapped: NvmeBinding,
    pub(super) config: SpdkConfig,
    pub(super) platform: &'a TestPlatform,
    pub(super) connects: u32,
    /// The monotonic instant of each turn of the owner's clock.
    pub(super) turns: Vec<u64>,
    pub(super) life: Option<(&'a Control, u64)>,
}

impl<'a, 'x> Device<'a, TestPlatform> for Simulated<'x> {
    type Disk = Capped<SimDisk>;

    fn admit(&mut self, _: Reach) -> Result<FreshAdmission, SpdkAttachError> {
        let locked = self.lock.mappings().ok().and_then(|mappings| mappings.nvme);
        if locked.as_ref() != Some(&self.mapped) {
            return Err(SpdkAttachError::Authority(AdmissionError::Binding));
        }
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
        let unconnected = |refused| Err(ConnectError::Attach(SpdkAttachError::Authority(refused)));
        let pair = match &kept {
            Kept::Admission(admitted) => admitted.pair(),
            Kept::Built(_) => match LocalSource::local(self.lock) {
                Ok(record) => record.pair(),
                Err(_) => return unconnected(AdmissionError::Record),
            },
        };
        let Ok(capped) = self.sim.driver() else {
            return Err(ConnectError::Attach(SpdkAttachError::Connect));
        };
        let reach = identity_reach(self.mapped.kind, self.mapped.pci);
        let control = self.sim.control().expect("a started driver's control");
        control.state_single_reach(pair, reach);
        self.connects += 1;
        Ok((capped, pair, Compared::assumed()))
    }

    fn statistics(&self, _: &Capped<SimDisk>) -> Option<StatisticsHandle> {
        Some(StatisticsHandle(Arc::default()))
    }

    fn turn(&mut self, ticks_ns: u64) {
        if let Some((control, slows_ns)) = self.life
            && control.live.load(Ordering::Acquire)
        {
            let clock = || super::loads::clock().expect("a reading");
            let until = clock() + slows_ns;
            if slows_ns > 0 && control.phase.load(Ordering::Acquire) > 0 {
                super::loads::turns::idle_until(until);
                while clock() < until {}
            }
        }
        self.turns.extend(monotonic_ns());
        self.sim.service();
        self.platform.ticks(&[Some(ticks_ns)]);
    }

    fn stop(&mut self, disk: Capped<SimDisk>) -> Result<(), Cut> {
        self.sim.stop_driver(disk)
    }
}

/// A file of the cell's own sizes that omits `engine_bytes`, as an owner's start loads it.
fn loaded(kind: DeviceKind, sizes: &Sizes) -> crate::host::plan::Plan {
    let scratch = Scratch::new();
    let file = scratch.path().join("owner.conf");
    let text = format!(
        "format=1\nstate={}\nkeys={}\nendpoint=0\nport=4000\nclient.0=1@10.0.0.2:4100\nclient.1=2@10.0.0.3:4100\n\
         put=1;2\nhugepages=/dev/hugepages\nno_iommu=0\nregistrant_max=8\nretry_max=3\nwindow_us=10000000\n\
         report_deadline_us=100000\nreport_period_us=90000\nclock_error_us=1000\npreempt_deadline_us=200000\n\
         view_us=150000\nlisting_us=1000000\nstore_deadline_us=5000\nlisting_deadline_us=5000\nvolume_bytes={}\n\
         keys_max={}\nobject_bytes={}\nattachment=i-0123456789abcdef0\n",
        scratch.path().display(),
        scratch.path().join("owner.keys").display(),
        sizes.volume_bytes,
        sizes.keys_max,
        sizes.object_bytes
    );
    std::fs::write(&file, text).unwrap();
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o600);
    std::fs::set_permissions(&file, mode).unwrap();
    let config = crate::host::config::Config::load(&file).expect("the file loads");
    assert!(config.engine_absent, "premise: the file omits the key");
    let plan = crate::host::plan::Plan::starting(&config, CpuSet::empty(), Some(&entry(kind)));
    plan.expect("the file plans")
}

#[test]
fn a_run_that_states_no_engine_bytes_plans_as_an_owner_whose_file_omits_the_key() {
    let scratch = Scratch::new();
    let planned = |kind, engine_bytes| {
        let sizes = Sizes {
            volume_bytes: 1 << 40,
            keys_max: 900_000,
            object_bytes: 4_096,
            engine_bytes,
            rates: None,
        };
        let instance = InstanceId::new("i-0123456789abcdef0").expect("an instance");
        let placed = (scratch.path(), instance);
        let plan = Plan::of(&sizes, &entry(kind), placed, Seats::unplaced(), 0);
        (sizes, plan.expect("the cell plans the sizes"))
    };
    let figures = |plan: &crate::host::plan::Plan| {
        let tables = (plan.shares_tails(), plan.tails_lack());
        (plan.layout(), plan.kept_tails(), tables, plan.engine_budget())
    };
    for kind in [DeviceKind::Nvme, DeviceKind::Hdd, DeviceKind::Ebs] {
        let (sizes, cell) = planned(kind, None);
        let own = figures(&loaded(kind, &sizes));
        assert_eq!(figures(cell.product()), own, "{kind}");
        let word = kind.name();
        let checked = super::counted::unstated_budget(word, (1 << 40, 900_000, 4_096));
        assert_eq!(checked as u64, own.3, "{kind}: the input check's budget");
    }
    let (_, stated) = planned(DeviceKind::Nvme, Some(ENGINE_BYTES));
    let (_, unstated) = planned(DeviceKind::Nvme, None);
    let kept = |plan: &Plan| plan.product().kept_tails().map(|(kept, _)| kept);
    assert_eq!(stated.product().engine_budget(), ENGINE_BYTES);
    assert_eq!([kept(&stated), kept(&unstated)], [Some(235_073), Some(715_298)]);
}

pub(super) struct Ground {
    setup: Setup,
    mapped: NvmeBinding,
    pub(super) plan: Plan,
    pub(super) store: Behind,
    pub(super) marks: Marks,
    media: Option<Media>,
    turns: Vec<u64>,
    pub(super) slows_ns: u64,
}

fn monotonic_ns() -> Option<u64> {
    crate::storage::os::clock_ticks(libc::CLOCK_MONOTONIC)
}

pub(super) fn ground(kind: DeviceKind, store_ms: u64) -> Ground {
    let recovery = crate::host::plan::recovery_cpus().expect("recovery processors");
    ground_on(recovery.0, kind, store_ms)
}

pub(super) fn ground_on(recovery: CpuSet, kind: DeviceKind, store_ms: u64) -> Ground {
    let mapped = entry(kind);
    let setup = bound(&mapped);
    let instance = owner_records(&setup).binding.instance.clone();
    let instance = InstanceId::new(&instance).expect("the fixture's instance");
    let plan = Plan::of(
        &SIZES,
        &mapped,
        (&setup.state, instance),
        Seats {
            recovery,
            ..Seats::unplaced()
        },
        store_ms,
    )
    .expect("the product plans the simulated drive");
    let state = setup.state.clone();
    Ground {
        setup,
        mapped,
        plan,
        store: Behind::new(store_ms),
        marks: Marks::laid(&state).expect("the watermark file"),
        media: None,
        turns: Vec::new(),
        slows_ns: 0,
    }
}

fn lived(
    ground: &mut Ground,
    incarnation: u64,
    load: &mut Load,
    (asks, kill): (&[Ask<'_>], bool),
) -> Tenure<Report> {
    lived_keeping(ground, incarnation, load, (asks, kill), false).tenure
}

pub(super) fn lived_keeping(
    ground: &mut Ground,
    incarnation: u64,
    load: &mut Load,
    (asks, kill): (&[Ask<'_>], bool),
    keeps: bool,
) -> Lived {
    let ahead = super::loads::clock().expect("a reading");
    let storage = ground
        .plan
        .storage(TestPlatform::heap(4096))
        .expect("storage");
    let mut budget = ground.plan.budget();
    let arena = (ground.plan.arena(TestPlatform::heap(4096), &mut budget)).expect("arena");
    let view = ground.plan.view(&arena).expect("the receive view");
    let fencing = BootClock::default();
    let mut sim = Sim::new(&arena, SIZES.volume_bytes);
    sim.facts = Some(facts(ground.mapped.kind));
    sim.depth = ground.plan.product().depth();
    if let Some(media) = &ground.media {
        sim.media = Rc::clone(media);
    }
    ground.media = Some(Rc::clone(&sim.media));
    let control = Control::default();
    let device = RefCell::new(Simulated {
        sim,
        lock: &ground.setup.lock,
        mapped: ground.mapped.clone(),
        config: ground.plan.product().spdk(),
        platform: &storage.platform,
        connects: 0,
        turns: Vec::new(),
        life: Some((&control, ground.slows_ns)),
    });
    let (card, far, wires) = Card::laid(&ground.plan);
    control.kill.store(kill, Ordering::Relaxed);
    readied(load, &control, asks).expect("the load plans the life");
    let moved = || card.moved();
    let mut clocks = || Ok(ScriptedClock::trusted());
    let tenure = played(
        &control,
        (far, wires),
        (load, asks, unattended()),
        ground.plan.seats(),
        || {
            let wire = ground.plan.wire(&storage)?;
            let lived = life(Parts {
                plan: &ground.plan,
                storage: &storage,
                arena: &arena,
                view: &view,
                fencing: &fencing,
                budget: &mut budget,
                device: &device,
                transport: card.open(wire)?,
                moved: &moved,
                store: ground.store.clone(),
                marks: ground.marks.clone(),
                local: owner_records(&ground.setup),
                clocks: &mut clocks,
                platform: TestPlatform::heap(4096),
                control: &control,
                incarnation,
            })?;
            Card::close(lived.transport)?;
            Ok(lived.report)
        },
        keeps,
    );
    let (tenure, rounds) = tenure.expect("the load's thread returns");
    assert_eq!(device.borrow().connects, 1, "{:?}", tenure.report);
    ground.turns = device.into_inner().turns;
    Lived {
        tenure,
        rounds,
        ahead,
        command: super::loads::Flags::command(&control),
    }
}

const KEYS: u64 = 8;
pub(super) const CLASSES: [Class; 2] = [
    Class {
        metadata: 64,
        body: 4_096,
    },
    Class {
        metadata: 64,
        body: 200_000,
    },
];

fn load() -> Load {
    load_of(KEYS)
}

fn load_of(keys: u64) -> Load {
    let rows = |op| {
        let row = |key| Row {
            offset_us: None,
            request: Request {
                op,
                key,
                version: 1,
                class: (key % 2) as usize,
            },
        };
        (0..keys).map(row).collect::<Vec<_>>()
    };
    let pool = Pool::drawn(7, 200_064, BLOCKS * BLOCK * 64).expect("a pool");
    let (laid, asked) = (rows(Op::Fill), rows(Op::Get));
    Load::new(
        &laid,
        &asked,
        CLASSES.to_vec(),
        pool,
        Compare::Whole,
        late_ns(DeviceKind::Nvme),
    )
    .expect("a load")
}

/// The load compares each body with the bytes it drew, so the warm life's hits show that the first life's stop left
/// every object readable, and the third life's hits show the same of a life that ended with a fault.
#[test]
fn a_life_on_a_simulated_drive_stores_fills_and_serves_them_warm_behind_a_clean_stop_and_a_fault() {
    let turned = asked(&words(&product())).expect("the words read");
    let turned = turned.expect("the product's owner is named");
    let mut records = Vec::new();
    let kind = DeviceKind::Nvme;
    let _supplied = crate::storage::device::assume_supplies(kind);
    let (mut ground, mut load) = (ground(kind, 0), load());
    let hits = Ask::Hits {
        pace: Pace::Closed,
        sends: KEYS,
    };
    let lives = [
        ("fresh", &[Ask::Standing, hits][..], false),
        ("warm", &[hits][..], true),
        ("warm", &[hits][..], false),
    ];
    for (incarnation, (start, asks, kill)) in (1..).zip(lives) {
        let mut tenure = lived(&mut ground, incarnation, &mut load, (asks, kill));
        assert_eq!(
            (tenure.cut.as_ref(), tenure.phases.len()),
            (None, asks.len()),
            "{:?}",
            tenure.report
        );
        for phase in &tenure.phases {
            let counts = (phase.offered, phase.ended, phase.missed, phase.unlike);
            assert_eq!(counts, (KEYS, KEYS, 0, 0), "{start}: {}", phase.name);
        }
        let report = tenure.report.clone().expect("the owner's report");
        logged(&report, &mut tenure.phases);
        let failed: Vec<_> = tenure
            .phases
            .iter()
            .filter_map(|phase| phase.failed.clone())
            .collect();
        assert_eq!(failed, Vec::<String>::new(), "{start}");
        let last = asks.len() - 1;
        let bytes = KEYS / 2 * (4_160 + 200_064);
        assert_eq!(
            report.hits_hashed[last],
            serde_json::json!({"tag": bytes, "crc": bytes}),
            "{start}"
        );
        assert_eq!(
            (report.start, report.closed_cleanly, report.selected),
            (start, !kill, true),
            "{report:?}"
        );
        assert_eq!(
            (report.ended_by.contains(KILLED), report.stopped.is_ok()),
            (kill, true),
            "{report:?}"
        );
        let phased = [
            &report.phase_work,
            &report.owner_refused,
            &report.drive_seconds,
            &report.journal,
            &report.evicted,
            &report.passes,
            &report.stood,
            &report.commands,
            &report.record_waits,
            &report.command_waits,
            &report.journal_least_room,
            &report.dropped_by,
        ];
        assert_eq!(phased.map(Vec::len), [asks.len(); 12], "{report:?}");
        for (least, ends) in report.journal_least_room.iter().zip(&report.journal) {
            let free = ["/begin/blocks_free", "/end/blocks_free"].map(|end| ends.pointer(end)?.as_u64());
            let free = free.map(|free| free.expect("the free blocks of an open log"));
            let least = least.as_u64().expect("the phase's least room");
            assert!(least <= free[0].min(free[1]), "{start}: {least} of {ends}");
        }
        for (seconds, commands) in report.drive_seconds.iter().zip(&report.commands) {
            let listed = seconds.as_array().expect("a list of seconds").iter();
            let sizes = listed.flat_map(|second| (4..8).map(|at| second[at].as_u64()));
            let written = sizes.sum::<Option<u64>>();
            assert_eq!(written, commands["writes"]["count"].as_u64(), "{start}: {seconds}");
        }
        for phase in &report.phase_work {
            let of = |path: &str| phase.pointer(path).and_then(serde_json::Value::as_u64);
            let of = |path: &str| of(path).unwrap_or_else(|| panic!("{path}: {phase}"));
            assert_eq!(of("/worked") + of("/left_out/turns"), of("/turns"));
            assert_eq!(
                of("/busy_ns") + of("/own_ns") + of("/left_out/ns"),
                of("/wall_ns"),
                "{phase}"
            );
        }
        let record = said(&turned, (incarnation, Some(7), BOOT), tenure);
        assert_eq!(record["exit"], i32::from(kill), "{record}");
        let held_back = record.get("held_back");
        assert_eq!(held_back, Some(&serde_json::Value::Null), "an nvme device");
        let blocks = crate::failover::records::delta_blocks(&ground.plan.product().layout());
        assert_eq!(record["plan"]["defer_blocks"], blocks / 4, "{start}");
        for phase in record["phases"].as_array().expect("the phases") {
            let (passes, end) = (&phase["passes"], phase["end_ns"].as_u64());
            let each = passes["each"].as_array().expect("a list");
            let working = u64::from(passes["at_the_end"] == "a pass at work");
            assert_eq!(passes["ended"].as_u64(), Some(each.len() as u64 - working));
            for pass in each {
                let begun = pass[0].as_u64().expect("an instant");
                let apart = end.expect("an instant").abs_diff(begun * 1_000);
                assert!(apart < 60_000_000_000, "one clock: {phase}");
                assert!(pass[1].as_u64().is_none_or(|ended| ended >= begun));
            }
        }
        records.push(record);
    }

    let scratch = Scratch::new();
    let ran = Ran {
        lives: records,
        ..whole(&scratch)
    };
    let ended = cell_ended(
        (&inputs(scratch.path()), "nvme"),
        Ok(&ran),
        released(),
        || panic!("a judge started behind a shipped life"),
        provenance(),
        Attached::scripted(),
    );
    assert_eq!(ended.exit, 1, "the second life ended with a fault");
    let words = [
        (
            "generator",
            serde_json::json!({"share_ppm": 0, "threads": "the peer's"}),
        ),
        ("clock", "the caller's".into()),
        ("journal_from", "the owner".into()),
        ("owner_code", "of the product".into()),
        ("compare", "edges".into()),
        ("turn", "plan".into()),
        ("arrival", "in the turn".into()),
        ("begins", "at its BEGIN, every fragment ready".into()),
        ("bodies", "packets".into()),
        ("gets_left_out", 7.into()),
        ("volume_full", false.into()),
    ];
    for (record, lived) in ended.record.as_array().unwrap().iter().zip(&ran.lives) {
        for (name, word) in &words {
            assert_eq!(&record[*name], word, "{name}");
        }
        for phase in record["phases"].as_array().unwrap() {
            let kept = [&phase["evicted"], &phase["standing_missed"]];
            assert_eq!(kept, [0, 0], "{phase}");
        }
        assert!(record["store"]["calls"].as_u64() > Some(0));
        let members = lived.as_object().unwrap();
        let changed = members
            .iter()
            .find(|(name, member)| &record[*name] != *member);
        assert_eq!(changed, None, "a member of the run took the life's place");
    }
}

/// The owner behind the
/// stop answers each key that the first one answered, but for as many as were evicted.
#[test]
fn a_restart_on_a_full_volume_of_hdd_and_nvme_serves_what_the_owner_ahead_of_it_answered() {
    let _memory = crate::host::plan::tests::holding_mib(330);
    const LAID: u64 = 1_092;
    const FILLS: u64 = 64;
    for kind in [DeviceKind::Hdd, DeviceKind::Nvme] {
        let _supplied = crate::storage::device::assume_supplies(kind);
        let turned = asked(&words(&product())).expect("the words read");
        let turned = turned.expect("the product's owner is named").over(true);
        let (mut ground, mut load) = (ground(kind, 0), load_of(LAID).filling(0));
        let (ahead, behind) = restarted(FILLS);
        let (mut answered, mut evicted) = (0, 0);
        for (incarnation, asks) in [(1, &ahead[..]), (2, &behind[..])] {
            let mut tenure = lived(&mut ground, incarnation, &mut load, (asks, false));
            assert_eq!(tenure.cut, None, "{kind:?}: {:?}", tenure.report);
            let report = tenure.report.clone().expect("the owner's report");
            logged(&report, &mut tenure.phases);
            load.stopped(report.evicted_behind("held", &tenure.phases));
            let last = tenure.phases.last().expect("the last phase");
            let counts = (last.name, last.offered, last.ended, last.missed);
            let counted: Vec<u64> = report
                .evicted
                .iter()
                .filter_map(serde_json::Value::as_u64)
                .collect();
            evicted += counted.iter().sum::<u64>();
            if incarnation == 1 {
                assert_eq!((counts.0, counts.1), ("held", LAID + FILLS), "{kind:?}");
                assert_eq!(counts.2 + counts.3, LAID + FILLS, "{kind:?}");
                assert!(
                    counts.2 <= SIZES.keys_max && evicted >= 132,
                    "{kind:?} {counts:?}"
                );
                answered = counts.2;
            } else {
                assert_eq!((counts.0, counts.1), ("kept", answered), "{kind:?}");
                assert_eq!(report.start, "warm", "{kind:?}");
            }
            let record = said(&turned, (incarnation, None, BOOT), tenure);
            assert_eq!(record["exit"], 0, "{kind:?}: {record}");
        }
    }
}

#[test]
fn a_phase_states_the_passes_between_its_own_ends_and_the_longest_that_ended_inside_it() {
    let at = |begun, ended, last_us| Passes {
        begun,
        ended,
        last_us,
    };
    type Each<'e> = &'e [(u64, Option<u64>)];
    let stated = |(begun, ended, longest_ms): (u64, u64, u64), at_the_end: &str, each: Each<'_>| {
        serde_json::json!({
            "begun": begun,
            "ended": ended,
            "longest_ms": longest_ms,
            "at_the_end": at_the_end,
            "each": each,
        })
    };
    let mut passed = Passed::default();
    for (turn, at_us) in [(at(1, 0, 0), 5_000), (at(1, 1, 90_000), 95_000)] {
        passed.turned(turn, at_us);
    }
    let each = [(5_000, Some(95_000))];
    assert_eq!(passed.closed(), stated((1, 1, 90), "no pass", &each));
    for (turn, at_us) in [
        (at(1, 1, 90_000), 100_000),
        (at(2, 1, 90_000), 110_000),
        (at(2, 2, 30_000), 140_000),
        (at(3, 3, 12_999), 160_000),
        (at(4, 3, 12_999), 170_000),
    ] {
        passed.turned(turn, at_us);
    }
    // The third pass began and ended in one turn, so its begin lies its own length ahead of that turn's end.
    let each = [
        (110_000, Some(140_000)),
        (147_001, Some(160_000)),
        (170_000, None),
    ];
    assert_eq!(passed.closed(), stated((3, 2, 30), "a pass at work", &each));
    passed.turned(at(4, 3, 12_999), 180_000);
    let each = [(170_000, None)];
    assert_eq!(passed.closed(), stated((0, 0, 0), "a pass at work", &each));
    // One turn ends a pass and begins the next.
    passed.turned(at(5, 4, 20_000), 190_000);
    let each = [(170_000, Some(190_000)), (190_000, None)];
    assert_eq!(passed.closed(), stated((1, 1, 20), "a pass at work", &each));
}

/// The log fills to 5 blocks of its end inside the phase and a pass frees 90, so both ends of the phase show 60 or more.
#[test]
fn a_phase_states_the_least_room_of_the_log_where_a_pass_freed_it_between_the_phase_s_ends() {
    let mut room = Room::default();
    let _ahead = room.closed(Some((0, 100)));
    for read in [(40, 60), (95, 5), (97, 93)] {
        room.looked(Some(read));
    }
    // The look behind the pass holds its head of 97 against the end of 100 that stood ahead of the pass.
    assert_eq!(room.closed(Some((120, 70))), 3);
    // The next phase begins with the last look: nothing of the phase before is in its least.
    room.looked(Some((130, 60)));
    assert_eq!(room.closed(Some((131, 159))), 59);
    // A log that closed states what it had; one that opened again is held against its own end alone.
    room.looked(None);
    room.looked(Some((10, 90)));
    assert_eq!(room.closed(None), 90);
    assert_eq!(room.closed(None), serde_json::Value::Null);
}

#[test]
fn the_cell_attaches_nvme_and_hdd_under_the_allowance_of_the_product_s_plan() {
    for kind in [DeviceKind::Nvme, DeviceKind::Hdd] {
        let _supplied = crate::storage::device::assume_supplies(kind);
        let planned = ground(kind, 0).plan.product().allowance();
        let budget = super::binding::attach_budget(kind.name());
        assert_eq!(budget, planned, "{kind:?}");
    }
}

#[test]
fn a_send_is_late_past_a_millisecond_on_hdd_10_microseconds_on_nvme_and_5_on_ebs() {
    let bounds = [DeviceKind::Hdd, DeviceKind::Nvme, DeviceKind::Ebs].map(late_ns);
    assert_eq!(bounds, [1_000_000, 10_000, 5_000]);
}

#[test]
fn a_listing_of_50_ms_holds_the_store_s_lane_and_no_turn_of_the_owner() {
    let kind = DeviceKind::Nvme;
    let _supplied = crate::storage::device::assume_supplies(kind);
    let mut ground = ground(kind, 0);
    ground.plan = ground.plan.listing(50).expect("the periods hold");
    let hits = Ask::Hits {
        pace: Pace::Half(200),
        sends: 40,
    };
    let tenure = lived(&mut ground, 1, &mut load(), (&[Ask::Standing, hits], false));
    let report = tenure.report.expect("the owner's report");
    assert!(report.closed_cleanly, "{report:?}");
    let listings = &report.listings;
    assert_eq!(
        (report.listing_ms, &listings["every_ms"]),
        (50, &60_000.into())
    );
    assert_eq!(listings["calls"], 1, "one call ahead of the first minute");
    let ends = |at: usize| listings["spans_ns"][0][at].as_u64().expect("an instant");
    let (began, ended) = (ends(0), ends(1));
    assert!(ended - began >= 50_000_000, "{listings}");
    let beside = ground.turns.iter().filter(|&&at| began < at && at < ended);
    assert!(beside.count() > 1, "the owner turns while the lane waits");
}

#[test]
fn a_listing_above_a_second_is_refused_by_name() {
    let said = |word: &str| {
        let [owner, trimmed] = product();
        let pairs = [owner, trimmed, ("LISTING_MS", word.to_owned())];
        asked(&words(&pairs)).err()
    };
    assert_eq!((said("0"), said("1000")), (None, None));
    let refused = "KESTRIKE_CELL_LISTING_MS: 1001: 0 to 1000";
    assert_eq!(said("1001").as_deref(), Some(refused));
}

/// Each word of the range gives periods that the owner's rules admit.
#[test]
fn a_plan_takes_a_listing_of_each_length_up_to_a_second() {
    let kind = DeviceKind::Nvme;
    let _supplied = crate::storage::device::assume_supplies(kind);
    for ms in [0, 1, 70, 181, 1_000] {
        let plan = ground(kind, STORE_MS).plan.listing(ms);
        assert!(plan.is_ok(), "{ms}: {:?}", plan.err());
    }
}

/// The plan admits several fills of a session at once, so a fill takes the place of one that ended while others are
/// under way. What the peer noted for the ended fill then meets a fill whose serial the owner has not named.
#[test]
fn a_lay_of_more_fills_than_the_plan_has_places_ends_with_each_one_stored() {
    let kind = DeviceKind::Nvme;
    let _supplied = crate::storage::device::assume_supplies(kind);
    let tenure = lived(
        &mut ground(kind, 0),
        1,
        &mut load_of(400),
        (&[Ask::Standing], false),
    );
    assert_eq!((&tenure.cut, tenure.phases[0].ended), (&None, 400));
}

/// Two nodes of eight processors, two a core: `n` and `n + 8` share a core, and node 1 holds the odd numbers.
#[test]
fn seats_keep_the_owner_s_core_and_each_peer_s_core_to_themselves_on_the_owner_s_node() {
    let node = |cpu: u32| Some(cpu % 2);
    let core = |cpu: usize| Ok(vec![cpu % 8, cpu % 8 + 8]);
    let rest: Vec<usize> = (0..16).filter(|cpu| *cpu != 2).collect();
    let rest = CpuSet::from_cpus(&rest).unwrap();
    let seats = seated(2, rest, &node, &core).expect("seats");
    let recovery: Vec<usize> = seats.recovery.cpus().collect();
    assert_eq!(
        (seats.owner, seats.node, seats.peers),
        (Some(2), Some(0), vec![14, 12])
    );
    assert_eq!(recovery, [0, 8]);
    let few = CpuSet::from_cpus(&[0, 4, 8, 12]).unwrap();
    let seats = seated(2, few, &node, &core).expect("seats of one peer");
    assert_eq!(seats.peers, [12]);
    assert_eq!(seats.recovery.cpus().collect::<Vec<_>>(), [0, 8]);
    let alone = CpuSet::from_cpus(&[1, 3, 10]).unwrap();
    assert!(
        seated(2, alone, &node, &core).is_err(),
        "the far node and the owner's core seat no peer"
    );
}

pub(super) const BOOT: &str = "6f2a9a1c-0000-4000-8000-000000000001";

pub(super) fn words<'w>(
    pairs: &'w [(&'w str, String)],
) -> impl Fn(&str) -> Option<std::ffi::OsString> + 'w {
    |name| {
        let short = name.strip_prefix("KESTRIKE_CELL_")?;
        let (_, word) = pairs.iter().find(|(named, _)| *named == short)?;
        Some(word.into())
    }
}

fn product() -> [(&'static str, String); 2] {
    [
        ("OWNER", "product".to_owned()),
        ("SINCE_TRIM_BYTES", "0".to_owned()),
    ]
}

#[test]
fn a_run_that_names_its_turn_is_refused_a_processor_of_another_node_by_its_number() {
    let node = |cpu: u32| Some(u32::from(cpu >= 96));
    let turned = |pairs: &[(&'static str, String)]| {
        let pairs: Vec<_> = product().into_iter().chain(pairs.to_vec()).collect();
        let turned = asked(&words(&pairs)).expect("the words read");
        turned.expect("the product's owner is named")
    };
    let cpus = |cpus: &[usize]| CpuSet::from_cpus(cpus).unwrap();
    let named = turned(&[("TURN_CPU", "97".to_owned())]);
    let whole: Vec<usize> = (108..115).collect();
    assert_eq!(named.on_one_node(cpus(&whole), &node), Ok(()));
    let mut crossed = whole.clone();
    crossed.extend([8, 95]);
    let refused = "KESTRIKE_CELL_TURN_CPU: 97: each processor of the run on its node, 1: 2 lie off it, 8 the first";
    let read = named.on_one_node(cpus(&crossed), &node);
    assert_eq!(read, Err(refused.to_owned()));
    let unnamed = turned(&[]);
    assert_eq!(unnamed.on_one_node(cpus(&crossed), &node), Ok(()));
}

#[test]
fn a_named_processor_takes_the_turn_s_thread_and_leaves_its_permitted_set() {
    let permitted = CpuSet::current().expect("the thread's affinity reads");
    let turn = |word: &str| stand(&words(&[("TURN_CPU", word.to_owned())]));
    assert_eq!(stand(&words(&[])), Ok(()), "no word");
    for cpu in permitted.cpus().filter(|cpu| *cpu < 128).take(8) {
        let stood = (0..100).any(|_| {
            assert_eq!(turn(&cpu.to_string()), Ok(()));
            // SAFETY: `sched_getcpu` takes no argument and reads the calling thread's processor.
            usize::try_from(unsafe { libc::sched_getcpu() }).ok() == Some(cpu)
        });
        assert!(stood, "processor {cpu}");
        assert_eq!(CpuSet::current().ok(), Some(permitted), "processor {cpu}");
    }
    let digits = "a whole number of digits alone, at most 18446744073709551615";
    for (word, rule) in [
        ("128", "0 to 127"),
        ("-1", digits),
        ("two", digits),
        ("", digits),
    ] {
        let refused = format!("KESTRIKE_CELL_TURN_CPU: {word}: {rule}");
        assert_eq!(turn(word), Err(refused));
    }
    let last = permitted.cpus().last().expect("a permitted processor");
    let others = permitted.cpus().filter(|cpu| *cpu != last && last < 128);
    let others: Vec<usize> = others.collect();
    if let Some(narrow) = CpuSet::from_cpus(&others).filter(|_| !others.is_empty()) {
        narrow.apply_current().expect("the narrower set");
        let refused = format!("KESTRIKE_CELL_TURN_CPU: {last}: the thread may not run there");
        assert_eq!(turn(&last.to_string()), Err(refused));
        assert_eq!(CpuSet::current().ok(), Some(narrow));
    }
}

#[test]
fn the_record_of_each_life_names_its_boot_its_build_its_commit_and_both_switches() {
    let commit = "0123456789abcdef0123456789abcdef01234567";
    let pairs = [
        ("OWNER", "product".to_owned()),
        ("SINCE_TRIM_BYTES", "0".to_owned()),
        ("COMMIT", commit.to_owned()),
    ];
    let turned = asked(&words(&pairs)).expect("the words read");
    let turned = turned.expect("the product's owner is named");
    let unmade = Tenure {
        report: Err("no life was made".to_owned()),
        phases: Vec::new(),
        cut: None,
    };
    let record = said(&turned, (1, None, BOOT), unmade);
    assert_eq!(record.get("gets_left_out"), None);
    let build = record["build"].as_object().expect("the build is an object");
    let of = |name: &str| build.get(name).cloned().unwrap_or_default();
    assert_eq!(of("executable"), "test");
    assert_eq!(of("commit"), commit);
    assert_eq!(of("measure"), cfg!(feature = "measure"));
    let mut program = <sha2::Sha256 as sha2::Digest>::new();
    crate::exact_child::executable_blocks(|block| sha2::Digest::update(&mut program, block))
        .expect("the executable reads");
    let digest = sha2::Digest::finalize(program);
    let digest: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(of("program_sha256"), digest);
    assert_eq!((&record["exit"], build.len()), (&1.into(), 5), "{record}");
    assert_eq!(record["boot_id"], BOOT);
}

#[test]
fn each_wrong_word_of_the_shipped_owner_is_refused_by_its_name_ahead_of_any_file() {
    let scratch = Scratch::new();
    let absent = scratch.path().join("absent.json");
    let absent = absent.to_str().unwrap();
    let whole = given(
        &admitted(&scratch),
        &[
            ("OWNER", "product"),
            ("SINCE_TRIM_BYTES", "0"),
            ("CLASS", "characterization"),
            ("WORKLOAD", absent),
        ],
    );
    let read = refusal(&whole, &[]).expect("the absent workload");
    assert!(read.starts_with("KESTRIKE_CELL_WORKLOAD: "), "{read}");

    let answers = scratch.path().join("answers");
    std::fs::create_dir_all(answers.join("life-2")).unwrap();
    let (answers, beside) = (
        answers.to_str().unwrap(),
        "no word beside KESTRIKE_CELL_OWNER=product",
    );
    let digits = "a whole number of digits alone, at most 18446744073709551615";
    let vacant = "an existing directory with no entry life-1 or life-2";
    let words = [
        ("OWNER", "", "the one word is product"),
        ("OWNER", "Product", "the one word is product"),
        ("SINCE_TRIM_BYTES", "", digits),
        ("STORE_MS", "20ms", digits),
        ("SENDS", "+5", digits),
        ("SENDS", "0", "1 to 268435456"),
        ("SENDS", "268435457", "1 to 268435456"),
        ("LOADS", "hits:closed:10,", Ask::RULE),
        ("PLAYS", "restart:0", Road::RULE),
        ("YOUNG_KEYS", "0", "1 to 18446744073709551615"),
        ("KEYS_ABOVE", "-1", digits),
        ("ENGINE_BYTES", "1e9", digits),
        ("PEER", "Client", "ahead or client"),
        ("WATCH", "third", Watch::RULE),
        ("CAPACITY_BYTES", "0", "1 to 18446744073709551615"),
        ("ANSWERS", "answers", "an absolute path"),
        ("ANSWERS", absent, vacant),
        ("ANSWERS", answers, vacant),
        ("ZEROED", "all", digits),
        ("BESIDE_RELEASE", "{", "a JSON value"),
        ("COMPARE", "half", "whole or edges"),
        ("LISTING_MS", "1001", "0 to 1000"),
        ("TTL_S", "0", "1 to 4294967"),
        ("TTL_S", "4294968", "1 to 4294967"),
        ("TTL_S", "6h", digits),
    ];
    for (name, word, rule) in words {
        let refused = format!("KESTRIKE_CELL_{name}: {word}: {rule}");
        assert_eq!(refusal(&whole, &[(name, word)]), Some(refused));
    }
    for (name, word) in [
        ("SHAPE", absent),
        ("ENDS", "saturation"),
        ("FILLS_IN_FLIGHT", "plan"),
        ("GETS_IN_FLIGHT", "plan"),
        ("JOURNAL", "plan"),
        ("BODIES", "whole"),
    ] {
        let refused = format!("KESTRIKE_CELL_{name}: {beside}");
        assert_eq!(refusal(&whole, &[(name, word)]), Some(refused));
    }
    for counted in [("SENDS", "5"), ("LOADS", "hits:closed:10")] {
        let refused = refusal(&whole, &[("PLAYS", "tape:9"), counted]);
        let named = format!(
            "KESTRIKE_CELL_{}: no word beside KESTRIKE_CELL_PLAYS, whose word states the sends",
            counted.0
        );
        assert_eq!(refused, Some(named));
    }

    let mut unowned = whole.clone();
    unowned.remove("KESTRIKE_CELL_OWNER");
    let alone = "a word beside KESTRIKE_CELL_OWNER=product alone";
    let refused = format!("KESTRIKE_CELL_SINCE_TRIM_BYTES: {alone}");
    assert_eq!(refusal(&unowned, &[]), Some(refused));
    let mut untrimmed = whole.clone();
    untrimmed.remove("KESTRIKE_CELL_SINCE_TRIM_BYTES");
    let refused = "KESTRIKE_CELL_SINCE_TRIM_BYTES is not set: the bytes written to the drive since its last trim";
    assert_eq!(refusal(&untrimmed, &[]).as_deref(), Some(refused));
    assert!(!scratch.path().join("state").exists());
}

#[test]
fn a_word_that_the_product_s_plan_refuses_ends_the_check_ahead_of_the_state_directory() {
    let scratch = Scratch::new();
    let whole = given(
        &admitted(&scratch),
        &[
            ("OWNER", "product"),
            ("SINCE_TRIM_BYTES", "0"),
            ("CLASS", "characterization"),
        ],
    );
    let path = whole.get("KESTRIKE_CELL_WORKLOAD").unwrap();
    let made = std::fs::read_to_string(path).unwrap();
    let kinded = made.replace("\"kind\":\"made\"", "\"kind\":\"nvme\"");
    let sized = kinded.replace("1048576", "253888");
    std::fs::write(path, &sized).unwrap();
    assert_eq!(refusal(&whole, &[]), None);
    for (kind, refused) in [
        (
            "made",
            "KESTRIKE_CELL_OWNER: product: the cell starts it on the kinds ebs, nvme and hdd alone",
        ),
        (
            "ebs",
            "KESTRIKE_CELL_ADMITTED_SERIAL: unset: a run of kind ebs states it",
        ),
    ] {
        std::fs::write(path, sized.replace("nvme", kind)).unwrap();
        assert_eq!(refusal(&whole, &[]).as_deref(), Some(refused));
    }
    std::fs::write(path, &sized).unwrap();
    for word in ["begin", "window", "whole"] {
        assert_eq!(refusal(&whole, &[("PREPARES", word)]), None, "{word}");
    }
    let worded = refusal(&whole, &[("PREPARES", "soon")]);
    let rule = "KESTRIKE_CELL_PREPARES: soon: authority, begin, window or whole";
    assert_eq!(worded.as_deref(), Some(rule));
    std::fs::write(path, sized.replace("nvme", "hdd")).unwrap();
    assert_eq!(refusal(&whole, &[]), None, "premise: the words pass on hdd");
    let unheld = refusal(&whole, &[("PREPARES", "begin")]).expect("hdd takes no fragment ahead");
    let why = "the plan of hdd takes no fragment ahead of its READY";
    assert!(unheld.ends_with(why), "{unheld}");
    for word in ["window", "whole"] {
        let unheld = refusal(&whole, &[("PREPARES", word)]).expect("hdd takes no window ahead");
        let why = "the plan of hdd takes no window ahead of its READY";
        assert!(unheld.ends_with(why), "{word}: {unheld}");
    }
    std::fs::write(path, &sized).unwrap();
    let laid = refusal(&whole, &[("YOUNG_KEYS", "9")]);
    let rule = "KESTRIKE_CELL_YOUNG_KEYS: 9: at most the 8 keys that the workload lays";
    assert_eq!(laid.as_deref(), Some(rule));
    let names = "KESTRIKE_CELL_STORE_MS, KESTRIKE_CELL_ENGINE_BYTES, KESTRIKE_CELL_KEYS_ABOVE: ";
    for (name, word) in [
        ("STORE_MS", "3600000"),
        ("KEYS_ABOVE", "18446744073709551615"),
        ("KEYS_ABOVE", "1099511627776"),
    ] {
        let refused = refusal(&whole, &[(name, word)]).expect(name);
        assert!(refused.starts_with(names), "{name}: {refused}");
    }
    let two = [
        ("OWNERS", "2"),
        ("OWNERS_STATE", "/var/lib/owners"),
        ("OWNERS_SEATS", "4/5-10/11,12;13/14-19/20,21"),
        ("OWNERS_RECORD", "/var/tmp/owners.json"),
    ];
    assert_eq!(
        refusal(&whole, &two),
        None,
        "two owners of one drive, each with a range of the stated bytes"
    );
    let mut above = two.to_vec();
    above.push(("KEYS_ABOVE", "1099511627776"));
    let split = refusal(&whole, &above).expect("two owners and more keys than a range holds");
    let names = "KESTRIKE_CELL_STORE_MS, KESTRIKE_CELL_ENGINE_BYTES, KESTRIKE_CELL_KEYS_ABOVE, KESTRIKE_CELL_OWNERS: ";
    assert!(split.starts_with(names), "{split}");
    let small = refusal(&whole, &[("ENGINE_BYTES", "4096")]).expect("4096 bytes");
    let names = "KESTRIKE_CELL_ENGINE_BYTES, KESTRIKE_CELL_WORKLOAD: ";
    assert!(small.starts_with(names), "{small}");
    assert!(!scratch.path().join("state").exists());
}

/// At these rates the command's arena takes 47 pages and the owner's 60, each by its own plan.
#[test]
fn a_share_of_huge_pages_holds_the_owner_s_arena_beside_the_command_s() {
    let scratch = Scratch::new();
    let whole = given(
        &admitted(&scratch),
        &[
            ("OWNER", "product"),
            ("SINCE_TRIM_BYTES", "0"),
            ("CLASS", "characterization"),
            ("ADMITTED_SERIAL", "vol0123456789abcdef0"),
            ("CAPACITY_BYTES", "274877906944"),
            ("ATTACHED_HOSTS", "1"),
            ("VOLUME_IOPS", "64000"),
            ("VOLUME_BYTES_PER_SEC", "4194304000"),
        ],
    );
    let path = whole.get("KESTRIKE_CELL_WORKLOAD").unwrap();
    let made = std::fs::read_to_string(path).unwrap();
    let kinded = made.replace("\"kind\":\"made\"", "\"kind\":\"ebs\"");
    std::fs::write(path, kinded.replace("1048576", "253888")).unwrap();
    assert_eq!(refusal(&whole, &[]), None, "a run that states no share");
    let above = |share: u64| {
        format!(
            "hugepages: the command's arena and its owners' take 107 pages of 2 MiB, above the share of {share}"
        )
    };
    for share in [47, 60, 106] {
        let refused = refusal(&whole, &[("HUGEPAGES", &share.to_string())]);
        assert_eq!(refused, Some(above(share)));
    }
    let held = refusal(&whole, &[("HUGEPAGES", "107")]);
    assert!(held.is_none_or(|why| !why.contains("above the share")));
    assert!(!scratch.path().join("state").exists());
}

#[test]
fn a_run_of_two_lives_ends_in_a_record_a_life_and_what_ends_behind_them_cuts_the_last() {
    let scratch = Scratch::new();
    let inputs = inputs(scratch.path());
    let life = |life: u64, exit: i32| serde_json::json!({"life": life, "cut": null, "exit": exit});
    let mut ran = whole(&scratch);
    let mut ended = |exits: [i32; 2], released, provenance| {
        ran.lives = vec![life(1, exits[0]), life(2, exits[1])];
        let judge = || panic!("a judge started behind a shipped life");
        let attached = Attached::scripted();
        cell_ended(
            (&inputs, "nvme"),
            Ok(&ran),
            released,
            judge,
            provenance,
            attached,
        )
    };
    let printed = |end, locked| {
        let mut printed = Vec::new();
        let exit = finished(&inputs, end, locked, &mut printed);
        let lines = String::from_utf8(printed).unwrap();
        let record = |line: &str| line.strip_prefix("cell-shipped ").map(str::to_owned);
        let records: Option<Vec<String>> = lines
            .lines()
            .filter(|line| !line.is_empty())
            .map(record)
            .collect();
        (exit, records.expect("the one tag of the run"))
    };
    let read = |line: &String| serde_json::from_str::<serde_json::Value>(line).unwrap();

    let (exit, lines) = printed(ended([0, 0], released(), provenance()), true);
    let kept = super::state::read(scratch.path(), "cell-record").unwrap();
    assert_eq!(kept, Some(format!("{}\n", lines.join("\n"))));
    let members = ["life", "run", "commit", "kernel_read", "exit"];
    let stated: Vec<_> = (lines.iter().map(read))
        .map(|record| members.map(|name| record[name].clone()))
        .collect();
    let owed = |life: u64| {
        let (run, commit) = (inputs.run.as_str(), inputs.commit.as_str());
        [
            life.into(),
            run.into(),
            commit.into(),
            "ok".into(),
            0.into(),
        ]
    };
    assert_eq!((exit, stated), (0, vec![owed(1), owed(2)]));

    let behind = [
        ("release: held", Err("held".to_owned()), provenance()),
        (
            "teardown: the arena",
            released(),
            Provenance {
                teardown: Some("the arena".to_owned()),
                ..provenance()
            },
        ),
        (
            "limit",
            released(),
            Provenance {
                limit_reached: true,
                ..provenance()
            },
        ),
        (
            "the samples file was not published",
            released(),
            Provenance {
                samples_sha256: None,
                ..provenance()
            },
        ),
    ];
    for (why, released, provenance) in behind {
        let end = ended([0, 0], released, provenance);
        let [first, last] = [0, 1].map(|at: usize| &end.record[at]);
        assert_eq!(
            (end.exit, &first["exit"], &first["cut"]),
            (1, &0.into(), &().into())
        );
        assert_eq!((&last["exit"], &last["cut"]), (&1.into(), &why.into()));
    }
    assert_eq!(ended([1, 0], released(), provenance()).exit, 1);
    let (exit, lines) = printed(ended([0, 0], released(), provenance()), false);
    let last = read(&lines[1]);
    assert_eq!((exit, &last["exit"]), (1, &1.into()));
    assert_eq!(last["unsynced"], "WouldBlock");
}

#[test]
fn no_body_is_laid_ahead_over_a_rotating_disk() {
    let forms =
        [DeviceKind::Hdd, DeviceKind::Ebs, DeviceKind::Nvme].map(|kind| form_of(true, kind));
    assert_eq!(forms, [Form::Unlaid, Form::Laid, Form::Laid]);
    assert_eq!(form_of(false, DeviceKind::Hdd), Form::Client);
}

#[test]
fn a_turn_in_which_a_pass_waits_for_its_write_is_no_work() {
    let mut sign = Sign::default();
    let (mut waited, mut counted, mut stepped) = (0, 0, 0);
    waiting_for_its_write(500, |duties, waits| {
        let works = u64::from(sign.works(duties, [0; 4]));
        match waits {
            true => (waited, counted) = (waited + 1, counted + works),
            false => stepped += works,
        }
    });
    assert_eq!((waited, counted), (500, 0));
    assert!(
        stepped >= 4,
        "the walk, the encode's start, its end and the write each count: {stepped}"
    );
}

#[test]
fn a_turn_that_takes_a_verdict_or_runs_upkeep_is_work_with_no_datagram() {
    let mut sign = Sign::default();
    let (mut calls, mut verdicts) = (0, 0);
    let (mut others, mut upkeep, mut counted) = (0, 0, 0);
    taking_one_verdict_each(500, |owner, takes| {
        let works = u64::from(sign.moved(counts(owner, 0)));
        let ran = u64::from(owner.maintenance_calls() > calls);
        calls = owner.maintenance_calls();
        match takes {
            true => verdicts += works,
            false => (others, upkeep, counted) = (others + 1, upkeep + ran, counted + works),
        }
    });
    assert_eq!(verdicts, 500);
    assert_eq!((others, counted), (1_500, upkeep));
    assert!(
        (1..others).contains(&upkeep),
        "upkeep ran in {upkeep} turns"
    );
}

#[test]
fn the_turns_left_out_state_their_time_above_the_shortest_of_them() {
    let mut left = LeftOut::default();
    for ns in [700, 250, 300, 250] {
        left.take(ns);
    }
    assert_eq!(
        left.stated(),
        serde_json::json!({
            "turns": 4, "ns": 1_500, "longest_ns": 700, "shortest_ns": 250, "over_shortest_ns": 500,
        })
    );
}

/// Names of the functions by which the product's turn, its duties, its store lane, its volume or its checks take a
/// step. `with_suffix` hands out the log itself.
const STEPS: [&str; 23] = [
    "begin_fill",
    "begin_write_turn",
    "capture_key_pair",
    "certify",
    "certify_to",
    "check_hits_apart",
    "flush_writes",
    "lend_ahead",
    "maintain",
    "poll",
    "poll_storage",
    "poll_storage_folding",
    "poll_terminals",
    "publish_ahead",
    "publish_fill",
    "receive_fill",
    "ring",
    "service_disk",
    "service_fills",
    "step",
    "submit",
    "turn",
    "with_suffix",
];

/// Each reach of a file of the counted command into the product's owner, with its reason.
const REACHES: [(&str, &str, &str); 43] = [
    (
        "shipped.rs",
        "owner.volume_disk",
        "reads the driver under a shared borrow",
    ),
    (
        "shipped.rs",
        "owner.volume_format_id",
        "reads the format of the roots",
    ),
    (
        "shipped.rs",
        "counts(owner",
        "a reader over a shared borrow",
    ),
    (
        "shipped.rs",
        "owner.verdicts_taken",
        "reads a count: a verdict settles a fragment or a hit with no datagram and no drive command",
    ),
    (
        "shipped.rs",
        "owner.maintenance_calls",
        "reads a count: an upkeep call evicts or certifies with no datagram and no drive command",
    ),
    (
        "shipped.rs",
        "works(duties",
        "a reader over a shared borrow",
    ),
    ("shipped.rs", "Ok(owner", "a processor's number"),
    (
        "peer.rs",
        "turn.step",
        "the peer's own turn over its two clients",
    ),
    ("shipped.rs", "&owner", "a processor's number"),
    (
        "shipped.rs",
        ").turn",
        "the cell's device, which a simulated drive ticks",
    ),
    (
        "shipped.rs",
        "Owner(owner",
        "the custody that the incarnation hands back",
    ),
    (
        "shipped.rs",
        "failover::poll",
        "the path of the type Holder",
    ),
    (
        "shipped.rs",
        "seconds::turn",
        "the reading of the drive's seconds",
    ),
    ("shipped.rs", "shared(owner", "a processor's number"),
    ("counted.rs", "&owner", "the owner's report as a value"),
    ("counted.rs", "Some(owner", "a processor's number"),
    ("counted.rs", "node_of(owner", "a processor's number"),
    (
        "loads.rs",
        "owner.is_finished",
        "the handle of the life's thread",
    ),
    ("loads.rs", "owner.join", "the handle of the life's thread"),
    ("memory.rs", "Lane::new", "the rings' own lane"),
    ("memory.rs", "Lane::reaches", "the rings' own lane"),
    (
        "peer.rs",
        "Client::poll",
        "the turn of the product's client",
    ),
    (
        "shipped.rs",
        ").with_suffix",
        "reads the log's opening, head and durable end",
    ),
    (
        "shipped.rs",
        "Lane::start",
        "the start that the incarnation calls",
    ),
    (
        "shipped.rs",
        "contain(owner",
        "keeps an owner whose stop is unproven",
    ),
    (
        "shipped.rs",
        "duties.open",
        "reads the state of the journal's open",
    ),
    (
        "shipped.rs",
        "journal(owner",
        "a reader over a shared borrow",
    ),
    ("shipped.rs", "owner.authority_refusal", "reads a cause"),
    (
        "shipped.rs",
        "owner.authority_report_counts",
        "reads a count",
    ),
    ("shipped.rs", "owner.body_check_threads", "reads a count"),
    (
        "shipped.rs",
        "duties.pass_stepped",
        "compares where the pass stands with where it stood a turn before",
    ),
    ("shipped.rs", "duties.passes", "reads counts"),
    (
        "shipped.rs",
        "standing(owner",
        "a reader over a shared borrow",
    ),
    ("shipped.rs", "owner.hits_hashed", "reads a count"),
    ("shipped.rs", "owner.put_report", "reads counters"),
    ("shipped.rs", "owner.report", "reads counters"),
    (
        "shipped.rs",
        "owner.recovery_report",
        "reads the count of a warm load once a life",
    ),
    ("shipped.rs", "owner.serve_report", "reads counters"),
    (
        "shipped.rs",
        "owner.serving_window",
        "reads the window's start",
    ),
    (
        "shipped.rs",
        "owner.storage",
        "reads the journal's log, and the pool's count once a life",
    ),
    ("shipped.rs", "owner.volume_report", "reads counters"),
    (
        "shipped.rs",
        "owner.window_basis",
        "reads what renews the window",
    ),
    (
        "shipped.rs",
        "refusals(owner",
        "a reader over a shared borrow",
    ),
];

/// The reaches of `text`: each call on a binding named `owner` or `duties`, each use of either as an argument, each
/// function named on a type of the product's turn, and each name of [`STEPS`] that is called or named by a path.
fn reaches(text: &str) -> std::collections::BTreeSet<String> {
    let tokens = crate::oracle::guard_tests::tokens(text);
    let token = |at: Option<usize>| at.and_then(|at| tokens.get(at)).copied().unwrap_or("");
    let mut found = std::collections::BTreeSet::new();
    for (at, word) in tokens.iter().enumerate() {
        let (before, behind) = (token(at.checked_sub(1)), token(Some(at + 1)));
        let further = token(at.checked_sub(2));
        if ["owner", "duties"].contains(word) && before != "." {
            match (before, behind) {
                (_, ".") if token(Some(at + 3)) == "(" => {
                    found.insert(format!("{word}.{}", token(Some(at + 2))));
                }
                ("(", "," | ")") => {
                    found.insert(format!("{further}({word}"));
                }
                ("," | "&" | "mut" | "*" | "=", "," | ")" | ";") => {
                    found.insert(format!("{before}{word}"));
                }
                _ => {}
            }
        }
        if ["Owner", "Duties", "Lane", "Volume", "Storage"].contains(word) && behind == "::" {
            found.insert(format!("{word}::{}", token(Some(at + 2))));
        }
        let called = before == "." && behind == "(";
        if STEPS.contains(word) && (called || before == "::") {
            found.insert(format!("{further}{before}{word}"));
        }
    }
    found
}

/// The files that serve a counted run step no part of the owner's turn. A step called on the hook's `&mut Owner`, as
/// the first planted text has it, would do work that the shipped owner does at another place of its turn.
#[test]
fn no_file_of_a_counted_run_takes_a_step_of_the_product_s_turn() {
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let cell = source.join("storage/device/spdk/hardware_tests/cell");
    let read = |path: std::path::PathBuf| std::fs::read_to_string(path).expect("a source");
    let files = [
        "ahead.rs",
        "counted.rs",
        "loads.rs",
        "loads_tape.rs",
        "memory.rs",
        "peer.rs",
        "counted/sealed.rs",
        "shipped.rs",
    ];
    let found: Vec<(String, String)> = (files.iter())
        .flat_map(|file| {
            let reached = reaches(&read(cell.join(file)));
            reached.into_iter().map(|reach| ((*file).to_owned(), reach))
        })
        .collect();
    let listed = |(file, reach): &(String, String)| {
        (REACHES.iter()).any(|(at, name, _)| (*at, *name) == (file.as_str(), reach.as_str()))
    };
    let unlisted: Vec<_> = found.iter().filter(|found| !listed(found)).collect();
    assert!(
        unlisted.is_empty(),
        "a step of the turn, or a reach with no reason: {unlisted:?}"
    );
    let gone: Vec<_> = (REACHES.iter())
        .filter(|(file, reach, _)| {
            !found
                .iter()
                .any(|(at, name)| (at, name) == (&(*file).to_owned(), &(*reach).to_owned()))
        })
        .collect();
    assert!(gone.is_empty(), "a reason that no reach needs: {gone:?}");

    let product = [
        "net/owner.rs",
        "host/duties.rs",
        "host/duties_capture.rs",
        "host/lane.rs",
        "storage/attempt.rs",
        "storage/capture.rs",
        "storage/checkpoint.rs",
        "storage/owner.rs",
        "storage/volume/attach.rs",
        "storage/volume/hit_checks.rs",
        "storage/volume/readiness.rs",
        "storage/volume/tick.rs",
        "storage/volume/write.rs",
    ];
    let product: Vec<String> = product.iter().map(|path| read(source.join(path))).collect();
    let declared = |name: &str| {
        product
            .iter()
            .any(|text| text.contains(&format!("fn {name}")))
    };
    let unknown: Vec<_> = STEPS.iter().filter(|name| !declared(name)).collect();
    assert!(
        unknown.is_empty(),
        "a step that the product declares nowhere: {unknown:?}"
    );

    let command = read(cell.join("counted.rs"));
    let command = crate::oracle::guard_tests::tokens(&command);
    let calls = |name: &str| {
        command
            .windows(2)
            .filter(|pair| *pair == [name, "("])
            .count()
    };
    assert_eq!(
        (calls("drive"), calls("life")),
        (1, 0),
        "one constructor makes a counted life"
    );

    let planted = [
        (
            "|owner, duties, now| { owner.flush_writes(); }",
            "owner.flush_writes",
        ),
        (
            "fn hook(owner: &mut Owner) { Owner::poll(owner, 0) }",
            "Owner::poll",
        ),
        ("let step = Duties::turn;", "Duties::turn"),
        (
            "fn hook(owner: &mut Owner) { ahead(now, owner); }",
            ",owner",
        ),
        ("volume.poll_storage(now, out);", "volume.poll_storage"),
    ];
    for (text, reach) in planted {
        let found = reaches(text);
        assert!(found.contains(reach), "{text}: {found:?}");
        assert!(
            !listed(&("shipped.rs".to_owned(), reach.to_owned())),
            "{reach}"
        );
    }
    let quiet =
        "// owner.poll(now)\nconst NOTE: &str = \"owner.poll(now)\"; seats.owner.is_some();";
    assert_eq!(reaches(quiet), std::collections::BTreeSet::new());
}

/// The value rules count a restart and a refill from the instant the start begins, and the arena's registration is a step of the start. A registration needs a device's host, so the case reads the order of the steps in the source.
#[test]
fn the_start_s_instant_is_read_once_the_arena_stands_and_ahead_of_its_registration() {
    let source = crate::oracle::guard_tests::tokens(include_str!("shipped.rs")).concat();
    let (_, start) = source.split_once("fndriven(").expect("the counted life");
    let steps = [
        "=plan.arena(",
        "control.commanded();",
        "ArenaRegistration::register(",
        "life(Parts{",
    ];
    let places = steps.map(|step| {
        let places: Vec<_> = start.match_indices(step).map(|(at, _)| at).collect();
        assert_eq!(places.len(), 1, "{step}");
        places[0]
    });
    assert!(places.is_sorted(), "{places:?}");
}
}

/// Checks on the other node would read each body across the link between the two, so a set that spans both keeps them on
/// the owner's. No set is refused for its nodes: one with nothing on the owner's keeps the product's choice.
#[test]
fn the_checks_stand_on_the_owner_s_node_where_its_set_spans_two() {
    let node_of = |cpu: usize| Some(u32::from(cpu >= 96));
    let checks = |picked: &[usize], set: &[usize], node: Option<u32>| {
        near(picked, CpuSet::from_cpus(set).unwrap(), node, node_of)
    };
    let (far, both) = ([97, 98, 99], [4, 5, 6, 7, 97, 98, 99]);
    assert_eq!(checks(&far, &both, Some(0)), [5, 6, 7]);
    assert_eq!(checks(&far, &[5, 97, 98, 99], Some(0)), [5]);
    assert_eq!(checks(&far, &both, Some(1)), far);
    assert_eq!(checks(&[4, 5, 6], &both, Some(0)), [4, 5, 6]);
    assert_eq!(checks(&far, &[96, 97, 98, 99], Some(0)), far);
    assert_eq!(checks(&far, &both, None), far);
}
