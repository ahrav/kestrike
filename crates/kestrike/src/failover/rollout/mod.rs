//! [`gate`] admits planned restarts and transfers. [`mod@print`] holds the word `format-set` of the programs
//! beside the inspector, which prints a build's declared [`FormatSet`], and reads a file of such sets.

pub mod formats;
pub mod gate;
pub mod grade;
pub mod print;

pub use formats::{Family, FormatRefusal, FormatSet, Versions, compatible};
pub use gate::{
    Action, ActionKind, Authorization, Bounds, BoundsError, Canary, Command, Decision, Detail,
    Flight, Gate, Handover, HostFact, Inputs, Kept, MAX_KEPT, Member, Members, MoveId, Moving,
    Observation, Reason, RebuildError, Release, ShardFact, State, TickOutcome, Wave, room,
};
pub use grade::{Grade, grade};

#[cfg(test)]
#[path = "../rollout_tests/mod.rs"]
pub(crate) mod tests;
