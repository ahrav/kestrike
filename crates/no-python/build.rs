//! The script judges the index of the checkout this package stands in by the rule of the tool
//! `no-python`, whose three source files it compiles, and stops the build with one line for each
//! fault. A build of the workspace therefore fails where the pre-commit hook would.
//!
//! Git runs in the checkout's top directory without the variables that point it at another
//! repository, work tree, index or object store, so the script reads the index of the checkout
//! Cargo builds whatever the caller's environment names. Git runs with `GIT_NO_REPLACE_OBJECTS=1`
//! and `GIT_NO_LAZY_FETCH=1`, so it reads each object as the repository stores it and fetches
//! none. Cargo runs the script again when that
//! index file changes. A directory that is not the top of a Git work tree gets no verdict and
//! stops the build.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};

#[path = "../kestrike-tools/src/tools/no_python/left.rs"]
mod left;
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
    match judged() {
        Ok(faults) if faults.is_empty() => ExitCode::SUCCESS,
        Ok(faults) => {
            for fault in faults {
                eprintln!("no-python: the index: {fault}");
            }
            ExitCode::FAILURE
        }
        Err(sentence) => {
            let sentence = rule::shown(sentence.as_bytes());
            eprintln!("no-python: the index has no verdict: {sentence}");
            ExitCode::FAILURE
        }
    }
}

/// `judged` returns the faults of the index of the checkout two directories above the package,
/// and tells Cargo to watch that index file.
fn judged() -> Result<Vec<String>, String> {
    // Cargo names the package's directory to each run of the script, so a script built for
    // one checkout reads the checkout it runs for.
    let package = std::env::var_os("CARGO_MANIFEST_DIR").ok_or("CARGO_MANIFEST_DIR is not set")?;
    let top = Path::new(&package).join("../..");
    let start = |args: &[&str], piped: bool| -> io::Result<Child> {
        let mut git = Command::new("git");
        git.args(args)
            .current_dir(&top)
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("GIT_NO_LAZY_FETCH", "1")
            .stdin(if piped { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for name in REPOSITORY_VARIABLES {
            git.env_remove(name);
        }
        git.spawn()
    };
    // An empty answer says that the directory is the top of a work tree. In a directory below
    // one, the listing of the index would hold that directory's paths alone.
    if tree::output(&start, &["rev-parse", "--show-cdup"])? != b"\n" {
        return Err("the checkout's top directory is not the top of a Git work tree".to_owned());
    }
    let args = ["rev-parse", "--path-format=absolute", "--git-path", "index"];
    let reply = tree::output(&start, &args)?;
    let index = reply
        .strip_suffix(b"\n")
        .and_then(|path| std::str::from_utf8(path).ok())
        .map(PathBuf::from)
        .filter(|path| path.is_absolute() && !path.to_string_lossy().contains('\n'))
        .ok_or("git rev-parse --git-path index: the reply is no absolute path of one line")?;
    println!("cargo::rerun-if-changed={}", index.display());
    tree::judged(&start, tree::Tree::Staged)
}
