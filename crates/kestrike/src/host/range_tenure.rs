//! [`tenure`] runs [`incarnate`] for the owner of one range beside other owners of the process.
//!
//! Invariants:
//!
//! - STOP-RETURNS: each stop returns to the owner's thread. A stop that stays unproven adds a [`Stuck`] with its
//!   [`Place`] to [`Ended::stuck`], and the incarnation then ends.
//! - DRIVER-GIVEN-UP: [`tenure`] drops the range's driver before it returns, so the drive's holder takes over the
//!   range's queue pairs.
//! - DISK-THEN-PORT: the disk side's stop returns before the port's stop begins.

use std::cell::Cell;
use std::fmt;

use super::duties::Duties;
use super::exit::Exit;
use super::fencer::Connect;
use super::gate::HostGate;
use super::incarnation::{Composition, Ending, Held, Opening, Stopped, incarnate};
use super::lane::Lane;
use super::recover::Role;
use crate::failover::attachments::ControlPlane;
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{ShardRecord, VolumeRecord};
use crate::failover::single_reach::{HoldRecords, HoldSource};
use crate::native::{Burst, DeviceStopped, EnaPort, Returned};
use crate::net::{Datagrams, Owner};
use crate::storage::store::{Client, Store, WatermarkLog};
use crate::storage::{CommandTable, DRAIN_BOUND_US, Disk, Platform, QuiesceProgress, contain};

pub const TABLE_BOUND_US: u64 = 4 * DRAIN_BOUND_US;

/// Where the stop of a range's incarnation stayed unproven.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Volume,
    Owner,
    /// The release of the volume or of the owner unwound and dropped the driver, or the connect unwound behind
    /// its take of the leased driver and dropped it.
    Unwound,
    Driver,
    Port,
    Unported,
}

impl Place {
    fn words(self) -> &'static str {
        match self {
            Self::Volume => "its volume did not quiesce",
            Self::Owner => "its owner did not shut down",
            Self::Unwound => "the release of its volume or its owner, or its connect, unwound",
            Self::Driver => "its range's driver is not proven stopped",
            Self::Port => "its port is not proven stopped",
            Self::Unported => "its stop handed no port back",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stuck {
    pub place: Place,
    pub cause: Option<String>,
}

impl Stuck {
    fn at(place: Place, cause: Option<String>) -> Self {
        Self { place, cause }
    }
}

impl fmt::Display for Stuck {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.place.words())?;
        match &self.cause {
            Some(cause) => write!(f, " ({cause})"),
            None => Ok(()),
        }
    }
}

/// [`tenure`] stops a range's driver and its port through `Devices`.
///
/// The caller pairs `Devices` with the connector of the composition it hands [`tenure`]: that connector
/// attaches no controller of its own, and the one driver it can return is the leased driver that
/// [`unconnected`](Self::unconnected) returns until the connector takes it. [`tenure`] rests its proof on
/// that pairing. Behind a connect that refused or unwound, a driver that `unconnected` still returns attests
/// that the connect never took it, so its stop is the range's whole proof. The pairing binds a connect that
/// refuses as well: an attach refusal ahead of the take leaves the unresolved lease where `unconnected`
/// finds it, and a refusal behind the take hands the driver back with its error, as the range's connector
/// does, so that the incarnation hands [`tenure`] that driver. A connector that kept the taken driver behind
/// an attach error would leave the stop of that refusal nothing to stop and no place to report. A connector
/// that can attach a controller this value does not lease is outside this contract: its unwind would leave
/// a controller that no stop here reaches and no proof here covers.
pub trait Devices<D: Disk, T> {
    type Port;
    type Serial<'g>
    where
        Self: 'g;

    /// Takes the process's lock.
    fn serial(&self) -> Self::Serial<'_>;

    /// Reads a clock that counts suspended time, in microseconds.
    fn now_us(&self) -> u64;

    fn pause(&self);

    /// Attempts to drain the range, then drops `disk`.
    ///
    /// # Errors
    ///
    /// Returns the cause when the drain stays unproven.
    fn driver(&self, disk: D) -> Result<DeviceStopped, String>;

