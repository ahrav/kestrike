use std::process::Command;

use crate::restart::{rerun, started_again};

const STARTED: &str = "KESTRIKE_CHAOS_HARNESS_ALONE";

/// `alone` returns true in the process that runs the case `name` of `module` alone, and starts that
/// process otherwise. A case runs its body in a process with one thread to prevent a concurrent fork
/// from inheriting a descriptor the body holds: a writable descriptor for an executable the body
/// then starts, or a descriptor that holds a file lock the body then takes again.
pub(crate) fn alone(module: &str, name: &str) -> bool {
    if started_again(STARTED).is_some() {
        return true;
    }
    let launcher = Command::new(std::env::current_exe().expect("the test executable"));
    rerun(launcher, module, name, STARTED);
    false
}
