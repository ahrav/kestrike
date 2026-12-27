//! The cases of the `weaken-orderings` tool that start the built binary: the `check` command on the
//! checkout and on trees that lack its inputs, the command reader's usage and help, and the `run` command
//! over a clone of the checkout.
#![cfg(target_os = "linux")]

mod check;
mod check_guard;
mod configuration;
mod drift;
mod fixture;
mod genmc;
mod kept;
mod loom;
mod record;
mod refusals;
mod signals;
pub(crate) mod standins;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::paths::tests::Scratch;

pub const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

/// The checkout's top level.
pub fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout resolves")
}

/// `scratch` makes a directory of the checked helper under the scratch root as the test support's
/// `judged` returns it, named for `label`.
pub(crate) fn scratch(label: &str) -> Scratch {
    let root = crate::scratch_support::judged(crate::scratch_support::scratch_root());
    Scratch::within(&root, &format!("weaken-{label}"))
}

/// `tool` starts the binary as `weaken-orderings` with the checkout `top` and `args`, in `cwd`.
pub fn tool(top: &Path, args: &[&str], cwd: &Path) -> Output {
    Command::new(BINARY)
        .arg(top)
        .arg("weaken-orderings")
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("the binary starts")
}
