//! The bring-up and its one release path over scripted stages. The script
//! builds each native value through the constructors the crate's tests
//! already have: a detached environment, a registration over the scripted
//! DMA port, a detached port over a scripted PCI function, and mock packet
//! pools over the start's own heap arena. So the gates of the pieces run for
//! real under it: the registration's device count, the environment's
//! registration count, the port's stop and close, and the arena's release.

use std::cell::{Cell, RefCell};
use std::net::Ipv4Addr;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use super::bringup::{
    CallerStage, Cause, Dataplane, DataplaneConfig, Ended, Held, ReleaseStage, Returned, Stage,
    Stages, StartError, run,
};
use super::burst::{Burst, BurstError, BurstRefusal, Link, Port, Unproven};
use super::dataplane::{DataplaneError, StartupReport, stations, stop_port};
use super::dataplane_tests::mappings;
use super::dma::{DmaPolicy, DmaReport};
use super::ena::{EnaPort, PortError};
use super::env::{EnvConfig, EnvError, Environment, Unfinished};
use super::mempool::{MempoolError, OpsState, PacketMempool, Role};
use super::mock::{self, MockPool};
use super::pci::Function;
use super::pci_tests::Dir;
use super::recovery::RecoveryWatch;
use super::registration::{
    ArenaRegistration, DeviceLease, DeviceStopped, RegistrationError, RegistrationStep, Retained,
    Unregistered,
};
use super::registration_tests::{Call, Fake, Recorder, register};
use super::watchdog::{Supervisor, Watchdog};
use super::watchdog_tests::{self, scripted};
use super::wire::{Station, Wire, WireError};
use crate::bind::Mappings;
use crate::net::{PacketPool, PacketPoolError};
use crate::storage::test_platform::TestPlatform;
use crate::storage::{
    ArenaFailure, BufferArena, BufferConfig, BufferConfigError, EngineBudget, HugepageSize,
    InitError, NodeMask, OsCode, PoolKind, PoolSpec, ReleaseBlocked, Released,
    ValidatedBufferConfig,
};

/// The acquisition order.
const UP: [Stage; 16] = [
    Stage::Arena,
    Stage::Environment,
    Stage::Registration,
    Stage::CallerAttach,
    Stage::PortAttach,
    Stage::Map,
    Stage::Verify,
    Stage::CallerCheck,
    Stage::View,
    Stage::HeaderPool,
    Stage::PayloadPool,
    Stage::ReceivePool,
    Stage::PortStart,
    Stage::Stations,
    Stage::Wire,
    Stage::Burst,
];

/// The release order, each stage beside the acquisition it ends: a release
/// runs, in this order, the stages whose acquisition completed.
const DOWN: [(ReleaseStage, Stage); 12] = [
    (ReleaseStage::PortBack, Stage::Burst),
    (ReleaseStage::CallerStop, Stage::CallerAttach),
    (ReleaseStage::PortStop, Stage::PortAttach),
    (ReleaseStage::ReceivePool, Stage::ReceivePool),
    (ReleaseStage::HeaderPool, Stage::HeaderPool),
    (ReleaseStage::PayloadPool, Stage::PayloadPool),
    (ReleaseStage::Undo, Stage::Registration),
    (ReleaseStage::PortClose, Stage::PortAttach),
    (ReleaseStage::CallerDetach, Stage::CallerAttach),
    (ReleaseStage::EnvironmentFinish, Stage::Environment),
    (ReleaseStage::ViewDrop, Stage::View),
    (ReleaseStage::ArenaRelease, Stage::Arena),
];

/// One call a start made on its stages or on the caller's stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Up(Stage),
    Down(ReleaseStage),
}

/// The one fault a script plants in a start's release, or ahead of its first stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plant {
    /// The release stage refuses: the caller's stage and the port's close by
    /// their word, the port's stop by its driver, a pool by handing itself
    /// back, and the undo by the DMA port's SPDK unregistration.
    Refuse(ReleaseStage),
    /// The teardown watchdog's deadline passes ahead of the release stage.
    Expire(ReleaseStage),
    /// The teardown watchdog cannot start.
    NoWatchdog,
    /// The calling thread's core is unreadable.
    Coreless,
    /// The header pool's release returns its proof and leaves its kind served.
    KeptPool,
    /// The receive pool's release takes effect behind the arena's release.
    LatePool,
}

