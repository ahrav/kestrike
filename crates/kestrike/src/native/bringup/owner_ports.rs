use std::cell::Cell;
use std::convert::Infallible;
use std::ffi::CString;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::rc::Rc;
use std::sync::Arc;

use super::port::{self, Over, Rig};
use super::{
    Cause, Dataplane, DataplaneConfig, Native, Pools, Refused, ReleaseStage, Returned, Stage,
    Stages, StartError,
};
use crate::bind::Mappings;
use crate::host::several::{Lends, Ports};
use crate::native::dataplane::owner_pools;
use crate::native::ena::EnaPort;
use crate::native::env::{Lcore, Registrations};
use crate::native::handoff::Handoff;
use crate::native::registration::{ArenaRegistration, DeviceStopped};
use crate::native::watchdog::{Asked, Supervisor};
use crate::storage::{BufferArena, EngineBudget, Platform};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    Owner,
    Lcore(i32),
    Down,
    Step(Box<StartError<Infallible>>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortRefused {
    pub owner: usize,
    pub pool: Option<CString>,
    pub why: Why,
    pub kept: Option<Box<(ReleaseStage, Cause<Infallible>)>>,
}

impl PortRefused {
    fn step(owner: usize, error: StartError<Infallible>) -> Self {
        let pool = match error.stage() {
            Some(Stage::HeaderPool) => pool_of(owner, 0),
            Some(Stage::PayloadPool) => pool_of(owner, 1),
            Some(Stage::View | Stage::ReceivePool) => pool_of(owner, 2),
            _ => None,
        };
        Self {
            pool,
            ..Self::new(owner, Why::Step(Box::new(error)))
        }
    }

    fn new(owner: usize, why: Why) -> Self {
        Self {
            owner,
            pool: None,
            why,
            kept: None,
        }
    }
}

impl fmt::Display for PortRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the port of owner {} is refused: {:?}",
            self.owner, self.why
        )?;
        if let Some(pool) = &self.pool {
            write!(f, "; its pool {}", pool.to_string_lossy())?;
        }
        if let Some((stage, cause)) = self.kept.as_deref() {
            write!(f, "; its release is held at {stage:?}: {cause:?}")?;
        }
        Ok(())
    }
}

fn pool_of(owner: usize, at: usize) -> Option<CString> {
    let [header, payload, receive] = owner_pools(u8::try_from(owner).ok()?);
    [header, payload, receive].into_iter().nth(at)
}

#[derive(Debug, Clone, Copy)]
pub struct PortOf<'e> {
    pub config: DataplaneConfig<'e>,
    pub mappings: &'e Mappings,
}

pub(crate) struct Shared<'e> {
    pub(crate) registrations: &'e Registrations,
    pub(crate) probe: &'e str,
    pub(crate) supervisor: Arc<dyn Supervisor>,
    pub(crate) lines: Option<&'e Handoff>,
}

pub(crate) struct Raised<'e, 't, S> {
    owner: usize,
    of: PortOf<'e>,
    supervisor: Arc<dyn Supervisor>,
    stages: S,
    port: Option<EnaPort<'e>>,
    left: Rc<Cell<Option<DeviceStopped>>>,
    rig: Rig<'t, 't>,
    lcore: Option<Lcore<'e>>,
}

