//! Quint case declarations and family dispatch. Lookup follows family names; generation follows module
//! order. A projection yields cases only when every declaration passes validation.

mod allowance;
mod binder;
mod board;
mod burst;
pub(crate) mod capture;
mod case;
mod claims;
#[cfg(target_os = "linux")]
pub mod command;
#[cfg(target_os = "linux")]
pub mod compiled;
pub(crate) mod coverage;
pub(crate) mod creation;
mod custody;
mod detect_route;
mod dispatch;
pub(crate) mod displaced;
pub mod endbind;
mod episode;
mod escrow;
pub(crate) mod extent;
pub mod fill;
mod following;
pub mod forms;
mod gate;
mod grace;
mod identity;
pub(crate) mod join;
mod judge;
pub(crate) mod keyops;
#[cfg(target_os = "linux")]
pub mod listing;
mod lookup;
mod loss;
mod marklog;
mod mempool;
mod mint;
mod overlap;
mod parked;
mod payload;
pub(crate) mod pool;
pub(crate) mod prefix;
pub(crate) mod preserve;
mod projection;
pub mod put;
pub(crate) mod read;
mod reclaim;
mod register;
mod report;
mod rewrite;
#[cfg(target_os = "linux")]
mod run;
mod run_table;
pub(crate) mod saturation;
pub(crate) mod session;
pub(crate) mod session_argv;
mod session_cases;
mod settings;
mod settle;
mod shell;
pub(crate) mod siblings;
pub mod standbys;
mod starting;
#[cfg(target_os = "linux")]
mod stepped;
pub(crate) mod suffix;
mod tail;
mod tails;
pub mod tenure;
mod traces;
pub(crate) mod visit;
mod watchdog;
mod watermark;
mod window;

#[cfg(test)]
mod case_tests;
#[cfg(test)]
mod detect_witness_recorded_tests;
#[cfg(test)]
mod forms_tests;
#[cfg(test)]
pub(crate) mod names_tests;
#[cfg(test)]
mod recorded_tests;
#[cfg(test)]
mod session_tests;
#[cfg(test)]
mod sweep_tests;

pub(crate) use binder::{fixture_recipes as binder_recipes, trace_case as binder_trace_case};
pub use case::{Case, CaseFields, Command, Depth, Expected, Refusal};
#[cfg(target_os = "linux")]
pub use command::{End, RunCase};
pub(crate) use detect_route::{
    Recipes, fixture_model as detect_route_fixture_model, fixture_recipes as detect_route_recipes,
    trace_case as detect_route_trace_case, witness_recipes as detect_witness_recipes,
};
#[cfg(target_os = "linux")]
pub(crate) use dispatch::read_model;
pub use dispatch::{DISPATCH, Dispatch, Family, InputTexts, LoadedCases};
pub use judge::{REPLAY_TRACES, Refused, SessionModel, judge, model_actions};
pub(crate) use loss::{REPLAY_STYLE as LOSS_REPLAY_STYLE, replay_jobs as loss_replay_jobs};
pub use projection::{Mutant, Mutants, Projection, projection_cases};
pub use run_table::RUN_TABLE;
pub use settings::{ProjectionSettings, Settings};
pub(crate) use traces::LIMIT as FIXTURE_LIMIT;
#[cfg(target_os = "linux")]
pub(crate) use traces::first_module;
pub use traces::{Declaration, Source, Trace, Traces, verify_fixtures};
