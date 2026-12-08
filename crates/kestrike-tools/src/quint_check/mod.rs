//! Quint case declarations and family dispatch. Lookup follows family names; generation follows module
//! order. A projection yields cases only when every declaration passes validation.
//!
//! The recorded names identify the runner by its blob. A change confined to a family module can leave
//! its recording stale until registration brings that family's generated names into the comparison.

#[cfg(target_os = "linux")]
pub mod bridge;
mod case;
mod dispatch;
pub mod forms;
mod projection;
mod run_table;
mod session;
mod session_argv;
mod session_cases;
mod settings;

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

pub use case::{Case, CaseFields, Command, Depth, Expected, Refusal};
pub use dispatch::{DISPATCH, Dispatch, Family, InputTexts, LoadedCases};
pub use projection::{Mutant, Mutants, Projection, projection_cases};
pub use run_table::RUN_TABLE;
pub use settings::{ProjectionSettings, Settings};
