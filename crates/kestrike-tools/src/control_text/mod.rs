//! Test ids select module scopes by the declarations reachable from each crate root, from a
//! package's first root alone, from its binary root alone, or from the root of one integration
//! target. The tools crate's
//! build script declares that crate's tool modules and cases, and `generated` reads them by the
//! script's rule.

mod cases;
mod cfg;
#[cfg(test)]
mod cfg_tests;
mod declarations;
mod generated;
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

pub use cfg::{Formula, Refusal, cfg_formula, cfg_truth, cfg_weigh};
pub(crate) use generated::spliced;
pub(crate) use items::listed_name;
pub use reader::{Reader, control_text, declares_test};
pub(crate) use roots::{placed_root, source_root};
pub(crate) use walk::{Declared, Input, gated_listing_walk};
pub use walk::{Gate, Scope, Start, module_scopes};

pub(crate) fn name_of(written: &str) -> String {
    cfg::name_of(written)
}

pub(crate) fn word_of(name: &str) -> &str {
    cfg::word_of(name)
}