    /// Returns the leased driver until a connect takes it. `Some` says that no connect of this range took the
    /// driver, and by the pairing the trait states that the connect attached none.
    fn unconnected(&self) -> Option<D>;

    /// Stops the port of `transport`. The caller holds [`serial`](Self::serial).
    fn port(&self, transport: T) -> (Option<Self::Port>, Result<(), String>);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handed<T, O> {
    /// The port of `Transport` is running.
    Transport(T),
    Port(O),
}

pub struct Ended<S, L, T, O> {
    pub ending: Ending<S, L, (), ()>,
    /// `None` when the port dropped with the owner that held it, or when [`Devices::port`] returned `None`.
    pub port: Option<Handed<T, O>>,
    pub proof: Option<DeviceStopped>,
    pub stuck: Vec<Stuck>,
}

struct Left<O> {
    port: Option<O>,
    proof: Option<DeviceStopped>,
    stuck: Vec<Stuck>,
}

fn drained<D: Disk, T, X: Devices<D, T>>(
    devices: &X,
    mut table: CommandTable<'_, D>,
) -> Result<DeviceStopped, String> {
    let began = devices.now_us();
    let mut out = Vec::with_capacity(usize::from(table.report().depth));
    loop {
        let progress = table.quiesce(&mut out);
        out.clear();
        if matches!(progress, QuiesceProgress::Quiesced(_)) {
            break;
        }
        if devices.now_us().saturating_sub(began) >= TABLE_BOUND_US {
            return Err(format!(
                "the fencer's table still owns a command: {progress:?}"
            ));
        }
        devices.pause();
    }
    match table.release_idle() {
        Ok(disk) => devices.driver(disk),
        Err(_) => Err("the fencer's quiesced table still owns a command".to_owned()),
    }
}

fn dropped<V>(stuck: &mut Vec<Stuck>, place: Place, cause: String, value: V) {
    let unwound = match contain(|| drop(value)) {
        Ok(()) => "",
        Err(_) => "; its drop unwound",
    };
    stuck.push(Stuck::at(place, Some(format!("{cause}{unwound}"))));
}

fn stop<P, D, T, X>(held: Held<'_, '_, '_, P, D, T>, devices: &X) -> Left<X::Port>
where
    P: Platform,
    D: Disk,
    X: Devices<D, T>,
{
    let mut stuck = Vec::new();
    let (driver, transport) = match held {
        Held::Driver { disk, transport } => (Some(devices.driver(disk)), Some(transport)),
        Held::Table { table, transport } => (Some(drained(devices, table)), Some(transport)),
        Held::Transport(transport) | Held::Refused(transport) => {
            let leased = devices.unconnected();
            (leased.map(|disk| devices.driver(disk)), Some(transport))
        }
        Held::Volume { kept, transport } => {
            let cause = match &kept.1 {
                Some(progress) => format!("its last close: {progress:?}"),
                None => "its drain unwound".to_owned(),
            };
            dropped(&mut stuck, Place::Volume, cause, kept);
            (None, Some(transport))
        }
        Held::Owner(kept) => {
            let cause = format!("{:?}", kept.1);
            let _serial = devices.serial();
            dropped(&mut stuck, Place::Owner, cause, kept);
            (None, None)
        }
        Held::Unwound(transport) => {
            // The frame that unwound dropped what it held. A connect that unwound ahead of its take of the
            // leased driver left that driver with the lender: the connect attaches no other controller, so
            // the stop of that driver is the range's whole proof. Where the lender holds none, a release
            // or a connect took the driver and dropped it, and no stop of it is proven.
            match devices.unconnected() {
                Some(disk) => (Some(devices.driver(disk)), transport),
                None => {
                    stuck.push(Stuck::at(Place::Unwound, None));
                    (None, transport)
                }
            }
        }
    };
    let proof = match driver.transpose() {
        Ok(proof) => proof,
        Err(cause) => {
            stuck.push(Stuck::at(Place::Driver, Some(cause)));
            None
        }
    };
    let port = transport.and_then(|transport| {
        let _serial = devices.serial();
        let (port, stopped) = devices.port(transport);
        match (&port, stopped) {
            (_, Err(cause)) => stuck.push(Stuck::at(Place::Port, Some(cause))),
            (None, Ok(())) => stuck.push(Stuck::at(Place::Unported, None)),
            (Some(_), Ok(())) => {}
        }
        port
    });
    Left { port, proof, stuck }
}

pub fn tenure<'s, 'a, 'm, 'l, P, D, C, T, S, L, R, K, X>(
    gates: (&HostGate, StandbyGate),
    composition: Composition<'_, 's, 'a, 'm, 'l, P, C, T, S, L, R, K>,
    now_us: impl FnMut() -> u64,
    (vet, lane, opened): (
        impl FnMut(&mut Client<S, L>, Role, &VolumeRecord, &ShardRecord) -> Result<(), String>,
        impl FnOnce(&mut Option<Client<S, L>>) -> std::io::Result<Lane<'l, S, L, P>>,
        impl FnOnce(&Opening),
    ),
    hook: impl FnMut(&mut Owner<'s, 'a, 'm, P, D, T>, &Duties<'l, S, L, P>, u64) -> Option<Exit>,
    park: impl FnMut(u64) -> bool,
    devices: &X,
) -> Ended<S, L, T, X::Port>
where
    P: Platform + 'l,
    D: Disk,
    C: Connect<D>,
    T: Datagrams<'a>,
    S: Store,
    L: WatermarkLog,
    R: HoldSource + HoldRecords,
    K: ControlPlane,
    X: Devices<D, T>,
{
    let left = Cell::new(None);
    let stopping = |held: Held<'s, 'a, 'm, P, D, T>| {
        let stopped = stop(held, devices);
        let proven = stopped.stuck.is_empty();
        left.set(Some(stopped));
        proven.then_some(()).ok_or(())
    };
    let ending = incarnate(
        gates,
        composition,
        now_us,
        (vet, lane, opened, |_| false),
        hook,
        stopping,
        park,
    );
    let Ending {
        exit,
        role,
        left: parked,
        open,
        refusal,
        fallback,
        unpublished,
        stopped,
        client,
        unreceived,
        counted,
        passes,
    } = ending;
    let (stopped, port, proof, stuck) = match (stopped, left.take()) {
        (Stopped::Custody(stopped), Some(Left { port, proof, stuck })) => {
            let port = port.map(Handed::Port);
            (Stopped::Custody(stopped), port, proof, stuck)
        }
        (Stopped::Custody(stopped), None) => (Stopped::Custody(stopped), None, None, Vec::new()),
        (Stopped::Nothing(transport), _) => {
            let leased = devices.unconnected();
            let stopped = leased.map(|disk| devices.driver(disk)).transpose();
            let (proof, stuck) = match stopped {
                Ok(proof) => (proof, Vec::new()),
                Err(cause) => (None, vec![Stuck::at(Place::Driver, Some(cause))]),
            };
            let port = Some(Handed::Transport(transport));
            (Stopped::Nothing(()), port, proof, stuck)
        }
    };
    Ended {
        ending: Ending {
            passes,
            counted,
            unreceived,
            exit,
            role,
            left: parked,
            open,
            refusal,
            fallback,
            unpublished,
            stopped,
            client,
        },
        port,
        proof,
        stuck,
    }
}

impl<'b, 'e> From<Handed<Burst<'b, EnaPort<'e>>, EnaPort<'e>>> for Returned<'b, 'e> {
    fn from(handed: Handed<Burst<'b, EnaPort<'e>>, EnaPort<'e>>) -> Self {
        match handed {
            Handed::Transport(transport) => Self::Transport(transport),
            Handed::Port(port) => Self::Port(port),
        }
    }
}

#[cfg(test)]
#[path = "range_tenure_tests.rs"]
mod tests;
