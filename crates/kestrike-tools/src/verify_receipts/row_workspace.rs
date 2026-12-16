//! The `workspace` arm of the command `row`: the entry of a test in a credited detail line.

use super::admit::Checkout;
use super::fault::Fault;
use super::pointer::WORKSPACE;
use super::row::Arm;

/// The arm of the job `workspace`.
pub(super) struct Workspace;

impl Arm for Workspace {
    fn jobs(&self) -> &'static [&'static str] {
        &[WORKSPACE]
    }

    fn entry(&self, _checkout: &Checkout<'_>, name: &str) -> Result<String, Fault> {
        Ok(format!("{name} ... ok"))
    }
}
