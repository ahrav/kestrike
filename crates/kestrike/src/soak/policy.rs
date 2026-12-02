//! The bound soak run opens its store only for a mapped device of [`Reach::Shared`] reach and requires both
//! reservation inputs for every device kind.

use std::path::Path;

use super::bound::{OperatorInputError, operator_reservations};
use crate::bind::{DeviceKind, NvmeBinding};
use crate::failover::records::Reach;
use crate::failover::single_reach::SingleReachCheck;
use crate::storage::{OpenReason, ReservationLimits};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Refused {
    pub(super) kind: DeviceKind,
    pub(super) code: OpenReason,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the mappings record kind {} on single reach, whose store the soak does not open: {}",
            self.kind, self.code
        )
    }
}

pub(super) fn admitted(
    nvme: &NvmeBinding,
    reach: Reach,
    _reservations: Option<ReservationLimits>,
) -> Result<(), Refused> {
    if reach == Reach::Shared || simulated_entry() {
        return Ok(());
    }
    Err(Refused {
        kind: nvme.kind,
        code: OpenReason::SingleReach(SingleReachCheck::Reach(reach)),
    })
}

/// `reservation_inputs` uses operator-supplied limits for every `DeviceKind` and propagates the first
/// `OperatorInputError` from `operator_reservations`.
pub(super) fn reservation_inputs(
    read: impl Fn(&'static str) -> Result<String, OperatorInputError>,
    _mappings: &Path,
) -> Result<Option<ReservationLimits>, OperatorInputError> {
    operator_reservations(read).map(Some)
}

#[cfg(not(test))]
const fn simulated_entry() -> bool {
    false
}

#[cfg(test)]
fn simulated_entry() -> bool {
    tests::SIMULATED.get()
}

#[cfg(test)]
#[path = "policy_tests.rs"]
pub(super) mod tests;
