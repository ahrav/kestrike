//! The model-links registry and the check of its rows. The registry's reader builds on every target:
//! `input_paths` names the registry and each file it cites, which the pre-push hook takes among the
//! paths whose change selects the links check at a pushed tip. `check` and the readers of a cited
//! file and of a model's `Next` build on Linux alone.

#[cfg(target_os = "linux")]
mod anchor;
#[cfg(target_os = "linux")]
mod check;
#[cfg(target_os = "linux")]
mod next;
mod registry;

#[cfg(target_os = "linux")]
pub use check::{Outcome, check};
#[cfg(target_os = "linux")]
pub(crate) use registry::beneath;
pub(crate) use registry::{REGISTRY, input_paths};

#[cfg(all(test, target_os = "linux"))]
#[path = "../links_tests.rs"]
mod tests;
