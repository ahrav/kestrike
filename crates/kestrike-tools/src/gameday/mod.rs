//! The rules that read a game-day package for GD-2: a file's bytes, strict JSON, the layout's schemas, the
//! package, GD-2's catalog entry and the reach's conditions before the stop. The evidence layout is
//! stated in the section "The evidence layout, the rules and the record" of `docs/agents/ci.md`. A caller checks the package, reads the roles mark against the names the
//! package gives, and then reads the reach's conditions from the two.
//!
//! The judge passes evidence from [`load_evidence`] to [`reading`], which returns the evidence cut at the
//! end of observation, the budgets, the facts, and the reach. The reach reads the evidence as loaded.
//!
//! Each rule returns a value or a [`Refusal`] that holds the judge's sentence; where several refusals
//! apply, the rule returns the one the judge raises first.

mod catalog;
mod constants;
mod evidence;
mod exact;
mod facts;
mod layout;
mod listing;
mod order;
mod package;
mod parse;
mod reach;
mod read;
mod refusal;
mod schema;
mod seal;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod version_controls;
mod version_rules;

pub use crate::decimal::Decimal;
pub use catalog::gd2_entry;
pub use constants::{CATALOG, FILE_LIMIT, TBD};
pub use evidence::{
    Evidence, admit, collected, layout_of, load_evidence, package_of, read_evidence,
};
pub use exact::{exact, shown};
pub use facts::{
    BUDGETS, Budget, Facts, History, Observed, Reach, Reading, Verdict, Word, bounds,
    found_or_held, in_run, inside, observed, placed, reach, reading, takeover_write,
};
pub use layout::{LAYOUT, REQUEST, VERSION, VERSION_FIELDS, layout};
pub use listing::{entries, open_dir};
pub use order::{ends_observation, later, ordered};
pub use package::{FleetBounds, check_package};
pub use parse::{decode, parsed};
pub use reach::roles_reach;
pub(crate) use read::read_file_with;
pub use read::{ReadError, read_file};
pub use refusal::{Refusal, need};
pub use schema::{Each, Names, Scalar, Schema, conform, encodable, finite};
pub use version_rules::{
    changes_hands_once, no_generation_change, one_owner_per_tenure, others_keep_owner, takeover,
};
