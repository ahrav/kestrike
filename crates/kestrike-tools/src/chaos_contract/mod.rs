//! A check appends each finding to its [`Checker`] as a line and continues; a [`Refusal`] ends the
//! check with no verdict.

pub mod checker;
pub mod entry;
pub mod freeze;
pub mod ledger;
pub mod locale;
pub mod project;
pub mod projection;
pub mod python_json;
pub mod python_text;
pub mod reads;
pub mod receipt_files;
pub mod receipts;
pub mod run;
pub mod scenarios;
pub mod status;
pub mod streams;
#[cfg(test)]
mod support_tests;
pub mod tools;
pub mod values;

pub use checker::{Arguments, Checker};
pub use entry::{run, validate};
pub use project::{PROJECT_LISTS, cell, claim, yaml_list};
pub use reads::{Files, Refusal, git, load, read_text};
pub use run::{Clock, Run, system_clock};
pub use streams::Streams;
pub use values::{
    Parameters, Rows, SHA256, Table, as_dict, as_list, digests, get, inside, names, number,
    out_of_range, positive, row_id, rows_by_id, text, under,
};
