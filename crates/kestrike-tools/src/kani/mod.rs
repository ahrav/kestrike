//! The Kani judge's library code.

#[cfg(target_os = "linux")]
mod surface;

#[cfg(all(test, target_os = "linux"))]
mod surface_tests;

#[cfg(target_os = "linux")]
pub use surface::{COMPILED, GIT_SECONDS, MANIFESTS, compiled_sources};
