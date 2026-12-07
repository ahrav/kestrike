//! The TLC judge reads the registry and the committed models and checks the registry's `cases` map.

#[cfg(target_os = "linux")]
mod registry;

#[cfg(target_os = "linux")]
pub use registry::{
    Kind, Model, READ_BOUND, REGISTRY, check_entries, entry, model_digests, model_files, read_json,
    registry, section,
};
