//! Fixtures use [`unmaintained`] to disable automatic maintenance for each Git command.
//!
//! With `maintenance.auto` enabled (the default), `git commit`, `git merge` and `git fetch` can
//! start automatic maintenance as a detached process before returning. The detached process can
//! outlive the command that a fixture waits for. A test executable that is a child subreaper
//! adopts the orphaned process. Detached maintenance can race with fixture cleanup when it
//! accesses the scratch repository.

use std::ffi::OsStr;
use std::path::PathBuf;
use std::process::Command;

use crate::scratch_support::executable_on;

/// Git's `-c maintenance.auto=false` overrides repository configuration and propagates to child
/// Git commands. The option precedes the subcommand. The receiving side of a push reads its own
/// configuration.
pub const UNMAINTAINED: [&str; 2] = ["-c", "maintenance.auto=false"];

/// Call [`unmaintained`] before adding the Git subcommand.
pub fn unmaintained(git: &mut Command) -> &mut Command {
    git.args(UNMAINTAINED)
}

/// `git_under` returns the first executable `git` on the last `PATH` of `env`. Resolving `git`
/// before launch makes the fixture's `PATH` determine which executable runs.
///
/// # Panics
///
/// `git_under` panics where `env` holds no `PATH` or that `PATH` holds no executable `git`.
pub fn git_under<N: AsRef<OsStr>, V: AsRef<OsStr>>(env: &[(N, V)]) -> PathBuf {
    let path = env
        .iter()
        .rev()
        .find(|(name, _)| name.as_ref() == "PATH")
        .map(|(_, value)| value.as_ref())
        .expect("the fixture's environment holds a PATH");
    executable_on("git", path)
}

#[test]
fn a_command_through_the_helper_reads_maintenance_auto_as_false_over_the_repository_s_true() {
    let scratch = crate::paths::tests::Scratch::new("git-support");
    let env = [
        (
            "PATH",
            std::env::var_os("PATH").expect("the test process has a PATH"),
        ),
        ("HOME", scratch.0.clone().into_os_string()),
        ("GIT_CONFIG_NOSYSTEM", "1".into()),
        ("GIT_CONFIG_GLOBAL", "/dev/null".into()),
    ];
    let said = |git: &mut Command, words: &[&str]| {
        let output = git
            .arg("-C")
            .arg(&scratch.0)
            .args(words)
            .env_clear()
            .envs(env.iter().cloned())
            .output()
            .expect("git starts");
        assert!(output.status.success(), "git {words:?}: {output:?}");
        String::from_utf8(output.stdout).expect("git prints UTF-8")
    };
    let plain = || Command::new(git_under(&env));
    said(&mut plain(), &["init", "-q", "--template="]);
    said(&mut plain(), &["config", "maintenance.auto", "true"]);
    let read = ["config", "--get", "maintenance.auto"];
    assert_eq!(said(unmaintained(&mut plain()), &read), "false\n");
    assert_eq!(said(&mut plain(), &read), "true\n");
}
