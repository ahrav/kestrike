//! [`bring_up_several`] holds one drive for the owners of one process.
//!
//! Invariants:
//!
//! - ADMITTED-FIRST: before any claim, `run` verifies that `owners.len()` matches the owner count in [`Admitted`].
//! - MARK-AHEAD: when the DMA policy admits a host without an IOMMU, `run` takes the boot mark that the start laid
//!   ahead of the owners' records ([`readied`](crate::host::several_start::readied)) and refuses a start without
//!   one ahead of every claim. `run` lifts the mark only when [`SeveralEnded::stopped`] is `true`.
//! - FUNCTIONS-AHEAD-OF-FINISH: before the environment finishes, `run` proves the stop of every network function
//!   in `owners`, regardless of owner attachment.
//! - KEPT-WHOLE: when a release step refuses, `run` skips every later step and leaks the memory they free.

use std::io;
use std::marker::PhantomData;
use std::mem::ManuallyDrop;
use std::sync::Arc;

use super::{
    Cause, DataplaneConfig, Held, Native, ReleaseReport, ReleaseStage, Slot, Stages, Start,
    StartError, Unstopped, behind, in_time, shortage,
};
use crate::bind::{
    BootMark, BootMarkRefusal, HeldRanges, HeldStart, Mappings, NodePages, OwnerLock,
};
use crate::host::owners::Ran;
use crate::host::several::{self, Closed, Ground};
use crate::host::several_start::{Given, Readied};
use crate::native::dataplane::DataplaneError;
use crate::native::dma::{DmaObserved, DmaReport};
use crate::native::ena::unstopped;
use crate::native::env::{EnvConfig, EnvError, Environment, Registrations};
use crate::native::handoff::Handoff;
use crate::native::registration::{ArenaRegistration, DeviceStopped, Unregistered};
use crate::native::watchdog::{Supervisor, Watchdog};
use crate::storage::device::Native as Driver;
use crate::storage::{
    BufferArena, BufferConfig, Drive, EngineBudget, IO_UNIT, Platform, PoolKind, PoolSpec,
};

const HEAD: [PoolSpec; 1] = [PoolSpec {
    kind: PoolKind::ReadResponse,
    count: 1,
    buffer_len: IO_UNIT as u32,
}];

pub trait DriveStage<'l, P: Platform, N: Driver> {
    type Error;

    fn claim(&mut self) -> Result<(), Self::Error>;

    fn attach(&mut self, registration: &mut ArenaRegistration<'_>) -> Result<(), Self::Error>;

    fn split(
        &mut self,
        registration: &ArenaRegistration<'_>,
        arena: &BufferArena<P>,
    ) -> Result<Drive<'l, N>, Self::Error>;

    fn stop(&mut self) -> Result<DeviceStopped, Self::Error>;

    fn detach(&mut self, undone: &Unregistered<'_>) -> Result<(), Self::Error>;
}

pub struct LentDrive<'b, 'l, N: Driver> {
    pub(crate) drive: Drive<'l, N>,
    pub(crate) registrations: &'b Registrations,
    pub(crate) probe: &'b str,
    pub report: DmaReport,
}

impl<'b, N: Driver> LentDrive<'b, '_, N> {
    pub fn registrations(&self) -> &'b Registrations {
        self.registrations
    }

    pub fn probe(&self) -> &'b str {
        self.probe
    }
}

#[derive(Debug)]
pub enum Stays<E> {
    Stage(Held<E>),
    Close(several::Held),
}

#[derive(Debug)]
#[must_use = "a start whose devices are not shown stopped keeps its process"]
pub struct SeveralEnded<R, E> {
    pub body: Result<R, StartError<E>>,
    pub release: Result<ReleaseReport, Stays<E>>,
    pub stopped: bool,
    pub unlifted: Option<BootMarkRefusal>,
    /// Why a directory of this start stays in the hugepage pool behind the proven stop of every device.
    pub unreturned: Option<io::Error>,
}

