//! The binary's start of the service and the two names of the setting (ACT-SETTING in `act`).

use std::io;

use kestrike::failover::zone_loop::sources::{InstanceSource, VolumeSource};
use kestrike::storage::store::dynamo::Exchange;
use kestrike_aws::CallFaults;

use crate::config::Service;
use crate::run::{self, Exit};
use crate::sources::Refused;

/// Whether this build was made under the lab cfg, the one build that compiles the acting start.
pub const LAB: bool = cfg!(kestrike_lab);

/// The configuration member that asks the service to act (ACT-SETTING).
pub const SETTING: &str = "lab_acts";

/// Runs the zone `service` configures, as the binary does: the acting start of a lab build where the
/// configuration holds the setting (ACT-SETTING), and `run::serve`, the planner, in every other case.
pub fn serve<X, F, I, V>(
    service: &Service,
    table: impl FnOnce() -> Result<(X, F), String>,
    instances: I,
    volumes: V,
    clock: impl FnMut() -> io::Result<u64>,
    wall: impl FnMut() -> u64,
) -> Exit
where
    X: Exchange,
    F: FnMut() -> Option<CallFaults>,
    I: InstanceSource + Refused,
    V: VolumeSource + Refused,
{
    #[cfg(kestrike_lab)]
    if let Some(files) = service.lab_acts() {
        return super::lab::started(service, files, table, (instances, volumes), clock, wall);
    }
    run::serve(service, table, instances, volumes, clock, wall)
}
