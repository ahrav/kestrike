//! [`gate`] admits planned restarts and transfers.

pub mod formats;
pub mod gate;
pub mod grade;

pub use formats::{Family, FormatRefusal, FormatSet, Versions, compatible};
pub use gate::{
    Action, ActionKind, Authorization, Bounds, BoundsError, Canary, Command, Decision, Detail,
    Flight, Gate, Handover, HostFact, Inputs, Kept, MAX_KEPT, Member, Members, MoveId, Moving,
    Observation, Order, Reason, RebuildError, Release, ShardFact, State, TickOutcome, Wave,
    cancel_identity, room,
};
pub use grade::{Grade, grade};

#[cfg(test)]
#[path = "../rollout_tests/mod.rs"]
pub(crate) mod tests;
