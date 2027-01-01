use std::sync::Arc;

use super::{
    Cause, Dataplane, DataplaneConfig, Pools, Refused, ReleaseStage, Returned, Stage, Stages,
    StartError, Watch,
};
use crate::bind::Mappings;
use crate::native::burst::{BurstRefusal, Port, Unproven};
use crate::native::dataplane::{DataplaneError, StartupReport};
use crate::native::dma::DmaMode;
use crate::native::ena::{EnaPort, PortReading};
use crate::native::env::Registrations;
use crate::native::handoff::Handoff;
use crate::native::mempool::{MempoolError, PacketMempool};
use crate::native::recovery::RecoveryWatch;
use crate::native::registration::{ArenaRegistration, DeviceStopped};
use crate::native::watchdog::Supervisor;
use crate::native::wire::{Station, WireError, stations_charge};
use crate::net::PacketPool;
use crate::storage::{BufferArena, EngineBudget, Platform};

pub(crate) struct Rig<'a, 'r> {
    view: PacketPool<'a>,
    header: PacketMempool<'r>,
    payload: PacketMempool<'r>,
    receive: PacketMempool<'r>,
    startup: StartupReport,
    local: Station,
    peers: Box<[Station]>,
}

impl<'a, 'r> Rig<'a, 'r> {
    pub(super) fn into_parts(self) -> (PacketPool<'a>, Pools<'r>) {
        let pools = [self.receive, self.header, self.payload];
        (self.view, pools.map(Some))
    }
}

pub(super) struct Unrigged<'a, 'r, E> {
    pub(super) error: StartError<E>,
    pub(super) view: Option<PacketPool<'a>>,
    pub(super) pools: Pools<'r>,
}

pub(super) fn attached<'e, P: Platform, S: Stages<P>>(
    stages: &mut S,
    (shared, probe): (&'e Registrations, &str),
    registration: &mut ArenaRegistration<'_>,
    mappings: &Mappings,
    receive: u32,
    supervisor: &Arc<dyn Supervisor>,
    lines: Option<&'e Handoff>,
) -> Result<EnaPort<'e>, DataplaneError> {
    let mut own = PortReading::Failed;
    let attached = stages.attach_port(
        (shared, probe),
        registration,
        mappings,
        receive,
        Arc::clone(supervisor),
        &mut own,
    );
    stages.attached(own);
    let mut port = attached?;
    if let Some(lines) = lines {
        port.replay_to(lines);
    }
    port.contained(registration.report().mode == DmaMode::Iommu);
    Ok(port)
}

macro_rules! stage {
    ($told:ident, $stage:ident, $result:expr, $view:expr, $pools:expr) => {
        match $result {
            Ok(acquired) => {
                $told(Stage::$stage);
                acquired
            }
            Err(error) => {
                return Err(Box::new(Unrigged {
                    error: StartError::$stage(error),
                    view: $view,
                    pools: $pools,
                }))
            }
        }
    };
}

#[expect(
    clippy::too_many_arguments,
    reason = "the stages' own arguments and the listener of each stage"
)]
pub(super) fn rigged<'a: 'r, 'r, P: Platform, S: Stages<P>, E>(
    stages: &mut S,
    config: &DataplaneConfig<'_>,
    mappings: &Mappings,
    arena: &'a BufferArena<P>,
    registration: &ArenaRegistration<'r>,
    port: &mut EnaPort<'_>,
    budget: &mut EngineBudget,
    mut told: impl FnMut(Stage),
) -> Result<Rig<'a, 'r>, Box<Unrigged<'a, 'r, E>>> {
    let view = stages.view(arena, config.reserve);
    let view = stage!(told, View, view, None, [None, None, None]);
    let Some(device) = port.device_lease() else {
        return Err(Box::new(Unrigged {
            error: StartError::HeaderPool(MempoolError::Device),
            view: Some(view),
            pools: [None, None, None],
        }));
    };
    let header = stages.header_pool(arena, registration, device, budget);
    let header = stage!(told, HeaderPool, header, Some(view), [None, None, None]);
    let payload = stages.payload_pool(arena, registration, device, config.descriptors, budget);
    let payload = stage!(
        told,
        PayloadPool,
        payload,
        Some(view),
        [None, Some(header), None]
    );
    let receive = stages.receive_pool(&view, registration, device, budget);
    let receive = stage!(
        told,
        ReceivePool,
        receive,
        Some(view),
        [None, Some(header), Some(payload)]
    );
    let startup = stages.start_port(port, &receive, registration, mappings);
    let startup = stage!(
        told,
        PortStart,
        startup,
        Some(view),
        [Some(receive), Some(header), Some(payload)]
    );
    let stations = stages.stations(mappings, config.port, config.peers);
    let (local, peers) = stage!(
        told,
        Stations,
        stations,
        Some(view),
        [Some(receive), Some(header), Some(payload)]
    );
    Ok(Rig {
        view,
        header,
        payload,
        receive,
        startup,
        local,
        peers: peers.into_boxed_slice(),
    })
}

pub(super) struct Over<'b, 'r, P: Platform> {
    pub(super) arena: &'b BufferArena<P>,
    pub(super) registration: &'b ArenaRegistration<'r>,
    pub(super) budget: &'b mut EngineBudget,
}

