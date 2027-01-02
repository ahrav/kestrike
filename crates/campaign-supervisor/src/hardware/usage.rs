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
         --wall is the seconds the child may run before run sends it SIGTERM, and --grace the seconds it then has to end. A sweep's lane refuses a --wall below what its longest role may take, among it the deadlines, graces and closes of that role's cases, its waits for the roles it starts after and its waits for locks. Take the number from the refusal and make no sum of your own: it reads `the provisioned roles need up to N s`, and a rejected run keeps it in its stdout. A run whose --wall passes ahead of that refusal is held and names none. The number stands behind the build and counts none of it: the build of the tools and of the library's tests runs inside the wall, ahead of the first case. So build first, in the run's directory and environment, with `bash {DEFAULT_LAUNCHER} hardware-lane --help` and `{DEFAULT_CARGO} test --locked -p kestrike --lib --no-run`, and give --wall the number the lane names plus 600 seconds or more, since behind a build the calls of Cargo, each role's probes, each case's listings and the receipt still run inside the wall. No check holds --grace to a case's grace: give it the longest grace of the profile's cases in the manifest plus 120 seconds.\n\
         run prints the run's record as one JSON line and exits by the record's class: completed, the child exited 0, exit 0; uncredited, it exited 1, exit 1; rejected, it exited 2, exit 1; interrupted, it exited 5 or exited with a code other than 0, 1 and 4 behind a stop, exit 1; infrastructure, any other exit, exit 1; gated, the manifest does not run the profile on this machine and no child starts, exit 1; held, exit 4; unrun, which a later command records for a run whose supervisor ended before the child started.\n\
         KESTRIKE_HARDWARE_ROLES, where it is set and not empty, limits a sweep to the roles it names: exit 0 covers those roles alone, and the run's stdout lists each other role as unrun.\n\
         A run is held where the child exited 4, ended by a signal or had not ended at the grace, where the custody directory holds a .json entry or cannot be read behind the run, or where the supervisor ended behind the child's start. While a held run has no disposition, run starts no child and exits 4. Read the held run's stdout and stderr under DIR/hardware/runs, each marker in the custody directory and, for an episode, the .case.log under the run's artifacts and the receipt that stderr names. Where they read `held: process group N stopped until an operator contains it`, end no process of group N, and none of a group that another `custody` line names. The lane stopped that group and sent it no SIGKILL: the end of a process frees its memory, and a device of its case may still write into it. The absence of that line clears nothing. Where what you read leaves the state of a device unknown, end no process of a case, clear nothing and dispose of nothing. This repository names no way to show such a device stopped, so take the host out of use. Copy what you have read to storage off the host, since a stop can lose it. Then stop the instance from outside, and skip the guest's shutdown: on EC2 the member `SkipOsShutdown` of `StopInstances`, set to true. `Force` alone asks the guest to shut down first, as an ordinary stop does. A shutdown or a reboot can end processes first, those of group N too, while the device may still write into the memory they free. Where you can make no such stop, leave the host out of use and the group as it is. The custody directory and the state directory have to outlive the stop. The marker of an episode's fault holds across boots only on storage that survives one, so where it is gone behind a new boot, that is no release. The clearing and the disposition wait for the host's next start. Leave alone the lock fis.lock and any marker that another run holds. The child may still run where it had not ended at the grace or its supervisor was killed. The record's argv can match another process: send SIGTERM to the one process that you have identified as this run's own sweep or controller, never to a group, and where you cannot identify it, the run stays held. When the child has ended, read all of it again. A lane that makes no progress is a host to stop in the same way, and no reason for a stronger signal. Clear the custody directory as the child's text says, then record what you confirmed with dispose, which changes nothing on the host."
    )
}

#[cfg(test)]
#[path = "usage_tests.rs"]
mod tests;
