//! The storage limits that the second host's enrolled pair states. The product's standby states them in its enrollment, and
//! the first host's owner compares them with its own storage's ahead of a transfer.
//!
//! SAME-SIZING: the limits are read off a storage that the gated sizing builds from the exercise, as the second host's own
//! start builds its storage from the same words. The storage is dropped ahead of the first host's tenure.

use super::super::super::cell::commands::admitted_workload;
use super::super::super::cell::exercise::Exercise;
use super::super::super::cell::tools::sha256_of;
use super::super::commands::carried;
use super::super::instants::Given;
use super::super::sizing::{self, Pattern, Wide};
use crate::bind::DeviceKind;
use crate::failover::records::StatedLimits;
use crate::storage::device::kind_block_write;

/// The limits of a second host that starts with the words of `exercise`.
///
/// # Errors
///
/// The refusal of the sizing, which the owner's own start would give as well.
pub(super) fn stated(exercise: &Exercise) -> Result<StatedLimits, String> {
    let workload = admitted_workload(exercise)?;
    let (_, shape) = exercise.shaped(&workload, None)?;
    let shape = sizing::kinded(shape)?;
    let sha256 = sha256_of(&workload);
    let (pattern, width) = carried(exercise, &sha256, &Given::default(), None)?;
    let wide = Wide {
        shape: &shape,
        width,
        cut: None,
    };
    limits_of(&wide, pattern)
}

/// The limits of the storage of `wide` under `pattern`, admitted, for a volume of the kind that the cell binds.
pub(super) fn limits_of(wide: &Wide<'_>, pattern: Pattern) -> Result<StatedLimits, String> {
    let sized = sizing::sized(wide, pattern, &wide.bounds())?;
    let storage = sizing::storage(wide, pattern, &sized.layout)?;
    let encoding =
        kind_block_write(DeviceKind::Ebs).ok_or("the volume's kind has no block write")?;
    let limits = storage.stated_limits(encoding);
    let limits = limits.ok_or("the sized storage states no limits")?;
    Ok(StatedLimits {
        admitted: true,
        ..limits
    })
}
