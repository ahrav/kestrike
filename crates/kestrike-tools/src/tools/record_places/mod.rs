#![doc = include_str!("help.md")]

pub const NAME: &str = "record-places";

mod command;
mod judge;
mod record;
mod source;
pub(crate) mod top;

pub use command::run;
pub use judge::RECORDS;
pub(crate) use source::resolved;