const SPENT: &str =
    "a bring-up took this start already, so this one takes no device and gives nothing back";
impl<R, E> SeveralEnded<R, E> {
    pub fn short_pool(
        &self,
        config: &DataplaneConfig<'_>,
        held: Option<&HeldRanges>,
        free: &NodePages,
    ) -> Option<String> {
        let head = DataplaneConfig {
            arena: BufferConfig {
                pools: &HEAD,
                ..config.arena
            },
            ..*config
        };
        let unported = matches!(&self.release, Err(Stays::Stage(held)) if held.cause.unported());
        let refused = (self.body.as_ref().err(), unported);
        shortage(&head, refused, library(held).as_deref(), free)
    }
}

pub(crate) fn library(held: Option<&HeldRanges>) -> Option<Arc<HeldStart>> {
    held.map(|ranges| Arc::clone(ranges.start()))
}

#[expect(
    clippy::too_many_arguments,
    reason = "each argument is one of the caller's own resources, which the stages borrow for the call"
)]
pub fn bring_up_several<'l, P, N, C, B, R>(
    config: &DataplaneConfig<'_>,
    ready: &Readied,
    supervisor: Arc<dyn Supervisor>,
    lines: &Handoff,
    platform: P,
    budget: &mut EngineBudget,
    stage: &mut C,
    body: B,
) -> SeveralEnded<R, C::Error>
where
    P: Platform,
    N: Driver,
    C: DriveStage<'l, P, N>,
    B: FnOnce(LentDrive<'_, 'l, N>) -> (Ran<Drive<'l, N>>, R),
{
    let Some(given) = ready.given() else {
        // The earlier bring-up can have left a device that writes the start's files, so this end shows no stop.
        return SeveralEnded {
            body: Err(StartError::BootMark(SPENT.to_owned())),
            release: Ok(ReleaseReport::default()),
            stopped: false,
            unlifted: None,
            unreturned: None,
        };
    };
    if given.admitted.ground() == Ground::Files && given.held.is_none() {
        let (lock, laid) = Laid::of(given);
        return unstarted(StartError::Unheld, (lock, laid));
    }
    let mut stages = Native {
        held: library(given.held),
        observed: Some(given.observed),
        ..Native::default()
    };
    run(
        &mut stages,
        config,
        given,
        supervisor,
        lines,
        platform,
        budget,
        stage,
        body,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "the arguments of `bring_up_several` and the binding of its stages"
)]
pub(crate) fn run<'l, P, S, N, C, B, R>(
    stages: &mut S,
    config: &DataplaneConfig<'_>,
    given: Given<'_>,
    supervisor: Arc<dyn Supervisor>,
    lines: &Handoff,
    platform: P,
    budget: &mut EngineBudget,
    stage: &mut C,
    body: B,
) -> SeveralEnded<R, C::Error>
where
    P: Platform,
    S: Stages<P>,
    N: Driver,
    C: DriveStage<'l, P, N>,
    B: FnOnce(LentDrive<'_, 'l, N>) -> (Ran<Drive<'l, N>>, R),
{
    let (admitted, drive, owners) = (given.admitted, given.drive, given.cards.records());
    let owners = owners.as_slice();
    let (lock, mut laid) = Laid::of(given);
    if admitted.ground() == Ground::Files && laid.mark.is_none() {
        let unlaid = "the start laid no mark of the boot, and this host may run without an IOMMU";
        return unstarted(StartError::BootMark(unlaid.to_owned()), (lock, laid));
    }
    if usize::from(admitted.cost().owners) != owners.len() {
        return unstarted(
            StartError::Inventory(DataplaneError::Inventory("owners")),
            (lock, laid),
        );
    }
    let allowed = match stages.several(drive, owners) {
        Ok(allowed) => allowed,
        Err(error) => return unstarted(StartError::Inventory(error), (lock, laid)),
    };
    if let Err(error) = stage.claim() {
        return unstarted(StartError::CallerClaim(error), (lock, laid));
    }
    let Some(reservation) = stages.reserve() else {
        return unstarted(StartError::Second, (lock, laid));
    };
    let mut reservation = Slot(Some(reservation));
    let Some(core) = stages.core() else {
        reservation.give_back();
        return unstarted(StartError::Core, (lock, laid));
    };
    let arena = BufferConfig {
        pools: &HEAD,
        ..config.arena
    };
    let validated = match arena.validate() {
        Ok(validated) => validated,
        Err(error) => {
            reservation.give_back();
            return unstarted(StartError::Config(error), (lock, laid));
        }
    };
    let observed = stages.observed();
    if !observed.admitted(config.dma) {
        reservation.give_back();
        let movable = observed.movable.filter(|_| config.dma.allow_no_iommu);
        let refused = StartError::Dma(DmaObserved {
            movable,
            ..observed
        });
        return unstarted(refused, (lock, laid));
    }
    let arena = match stages.arena(&validated, platform, budget) {
        Ok(arena) => arena,
        Err(failure) => {
            let release = match failure.retained {
                None => {
                    reservation.give_back();
                    Ok(ReleaseReport::default())
                }
                Some(mapping) => Err(Stays::Stage(Held {
                    stage: ReleaseStage::ArenaRelease,
                    cause: Cause::Mapping(mapping),
                    ran: Vec::new(),
                })),
            };
            let (unreturned, unlifted) = laid.given_back(lock);
            return SeveralEnded {
                body: Err(StartError::Arena(failure)),
                release,
                stopped: true,
                unlifted,
                unreturned,
            };
        }
    };
    let arena = ManuallyDrop::new(arena);
    let environment = EnvConfig {
        core,
        hugepage_dir: config.hugepage_dir,
        allowed: &allowed,
    };
    let mut start = Start {
        stages,
        config,
        mappings: drive,
        supervisor,
        lines: Some(lines),
        contained: observed.contained(),
        ran: Vec::with_capacity(ReleaseStage::COUNT),
        platform: PhantomData,
    };
    let ring = match observed.frames() {
        Some(true) => start.stages.pin(&arena).map(Some),
        _ => Ok(None),
    };
    let environment = match ring {
        Err(refused) => Err(StartError::Pin(refused)),
        Ok(_) => {
            let environment = start.stages.environment(&environment, &mut reservation.0);
            environment.map_err(StartError::Environment)
        }
    };
    let (body, ended, stopped) = match environment {
        Err(error) => {
            let probed = matches!(&error, StartError::Environment(refused) if refused.probed());
            (Err(error), Ok(()), !probed)
        }
        Ok(env) => {
            let (body, devices) = match env.unheld() {
                Some(refused) => {
                    let refused = StartError::Environment(EnvError::Pin(refused));
                    let stopped = start.functions_stopped(&env, owners);
                    (Err(refused), stopped.map(|()| None).map_err(Short::Stage))
                }
                None => start.hold(&env, &arena, owners, stage, &mut laid, body),
            };
            let stopped = devices.is_ok();
            let ended = devices
                .and_then(|watchdog| (start.finish(env, None, watchdog)).map_err(Short::Stage));
            (body, ended, stopped)
        }
    };
    let released = ended.and_then(|()| {
        if let Ok(Some(made)) = ring {
            let finished = start.ran.contains(&ReleaseStage::EnvironmentFinish);
            start.stages.unpin(&arena, made && (finished || stopped));
        }
        (start.release_arena(ManuallyDrop::into_inner(arena))).map_err(Short::Stage)
    });
    let ran = start.ran;
    let release = match released {
        Ok(()) => Ok(ReleaseReport { stages: ran }),
        Err(Short::Stage((stage, cause))) => Err(Stays::Stage(Held { stage, cause, ran })),
        Err(Short::Close(held)) => Err(Stays::Close(held)),
    };
    if release.is_ok() {
        reservation.give_back();
    }
    let (unreturned, unlifted) = match stopped {
        true => laid.given_back(lock),
        false => (None, None),
    };
    SeveralEnded {
        body,
        release,
        stopped,
        unlifted,
        unreturned,
    }
}

enum Short<E> {
    Stage((ReleaseStage, Cause<E>)),
    Close(several::Held),
}

type Down<E> = Result<Option<Watchdog>, Short<E>>;

type Ended<R, E> = (Result<R, StartError<E>>, Down<E>);

impl<P: Platform, S: Stages<P>> Start<'_, P, S> {
    fn hold<'l, N, C, B, R>(
        &mut self,
        env: &Environment,
        arena: &BufferArena<P>,
        owners: &[Mappings],
        stage: &mut C,
        laid: &mut Laid<'_>,
        body: B,
    ) -> Ended<R, C::Error>
    where
        N: Driver,
        C: DriveStage<'l, P, N>,
        B: FnOnce(LentDrive<'_, 'l, N>) -> (Ran<Drive<'l, N>>, R),
    {
        let mut registration = match self.stages.register(env, arena, self.config.dma) {
            Ok(registration) => registration,
            Err(error) => {
                let stopped = self.functions_stopped(env, owners);
                let down = stopped.map(|()| None).map_err(Short::Stage);
                return (Err(StartError::Registration(error)), down);
            }
        };
        if let Err(error) = stage.attach(&mut registration) {
            let down = self.refused(env, owners, stage, registration, false);
            return (Err(StartError::CallerAttach(error)), down);
        }
        let mut split = || {
            (self.stages.map(&mut registration)).map_err(StartError::Map)?;
            let report = self.stages.verify(&mut registration);
            let report = report.map_err(StartError::Verify)?;
            let drive = stage.split(&registration, arena);
            Ok((drive.map_err(StartError::CallerCheck)?, report))
        };
        let (drive, report) = match split() {
            Ok(split) => split,
            Err(error) => {
                let down = self.refused(env, owners, stage, registration, true);
                return (Err(error), down);
            }
        };
        let drive = match laid.mark.take() {
            Some(mark) => drive.marked(mark),
            None => drive,
        };
        let (ran, value) = body(LentDrive {
            drive,
            registrations: env.registrations(),
            probe: env.probe_log(),
            report,
        });
        let down = self.closed(env, owners, ran, registration, laid);
        (Ok(value), down)
    }

    fn closed<N: Driver, E>(
        &mut self,
        env: &Environment,
        owners: &[Mappings],
        ran: Ran<Drive<'_, N>>,
        registration: ArenaRegistration<'_>,
        laid: &mut Laid<'_>,
    ) -> Down<E> {
        let watchdog = match self.watchdog(ReleaseStage::Undo) {
            Ok(watchdog) => watchdog,
            Err(refused) => {
                std::mem::forget((ran, registration));
                return Err(Short::Stage(refused));
            }
        };
        let functions = || self.shown_stopped(env, owners);
        match several::close(ran, functions, registration, &watchdog, laid.files) {
            Closed::Released { mark, files, .. } => {
                (laid.mark, laid.files, laid.unreturned) = (mark, None, files.err());
                self.ran.extend([
                    ReleaseStage::PortStop,
                    ReleaseStage::CallerStop,
                    ReleaseStage::Undo,
                    ReleaseStage::CallerDetach,
                ]);
                Ok(Some(watchdog))
            }
            Closed::Kept {
                held, drive, left, ..
            } => {
                std::mem::forget((drive, left));
                watchdog.disarm();
                Err(Short::Close(held))
            }
        }
    }

    fn refused<'l, N: Driver, C: DriveStage<'l, P, N>>(
        &mut self,
        env: &Environment,
        owners: &[Mappings],
        stage: &mut C,
        mut registration: ArenaRegistration<'_>,
        attached: bool,
    ) -> Down<C::Error> {
        let at = |stage, cause| Short::Stage((stage, cause));
        if attached {
            let step = ReleaseStage::CallerStop;
            let proof = stage
                .stop()
                .map_err(|error| at(step, Cause::Caller(error)))?;
            (registration.device_stopped(proof))
                .map_err(|error| at(step, Cause::Registration(error)))?;
            self.ran.push(step);
        }
        self.functions_stopped(env, owners).map_err(Short::Stage)?;
        let kept = registration.devices();
        if kept > 0 {
            return Err(at(ReleaseStage::Undo, Cause::CallerUnstopped(kept)));
        }
        let watchdog = self.watchdog(ReleaseStage::Undo).map_err(Short::Stage)?;
        let undone = self.stages.unregister(registration, &watchdog);
        let undone = undone.map_err(|retained| {
            let cause = Cause::Registration(retained.error);
            Short::Stage(behind(&watchdog, (ReleaseStage::Undo, cause)))
        })?;
        self.ran.push(ReleaseStage::Undo);
        if attached {
            let step = ReleaseStage::CallerDetach;
            in_time(&watchdog, step).map_err(Short::Stage)?;
            stage
                .detach(&undone)
                .map_err(|error| Short::Stage(behind(&watchdog, (step, Cause::Caller(error)))))?;
            self.ran.push(step);
        }
        Ok(Some(watchdog))
    }

    fn functions_stopped<E>(
        &mut self,
        env: &Environment,
        owners: &[Mappings],
    ) -> Result<(), (ReleaseStage, Cause<E>)> {
        let stage = ReleaseStage::PortStop;
        (self.shown_stopped(env, owners)).map_err(|_| (stage, Cause::Unproven))?;
        self.ran.push(stage);
        Ok(())
    }

    fn shown_stopped(&mut self, env: &Environment, owners: &[Mappings]) -> Result<(), String> {
        let mut unshown = Vec::new();
        for record in owners {
            let stopped = self.stages.stop_allowed(env, record);
            if let Err(Unstopped::Unported(why) | Unstopped::Unproven(why)) = stopped {
                unshown.push(why);
            }
        }
        if unshown.is_empty() {
            return Ok(());
        }
        let why = unshown.join("; ");
        if let Some(lines) = self.lines {
            unstopped(
                lines,
                format_args!("{why}"),
                &*self.supervisor,
                self.contained,
            );
        }
        Err(why)
    }
}

