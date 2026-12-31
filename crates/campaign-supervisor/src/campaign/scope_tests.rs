//! The outer command's result for each end of a scoped run.

use super::*;

/// A scoped command ends in the class its run exited with when that is a
/// rejection or a busy state, so the command exits alike with and
/// without a cgroup root. Every other end than success is a hold: a
/// verdict or a hold of the run, a panic's exit, a signal, and with them a
/// `systemd-run` that fails before it runs the command.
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
}

/// A scoped run's exit 1 is held with the two ways to name a cgroup root
/// beside its status, since `systemd-run` exits 1 where it starts no
/// scope and prints the service manager's reason alone. `sweep`,
/// `confirm` and `fuzz` each read the line with their own word in both
/// of its places. Another held end keeps the plain text. A message of
/// the status alone, as the exit 4 has, fails here, and so does a line
/// that names one command to all three.
#[test]
fn an_exit_1_of_a_scoped_run_names_the_ways_to_give_a_cgroup_root() {
    use std::os::unix::process::ExitStatusExt;
    use std::process::ExitStatus;

    let held = |command: &str, code: i32| {
        ended(command, ExitStatus::from_raw(code << 8))
            .unwrap_err()
            .to_string()
    };
    for command in ["sweep", "confirm", "fuzz"] {
        let unscoped = held(command, 1);
        let status = format!("the scoped {command} ended with exit status: 1");
        let advice = format!("a {command} given a delegated cgroup");
        let words = [
            status.as_str(),
            advice.as_str(),
            "--cgroup-root",
            "CAMPAIGN_CGROUP_ROOT",
        ];
        for word in words {
            assert!(unscoped.contains(word), "{unscoped}");
        }
        let other = held(command, 4);
        assert!(other.contains("exit status: 4"), "{other}");
        assert!(!other.contains("--cgroup-root"), "{other}");
    }
}
