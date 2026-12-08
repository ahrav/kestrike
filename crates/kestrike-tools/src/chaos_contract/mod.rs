//! A check appends each finding to its [`Checker`] as a line and continues; a [`Refusal`] ends the
//! check with no verdict.

pub mod checker;
pub mod ledger;
pub mod reads;
pub mod run;
pub mod scenarios;
pub mod values;

pub use checker::{Arguments, Checker};
pub use reads::{EVIDENCE_BOUND, Files, LEDGER_BOUND, Refusal, git, load};
pub use run::{Clock, Run, system_clock};
pub use values::{
    Parameters, Rows, SHA256, Table, as_dict, as_list, digests, get, inside, names, number,
    out_of_range, positive, row_id, rows_by_id, text, under,
};