/// What a start's stages and its caller's stage share: the faults and the calls in order.
#[derive(Default)]
struct Script {
    /// The acquisition stage that refuses.
    fail: Cell<Option<Stage>>,
    plant: Cell<Option<Plant>>,
    log: RefCell<Vec<Step>>,
}

impl Script {
    /// Records the acquisition `stage` and tells whether the script fails it.
    fn up(&self, stage: Stage) -> bool {
        self.log.borrow_mut().push(Step::Up(stage));
        self.fail.get() == Some(stage)
    }

    /// Records the release `stage` and tells whether the script refuses it.
    fn down(&self, stage: ReleaseStage) -> bool {
        self.log.borrow_mut().push(Step::Down(stage));
        self.plant.get() == Some(Plant::Refuse(stage))
    }

    fn plants(&self, plant: Plant) -> bool {
        self.plant.get() == Some(plant)
    }
}

/// The scripted stages of one process.
struct Scripted {
    script: Rc<Script>,
    /// Set by the first environment stage, as the process's latch is.
    latched: bool,
    fake: Fake,
    pci: Dir,
    /// The receive pool's mock, made at the view stage, the last ahead of it that gets the arena.
    receive: Option<MockPool>,
    /// The receive pool's state while [`Plant::LatePool`] holds its release back.
    late: Option<&'static OpsState>,
    /// The scripted clock of the teardown watchdog under [`Plant::Expire`].
    deadline: Option<watchdog_tests::Scripted>,
}

fn refused(step: RegistrationStep) -> RegistrationError {
    RegistrationError {
        step,
        code: None,
        page: None,
        retained: false,
    }
}

