pub const NAME: &str = "native-install";

mod apply;
mod command;
pub mod destinations;
pub mod prefix;
pub mod publish;
pub mod register;
mod sums;

pub use command::{USAGE, answer, run};
