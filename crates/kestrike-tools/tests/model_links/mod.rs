#![cfg(target_os = "linux")]

pub(crate) mod runs;
mod signals;

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::{Command, Output, Stdio};

use crate::links::support::{Tree, abstraction_row, rows};

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

const PASS: &str =
    "model-links: verification/models/links.json maps every action of its enrolled models\n";

fn command(top: &Path, args: &[&OsStr]) -> Command {
    let mut command = Command::new(BINARY);
    command
        .arg(top)
        .arg("model-links")
        .args(args)
        .env_clear()
        .stdin(Stdio::null());
    command
}

fn run(top: &Path, args: &[&OsStr]) -> Output {
    command(top, args).output().expect("the binary starts")
}

/// `check` passes `tree.scratch.0` as `top`, so `--root` selects the registry in `tree.root`.
fn check(tree: &Tree) -> Output {
    let root = tree.root.clone().into_os_string();
    let args: [&OsStr; 3] = ["check".as_ref(), "--root".as_ref(), &root];
    run(&tree.scratch.0, &args)
}

const REFUSED: [&str; 2] = [
    "model-links: tla/NotEnrolled.fixture action Planted: the row's model is not enrolled\n",
    "model-links: tla/NotEnrolled.fixture action Second: the row's model is not enrolled\n",
];

fn refusing(tree: &Tree) {
    let mut registry = tree.registry();
    rows(&mut registry)
        .extend(["Planted", "Second"].map(|name| abstraction_row("tla/NotEnrolled.fixture", name)));
    tree.write_registry(&registry);
}

fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).expect("the stream is UTF-8")
}

fn os(text: &str) -> OsString {
    OsString::from(text)
}
