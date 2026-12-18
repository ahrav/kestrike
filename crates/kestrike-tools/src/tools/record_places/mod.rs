#![doc = include_str!("help.md")]

pub const NAME: &str = "record-places";

mod command;
mod judge;
mod record;
mod source;

pub use command::run;
pub use judge::{IN_TREE, RECORDS, Reading, Verdict, judged};
pub use record::{CELL, Place, READ_AT, Record, is_path, read};
pub use source::{commit, committed, in_tree, standing};
