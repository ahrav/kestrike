//! The tool's words and its end: `check`, and the help.

use std::ffi::OsString;
use std::fs;
use std::path::Path;

use super::{NAME, fresh, inputs, targets};
use crate::environ::Environ;
use crate::process::refuse_ignored_sigchld;
use crate::text::escaped;
use crate::tools::json_field::document::{Stop, finish};

pub const USAGE: &str = "usage: end-to-end-inputs check
       end-to-end-inputs -h
Holds the boundary of the binary kestrike-end-to-end, the end-to-end benchmark's program, whose
root and files stand under crates/kestrike/benches/end_to_end/ behind one bin table of
crates/kestrike/Cargo.toml: no source of the cache library is an input of that binary's own unit.
The orderings check and the atomics check classify the files under crates/kestrike/src and read
no file of the program, so a library source that the program compiled itself would stand in the
binary unclassified. check reads the compiler's own record of a fresh build and refuses it.

Run check ahead of a push that changes crates/kestrike/Cargo.toml, a file under
crates/kestrike/benches/end_to_end/, one of the measuring driver's eight files, which the
program compiles from crates/kestrike-tools/src/tools/measure_drive/, or this tool's sources
under crates/kestrike-tools/src/tools/end_to_end_inputs/, with no profile value and no other
variable that shapes a build in the environment. No hook row runs it. The case
end_to_end_inputs::the_checkout_s_program_compiles_no_library_source of the tools crate's test
target tools runs it on the checkout with the workspace's cases.

check takes no option. It runs these steps in the checkout the tool is started for:
  1. It refuses a variable of the environment or an entry of the Cargo configuration that
     shapes a build: a compiler or its wrapper, flags, a target, a profile or a source
     override, and a variable of the configuration's env table whose name opens with CASE,
     RUST or CARGO. CARGO_TARGET_DIR and CARGO_BUILD_BUILD_DIR pass, since the check assigns
     both itself, and so does the checkout's own table that enables LSE atomics on aarch64.
  2. It reads Cargo's own list of the package's targets, cargo metadata --locked --no-deps, and
     requires one binary target kestrike-end-to-end of the package kestrike.
  3. It makes a new directory of mode 0700 below the checkout's target and starts
       cargo check --locked --message-format=json -p kestrike --bin kestrike-end-to-end
     with that directory as the target directory and as the build directory, so Cargo finds no
     fingerprint of an earlier build. It requires one artifact message of the bin target that
     is no test's and reads fresh false, which is Cargo's word that the compiler ran, and takes
     the dependency file beside that artifact, the one record of the unit in that directory.
  4. It judges each file the record lists and removes the directory.

check refuses, with exit 1 and one line for each on standard output:
  refused: an input under crates/kestrike/src: PATH
      a listed file whose place, with each link followed, stands under the place that
      crates/kestrike/src leads to: a path attribute, an include of code, of text or of bytes,
      and a symbolic link to such a file.
  refused: the input PATH is the same file as the candidate CANDIDATE
      a listed file with the device and the inode of a file that a name under
      crates/kestrike/src leads to, as a hard link has them. The spelled path decides nothing.
  refused: the binary target kestrike-end-to-end has its root at PATH, not at ROOT
  refused: a second binary, NAME, has its root at PATH
  refused: a second binary root outside crates/kestrike/src: NAME at PATH
      a root of Cargo's list that would let a binary pass unread. With one of these three
      lines the check starts no build.

check exits 2 with one line on standard error, and never 0, where it could not read what it
judges: SIGCHLD is ignored; the environment or a configuration shapes the build; Cargo's list
is not read or holds no such target; the build's directory is not made or not removed; the
build fails, where the line gives Cargo's status and no byte of its output; the build leaves
no compiled unit of the binary, or one that Cargo reads as fresh; the directory holds another
count of records than one; the record is no whole set of rules, lists no input or does not
list the root; a listed path leads to no regular file, a link loop among them; or
crates/kestrike/src is not walked whole, at a directory that does not list or a link that
leads to no file. Exit 2 with this text on standard error for other words.

