//! Changes to the imported [`super::target`] constants also update the
//! defaults the usage text of `campaign hardware` displays.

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
         Without --operator, run starts `bash LANE hardware-lane sweep` for hardware profile NAME; with it, `bash FIS fis-controller episode` for FIS profile NAME under the operator contract FILE. The child starts in the caller's working directory, where a relative FILE resolves; --custody takes a rooted path.\n\
         Defaults: --platform, the value of KESTRIKE_HARDWARE_PLATFORM; --manifest {DEFAULT_MANIFEST}; --fis-manifest {DEFAULT_FIS_MANIFEST}; --lane and --fis {DEFAULT_LAUNCHER}; --custody {DEFAULT_CUSTODY}; --cargo {DEFAULT_CARGO}; --grace {FIS_KILL_GRACE_SECONDS} for an episode. A sweep has no default grace.\n\
         A sweep runs every role of the profile, or the roles that the entries of KESTRIKE_HARDWARE_ROLES name where the variable holds any. --environment names a role's environment file by a rooted path. --wall is the seconds the child may run before run sends it SIGTERM; a sweep also takes it as its budget and refuses one below its roles' need. --grace is the seconds the child then has to end; an episode also takes it as its kill grace. --fleet is refused.\n\
         run prints the run's record as one JSON line and keeps it under DIR/hardware/runs/NUMBER beside the child's stdout and stderr. The record's class is one of: gated, where the manifest does not support the platform row on this machine or the profile does not run on it, and no child starts; completed, the child exited 0; uncredited, it exited 1; rejected, 2; interrupted, 5, or an exit other than 0, 1 and 4 behind a stop; infrastructure, any other exit; held; unrun, a run whose supervisor ended before the child started. A run is held where the child exited 4, ended by a signal or had not ended at the grace, where the custody directory holds a .json entry or cannot be read behind the run, or where the supervisor ended behind the child's start. run exits 4 for a held run and 0 for every other class: read the class.\n\
         While a held run has no disposition, run starts no child, exits 4 and names the held run. dispose records TEXT, printable ASCII, as the disposition of held run N and changes nothing on the host: read the run's stdout and stderr, end what the child left running and clear the custody directory as the child's text says, then dispose. A run's first disposition stands; a later one exits 0 with \"recorded\":false."
    )
}

#[cfg(test)]
#[path = "usage_tests.rs"]
mod tests;
