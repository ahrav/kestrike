use std::cell::RefCell;
use std::rc::Rc;

use super::cap::Capped;
use super::counted::{beside, logged, seated};
use super::loads::{Ask, Load, Pace, Tenure};
use super::ops::{BLOCK, BLOCKS, Class, Compare, Op, Pool, Request};
use super::owner::{CellRig, Cut};
use super::shipped::{
    Behind, Card, Control, Device, Marks, Parts, Plan, Report, Seats, Sizes, life,
};
use super::sim::Sim;
use super::timed::Row;
use crate::bind::authority_tests::{Setup, owner_records, owner_setup};
use crate::bind::{DeviceKind, NvmeBinding, OwnerLock, identity_reach};
use crate::failover::admission::AdmissionError;
use crate::failover::attachments::InstanceId;
use crate::failover::records::Reach;
use crate::failover::restart::LocalSource;
use crate::host::fencer::Kept;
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
    engine_bytes: crate::host::config::ENGINE_BYTES,
};

fn entry(kind: DeviceKind) -> NvmeBinding {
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

fn facts(capacity: u64) -> Option<AttachFacts> {
    let (kind, shape) = crate::host::plan::planned_shape("nvme");
    let mut facts = facts_for(capacity, shape.buffer_bytes);
    facts.kind = kind;
    facts.identify.grant(QueueGrant {
        entries: 1024,
        commands: 1023,
        pairs: AttachShape::queue_pairs(kind),
    });
    Some(facts)
}

fn bound(mapped: &NvmeBinding) -> Setup {
    let setup = owner_setup();
    let mappings = crate::bind::Mappings {
        nvme: Some(mapped.clone()),
        ..crate::bind::mappings_tests::sample(None)
    };
    mappings.write(&setup.state.join("mappings")).unwrap();
    setup
}

struct Simulated<'a> {
    sim: Sim<'a>,
    lock: &'a OwnerLock,
    mapped: NvmeBinding,
    config: SpdkConfig,
    platform: &'a TestPlatform,
    connects: u32,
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

    fn turn(&mut self, ticks_ns: u64) {
        self.sim.service();
        self.platform.ticks(&[Some(ticks_ns)]);
    }

    fn stop(&mut self, disk: Capped<SimDisk>) -> Result<(), Cut> {
        self.sim.stop_driver(disk)
    }
}

struct Ground {
    setup: Setup,
    mapped: NvmeBinding,
    plan: Plan,
    store: Behind,
    marks: Marks,
    media: Option<Media>,
}

fn ground(kind: DeviceKind, store_ms: u64) -> Ground {
    let mapped = entry(kind);
    let setup = bound(&mapped);
    let instance = owner_records(&setup).binding.instance.clone();
    let instance = InstanceId::new(&instance).expect("the fixture's instance");
    let plan = Plan::of(
        &SIZES,
        &mapped,
        (&setup.state, instance),
        Seats {
            recovery: crate::host::plan::recovery_cpus()
                .expect("recovery processors")
                .0,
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
    }
}

fn lived(
    ground: &mut Ground,
    incarnation: u64,
    load: &mut Load,
    asks: &[Ask<'_>],
) -> Tenure<Report> {
    let storage = ground
        .plan
        .storage(TestPlatform::heap(4096))
        .expect("storage");
    let mut budget = ground.plan.budget();
    let arena = (ground.plan.arena(TestPlatform::heap(4096), &mut budget)).expect("arena");
    let view = ground.plan.view(&arena).expect("the receive view");
    let fencing = BootClock::default();
    let mut sim = Sim::new(&arena, SIZES.volume_bytes);
    sim.facts = Some(facts);
    sim.depth = ground.plan.product().depth();
    if let Some(media) = &ground.media {
        sim.media = Rc::clone(media);
    }
    ground.media = Some(Rc::clone(&sim.media));
    let device = RefCell::new(Simulated {
        sim,
        lock: &ground.setup.lock,
        mapped: ground.mapped.clone(),
        config: ground.plan.product().spdk(),
        platform: &storage.platform,
        connects: 0,
    });
    let (card, far, wires) = Card::laid(&ground.plan);
    let control = Control::default();
    let moved = || card.moved();
    let mut clocks = || Ok(ScriptedClock::trusted());
    let tenure = beside(
        &control,
        (far, wires),
        (load, asks),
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
    );
    let tenure = tenure.expect("the load's thread returns");
    assert_eq!(device.borrow().connects, 1, "{:?}", tenure.report);
    tenure
}

const KEYS: u64 = 8;
const CLASSES: [Class; 2] = [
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
        (0..KEYS).map(row).collect::<Vec<_>>()
    };
    let pool = Pool::drawn(7, 200_064, BLOCKS * BLOCK * 64).expect("a pool");
    let (laid, asked) = (rows(Op::Fill), rows(Op::Get));
    Load::new(&laid, &asked, CLASSES.to_vec(), pool, Compare::Whole).expect("a load")
}

/// The load compares each body with the bytes it drew, so the warm life's hits show that the first life's stop left
/// every object readable.
#[test]
fn a_life_on_a_simulated_drive_stores_fills_serves_them_stops_clean_and_serves_them_warm() {
    let kind = DeviceKind::Nvme;
    let _supplied = crate::storage::device::assume_supplies(kind);
    let (mut ground, mut load) = (ground(kind, 0), load());
    let hits = Ask::Hits {
        pace: Pace::Closed,
        sends: KEYS,
    };
    let lives = [("fresh", &[Ask::Standing, hits][..]), ("warm", &[hits][..])];
    for (incarnation, (start, asks)) in (1..).zip(lives) {
        let mut tenure = lived(&mut ground, incarnation, &mut load, asks);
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
        let report = tenure.report.expect("the owner's report");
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
            (start, true, true),
            "{report:?}"
        );
        let phased = [
            &report.thread,
            &report.owner_refused,
            &report.drive_seconds,
            &report.journal,
        ];
        assert_eq!(phased.map(Vec::len), [asks.len(); 4], "{report:?}");
    }
}

/// Two nodes of eight processors, two a core: `n` and `n + 8` share a core, and node 1 holds the odd numbers.
#[test]
fn seats_keep_the_owner_s_core_and_the_peer_s_core_to_themselves_on_the_owner_s_node() {
    let node = |cpu: u32| Some(cpu % 2);
    let core = |cpu: usize| Ok(vec![cpu % 8, cpu % 8 + 8]);
    let rest: Vec<usize> = (0..16).filter(|cpu| *cpu != 2).collect();
    let rest = CpuSet::from_cpus(&rest).unwrap();
    let seats = seated(2, rest, &node, &core).expect("seats");
    let recovery: Vec<usize> = seats.recovery.cpus().collect();
    assert_eq!(
        (seats.owner, seats.node, seats.peers),
        (Some(2), Some(0), vec![14])
    );
    assert_eq!(recovery, [0, 4, 8, 12]);
    let alone = CpuSet::from_cpus(&[1, 3, 10]).unwrap();
    assert!(
        seated(2, alone, &node, &core).is_err(),
        "the far node and the owner's core seat no peer"
    );
}