/// A pool over `mock` that serves `port`'s device, its kind claimed as a native pool's constructor claims it.
fn pool(mock: &MockPool, port: &EnaPort<'_>) -> PacketMempool<'static> {
    let state = mock.state;
    if state.role() != Role::Payload {
        assert!(
            state.pool().claim_served(),
            "every buffer of the kind is free"
        );
    }
    let lease = port
        .device_lease()
        .expect("an attached port holds its lease");
    PacketMempool::mocked(mock.mp, state, lease.device())
}

impl Stages<TestPlatform> for Scripted {
    fn latched(&self) -> bool {
        self.latched
    }

    fn core(&mut self) -> Option<u32> {
        (!self.script.plants(Plant::Coreless)).then_some(0)
    }

    fn arena(
        &mut self,
        config: &ValidatedBufferConfig,
        platform: TestPlatform,
        budget: &mut EngineBudget,
    ) -> Result<BufferArena<TestPlatform>, ArenaFailure> {
        if self.script.up(Stage::Arena) {
            return Err(ArenaFailure {
                error: InitError::PageSizeUnavailable(OsCode(libc::ENOMEM)),
                retained: None,
            });
        }
        let arena = BufferArena::initialize(config, platform, budget)?;
        arena.backing().base().as_ptr().expose_provenance();
        Ok(arena)
    }

    fn environment(&mut self, _: &EnvConfig<'_>) -> Result<Environment, EnvError> {
        // The process latches at its first initialization past the configuration checks, whatever its outcome.
        self.latched = true;
        if self.script.up(Stage::Environment) {
            return Err(EnvError::Init(-libc::ENOMEM));
        }
        Ok(Environment::detached())
    }

    fn register<'a>(
        &mut self,
        env: &'a Environment,
        arena: &'a BufferArena<TestPlatform>,
        policy: DmaPolicy,
    ) -> Result<ArenaRegistration<'a>, RegistrationError> {
        if self.script.up(Stage::Registration) {
            return Err(refused(RegistrationStep::Mode));
        }
        register(env, arena, &self.fake, policy)
    }

    fn attach_port<'e>(
        &mut self,
        _: &'e Environment,
        registration: &mut ArenaRegistration<'_>,
        _: &Mappings,
        _: u32,
        supervisor: Arc<dyn Supervisor>,
    ) -> Result<EnaPort<'e>, DataplaneError> {
        if self.script.up(Stage::PortAttach) {
            return Err(DataplaneError::NoEni);
        }
        let unproven = self.script.plants(Plant::Refuse(ReleaseStage::PortStop));
        let function = Function::open(&self.pci.0).unwrap();
        let port = EnaPort::detached(function, None, registration.id(), false, supervisor);
        Ok(port
            .leased(registration.device_attached())
            .driver_stop(move |_| if unproven { -libc::EIO } else { 0 }))
    }

    fn map(&mut self, registration: &mut ArenaRegistration<'_>) -> Result<(), RegistrationError> {
        if self.script.up(Stage::Map) {
            return Err(refused(RegistrationStep::Map));
        }
        registration.map()
    }

    fn verify(
        &mut self,
        registration: &mut ArenaRegistration<'_>,
    ) -> Result<DmaReport, RegistrationError> {
        if self.script.up(Stage::Verify) {
            return Err(refused(RegistrationStep::Verify));
        }
        registration.verify()
    }

    fn view<'a>(
        &mut self,
        arena: &'a BufferArena<TestPlatform>,
        reserve: u32,
    ) -> Result<PacketPool<'a>, PacketPoolError> {
        if self.script.up(Stage::View) {
            return Err(PacketPoolError::Reserve);
        }
        // SAFETY: the mock's ops run only through the pool the receive stage returns and the burst over it, which borrow the arena and so end ahead of its release.
        let mock =
            unsafe { mock::unarmed_pool_over(arena, PoolKind::PacketReceive, Role::Receive) };
        mock.arm();
        self.receive = Some(mock);
        PacketPool::new(arena, PoolKind::PacketReceive, reserve)
    }

    fn header_pool<'a>(
        &mut self,
        arena: &'a BufferArena<TestPlatform>,
        _: &ArenaRegistration<'a>,
        port: &EnaPort<'_>,
        _: &mut EngineBudget,
    ) -> Result<PacketMempool<'a>, MempoolError> {
        if self.script.up(Stage::HeaderPool) {
            return Err(MempoolError::Native(libc::ENOMEM));
        }
        // SAFETY: as for the receive pool's mock; the returned pool borrows the arena.
        let mock = unsafe { mock::unarmed_pool_over(arena, PoolKind::PacketHeader, Role::Header) };
        mock.arm();
        Ok(pool(&mock, port))
    }

    fn payload_pool<'a>(
        &mut self,
        arena: &'a BufferArena<TestPlatform>,
        _: &ArenaRegistration<'a>,
        port: &EnaPort<'_>,
        descriptors: u32,
        _: &mut EngineBudget,
    ) -> Result<PacketMempool<'a>, MempoolError> {
        if self.script.up(Stage::PayloadPool) {
            return Err(MempoolError::Count);
        }
        // SAFETY: as for the receive pool's mock; the returned pool borrows the arena.
        let mock = unsafe { mock::payload_pool_over(arena, descriptors) };
        Ok(pool(&mock, port))
    }

    fn receive_pool<'a>(
        &mut self,
        _: &'a PacketPool<'a>,
        _: &ArenaRegistration<'a>,
        port: &EnaPort<'_>,
        _: &mut EngineBudget,
    ) -> Result<PacketMempool<'a>, MempoolError> {
        if self.script.up(Stage::ReceivePool) {
            return Err(MempoolError::Kind);
        }
        let mock = self.receive.take().expect("the view stage made the mock");
        self.late = self.script.plants(Plant::LatePool).then_some(mock.state);
        Ok(pool(&mock, port))
    }

    fn start_port(
        &mut self,
        port: &mut EnaPort<'_>,
        _: &PacketMempool<'_>,
        registration: &ArenaRegistration<'_>,
        mappings: &Mappings,
    ) -> Result<StartupReport, DataplaneError> {
        if self.script.up(Stage::PortStart) {
            return Err(DataplaneError::Port(PortError::NotReady));
        }
        let eni = &mappings.eni.as_ref().unwrap().eni;
        Ok(StartupReport {
            dma: registration.report(),
            port: port.report(),
            wc: mappings.wc.clone(),
            instance: mappings.instance.clone(),
            eni: eni.id.clone(),
            bdf: eni.bdf.clone(),
            allowances: None,
            configuration: None,
        })
    }

    fn stations(
        &mut self,
        mappings: &Mappings,
        port: u16,
        peers: &[(Ipv4Addr, u16)],
    ) -> Result<(Station, Vec<Station>), DataplaneError> {
        if self.script.up(Stage::Stations) {
            return Err(DataplaneError::Peer(Ipv4Addr::UNSPECIFIED));
        }
        stations(mappings, port, peers)
    }

    fn wire<'w>(
        &mut self,
        local: Station,
        peers: &'w [Station],
        budget: &mut EngineBudget,
    ) -> Result<Wire<'w>, WireError> {
        if self.script.up(Stage::Wire) {
            return Err(WireError::Ports);
        }
        Wire::new(local, peers, budget)
    }

    fn burst<'b, 'e>(
        &mut self,
        port: EnaPort<'e>,
        wire: Wire<'b>,
        pools: [&'b PacketMempool<'_>; 3],
        registration: &'b ArenaRegistration<'_>,
        watch: RecoveryWatch,
        batch: usize,
        budget: &mut EngineBudget,
    ) -> Result<Burst<'b, EnaPort<'e>>, BurstRefusal<'b, EnaPort<'e>>> {
        if self.script.up(Stage::Burst) {
            let error = BurstError::Batch;
            return Err(BurstRefusal { error, port, wire });
        }
        Burst::over(port, wire, pools, registration, watch, batch, budget)
    }

    fn port_back<'e>(&mut self, burst: Burst<'_, EnaPort<'e>>) -> EnaPort<'e> {
        self.script.down(ReleaseStage::PortBack);
        burst.into_port()
    }

    fn stop_port(&mut self, port: &mut EnaPort<'_>) -> Result<DeviceStopped, Unproven> {
        // A planted refusal stands in the port's driver, so the port's own stop meets it.
        self.script.down(ReleaseStage::PortStop);
        stop_port(port)
    }

    fn release_pool<'a>(
        &mut self,
        pool: PacketMempool<'a>,
        stopped: DeviceStopped,
    ) -> Result<DeviceStopped, (PacketMempool<'a>, DeviceStopped)> {
        let state = pool.ops();
        let stage = match state.role() {
            Role::Receive => ReleaseStage::ReceivePool,
            Role::Header => ReleaseStage::HeaderPool,
            Role::Payload => ReleaseStage::PayloadPool,
        };
        if stage == ReleaseStage::ReceivePool && self.late.is_some() {
            // The release is recorded and takes effect behind the arena's.
            return Ok(stopped);
        }
        if self.script.down(stage) || stopped.device() != pool.device() || state.outstanding() != 0
        {
            return Err((pool, stopped));
        }
        let kept = stage == ReleaseStage::HeaderPool && self.script.plants(Plant::KeptPool);
        if state.role() != Role::Payload && !kept {
            state.pool().end_served();
        }
        Ok(stopped)
    }

    fn watchdog(
        &mut self,
        deadline: Duration,
        supervisor: Arc<dyn Supervisor>,
    ) -> std::io::Result<Watchdog> {
        match self.script.plant.get() {
            Some(Plant::NoWatchdog) => Err(std::io::ErrorKind::WouldBlock.into()),
            Some(Plant::Expire(stage)) => {
                let (watchdog, clock) = scripted(supervisor);
                if stage == ReleaseStage::Undo {
                    assert!(clock.pass(), "the deadline passed ahead of the undo");
                }
                self.deadline = Some(clock);
                Ok(watchdog)
            }
            _ => Watchdog::arm(deadline, supervisor),
        }
    }

    fn unregister<'a>(
        &mut self,
        registration: ArenaRegistration<'a>,
        watchdog: &Watchdog,
    ) -> Result<Unregistered<'a>, Retained<'a>> {
        if self.script.down(ReleaseStage::Undo) {
            self.fake.fail(Call::SpdkUnregister, libc::EIO);
        }
        registration.unregister(watchdog)
    }

    fn close_port<'e>(
        &mut self,
        port: EnaPort<'e>,
        undone: &Unregistered<'_>,
    ) -> Result<(), Box<(EnaPort<'e>, PortError)>> {
        if self.script.down(ReleaseStage::PortClose) {
            return Err(Box::new((port, PortError::State)));
        }
        port.close(undone)
    }

    fn finish(&mut self, env: Environment, watchdog: &Watchdog) -> Result<(), Unfinished> {
        self.script.down(ReleaseStage::EnvironmentFinish);
        if self
            .script
            .plants(Plant::Expire(ReleaseStage::EnvironmentFinish))
        {
            let clock = self.deadline.as_ref().expect("the undo armed the watchdog");
            assert!(clock.pass(), "the deadline passed ahead of the finish");
        }
        env.finish_with(watchdog, |_| {})
    }

    fn drop_view(&mut self, view: PacketPool<'_>) {
        self.script.down(ReleaseStage::ViewDrop);
        drop(view);
    }

    fn release_arena(
        &mut self,
        arena: BufferArena<TestPlatform>,
    ) -> Result<Released, ReleaseBlocked<TestPlatform>> {
        self.script.down(ReleaseStage::ArenaRelease);
        let released = arena.release();
        if let Some(state) = self.late.take() {
            self.script.down(ReleaseStage::ReceivePool);
            state.pool().end_served();
        }
        released
    }
}

