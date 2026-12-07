//! Quint case declarations and family dispatch. Lookup follows family names; generation follows module
//! order. A projection yields cases only when every declaration passes validation.
//!
//! The recorded names identify the runner by its blob. A change confined to a family module can leave
//! its recording stale until registration brings that family's generated names into the comparison.

mod case;
mod dispatch;
pub(crate) mod extent;
pub mod forms;
pub(crate) mod pool;
mod projection;
mod settings;
pub(crate) mod visit;

#[cfg(test)]
mod case_tests;
#[cfg(test)]
mod forms_tests;
#[cfg(test)]
mod names_tests;
#[cfg(test)]
mod recorded_tests;

pub use case::{Case, CaseFields, Command, Depth, Expected, Refusal};
pub use dispatch::{DISPATCH, Dispatch, Family, InputTexts, LoadedCases};
pub use projection::{Mutant, Mutants, Projection, projection_cases};
pub use settings::{ProjectionSettings, Settings};
