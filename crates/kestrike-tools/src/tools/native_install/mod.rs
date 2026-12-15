pub const NAME: &str = "native-install";

mod apply;
mod command;
pub mod prefix;
pub mod register;
mod sums;

pub use command::{USAGE, answer, run};