/// The caller's stage's refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Refused;

/// The scripted caller's stage: it leases a device at its attach and gives that lease's proof at its stop.
struct Caller {
    script: Rc<Script>,
    lease: Option<DeviceLease>,
}

impl CallerStage<TestPlatform> for Caller {
    type Error = Refused;

    fn attach(&mut self, registration: &mut ArenaRegistration<'_>) -> Result<(), Refused> {
        if self.script.up(Stage::CallerAttach) {
            return Err(Refused);
        }
        self.lease = Some(registration.device_attached());
        Ok(())
    }

    fn check(
        &mut self,
        registration: &ArenaRegistration<'_>,
        _: &BufferArena<TestPlatform>,
    ) -> Result<(), Refused> {
        if self.script.up(Stage::CallerCheck) {
            return Err(Refused);
        }
        assert!(registration.is_ready(), "the check stands behind verify");
        Ok(())
    }

    fn stop(&mut self) -> Result<Option<DeviceStopped>, Refused> {
        if self.script.down(ReleaseStage::CallerStop) {
            return Err(Refused);
        }
        Ok(self.lease.take().map(DeviceLease::stopped))
    }

    fn detach(&mut self, _: &Unregistered<'_>) -> Result<(), Refused> {
        if self.script.down(ReleaseStage::CallerDetach) {
            return Err(Refused);
        }
        Ok(())
    }
}

