use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use super::cap::Capped;
use super::owner::{CellRig, Cut};
use super::shipped::{
    Behind, Control, Device, LEFT_OUT, Life, Marks, OWNER_CODE, Parts, Plan, Seats, Sizes, life,
};
use super::sim::Sim;
use crate::bind::authority_tests::{Setup, owner_records, owner_setup};
use crate::bind::{DeviceKind, NvmeBinding, OwnerLock, identity_reach};
use crate::failover::admission::AdmissionError;
use crate::failover::attachments::InstanceId;
use crate::failover::records::Reach;
use crate::failover::restart::LocalSource;
use crate::host::fencer::Kept;
use crate::net::MAX_DATAGRAM;
use crate::net::link::{Faults, LinkEnd, Net, network};
use crate::storage::device::connect::{Compared, ConnectError, FreshAdmission, SingleConnected};
use crate::storage::device::sim::{Media, SimDisk};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::volume_fixture::facts_for;
use crate::storage::{
    AttachFacts, AttachShape, BootClock, BufferArena, QueueGrant, SpdkAttachError, SpdkConfig,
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

type Wired<'a> = (LinkEnd<'a>, Rc<RefCell<Net<'a>>>);

fn lived<'a>(
    ground: &mut Ground,
    incarnation: u64,
    serve: Duration,
    peer: &mut dyn FnMut(&Wired<'_>, u64),
) -> Life<()> {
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
    let (near, owner_end, net) = network(64, MAX_DATAGRAM, 21, [Faults::default(); 2]);
    let wired = (near, Rc::clone(&net));
    let control = Control::default();
    let carried = || net.borrow().carried();
    let mut clocks = || Ok(ScriptedClock::trusted());
    let (began, over) = (Instant::now(), std::sync::atomic::AtomicBool::new(false));
    let _ = &mut *peer;
    let _ = &wired;
    let lived = std::thread::scope(|threads| {
        threads.spawn(|| {
            let ended =
                || over.load(Ordering::Acquire) || began.elapsed() > Duration::from_secs(60);
            while !control.live.load(Ordering::Acquire) && !ended() {
                std::thread::sleep(Duration::from_millis(1));
            }
            let live = Instant::now();
            while live.elapsed() < serve && !ended() {
                std::thread::sleep(Duration::from_millis(1));
            }
            control.stop.store(true, Ordering::Release);
        });
        let lived = life(Parts {
            plan: &ground.plan,
            storage: &storage,
            arena: &arena,
            view: &view,
            fencing: &fencing,
            budget: &mut budget,
            device: &device,
            transport: owner_end,
            moved: &carried,
            store: ground.store.clone(),
            marks: ground.marks.clone(),
            local: owner_records(&ground.setup),
            clocks: &mut clocks,
            platform: TestPlatform::heap(4096),
            control: &control,
            incarnation,
        });
        over.store(true, Ordering::Release);
        lived
    });
    let lived = lived.expect("a life over the simulated drive");
    assert_eq!(device.borrow().connects, 1, "{:?}", lived.report);
    Life {
        report: lived.report,
        transport: lived.transport.map(drop),
    }
}

#[test]
fn a_simulated_drive_opens_fresh_under_the_product_s_plan_stops_clean_and_opens_warm() {
    let kind = DeviceKind::Nvme;
    let _supplied = crate::storage::device::assume_supplies(kind);
    let mut ground = ground(kind, 0);
    let first = lived(&mut ground, 1, Duration::from_millis(300), &mut |_, _| {});
    let report = &first.report;
    assert_eq!(
        (report.owner_code, report.card, report.network),
        (OWNER_CODE, LEFT_OUT, LEFT_OUT)
    );
    assert_eq!(
        (report.start, report.closed_cleanly, &report.stopped),
        ("fresh", true, &Ok(())),
        "{report:?}"
    );
    assert!(report.work.turns > 0 && report.selected, "{report:?}");
    eprintln!("{}", serde_json::to_string(report).unwrap());
    let second = lived(&mut ground, 2, Duration::from_millis(300), &mut |_, _| {});
    let report = &second.report;
    assert_eq!(
        (report.start, report.closed_cleanly, &report.stopped),
        ("warm", true, &Ok(())),
        "{report:?}"
    );
}
