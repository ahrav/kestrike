//! A recorded single-reach mapping can exempt a bound soak run from reservation limits. The first read of the
//! mappings runs before the owner lock and opens the file only in a state directory the owner lock admits;
//! [`admitted`] checks the mapping again under the lock.

use std::path::Path;

use super::bound::{
    COMMANDS, OperatorInputError, Read, count, number, operator_reservations, reservation_limits,
    state_directory,
};
use crate::bind::{Host, NvmeBinding};
use crate::failover::records::Reach;
use crate::failover::single_reach::SingleReachCheck;
use crate::storage::device::{Exclusion, exclusion};
use crate::storage::{OpenReason, ReservationLimits};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Refused {
    pub(super) kind: &'static str,
    pub(super) reach: Reach,
    pub(super) code: OpenReason,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the mappings record kind {} of {:?} reach, read as single reach outside the owner lock: {}",
            self.kind, self.reach, self.code
        )
    }
}

pub(super) fn admitted(
    nvme: &NvmeBinding,
    reach: Reach,
    reservations: Option<ReservationLimits>,
) -> Result<(), Refused> {
    let reserves = exclusion(nvme.kind.name(), nvme.pci) == Some(Exclusion::Reservations);
    if reservations.is_none() && reserves {
        return Err(Refused {
            kind: nvme.kind.name(),
            reach,
            code: OpenReason::SingleReach(SingleReachCheck::Reach(reach)),
        });
    }
    Ok(())
}

pub(super) fn reservation_inputs(
    read: impl Fn(&'static str) -> Result<String, OperatorInputError>,
    mappings: &Path,
) -> Result<Option<ReservationLimits>, OperatorInputError> {
    operator_inputs(read, || recorded_exclusion(&Host::system(), mappings))
}

/// `operator_inputs` calls `recorded` only when `operator_reservations` fails and either `commands_pass` or
/// `deadline_passes` returns false.
pub(super) fn operator_inputs(
    read: impl Fn(&'static str) -> Result<String, OperatorInputError>,
    recorded: impl FnOnce() -> Option<Exclusion>,
) -> Result<Option<ReservationLimits>, OperatorInputError> {
    let baseline = operator_reservations(&read);
    let read: Read<'_> = &read;
    if baseline.is_ok()
        || (commands_pass(read) && deadline_passes(read))
        || !matches!(recorded(), Some(Exclusion::SingleReach(_)))
    {
        return baseline.map(Some);
    }
    single_reach_inputs(read).map(|()| None)
}

fn commands_pass(read: Read<'_>) -> bool {
    count(read, "KESTRIKE_N_RESV").is_ok_and(|commands| commands == COMMANDS)
}

fn deadline_passes(read: Read<'_>) -> bool {
    number(read, "KESTRIKE_T_PA").is_ok_and(|timeout| timeout > 0)
}

fn single_reach_inputs(read: Read<'_>) -> Result<(), OperatorInputError> {
    reservation_limits(
        count(read, "KESTRIKE_N_REG")?,
        COMMANDS,
        (number(read, "KESTRIKE_T_REPORT")?, 1),
        "KESTRIKE_T_REPORT",
    )
    .map(drop)
}

/// Returns the ownership mechanism of the volume `mappings` records. The read runs before the owner lock, from the
/// canonical state directory [`state_directory`] returns. The result is `None` when the state-directory rule
/// rejects the path before the read opens the file, when parsing fails or the file records an empty volume slot,
/// and when [`exclusion`] returns `None` for the recorded kind and PCI identity.
pub(super) fn recorded_exclusion(host: &Host, mappings: &Path) -> Option<Exclusion> {
    let state = state_directory(host, mappings).ok()?;
    let nvme = crate::bind::Mappings::read_regular(&state.join("mappings"))
        .ok()?
        .nvme?;
    exclusion(nvme.kind.name(), nvme.pci)
}

#[cfg(test)]
#[path = "policy_tests.rs"]
pub(super) mod tests;
