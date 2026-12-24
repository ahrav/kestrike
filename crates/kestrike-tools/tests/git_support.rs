//! Fixtures use [`unmaintained`] to disable automatic maintenance for each Git command.
//!
//! With `maintenance.auto` enabled (the default), `git commit` and `git merge` start automatic
//! maintenance as a detached process before returning. The detached process can outlive the
//! command that a fixture waits for. A test executable that is a child subreaper adopts the
//! orphaned process. Detached maintenance can race with fixture cleanup when it accesses the
//! scratch repository.

use std::process::Command;

/// Git's `-c maintenance.auto=false` overrides repository configuration and propagates to child
/// Git commands. The option precedes the subcommand.
pub const UNMAINTAINED: [&str; 2] = ["-c", "maintenance.auto=false"];

/// Call [`unmaintained`] before adding the Git subcommand.
pub fn unmaintained(git: &mut Command) -> &mut Command {
    git.args(UNMAINTAINED)
}
