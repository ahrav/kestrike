#![cfg(target_os = "linux")]

pub(crate) mod runs;
mod signals;

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::{Command, Output, Stdio};

use crate::links::support::{Tree, object, string};

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

const PASS: &str =
    "model-links: verification/models/links.json maps every action of its enrolled models\n";

/// `command` configures `BINARY <top> model-links <args>` with only `tree.env`, whose `PATH` is the
/// stand-in's directory.
fn command(tree: &Tree, top: &Path, args: &[&OsStr]) -> Command {
    let mut command = Command::new(BINARY);
    command
        .arg(top)
        .arg("model-links")
        .args(args)
        .env_clear()
        .envs(tree.env.iter().map(|(key, value)| (key, value)))
        .stdin(Stdio::null());
    command
}

fn run(tree: &Tree, top: &Path, args: &[&OsStr]) -> Output {
    tree.write_answers();
    command(tree, top, args)
        .output()
        .expect("the binary starts")
}

/// `check` passes `tree.scratch.0` as `top`, so `--root` selects the registry in `tree.root`.
fn check(tree: &Tree) -> Output {
    let root = tree.root.clone().into_os_string();
    let args: [&OsStr; 3] = ["check".as_ref(), "--root".as_ref(), &root];
    run(tree, &tree.scratch.0, &args)
}

const REFUSED: [&str; 2] = [
    "model-links: tla/NotEnrolled.tla action Planted: the row's model is not enrolled\n",
    "model-links: tla/NotEnrolled.tla action Second: the row's model is not enrolled\n",
];

fn refusing(tree: &Tree) {
    tree.change_row("Done", |rows, at| {
        for name in ["Planted", "Second"] {
            let mut row = rows[at].clone();
            object(&mut row).insert("model", string("tla/NotEnrolled.tla"));
            object(&mut row).insert("name", string(name));
            rows.push(row);
        }
    });
}

fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).expect("the stream is UTF-8")
}

fn os(text: &str) -> OsString {
    OsString::from(text)
}
