//! Quint case declarations and family dispatch. Lookup follows family names; generation follows module
//! order. A projection yields cases only when every declaration passes validation.
//!
//! The recorded names identify the runner by its blob. A change confined to a family module can leave
//! its recording stale until registration brings that family's generated names into the comparison.

mod allowance;
mod board;
#[cfg(target_os = "linux")]
pub mod bridge;
mod burst;
mod capture;
mod case;
mod claims;
#[cfg(target_os = "linux")]
pub mod command;
mod coverage;
mod creation;
mod custody;
mod dispatch;
pub mod endbind;
mod episode;
mod escrow;
pub(crate) mod extent;
pub mod fill;
pub mod forms;
mod gate;
mod grace;
mod identity;
mod join;
mod judge;
mod keyops;
#[cfg(target_os = "linux")]
pub mod listing;
mod lookup;
mod loss;
mod marklog;
mod mempool;
mod mint;
mod overlap;
mod parked;
pub(crate) mod pool;
mod prefix;
mod preserve;
mod projection;
pub mod put;
pub(crate) mod read;
mod reclaim;
mod register;
mod report;
#[cfg(target_os = "linux")]
mod run;
mod run_table;
mod saturation;
mod session;
mod session_argv;
mod session_cases;
mod settings;
mod settle;
pub mod standbys;
#[cfg_attr(not(test), expect(dead_code))]
mod suffix;
pub mod tenure;
mod traces;
pub(crate) mod visit;
mod watchdog;
mod watermark;
mod window;

#[cfg(test)]
mod case_tests;
#[cfg(test)]
mod forms_tests;
#[cfg(test)]
mod names_tests;
#[cfg(test)]
mod recorded_tests;
#[cfg(test)]
mod session_tests;
#[cfg(test)]
mod sweep_tests;

pub use case::{Case, CaseFields, Command, Depth, Expected, Refusal};
#[cfg(target_os = "linux")]
pub use command::{End, RunCase};
pub use dispatch::{DISPATCH, Dispatch, Family, InputTexts, LoadedCases};
pub use judge::{REPLAY_TRACES, Refused, SessionModel, judge, model_actions};
pub(crate) use loss::{REPLAY_STYLE as LOSS_REPLAY_STYLE, replay_jobs as loss_replay_jobs};
pub use projection::{Mutant, Mutants, Projection, projection_cases};
pub use run_table::RUN_TABLE;
pub use settings::{ProjectionSettings, Settings};
pub(crate) use traces::LIMIT as FIXTURE_LIMIT;
pub use traces::{Declaration, Trace, Traces, verify_fixtures};