/// Source buffers, packet receive buffers and header buffers, eight of each.
const POOLS: [PoolSpec; 3] = [
    PoolSpec {
        kind: PoolKind::ReadResponse,
        count: 8,
        buffer_len: 16384,
    },
    PoolSpec {
        kind: PoolKind::PacketReceive,
        count: 8,
        buffer_len: 16384,
    },
    PoolSpec {
        kind: PoolKind::PacketHeader,
        count: 8,
        buffer_len: 4096,
    },
];

/// The peer the fixture's inventory records a next hop for.
const PEERS: [(Ipv4Addr, u16); 1] = [(Ipv4Addr::new(10, 0, 2, 7), 9000)];

fn config() -> DataplaneConfig<'static> {
    DataplaneConfig {
        arena: BufferConfig {
            hugepage: HugepageSize::TwoMiB,
            nodes: NodeMask::from_nodes(&[0]).unwrap(),
            pools: &POOLS,
        },
        receive: 8,
        reserve: 2,
        descriptors: 8,
        batch: 4,
        port: 7000,
        hugepage_dir: Path::new("/dev/hugepages"),
        dma: DmaPolicy {
            allow_no_iommu: false,
        },
        recovery: Duration::from_secs(60),
        teardown: Duration::from_secs(60),
        peers: &PEERS,
    }
}

/// One process's scripted stages, its caller's stage and its supervisor.
struct Process {
    script: Rc<Script>,
    stages: Scripted,
    caller: Caller,
    supervisor: Arc<Recorder>,
}

impl Process {
    fn new() -> Self {
        let script = Rc::new(Script::default());
        Self {
            stages: Scripted {
                script: Rc::clone(&script),
                latched: false,
                fake: Fake::iommu(),
                pci: Dir::new(0x0406, None),
                receive: None,
                late: None,
                deadline: None,
            },
            caller: Caller {
                script: Rc::clone(&script),
                lease: None,
            },
            supervisor: Arc::new(Recorder::new()),
            script,
        }
    }

    /// One start whose `fail` stage refuses, under `plant`, with `body`: how it ended and the calls it made, in order.
    fn start<R>(
        &mut self,
        fail: Option<Stage>,
        plant: Option<Plant>,
        config: &DataplaneConfig<'_>,
        body: impl for<'b, 'e> FnOnce(
            Dataplane<'b, 'e, TestPlatform>,
            &mut Caller,
        ) -> (Returned<'b, 'e>, R),
    ) -> (Ended<R, Refused>, Vec<Step>) {
        self.script.fail.set(fail);
        self.script.plant.set(plant);
        self.script.log.borrow_mut().clear();
        let ended = run(
            &mut self.stages,
            config,
            &mappings(false),
            self.supervisor.clone(),
            TestPlatform::heap(4096),
            &mut EngineBudget::unlimited(),
            &mut self.caller,
            body,
        );
        (ended, self.script.log.take())
    }

