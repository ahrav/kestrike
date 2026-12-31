//! TLC case records, configuration generation, module definitions, mutation kill bases and log readers share one
//! failure type, [`Error`]. The family modules
//! `lifecycle`, `identity`, `recovery`, `device`, `loss_fence` and `reopen` are private, so callers access each
//! family's cases only through [`cases`].
//! [`member`] reads one member of the TLC jar and returns [`Archive`] for each failure.

mod archive;
mod case;
#[cfg(target_os = "linux")]
pub mod command;
mod configuration;
mod definitions;
mod device;
pub(crate) mod documents;
mod error;
mod identity;
mod kill;
mod lifecycle;
mod log;
mod loss_fence;
mod properties;
mod recovery;
mod reopen;
#[cfg(target_os = "linux")]
mod run;
mod second_open;

#[cfg(test)]
pub(crate) mod recorded_support;

pub use archive::{Archive, member};
pub use case::{
    COMPLETED, Case, EXIT_STATUS, PROFILES, Settings, cases, completes, exit_status, killing,
    needs_lasso, tlc_words, violation,
};
#[cfg(target_os = "linux")]
pub(crate) use configuration::configuration_from_text;
pub use configuration::{
    CHECKED, CONFIG_KEYWORDS, Checked, PRUNING, Statement, checked, configuration, statements,
    unchecked, uncommented, words,
};
pub use definitions::{
    Definition, Definitions, definitions, identifiers, names, reached, safety, unquoted,
};
pub use error::Error;
pub use kill::{kill_basis, module_lines, read_definitions};
pub use log::{
    Location, Section, ends_in_lasso, ends_with, listed, outcomes, parsed, state_counts, steps,
    takes_step, uncovered,
};
#[cfg(target_os = "linux")]
pub use run::{RunFailure, run_case};
#[cfg(test)]
pub(crate) use second_open::REFUSED_PAUSE;
#[cfg(target_os = "linux")]
pub(crate) use second_open::put_at_once;
pub(crate) use second_open::{Unwritten, put_all, second_open};
