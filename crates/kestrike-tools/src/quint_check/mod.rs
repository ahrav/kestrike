//! Quint case declarations and family dispatch. Lookup follows family names; generation follows module
//! order. A projection yields cases only when every declaration passes validation.
//!
//! The recorded names identify the runner by its blob. A change confined to a family module can leave
//! its recording stale until registration brings that family's generated names into the comparison.

mod allowance;
mod binder;
mod board;
mod burst;
mod capture;
mod case;
mod claims;
mod custody;
mod detect_route;
mod dispatch;
pub mod endbind;
mod escrow;
pub mod forms;
mod gate;
mod grace;
mod judge;
mod lookup;
mod loss;
mod marklog;
mod mempool;
mod projection;
mod reclaim;
mod register;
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
mod watchdog;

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

pub(crate) use binder::{fixture_recipes as binder_recipes, trace_case as binder_trace_case};
pub use case::{Case, CaseFields, Command, Depth, Expected, Refusal};
pub(crate) use detect_route::{
    Recipes, fixture_recipes as detect_route_recipes, trace_case as detect_route_trace_case,
    witness_recipes as detect_witness_recipes,
};
pub use dispatch::{DISPATCH, Dispatch, Family, InputTexts, LoadedCases};
pub use judge::{REPLAY_TRACES, Refused, SessionModel, judge, model_actions};
pub use projection::{Mutant, Mutants, Projection, projection_cases};
pub use settings::{ProjectionSettings, Settings};
pub use traces::{Declaration, Trace, Traces, verify_fixtures};