    /// [`start`](Self::start) with a body that checks what it was lent and hands the transport back.
    fn served(
        &mut self,
        fail: Option<Stage>,
        plant: Option<Plant>,
    ) -> (Ended<(), Refused>, Vec<Step>) {
        self.start(fail, plant, &config(), |dataplane, _| {
            assert_eq!(dataplane.transport.link(), Link::Up);
            assert!(dataplane.registration.is_ready());
            assert_eq!(dataplane.view.report().free, POOLS[1].count);
            assert!(dataplane.pools.iter().all(|pool| pool.armed()));
            assert!(dataplane.arena.acquire(PoolKind::ReadResponse).is_ok());
            assert_eq!(dataplane.startup.eni, "eni-0123");
            (Returned::Transport(dataplane.transport), ())
        })
    }
}

fn ups(log: &[Step]) -> Vec<Stage> {
    let up = |step: &Step| match step {
        Step::Up(stage) => Some(*stage),
        Step::Down(_) => None,
    };
    log.iter().filter_map(up).collect()
}

fn downs(log: &[Step]) -> Vec<ReleaseStage> {
    let down = |step: &Step| match step {
        Step::Down(stage) => Some(*stage),
        Step::Up(_) => None,
    };
    log.iter().filter_map(down).collect()
}

/// The release stages of a start that completed the acquisitions `acquired`, by [`DOWN`].
fn release_of(acquired: &[Stage]) -> Vec<ReleaseStage> {
    let ends = DOWN.iter().filter(|(_, ends)| acquired.contains(ends));
    ends.map(|(stage, _)| *stage).collect()
}

/// The stages of a release that ran to its end.
fn released(release: Result<super::ReleaseReport, Held<Refused>>) -> Vec<ReleaseStage> {
    match release {
        Ok(report) => report.stages,
        Err(Held { stage, cause, .. }) => panic!("the release held at {stage:?}: {cause:?}"),
    }
}

/// A start whose `stage` fails, under `plant`: the error names the stage,
/// which is the last one called; the release then runs to its end over
/// exactly what the start acquired, in order, so the arena is released and
/// the environment finished; and nothing asks for containment.
fn failed_start(stage: Stage, plant: Option<Plant>) {
    let mut process = Process::new();
    let (ended, log) = process.served(Some(stage), plant);
    let error = ended.body.expect_err("the start failed");
    assert_eq!(error.stage(), Some(stage), "{error:?}");
    let at = UP.iter().position(|up| *up == stage).unwrap();
    assert_eq!(ups(&log), UP[..=at], "no stage behind {stage:?} ran");
    let expected = release_of(&UP[..at]);
    let stages = released(ended.release);
    assert_eq!(stages, expected, "{stage:?}");
    assert_eq!(downs(&log), expected, "{stage:?}");
    if stage != Stage::Arena {
        assert_eq!(stages.last(), Some(&ReleaseStage::ArenaRelease));
    }
    let finished = stages.contains(&ReleaseStage::EnvironmentFinish);
    assert_eq!(
        finished,
        at > 1,
        "{stage:?}: an initialized environment finishes"
    );
    assert_eq!(process.supervisor.requests(), 0);
}

/// Record `b-failed-start-leaves-arena-releasable`: each acquisition stage
/// failing once ends with its typed error, the arena released and the
/// environment finished.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn each_failed_stage_ends_with_its_error_the_arena_released_and_the_environment_finished() {
    for stage in UP {
        failed_start(stage, None);
    }
}

/// The control of `b-failed-start-leaves-arena-releasable`: a release whose
/// header pool returns its proof and keeps its kind served fails the same
/// check at the arena's release, which the arena blocks.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
#[should_panic(expected = "the release held at ArenaRelease: ReleaseBlocked")]
fn negative_control_a_release_that_keeps_a_pool_fails_the_failed_start_at_the_arena() {
    failed_start(Stage::Burst, Some(Plant::KeptPool));
}

/// A start that reaches its body and gets its transport back, under `plant`:
/// every acquisition ran in [`UP`]'s order, then every release in [`DOWN`]'s,
/// and the release reports that order.
fn stop_in_order(plant: Option<Plant>) {
    let mut process = Process::new();
    let (ended, log) = process.served(None, plant);
    ended.body.expect("the start reached its body");
    let down = DOWN.map(|(stage, _)| stage);
    assert_eq!(released(ended.release), down);
    let calls = UP.map(Step::Up).into_iter().chain(down.map(Step::Down));
    assert_eq!(log, calls.collect::<Vec<_>>());
    assert_eq!(process.supervisor.requests(), 0);
}

