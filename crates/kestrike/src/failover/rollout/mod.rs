//! [`gate`] admits planned restarts and transfers. [`mod@print`] holds the word `format-set` of the programs
//! beside the inspector, which prints a build's declared [`FormatSet`], and reads a file of such sets.
//! [`builds`] holds the codec of the entry a build leaves of itself in the zone's table and of the origin of
//! a table's list of entries, and [`capture`] the capture of a table that such a list is read from.

pub mod builds;
pub mod capture;
pub mod formats;
pub mod gate;
pub mod grade;
pub mod print;

pub use formats::{Family, FormatRefusal, FormatSet, Versions, compatible};
pub use gate::{
    ABANDONED_MAX, Abandoned, Action, ActionKind, Authorization, Bounds, BoundsError, Canary,
    Command, Decision, Detail, Flight, Gate, GateReading, Handover, HostFact, Inputs, Installed,
    Kept, MAX_KEPT, Member, Members, MoveId, Moving, Observation, Order, Reason, RebuildError,
    Release, ShardFact, State, TickOutcome, Wave, cancel_identity, published, room,
};
pub use grade::{Grade, grade};

#[cfg(test)]
#[path = "../rollout_tests/mod.rs"]
pub(crate) mod tests;
