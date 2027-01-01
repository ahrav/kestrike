pub const NAME: &str = "scan-weakened-tests";

mod cases;
mod declarations;
mod digits;
mod failure;
mod finding;
mod hunks;
mod inventory;
mod landed;
mod models;
mod patterns;
mod scan;
mod statements;
mod tree;

#[cfg(test)]
mod tests;

use failure::Failure;
use finding::{Change, Class, Finding, Shown};
#[cfg(all(test, target_os = "linux"))]
pub(crate) use scan::entered;
pub use scan::{run, scan_range};