/// Record `b-stop-tears-down-in-order`: a stop runs the release stages in
/// order and reports them.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_stop_releases_in_order_and_reports_every_stage() {
    stop_in_order(None);
}

/// The control of `b-stop-tears-down-in-order`: a receive pool whose release
/// takes effect behind the arena's fails the same check at the arena's
/// release, which the arena blocks.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
#[should_panic(expected = "the release held at ArenaRelease: ReleaseBlocked")]
fn negative_control_the_arena_s_release_ahead_of_a_pool_fails_the_stop_s_order() {
    stop_in_order(Some(Plant::LatePool));
}

/// A second start in a process whose environment stage ran is refused with
/// its own error and calls no stage, whether the first start served or
/// failed at that stage; a start refused at the arena leaves the environment
/// unspent, so a later start runs.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_second_start_is_refused_and_reaches_no_stage() {
    for first in [None, Some(Stage::Environment)] {
        let mut process = Process::new();
        let (ended, _) = process.served(first, None);
        assert_eq!(ended.body.is_ok(), first.is_none());
        released(ended.release);
        let (second, log) = process.served(None, None);
        assert_eq!(second.body, Err(StartError::Second));
        assert_eq!(second.release, Ok(super::ReleaseReport::default()));
        assert_eq!(log, [], "a second start calls no stage");
    }
    let mut process = Process::new();
    let (refused, _) = process.served(Some(Stage::Arena), None);
    assert!(matches!(refused.body, Err(StartError::Arena(_))));
    let (later, _) = process.served(None, None);
    later
        .body
        .expect("a refused arena leaves the environment unspent");
    released(later.release);
}

/// A start that cannot begin calls no stage: an unreadable core and an
/// invalid arena configuration each return their error with nothing
/// acquired and the environment unspent.
#[test]
fn a_start_without_a_core_or_a_valid_configuration_reaches_no_stage() {
    let mut process = Process::new();
    let (ended, log) = process.served(None, Some(Plant::Coreless));
    assert_eq!(ended.body, Err(StartError::Core));
    assert_eq!(ended.release, Ok(super::ReleaseReport::default()));
    assert_eq!(log, []);
    let mut invalid = config();
    invalid.arena.pools = &[];
    let (ended, log) = process.start(None, None, &invalid, |dataplane, _| {
        (Returned::Transport(dataplane.transport), ())
    });
    assert_eq!(
        ended.body,
        Err(StartError::Config(BufferConfigError::NoPools))
    );
    assert_eq!(ended.release, Ok(super::ReleaseReport::default()));
    assert_eq!(log, []);
    assert!(!process.stages.latched);
}

/// Each refused release stage ends the release there with the stage, its
/// cause and the stages that ran ahead of it; no stage behind it is called,
/// so what it and the later stages would release stays held. An unproven
/// stop and an expired watchdog each asked the supervisor once.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn each_refused_release_stage_ends_the_release_there() {
    let undo = |step, code| {
        Cause::Registration(RegistrationError {
            step,
            code,
            page: None,
            retained: true,
        })
    };
    let pool = Cause::Pool(super::OpsReport::default());
    let blocked = Cause::ReleaseBlocked {
        held: PoolKind::ALL.map(|kind| (kind, 0)),
        served: PoolKind::ALL.map(|kind| (kind, kind == PoolKind::PacketHeader)),
        registrations: 0,
    };
    let unregister = RegistrationStep::SpdkUnregister;
    let rows = [
        (
            Plant::Refuse(ReleaseStage::CallerStop),
            ReleaseStage::CallerStop,
            Cause::Caller(Refused),
            0,
        ),
        (
            Plant::Refuse(ReleaseStage::PortStop),
            ReleaseStage::PortStop,
            Cause::Unproven,
            1,
        ),
        (
            Plant::Refuse(ReleaseStage::ReceivePool),
            ReleaseStage::ReceivePool,
            pool,
            0,
        ),
        (
            Plant::Refuse(ReleaseStage::HeaderPool),
            ReleaseStage::HeaderPool,
            pool,
            0,
        ),
        (
            Plant::Refuse(ReleaseStage::PayloadPool),
            ReleaseStage::PayloadPool,
            pool,
            0,
        ),
        (
            Plant::Refuse(ReleaseStage::Undo),
            ReleaseStage::Undo,
            undo(unregister, Some(libc::EIO)),
            0,
        ),
        (
            Plant::Expire(ReleaseStage::Undo),
            ReleaseStage::Undo,
            undo(RegistrationStep::Watchdog, None),
            1,
        ),
        (
            Plant::NoWatchdog,
            ReleaseStage::Undo,
            Cause::Watchdog(std::io::ErrorKind::WouldBlock),
            0,
        ),
        (
            Plant::Refuse(ReleaseStage::PortClose),
            ReleaseStage::PortClose,
            Cause::Port(PortError::State),
            0,
        ),
        (
            Plant::Refuse(ReleaseStage::CallerDetach),
            ReleaseStage::CallerDetach,
            Cause::Caller(Refused),
            0,
        ),
        (
            Plant::Expire(ReleaseStage::EnvironmentFinish),
            ReleaseStage::EnvironmentFinish,
            Cause::Expired,
            1,
        ),
        (Plant::KeptPool, ReleaseStage::ArenaRelease, blocked, 0),
    ];
    for (plant, stage, cause, contained) in rows {
        let mut process = Process::new();
        let (ended, log) = process.served(None, Some(plant));
        ended.body.expect("the start reached its body");
        let at = DOWN.iter().position(|(down, _)| *down == stage).unwrap();
        let ran: Vec<_> = DOWN[..at].iter().map(|(down, _)| *down).collect();
        let called = downs(&log);
        assert_eq!(called[..at], ran, "{plant:?}");
        assert!(
            called[at..].iter().all(|down| *down == stage),
            "{plant:?}: no stage behind {stage:?} is called: {called:?}"
        );
        assert_eq!(ended.release, Err(Held { stage, cause, ran }), "{plant:?}");
        assert_eq!(process.supervisor.requests(), contained, "{plant:?}");
    }
}