/// What the start laid ahead of its first device.
struct Laid<'f> {
    mark: Option<BootMark>,
    files: Option<&'f HeldRanges>,
    unreturned: Option<io::Error>,
}

impl<'f> Laid<'f> {
    fn of(given: Given<'f>) -> (&'f OwnerLock, Self) {
        let laid = Self {
            mark: given.laid,
            files: given.held,
            unreturned: None,
        };
        (given.lock, laid)
    }

    /// Gives the directories in the pool back and then lifts the mark. No device can reach their pages any more.
    fn given_back(self, lock: &OwnerLock) -> (Option<io::Error>, Option<BootMarkRefusal>) {
        let files = self
            .files
            .map_or(Ok(None), |files| files.clear_behind(true));
        let mark = self.mark.map_or(Ok(()), |mark| lock.lift_boot_mark(mark));
        (self.unreturned.or(files.err()), mark.err())
    }
}

fn unstarted<R, E>(
    error: StartError<E>,
    (lock, laid): (&OwnerLock, Laid<'_>),
) -> SeveralEnded<R, E> {
    let (unreturned, unlifted) = laid.given_back(lock);
    SeveralEnded {
        body: Err(error),
        release: Ok(ReleaseReport::default()),
        stopped: true,
        unlifted,
        unreturned,
    }
}
