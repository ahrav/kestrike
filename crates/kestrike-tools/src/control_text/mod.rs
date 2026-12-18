//! Test ids select module scopes by the declarations reachable from each crate root, from a
//! package's library root alone, from its binary root alone, from the root of one integration
//! target, or from the root of a target at another file of `src`. The tools crate's
//! build script declares that crate's tool modules and cases, and `generated` reads them by the
//! script's rule.
//!
//! A strict lookup reads one target through one selected root. It holds a closed list of forms
//! that it reads as the build reads them, and it refuses a form outside the list: a file or a
//! module on the way that it cannot read with the file's path, and a declaration that it
//! cannot read by refusing the cited name for its target. It takes no neighbouring file, no
//! other spelling and no other declaration in its place. The lenient walk, the library
//! holder's read through it and a citation with no placed origin search more widely, and their
//! answer names no exact target.
//!
//! No admission of the receipt verifier rests on such an answer. The verifier reads a holder
//! at its crate's library, and a citation that no list places, by a strict lookup, or it
//! refuses the citation. The lenient walk answers two reports alone, the tool
//! `classify-atomics` and the verifier's bulk check of witness sources, and neither decides
//! an admission.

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
pub(crate) use declarations::inner_attributes;
pub(crate) use generated::{attributed, spliced};
pub(crate) use items::{body_opens_inner, listed_name, live_text};
pub use reader::{Reader, control_text, declares_test};
pub(crate) use roots::{Root, Siblings, placed_root, source_root};
pub(crate) use walk::{Declared, Input, gated_listing_walk};
pub use walk::{Gate, Scope, Start, module_scopes};

pub(crate) fn name_of(written: &str) -> String {
    cfg::name_of(written)
}

pub(crate) fn word_of(name: &str) -> &str {
    cfg::word_of(name)
}