impl<'e, 't, S> Raised<'e, 't, S> {
    pub(crate) fn raise<P: Platform>(
        mut stages: S,
        owner: usize,
        of: PortOf<'e>,
        shared: &Shared<'e>,
        arena: &'t BufferArena<P>,
        registration: &mut ArenaRegistration<'t>,
        budget: &mut EngineBudget,
    ) -> Result<Self, PortRefused>
    where
        S: Stages<P>,
    {
        let lcore = stages.lcore(shared.registrations);
        let mut lcore = lcore.map_err(|code| PortRefused::new(owner, Why::Lcore(code)))?;
        let begun = Cell::new(false);
        let kept = (&mut lcore, &begun);
        let risen = catch_unwind(AssertUnwindSafe(|| {
            Self::risen(stages, owner, of, shared, arena, registration, budget, kept)
        }));
        match risen {
            Ok(risen) => risen,
            Err(unwound) => {
                if let Some(lcore) = lcore.take().filter(|_| !begun.get()) {
                    // SAFETY: `begun` is unset, so this thread has not called the driver's start for any port.
                    unsafe { lcore.release() }
                }
                resume_unwind(unwound)
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the arguments of `raise` and the thread's lcore with its mark"
    )]
    fn risen<P: Platform>(
        mut stages: S,
        owner: usize,
        of: PortOf<'e>,
        shared: &Shared<'e>,
        arena: &'t BufferArena<P>,
        registration: &mut ArenaRegistration<'t>,
        budget: &mut EngineBudget,
        (lcore, begun): (&mut Option<Lcore<'e>>, &Cell<bool>),
    ) -> Result<Self, PortRefused>
    where
        S: Stages<P>,
    {
        let attached = port::attached(
            &mut stages,
            (shared.registrations, shared.probe),
            registration,
            of.mappings,
            of.config.receive,
            &shared.supervisor,
            shared.lines,
        );
        let mut port = match attached {
            Ok(port) => port,
            Err(error) => {
                // SAFETY: this thread started no port on the lcore.
                if let Some(lcore) = lcore.take() {
                    unsafe { lcore.release() }
                }
                return Err(PortRefused::step(owner, StartError::PortAttach(error)));
            }
        };
        let left = Rc::default();
        port.leave_proof_in(Rc::clone(&left));
        let mut staged = *budget;
        let rigged = port::rigged(
            &mut stages,
            &of.config,
            of.mappings,
            arena,
            registration,
            &mut port,
            &mut staged,
            |stage| begun.set(begun.get() || stage == Stage::ReceivePool),
        );
        match rigged {
            Ok(rig) => {
                *budget = staged;
                Ok(Self {
                    owner,
                    of,
                    supervisor: Arc::clone(&shared.supervisor),
                    stages,
                    port: Some(port),
                    left,
                    rig,
                    lcore: lcore.take(),
                })
            }
            Err(unrigged) => {
                let (_, kept) = lowered(
                    &mut stages,
                    (Some(port), &left),
                    unrigged.pools,
                    lcore.take(),
                    registration,
                );
                Err(PortRefused {
                    kept: kept.map(Box::new),
                    ..PortRefused::step(owner, unrigged.error)
                })
            }
        }
    }

    pub(crate) fn lend<P: Platform, X, R>(
        &mut self,
        (arena, registration): (&BufferArena<P>, &ArenaRegistration<'t>),
        budget: &mut EngineBudget,
        beside: &mut X,
        body: impl for<'b> FnOnce(Dataplane<'b, 'e, P>, &'b mut X) -> (Option<Returned<'b, 'e>>, R),
    ) -> Result<R, PortRefused>
    where
        S: Stages<P>,
    {
        let Some(port) = self.port.take() else {
            return Err(PortRefused::new(self.owner, Why::Down));
        };
        let over = Over {
            arena,
            registration,
            budget,
        };
        let (lent, port) = port::lent(
            &mut self.stages,
            &self.of.config,
            &self.supervisor,
            &self.rig,
            port,
            over,
            None,
            &mut Vec::new(),
            beside,
            |_, _| {},
            body,
            |stages, ran, returned: Option<Returned<'_, 'e>>| {
                returned.map(|returned| port::port_of(stages, ran, returned))
            },
        );
        self.port = port;
        lent.map_err(|error| PortRefused::step(self.owner, error))
    }

    pub(crate) fn lower<P: Platform>(
        self,
        registration: &mut ArenaRegistration<'t>,
    ) -> (bool, Option<Refused<Infallible>>)
    where
        S: Stages<P>,
    {
        let Self {
            mut stages,
            port,
            left,
            rig,
            lcore,
            ..
        } = self;
        let (_view, pools) = rig.into_parts();
        lowered(&mut stages, (port, &left), pools, lcore, registration)
    }
}

fn lowered<P: Platform, S: Stages<P>>(
    stages: &mut S,
    (port, left): (Option<EnaPort<'_>>, &Cell<Option<DeviceStopped>>),
    pools: Pools<'_>,
    lcore: Option<Lcore<'_>>,
    registration: &mut ArenaRegistration<'_>,
) -> (bool, Option<Refused<Infallible>>) {
    let mut ran = Vec::new();
    let stopped = match port {
        Some(mut port) => port::stopped(stages, &mut port, &mut ran),
        None => (left.take()).ok_or((ReleaseStage::PortStop, Cause::Unproven)),
    };
    let proof = match stopped {
        Ok(proof) => proof,
        Err(unproven) => return (false, Some(unproven)),
    };
    // SAFETY: the port this thread started is proven stopped and nothing polls it behind that.
    if let Some(lcore) = lcore {
        unsafe { lcore.release() }
    }
    // No teardown watchdog stands over an owner's port, so no pool is gated by a teardown deadline; a pool that refuses its release still ends the release of the pools there, and the port's proven stop goes to the registration all the same.
    let (proof, given) = port::given_back(stages, pools, proof, &mut ran, |_| Ok(()));
    match registration.device_stopped(proof) {
        Ok(()) => (true, given.err()),
        Err(error) => (
            false,
            Some((ReleaseStage::Undo, Cause::Registration(error))),
        ),
    }
}

pub struct OwnerPorts<'e> {
    shared: Shared<'e>,
    owners: Vec<PortOf<'e>>,
    said: &'e (dyn Fn(String) + Sync),
}

impl<'e> OwnerPorts<'e> {
    pub fn new(
        registrations: &'e Registrations,
        probe: &'e str,
        owners: Vec<PortOf<'e>>,
        supervisor: Arc<Asked>,
        lines: Option<&'e Handoff>,
        said: &'e (dyn Fn(String) + Sync),
    ) -> Self {
        Self {
            shared: Shared {
                registrations,
                probe,
                supervisor,
                lines,
            },
            owners,
            said,
        }
    }
}

pub struct PortUp<'e, 't>(Raised<'e, 't, Native>);

impl<'e, P: Platform> Ports<P> for OwnerPorts<'e> {
    type Up<'t> = PortUp<'e, 't>;
    type Refusal = PortRefused;

    fn up<'t>(
        &self,
        owner: usize,
        arena: &'t BufferArena<P>,
        registration: &mut ArenaRegistration<'t>,
        budget: &mut EngineBudget,
    ) -> Result<PortUp<'e, 't>, PortRefused> {
        let planned = u8::try_from(owner).ok().zip(self.owners.get(owner));
        let Some((name, of)) = planned else {
            return Err(PortRefused::new(owner, Why::Owner));
        };
        let stages = Native::of_owner(name);
        let raised = Raised::raise(
            stages,
            owner,
            *of,
            &self.shared,
            arena,
            registration,
            budget,
        );
        raised.map(PortUp)
    }

    fn down<'t>(
        &self,
        owner: usize,
        up: PortUp<'e, 't>,
        registration: &mut ArenaRegistration<'t>,
    ) -> bool {
        let (proven, kept) = up.0.lower::<P>(registration);
        if let Some((stage, cause)) = kept {
            (self.said)(format!(
                "owner {owner}: the release of its port is held at {stage:?}: {cause:?}"
            ));
        }
        proven
    }
}

impl<'e, P: Platform> Lends<'e, P> for OwnerPorts<'e> {
    fn lend<'t, X, R>(
        &self,
        up: &mut PortUp<'e, 't>,
        places: (&BufferArena<P>, &ArenaRegistration<'t>),
        budget: &mut EngineBudget,
        beside: &mut X,
        body: impl for<'b> FnOnce(Dataplane<'b, 'e, P>, &'b mut X) -> (Option<Returned<'b, 'e>>, R),
    ) -> Result<R, PortRefused> {
        up.0.lend(places, budget, beside, body)
    }
}
