//! A GenMC case build compiles the kernel package's files and the production files they include via
//! `#[path]`; [`sources::package_sources`] lists those files.

pub mod case;
pub mod command;
pub mod configuration;
pub mod correspondence;
pub mod evidence;
#[cfg(target_os = "linux")]
pub mod identity;
pub mod input;
#[cfg(target_os = "linux")]
pub mod judgment;
pub mod names;
pub mod profile;
pub mod refusal;
pub mod sources;
pub mod transcription;

pub use names::{check_names, is_case_name, name_refusal};
pub use sources::{
    INCLUDED, WALK_DEPTH, bodies, body_spans, code, is_file, lexeme_text, no_nul, normalized,
    package_sources, read_decoded, read_text, under_target, walk,
};
