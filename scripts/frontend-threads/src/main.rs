//! The compiler wrapper of the local loop. Cargo starts it in the compiler's place where
//! `RUSTC_WRAPPER` names it, with the compiler's path and that compiler's arguments, and it becomes
//! that compiler: for a package Cargo was asked to build, with the front end's thread count behind
//! the arguments, and for every other package with the arguments as they came.
//!
//! Invariants owned by this module:
//!
//! - PRIMARY PACKAGES ALONE: Cargo sets `CARGO_PRIMARY_PACKAGE` for the compiler of a package its
//!   command selected, a workspace member, and for no dependency. Only such a compiler gets
//!   [`THREADS`] and, in its own environment, `RUSTC_BOOTSTRAP=1`, by which the pinned stable
//!   compiler takes the flag. A dependency's compiler, a dependency's build script and Cargo's own
//!   probes of the compiler start as they do without the wrapper, so a build script that reads
//!   `RUSTC_BOOTSTRAP` reads what the caller's environment holds.
//! - THE COMPILER'S ANSWER IS THE WRAPPER'S: the wrapper replaces its process image with the
//!   compiler's and keeps no process of its own, so the compiler's output, its exit status and a
//!   signal sent to it are Cargo's to read as without the wrapper.
//!
//! Cargo keeps no record of `RUSTC_WRAPPER` in a unit's fingerprint, so a tree built through the
//! wrapper is fresh for a build without it. The flag is the compiler's unstable `-Z threads`. The
//! variable that admits it would also admit a crate's `#![feature]` attributes, and no crate of
//! the workspace holds one.

use std::env;
use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitCode};

/// The front end's thread count for a primary package.
const THREADS: &str = "-Zthreads=8";

/// The variable Cargo sets for the compiler of a package its command selected.
const PRIMARY: &str = "CARGO_PRIMARY_PACKAGE";

/// The compiler `arguments` name, with the arguments behind its path: for a primary package with
/// [`THREADS`] behind them and `RUSTC_BOOTSTRAP=1` in its environment. `None` where `arguments`
/// holds no path.
fn compiler(mut arguments: impl Iterator<Item = OsString>, primary: bool) -> Option<Command> {
    let mut command = Command::new(arguments.next()?);
    command.args(arguments);
    if primary {
        // PRIMARY PACKAGES ALONE: the variable stands in this compiler's environment and in no
        // other process's.
        command.arg(THREADS).env("RUSTC_BOOTSTRAP", "1");
    }
    Some(command)
}

fn main() -> ExitCode {
    let primary = env::var_os(PRIMARY).is_some();
    let Some(mut command) = compiler(env::args_os().skip(1), primary) else {
        eprintln!("frontend-threads: Cargo starts this program as its `RUSTC_WRAPPER`");
        return ExitCode::from(2);
    };
    // THE COMPILER'S ANSWER IS THE WRAPPER'S: `exec` returns only where the compiler did not start.
    let refused = command.exec();
    eprintln!(
        "frontend-threads: {} did not start: {refused}",
        command.get_program().display()
    );
    ExitCode::from(126)
}

#[cfg(test)]
mod tests {
    use std::ffi::{OsStr, OsString};

    use super::compiler;

    fn words(words: &[&str]) -> impl Iterator<Item = OsString> {
        words
            .iter()
            .map(OsString::from)
            .collect::<Vec<_>>()
            .into_iter()
    }

    #[test]
    fn a_primary_packages_compiler_takes_the_thread_count_behind_its_arguments_and_the_variable() {
        let line = [
            "clippy-driver",
            "rustc",
            "--crate-name",
            "kestrike",
            "-D",
            "warnings",
        ];
        let command = compiler(words(&line), true).expect("the line names a compiler");
        assert_eq!(command.get_program(), "clippy-driver");
        let arguments: Vec<_> = command.get_args().collect();
        let expected = [
            "rustc",
            "--crate-name",
            "kestrike",
            "-D",
            "warnings",
            "-Zthreads=8",
        ];
        assert_eq!(arguments, expected);
        let environment: Vec<_> = command.get_envs().collect();
        let variable = (OsStr::new("RUSTC_BOOTSTRAP"), Some(OsStr::new("1")));
        assert_eq!(environment, [variable]);
    }

    #[test]
    fn a_dependencys_compiler_takes_its_arguments_alone_and_no_variable() {
        let line = ["rustc", "--crate-name", "libc", "--cap-lints", "allow"];
        let command = compiler(words(&line), false).expect("the line names a compiler");
        assert_eq!(command.get_program(), "rustc");
        let arguments: Vec<_> = command.get_args().collect();
        assert_eq!(arguments, ["--crate-name", "libc", "--cap-lints", "allow"]);
        assert_eq!(command.get_envs().count(), 0);
    }

    #[test]
    fn a_line_with_no_compiler_names_none() {
        assert!(compiler(words(&[]), true).is_none());
    }
}
