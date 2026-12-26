//! `campaign hardware --help` names `KESTRIKE_HARDWARE_PLATFORM` as the source of the `--platform`
//! default and prints the other default values from `super::target` constants.

use std::ffi::OsString;

use super::target::{
    DEFAULT_CARGO, DEFAULT_CUSTODY, DEFAULT_FIS_MANIFEST, DEFAULT_LAUNCHER, DEFAULT_MANIFEST,
    FIS_KILL_GRACE_SECONDS,
};

pub(super) fn asked(args: &[OsString]) -> bool {
    match args {
        [help] => *help == "--help",
        [word, help] => (*word == "run" || *word == "dispose") && *help == "--help",
        _ => false,
    }
}

pub(super) fn text() -> String {
    format!(
        "usage: campaign hardware run --state DIR --profile NAME --wall SECONDS --grace SECONDS [--platform ROW] [--manifest FILE] [--lane FILE] [--custody DIR] [--cargo PROGRAM] [--environment ROLE=FILE]...\n       \
         campaign hardware run --state DIR --profile NAME --wall SECONDS --operator FILE [--grace SECONDS] [--platform ROW] [--manifest FILE] [--fis-manifest FILE] [--lane FILE] [--fis FILE] [--custody DIR]\n       \
         campaign hardware dispose --state DIR --run N --evidence TEXT\n\
         Without --operator, run starts `bash LANE hardware-lane sweep` for hardware profile NAME; with it, `bash FIS fis-controller episode` for FIS profile NAME under the operator contract FILE. --fleet is refused.\n\
         Defaults: --platform, the value of KESTRIKE_HARDWARE_PLATFORM; --manifest {DEFAULT_MANIFEST}; --fis-manifest {DEFAULT_FIS_MANIFEST}; --lane and --fis {DEFAULT_LAUNCHER}; --custody {DEFAULT_CUSTODY}; --cargo {DEFAULT_CARGO}; --grace {FIS_KILL_GRACE_SECONDS} for an episode. A sweep has no default grace.\n\
         --wall is the seconds the child may run before run sends it SIGTERM, and --grace the seconds it then has to end.\n\
         run prints the run's record as one JSON line and exits by the record's class: completed, the child exited 0, exit 0; uncredited, it exited 1, exit 1; rejected, it exited 2, exit 1; interrupted, it exited 5 or exited with a code other than 0, 1 and 4 behind a stop, exit 1; infrastructure, any other exit, exit 1; gated, the manifest does not run the profile on this machine and no child starts, exit 1; held, exit 4; unrun, which a later command records for a run whose supervisor ended before the child started.\n\
         KESTRIKE_HARDWARE_ROLES, where it is set and not empty, limits a sweep to the roles it names: exit 0 covers those roles alone, and the run's stdout lists each other role as unrun.\n\
         A run is held where the child exited 4, ended by a signal or had not ended at the grace, where the custody directory holds a .json entry or cannot be read behind the run, or where the supervisor ended behind the child's start. While a held run has no disposition, run starts no child and exits 4. Read the held run's stdout and stderr under DIR/hardware/runs, end what the child left running and clear the custody directory as the child's text says, then record what you confirmed with dispose, which changes nothing on the host."
    )
}

#[cfg(test)]
#[path = "usage_tests.rs"]
mod tests;
