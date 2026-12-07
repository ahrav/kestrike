//! Declarations of Quint runs. A projection yields cases only when every declaration passes validation.

mod case;
mod projection;
mod settings;
pub mod standbys;

#[cfg(test)]
mod case_tests;
#[cfg(test)]
mod recorded_tests;

pub use case::{Case, CaseFields, Command, Depth, Expected, Refusal};
pub use projection::{Mutant, Mutants, Projection, projection_cases};
pub use settings::{ProjectionSettings, Settings};
