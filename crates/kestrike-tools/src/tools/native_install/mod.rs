pub const NAME: &str = "native-install";

mod command;
pub mod digest;
pub mod prefix;
pub mod register;

pub use command::{USAGE, answer, run};
