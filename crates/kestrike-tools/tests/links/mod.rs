#![cfg(target_os = "linux")]

mod anchors;
mod checks;
mod deadline;
mod fails_closed;
mod replay;
mod stops;
pub(crate) mod support;
