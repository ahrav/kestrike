pub const NAME: &str = "cargo-config";

mod command;
mod merged;

pub use command::{USAGE, answer, run};
