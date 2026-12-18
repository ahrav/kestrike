#![doc = include_str!("help.md")]

pub const NAME: &str = "record-places";

mod command;
mod judge;
mod record;
mod source;

pub use command::run;
pub use judge::RECORDS;