#[expect(
    clippy::too_many_arguments,
    reason = "the stages' own arguments, the caller with its listener and the body"
)]
pub(super) fn lent<'b, 'e, P, S, C, E, B, O, R>(
    stages: &mut S,
    config: &DataplaneConfig<'_>,
    supervisor: &Arc<dyn Supervisor>,
    rig: &'b Rig<'_, '_>,
    port: EnaPort<'e>,
    over: Over<'b, '_, P>,
    ran: &mut Vec<ReleaseStage>,
    caller: &'b mut C,
    told: fn(&mut C, Stage),
    body: impl FnOnce(Dataplane<'b, 'e, P>, &'b mut C) -> (B, R),
    back: impl FnOnce(&mut S, &mut Vec<ReleaseStage>, B) -> O,
) -> (Result<R, StartError<E>>, O)
where
    P: Platform,
    S: Stages<P>,
    O: From<EnaPort<'e>>,
{
    let Over {
        arena,
        registration,
        budget,
    } = over;
    let mut staged = *budget;
    let wire = stages.wire(rig.local, &rig.peers, &mut staged);
    let wire = wire.and_then(|wire| {
        let table = stations_charge(rig.peers.len());
        staged.charge(table).map_err(WireError::Budget)?;
        Ok(wire)
    });
    let wire = match wire {
        Ok(wire) => wire,
        Err(error) => return (Err(StartError::Wire(error)), port.into()),
    };
    *budget = staged;
    told(caller, Stage::Wire);
    let watch = RecoveryWatch::new(config.recovery, Arc::clone(supervisor));
    let pools = [&rig.header, &rig.payload, &rig.receive];
    let burst = stages.burst(port, wire, pools, registration, watch, config.batch, budget);
    let transport = match burst {
        Ok(burst) => burst,
        Err(BurstRefusal { error, port, .. }) => {
            return (Err(StartError::Burst(error)), port.into());
        }
    };
    told(caller, Stage::Burst);
    let dataplane = Dataplane {
        transport,
        view: &rig.view,
        arena,
        registration,
        pools,
        startup: rig.startup.clone(),
        budget,
    };
    let (returned, value) = body(dataplane, caller);
    (Ok(value), back(stages, ran, returned))
}

pub(super) fn port_of<'e, P: Platform, S: Stages<P>>(
    stages: &mut S,
    ran: &mut Vec<ReleaseStage>,
    returned: Returned<'_, 'e>,
) -> EnaPort<'e> {
    match returned {
        Returned::Transport(burst) => {
            let port = stages.port_back(burst);
            ran.push(ReleaseStage::PortBack);
            port
        }
        Returned::Port(port) => port,
    }
}

/// What a body's return leaves the release: the port, and what the arm of the teardown watchdog gave where the burst's hand-back was the release's first stage and asked for it.
pub(super) struct Back<'e> {
    pub(super) port: EnaPort<'e>,
    pub(super) watch: Option<Watch>,
}

/// A port that reaches the release with no hand-back of a burst: the release asks for its watchdog at its next stage.
impl<'e> From<EnaPort<'e>> for Back<'e> {
    fn from(port: EnaPort<'e>) -> Self {
        Self { port, watch: None }
    }
}

/// [`port_of`] for the bring-up's own release, whose teardown watchdog is asked for ahead of its first stage. The burst's hand-back is that stage where the body handed its transport back: `arm` runs ahead of it, once, and the hand-back is made whatever the arm gave. A port the body handed back itself passes through with no arm made.
pub(super) fn handed_back<'e, P: Platform, S: Stages<P>>(
    stages: &mut S,
    ran: &mut Vec<ReleaseStage>,
    returned: Returned<'_, 'e>,
    arm: impl FnOnce(&mut S) -> Watch,
) -> Back<'e> {
    let watch = match &returned {
        Returned::Transport(_) => Some(arm(stages)),
        Returned::Port(_) => None,
    };
    let port = port_of(stages, ran, returned);
    Back { port, watch }
}

pub(super) fn stopped<P: Platform, S: Stages<P>, E>(
    stages: &mut S,
    port: &mut EnaPort<'_>,
    ran: &mut Vec<ReleaseStage>,
) -> Result<DeviceStopped, Refused<E>> {
    let unproven = (ReleaseStage::PortStop, Cause::Unproven);
    // A stopped port gives the proof it holds: a repeated stop writes the function's configuration again, and a failed write would lose the proven stop. A stopped port that holds no proof, as where the body took it, is not stopped again either: the release holds here, with no proof to release the pools and the registration behind.
    let proof = match port.stop_proof() {
        Some(proof) => proof,
        None if port.is_stopped() => return Err(unproven),
        None => match stages.stop_port(port) {
            Ok(proof) => proof,
            Err(Unproven) => return Err(unproven),
        },
    };
    ran.push(ReleaseStage::PortStop);
    Ok(proof)
}

/// Releases the pools that exist, in release order, each behind `begins`, which a caller under a deadline answers from its watchdog: a pool whose stage `begins` refuses is not released, and the refusal holds the release there.
pub(super) fn given_back<P: Platform, S: Stages<P>, E>(
    stages: &mut S,
    pools: Pools<'_>,
    mut proof: DeviceStopped,
    ran: &mut Vec<ReleaseStage>,
    mut begins: impl FnMut(ReleaseStage) -> Result<(), Refused<E>>,
) -> (DeviceStopped, Result<(), Refused<E>>) {
    let order = [
        ReleaseStage::ReceivePool,
        ReleaseStage::HeaderPool,
        ReleaseStage::PayloadPool,
    ];
    for (stage, pool) in order.into_iter().zip(pools) {
        let Some(pool) = pool else { continue };
        if let Err(held) = begins(stage) {
            return (proof, Err(held));
        }
        proof = match stages.release_pool(pool, proof) {
            Ok(proof) => proof,
            Err((pool, proof)) => {
                let cause = Cause::Pool {
                    report: pool.report(),
                    outstanding: pool.ops().outstanding(),
                };
                return (proof, Err((stage, cause)));
            }
        };
        ran.push(stage);
    }
    (proof, Ok(()))
}