/// The port's stop is callable apart from the release: a body that takes
/// the port back and stops it keeps the lease, the pools and the
/// registration as they were, and the release then takes the stopped port's
/// proof and runs every later stage.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_port_the_body_stopped_releases_from_its_own_proof() {
    let mut process = Process::new();
    let (ended, log) = process.start(None, None, &config(), |dataplane, _| {
        let mut port = dataplane.transport.into_port();
        port.stop().expect("the scripted function proves its stop");
        assert!(port.device_lease().is_some(), "the stop keeps the lease");
        assert!(dataplane.pools.iter().all(|pool| pool.armed()));
        assert!(dataplane.registration.is_ready());
        (Returned::Port(port), ())
    });
    ended.body.expect("the start reached its body");
    let down = &DOWN.map(|(stage, _)| stage)[1..];
    assert_eq!(released(ended.release), down, "no burst gave the port back");
    assert_eq!(downs(&log), down);
}

/// A client passes no caller's stage, and a start may name no peer: the
/// start and the release run every other stage, and the release reports the
/// stage's two places, which hold nothing.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_start_without_a_caller_s_stage_or_a_peer_runs_every_other_stage() {
    let mut process = Process::new();
    let peerless = DataplaneConfig {
        peers: &[],
        ..config()
    };
    let ended = run(
        &mut process.stages,
        &peerless,
        &mappings(false),
        process.supervisor.clone(),
        TestPlatform::heap(4096),
        &mut EngineBudget::unlimited(),
        &mut (),
        |dataplane, ()| (Returned::Transport(dataplane.transport), ()),
    );
    ended.body.expect("the start reached its body");
    let report = ended.release.expect("the release ran to its end");
    assert_eq!(report.stages, DOWN.map(|(stage, _)| stage));
    let own = |stage: &Stage| !matches!(stage, Stage::CallerAttach | Stage::CallerCheck);
    let log = process.script.log.take();
    assert_eq!(ups(&log), UP.into_iter().filter(own).collect::<Vec<_>>());
}

/// A peer with no recorded next hop fails the start at the stations stage,
/// behind the started port, and the release then frees everything.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_peer_without_a_next_hop_fails_the_start_at_its_stations() {
    let stranger = Ipv4Addr::new(10, 0, 3, 3);
    let peers = [(stranger, 9000)];
    let unrouted = DataplaneConfig {
        peers: &peers,
        ..config()
    };
    let mut process = Process::new();
    let (ended, log) = process.start(None, None, &unrouted, |dataplane, _| {
        (Returned::Transport(dataplane.transport), ())
    });
    assert_eq!(
        ended.body,
        Err(StartError::Stations(DataplaneError::Peer(stranger)))
    );
    assert_eq!(ups(&log).last(), Some(&Stage::Stations));
    assert_eq!(released(ended.release), release_of(&UP[..13]));
}
