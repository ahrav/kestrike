//! Test ids select module scopes by the declarations reachable from each crate root.

mod cfg;
#[cfg(test)]
mod cfg_tests;
mod declarations;
#[cfg(test)]
mod item_tests;
mod items;
mod reader;
#[cfg(test)]
pub(crate) mod recorded_tests;
mod roots;
#[cfg(test)]
pub(crate) mod roots_tests;
mod walk;
#[cfg(test)]
mod walk_tests;

pub use cfg::{Formula, Refusal, cfg_formula, cfg_truth};
pub use reader::{Reader, control_text, declares_test};
pub(crate) use roots::crate_roots;
#[cfg(target_os = "linux")]
pub(crate) use roots::readable;
pub(crate) use walk::{Declared, Input, walk};
pub use walk::{Scope, module_scopes};

pub(crate) fn name_of(written: &str) -> String {
    cfg::name_of(written)
}

pub(crate) fn word_of(name: &str) -> &str {
    cfg::word_of(name)
}
