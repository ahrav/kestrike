//! The bound soak run opens its store only for a mapped device of [`Reach::Shared`] reach and requires both
//! reservation inputs for every device kind.

use super::bound::{OperatorInputError, operator_reservations};
use crate::bind::NvmeBinding;
use crate::failover::records::Reach;
use crate::failover::single_reach::SingleReachCheck;
use crate::storage::{OpenReason, ReservationLimits};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Refused {
    pub(super) kind: &'static str,
    pub(super) reach: Reach,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { kind, reach } = self;
        let unruled = match reach {
            Reach::Attached => "which is not ruled supported",
            Reach::Instance | Reach::Shared => "where this kind is not ruled supported",
        };
        let code = OpenReason::SingleReach(SingleReachCheck::Reach(*reach));
        write!(
            f,
            "the mappings record kind {kind} on reach {reach:?}, {unruled}, so the soak opens no store for it: {code}"
        )
    }
}

pub(super) fn admitted(nvme: &NvmeBinding, reach: Reach) -> Result<(), Refused> {
    if reach == Reach::Shared || crate::storage::device::soaks_kind(nvme.kind, nvme.pci) {
        return Ok(());
    }
    Err(Refused {
        kind: nvme.kind.name(),
        reach,
    })
}

/// `reservation_inputs` uses operator-supplied limits for every device kind and propagates the first
/// `OperatorInputError` from `operator_reservations`.
pub(super) fn reservation_inputs(
    read: impl Fn(&'static str) -> Result<String, OperatorInputError>,
) -> Result<Option<ReservationLimits>, OperatorInputError> {
    operator_reservations(read).map(Some)
}

#[cfg(test)]
#[path = "policy_tests.rs"]
pub(super) mod tests;
