//! The script judges the index of the checkout this package stands in by the rule of the tool
//! `no-python`, whose two source files `rule.rs` and `tree.rs` it compiles, and stops the build
//! with one line for each fault. A build of the workspace therefore fails where the pre-commit
//! hook would.
//!
//! Git runs in the checkout's top directory without the variables that point it at another
//! repository, work tree, index or object store, so the script reads the index of the checkout
//! Cargo builds whatever the caller's environment names. Git runs with the variables of
//! `tree::SETS`. Cargo runs the script in every build of the package, so each verdict is of
//! the index at that build, whatever checkout the target directory built before and whatever
//! modification time the index file has. A directory that is not the top of a Git work tree gets no verdict and
//! stops the build.

use std::io::{self, Write};
use std::path::Path;
use std::process::{Child, Command, ExitCode, Stdio};

// The build script expects a dead_code warning for rule::findings.
#[expect(dead_code)]
#[path = "../kestrike-tools/src/tools/no_python/rule.rs"]
mod rule;
// The script reads the index alone, so the variant that names a commit is never built here.
#[expect(dead_code)]
#[path = "../kestrike-tools/src/tools/no_python/tree.rs"]
mod tree;

/// The variables that point Git at another repository, work tree, index or object store than
/// the one its working directory names.
const REPOSITORY_VARIABLES: [&str; 5] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
];

fn main() -> ExitCode {
    let mut errors = io::stderr();
    match judged() {
        Ok(faults) if faults.is_empty() => ExitCode::SUCCESS,
        Ok(faults) => {
            for fault in faults {
                let _ = writeln!(errors, "no-python: the index: {fault}");
            }
            ExitCode::FAILURE
        }
        Err(sentence) => {
            let sentence = rule::preview(sentence.as_bytes(), usize::MAX);
            let _ = writeln!(errors, "no-python: the index has no verdict: {sentence}");
            ExitCode::FAILURE
        }
    }
}

/// Cargo reruns the build script whenever its `rerun-if-changed` path is missing. `/dev/null`
/// is a device, so `/dev/null/every-build` stays missing on Unix.
const EVERY_BUILD: &str = "cargo::rerun-if-changed=/dev/null/every-build";

fn judged() -> Result<Vec<String>, String> {
    // Cargo names the package's directory to each run of the script, so a script built for
    // one checkout reads the checkout it runs for.
    let package = std::env::var_os("CARGO_MANIFEST_DIR").ok_or("CARGO_MANIFEST_DIR is not set")?;
    let top = Path::new(&package).join("../..");
    writeln!(io::stdout(), "{EVERY_BUILD}").map_err(|error| format!("standard output: {error}"))?;
    let start = |args: &[&str], piped: bool| -> io::Result<Child> {
        let mut git = Command::new("git");
        git.args(tree::STORED)
            .args(args)
            .current_dir(&top)
            .envs(tree::SETS)
            .stdin(if piped { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for name in REPOSITORY_VARIABLES {
            git.env_remove(name);
        }
        git.spawn()
    };
    if tree::output(&start, &["rev-parse", "--show-cdup"])? != b"\n" {
        return Err("the checkout's top directory is not the top of a Git work tree".to_owned());
    }
    // The script reads one tree, so the room of its fault lines is that tree's.
    let mut room = tree::FOUND;
    tree::judged(&start, tree::Tree::Staged, &mut room)
}
