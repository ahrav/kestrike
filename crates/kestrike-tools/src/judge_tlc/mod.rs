//! On Linux, the TLC judge pins the TLC installation of a lane run and credits a profile of TLA+ cases
//! only where the runner reached every declared outcome. [`run`] serves its six commands. Each
//! function reports a failure as a [`crate::genmc::refusal::Error`], and the judge's own refusals carry
//! the code of their verdict.

#[cfg(target_os = "linux")]
mod case;
#[cfg(target_os = "linux")]
mod command;
#[cfg(target_os = "linux")]
mod contract;
#[cfg(target_os = "linux")]
mod derive;
#[cfg(target_os = "linux")]
mod identity;
#[cfg(target_os = "linux")]
mod installed;
#[cfg(target_os = "linux")]
mod pins;
#[cfg(target_os = "linux")]
mod registry;
#[cfg(target_os = "linux")]
mod report;
#[cfg(target_os = "linux")]
mod run;
#[cfg(target_os = "linux")]
mod spans;

#[cfg(target_os = "linux")]
pub use case::{Judged, evidence_rules};
#[cfg(target_os = "linux")]
pub use command::{GIT_REVISION_SECONDS, run};
#[cfg(target_os = "linux")]
pub use contract::{Basis, contract, profile_cases, static_contract};
#[cfg(target_os = "linux")]
pub use derive::{Credited, Judgment, derive, judgment};
#[cfg(target_os = "linux")]
pub use identity::{JAR_BOUND, JAVA_VERSION_SECONDS, identity};
#[cfg(target_os = "linux")]
pub use installed::{BANNER, DeclaredJar, JarRegistry, held_jar, installed, jar_registry};
#[cfg(target_os = "linux")]
pub use pins::pins;
#[cfg(target_os = "linux")]
pub use registry::{
    Kind, Model, NESTING_BOUND, READ_BOUND, REGISTRY, check_entries, entry, is_model,
    model_digests, model_files, read_json, registry, section,
};
#[cfg(target_os = "linux")]
pub use report::span_report;
#[cfg(target_os = "linux")]
pub use run::{JAR, OUTPUT, Run, command_rules, digests, identity_rules};
#[cfg(target_os = "linux")]
pub use spans::unreached;
