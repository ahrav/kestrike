//! The rules that read a game-day package for GD-2: a file's bytes, strict JSON, the layout's schemas, the
//! package, GD-2's catalog entry and the reach's conditions before the stop. The evidence layout is
//! stated in the section "The evidence layout, the rules and the record" of `docs/agents/ci.md`. A caller checks the package, reads the roles mark against the names the
//! package gives, and then reads the reach's conditions from the two.
//!
//! Each of those rules returns a value or a [`Refusal`] that holds the judge's sentence; where several
//! refusals apply, the rule returns the one the judge raises first.
//!
//! The six GD-2 rules that read a window ([`no_volume_created`], [`standby_again`], [`origin_load`],
//! [`witness_first_hit`], [`no_origin_before_hit`] and [`no_replacement_receipt`]) each take the cut
//! evidence and the facts of one reading, both drawn from the rows of one evidence by [`reading`], and
//! give what [`found_or_held`] gives: the result, its detail and whether the condition meets the rule's
//! guardrail. Each panics on the inputs its doc comment
//! names. The caller reads the reach, the observations the package names outside its world and whether
//! each collection covers the span its rule asks for, and calls a rule only where the rule is graded.

mod catalog;
mod constants;
mod evidence;
mod exact;
mod facts;
mod judge;
mod layout;
mod listing;
mod order;
mod package;
mod parse;
mod reach;
mod read;
mod record;
mod refusal;
mod schema;
mod seal;
#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod version_controls;
mod version_rules;
mod window;
#[cfg(test)]
mod window_controls;

pub use crate::decimal::Decimal;
pub use catalog::gd2_entry;
pub(crate) use constants::PACKAGE;
pub use constants::{CATALOG, FILE_LIMIT, PROFILES, TBD};
pub use evidence::{
    Evidence, admit, collected, layout_of, load_evidence, package_of, read_evidence,
};
pub use exact::{exact, shown};
pub use facts::{
    BUDGETS, Budget, Facts, History, Observed, Reach, Reading, RuleResult, Word, bounds,
    found_or_held, in_run, inside, observed, placed, reach, reading, takeover_write,
};
pub use judge::{InputRefusal, Unfound, encode, judge, package_digest, parse_input};
pub use layout::{LAYOUT, REQUEST, VERSION, VERSION_FIELDS, layout};
pub use listing::{entries, open_dir};
pub use order::{ends_observation, later, must_be_sealed, ordered};
pub use package::{FleetBounds, check_package};
pub use parse::{decode, parsed};
pub use reach::roles_reach;
pub use read::{ReadError, read_file};
pub(crate) use read::{SyncSteps, read_file_with};
pub use record::{
    Command, FileId, RecordFiles, Standing, Target, Unrecorded, check_target, command,
    link_outcome, run, unknown_outcome, write_record,
};
pub use refusal::{Refusal, need};
pub(crate) use schema::calendar;
pub use schema::{Each, Names, Scalar, Schema, conform, encodable, finite};
pub use version_rules::{
    changes_hands_once, no_generation_change, one_owner_per_tenure, others_keep_owner, takeover,
};
pub use window::{
    no_origin_before_hit, no_replacement_receipt, no_volume_created, origin_load, standby_again,
    witness_first_hit,
};