Where standard output or standard error refuses a line the tool writes, the exit status is 120
in the place of the status above: a refusal's line, a fault's line or this text that is not
delivered ends at 120, as with each tool that ends through the same writer.

A pass prints nothing and exits 0. It shows that the compiler opened no file under
crates/kestrike/src, and no file that is one of them, for the binary's own unit in this
build. It does not show:
  - the library. The binary links the cache library, which the compiler builds as a unit of
    its own with a record of its own. The orderings check and the atomics check hold that
    unit, and this check adds nothing there.
  - a declaration under a cfg that this build does not set. The record speaks for the default
    unit alone: default features, no test, this target. A module, a path attribute or an
    include under cfg(test), under a feature or under another cfg is read by no record of
    this check.
  - a copy. A file of the program with the text of a library source is another file, and
    neither rule reads text.
  - the measuring driver's eight files, which the program compiles from
    crates/kestrike-tools/src/tools/measure_drive/. They are inputs outside both rules and no
    file that either classifier reads.
  - a file exchanged between the build and the reading of its place.
  - a file that a procedural macro of the unit reads by itself, which no dependency record
    lists.
  - a source that the program selects by a variable of the environment, or of the
    configuration's env table, that this check admits. The check judges the files this build
    compiled under this environment.
  - a host shaped against the check: a mount view, a path that resolves by the reading
    process, a record or a link planted in the build's directory, or a Cargo that prints
    other than its own messages. The check holds a developer's change of the program, and it
    is no defence against such a host.
The check waits for Cargo's end and sets no limit of its own. A signal that ends the tool
leaves the build's directory below target.";

/// The end of a check that could not read what it judges: exit 2 with `fault` behind the tool's
/// name on standard error, each control character of it escaped.
fn unjudged(fault: &str) -> Stop {
    Stop {
        code: 2,
        stdout: String::new(),
        stderr: escaped(fault),
        named: true,
    }
}

/// The check of the checkout at `top` under `environ`: the refusals' lines, none for a pass.
///
/// # Errors
///
/// The sentence of the first step that could not read what it judges.
fn check(top: &Path, environ: &Environ) -> Result<Vec<String>, String> {
    refuse_ignored_sigchld()?;
    let top = fs::canonicalize(top)
        .map_err(|error| format!("the top {} is not resolved: {error}", top.display()))?;
    fresh::unshaped(environ, &top)?;
    let rooted = targets::refusals(&fresh::listed(environ, &top)?, &top)?;
    if !rooted.is_empty() {
        return Ok(rooted);
    }
    fresh::built(environ, &top, |record| inputs::refusals(&top, record))
}

/// The standard output of `end-to-end-inputs` for `args` in the checkout at `top` under
/// `environ`: nothing for a `check` that passes, and the help for `-h`.
///
/// # Errors
///
/// Exit 1 with the refusals' lines on standard output; exit 2 with one sentence for a check
/// that could not read what it judges; and exit 2 with [`USAGE`] for other words.
pub fn answer(top: &Path, args: &[OsString], environ: &Environ) -> Result<String, Stop> {
    match args {
        [word] if word == "check" => match check(top, environ) {
            Ok(lines) if lines.is_empty() => Ok(String::new()),
            Ok(lines) => {
                let lines: Vec<String> = lines.iter().map(|line| escaped(line)).collect();
                Err(Stop::exit(1, "").after(lines.join("\n") + "\n"))
            }
            Err(fault) => Err(unjudged(&fault)),
        },
        [word] if word == "-h" || word == "--help" => Ok(format!("{USAGE}\n")),
        _ => Err(Stop::exit(2, USAGE)),
    }
}

/// `run` answers `args` for the checkout at `top` under this process's environment.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let environ: Environ = std::env::vars_os().collect();
    finish(NAME, || answer(top, args, &environ))
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
