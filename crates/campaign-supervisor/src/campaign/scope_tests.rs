//! The outer command's result for each end of a scoped run.

use super::*;

/// A scoped command ends in the class its run exited with when that is a
/// rejection or a busy state, so the command exits alike with and
/// without a cgroup root. Every other end than success is a hold: a
/// verdict or a hold of the run, a panic's exit, a signal, and with them a
/// `systemd-run` that fails before it runs the command, whose exit 1
/// alone names the other route to a cgroup root.
#[test]
fn a_scoped_command_ends_in_the_class_of_its_run() {
    use std::os::unix::process::ExitStatusExt;
    use std::process::ExitStatus;

    use crate::exit::{Exit, Supervisor};

    let exited =
        |class: Supervisor| ExitStatus::from_raw(i32::from(Exit::Supervisor(class).code()) << 8);
    assert!(ended("confirm", exited(Supervisor::Success)).is_ok());
    for class in [Supervisor::Rejected, Supervisor::Busy] {
        assert_eq!(ended("confirm", exited(class)).unwrap_err().exit(), class);
    }
    for status in [
        exited(Supervisor::Verdict),
        exited(Supervisor::Held),
        ExitStatus::from_raw(101 << 8),
        ExitStatus::from_raw(9),
    ] {
        assert_eq!(ended("sweep", status).unwrap_err().exit(), Supervisor::Held);
    }
    // Exit 1 with no recorded verdict is the end of a `systemd-run` that
    // started no scope: the line names the option and the variable that
    // give a cgroup root without it. Every other held end keeps the plain
    // line, so a text that names the route for each of them fails here.
    assert_eq!(
        ended("sweep", exited(Supervisor::Verdict))
            .unwrap_err()
            .to_string(),
        "the scoped sweep ended with exit status: 1: systemd-run exits 1 where it starts no \
         scope, and --cgroup-root or CAMPAIGN_CGROUP_ROOT names a delegated cgroup on a host \
         where it starts none"
    );
    assert_eq!(
        ended("confirm", exited(Supervisor::Held))
            .unwrap_err()
            .to_string(),
        "the scoped confirm ended with exit status: 4"
    );
    assert_eq!(
        ended("fuzz", ExitStatus::from_raw(101 << 8))
            .unwrap_err()
            .to_string(),
        "the scoped fuzz ended with exit status: 101"
    );
}
