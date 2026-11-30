//! A package's injection fixes its class, and a repeat prints its injection on a line named by that class.

use crate::text::Text;

/// The injection determines the package's class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Injection {
    /// `controller-disable`, of the class `controller-reset`.
    ControllerDisable,
    /// `sigkill`, of the class `process-kill`.
    Sigkill,
}

impl Injection {
    pub fn named(text: &Text) -> Option<Self> {
        [Self::ControllerDisable, Self::Sigkill]
            .into_iter()
            .find(|injection| *text == injection.name())
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::ControllerDisable => "controller-disable",
            Self::Sigkill => "sigkill",
        }
    }

    /// The package's class, which also names the line that observes the injection.
    pub fn label(self) -> &'static str {
        match self {
            Self::ControllerDisable => "controller-reset",
            Self::Sigkill => "process-kill",
        }
    }
}

/// The lines every repeat prints beside its injection's, in the order they are read.
pub const WITNESS: [&str; 3] = ["retained", "residual", "persisted"];

#[cfg(test)]
#[path = "shapes_tests.rs"]
mod tests;
