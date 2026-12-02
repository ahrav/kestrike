//! A recorded single-reach mapping can permit a bound soak run to proceed without reservation limits.

use std::path::Path;

use super::bound::{
    COMMANDS, HUGEPAGE, OperatorInputError, Read, count, number, operator_reservations,
};
use crate::bind::{DeviceKind, NvmeBinding};
use crate::failover::records::Reach;
use crate::failover::single_reach::SingleReachCheck;
use crate::storage::device::{Exclusion, exclusion};
use crate::storage::{OpenReason, ReservationLimits};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Refused {
    pub(super) kind: DeviceKind,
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
            kind: nvme.kind,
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
    operator_inputs(read, || recorded_exclusion(mappings))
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
    let registrants = count(read, "KESTRIKE_N_REG")?;
    let report = number(read, "KESTRIKE_T_REPORT")?;
    let limits = ReservationLimits::new(registrants, COMMANDS, report, 1).map_err(|error| {
        OperatorInputError::Invalid(match error {
            crate::storage::ReservationLimitsError::Registrants => "KESTRIKE_N_REG",
            crate::storage::ReservationLimitsError::Commands => "KESTRIKE_N_RESV",
            crate::storage::ReservationLimitsError::Deadline => "KESTRIKE_T_REPORT",
        })
    })?;
    match limits.report_bytes() as usize > HUGEPAGE.bytes() {
        true => Err(OperatorInputError::Invalid("KESTRIKE_N_REG")),
        false => Ok(()),
    }
}

pub(super) fn recorded_exclusion(mappings: &Path) -> Option<Exclusion> {
    let nvme = crate::bind::Mappings::read_regular(mappings).ok()?.nvme?;
    exclusion(nvme.kind.name(), nvme.pci)
}

#[cfg(test)]
#[path = "policy_tests.rs"]
pub(super) mod tests;
