//! On Linux, the TLC judge reads JSON, the registry and the committed models, and checks the registry's
//! `cases` map. Each function reports a failure as a [`crate::genmc::refusal::Error`], and the judge's
//! own refusals are tool failures.

#[cfg(target_os = "linux")]
mod contract;
#[cfg(target_os = "linux")]
mod registry;
#[cfg(target_os = "linux")]
mod report;
#[cfg(target_os = "linux")]
mod spans;

#[cfg(target_os = "linux")]
pub use contract::{Basis, contract, profile_cases, static_contract};
#[cfg(target_os = "linux")]
pub use registry::{
    Kind, Model, NESTING_BOUND, READ_BOUND, REGISTRY, check_entries, entry, model_digests,
    model_files, read_json, registry, section,
};
#[cfg(target_os = "linux")]
pub use report::span_report;
#[cfg(target_os = "linux")]
pub use spans::unreached;
