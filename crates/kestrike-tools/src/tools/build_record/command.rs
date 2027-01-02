//! The tool's words and its end: `write`, and the help. `write` refuses, in this order, the
//! command line, the directory's path, an ignored SIGCHLD, an environment that shapes a build, the
//! checkout, a commit that pins no single toolchain or an environment that selects another, and a
//! Cargo configuration that shapes a build. Then it reads the checkout again, makes the directory,
//! builds and takes each output with its digest, reads the checkout once more, starts the outputs
//! for their prints, and writes the record last.

use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;

use sha2::{Digest as _, Sha256};

use super::checkout::{self, Source};
use super::{NAME, outputs, prints, record};
use crate::chaos_contract::projection::Input;
use crate::environ::{self, Environ};
use crate::host_stop::Disk;
use crate::process::refuse_ignored_sigchld;
use crate::text::escaped;
use crate::tools::end_to_end_inputs::fresh::{unshaped, unshaped_variables};
use crate::tools::json_field::document::{Stop, finish};

/// The file of the commit whose one line `STABLE: "VALUE"` pins the toolchain.
const WORKFLOW: &str = ".github/workflows/agent-checks.yml";

/// The variable by which rustup's `cargo` takes a toolchain ahead of the host's default.
const TOOLCHAIN: &str = "RUSTUP_TOOLCHAIN";

pub const USAGE: &str = "usage: build-record write --directory DIRECTORY
       build-record -h
Makes one release build of the seven programs a release ships and writes one record of it:
kestrike-bind, kestrike-client, kestrike-inspect, kestrike-record and kestrike-soak of the
package kestrike, kestrike-owner of kestrike-aws and kestrike-reconciler of its own package.
The record names each output by the SHA-256 of its file, with the commit the build was made
from and the format set that each output but the owner's printed. kestrike-inspect formats
built reads the record and holds laid files and captured prints to it.

write runs these steps in the checkout the tool is started for:
  1. It refuses a DIRECTORY that is no absolute UTF-8 path, holds a . or a .. component or a
     brace, which Cargo reads as a template, or at which an entry stands.
  2. It refuses an ignored SIGCHLD, and a variable of the environment that shapes a build: a
     compiler or its wrapper, flags, a target, a profile or a source override.
     CARGO_TARGET_DIR and CARGO_BUILD_BUILD_DIR pass, since the run assigns both itself. Behind
     both it starts Git: it
     reads the checkout's commit and whether a tracked file
     differs from it, by the two reads the help of kestrike-bind gives for a build command, in
     the checkout's top with GIT_DIR=.git and no other variable whose name opens with GIT_. So a
     changed file is told ahead of a forbidden entry of the Cargo configuration, which step 3
     reads.
  3. It refuses a commit that holds no file .github/workflows/agent-checks.yml or whose file
     pins no single STABLE toolchain. It takes the file out of the commit that the record will
     name, and not from the disk, and finds the pin by the rule of scripts/tool.sh: a line ends
     at a line feed or a carriage return, one line alone pins, and the value is ASCII from 0x21
     to 0x7e up to the closing quote.
     It refuses a RUSTUP_TOOLCHAIN of another value than that pin, and an entry of the Cargo
     configuration that shapes a build, a source override among them. Each start of Cargo by
     this tool gets the pin as
     RUSTUP_TOOLCHAIN. Behind Cargo's read of its configuration it makes both reads of the
     checkout again.
  4. It makes DIRECTORY with mode 0700 and starts, for each of the three packages,
       cargo build --locked --release --message-format=json -p PACKAGE --bin PROGRAM ...
     with DIRECTORY as the target directory and as the build directory and the commit as
     KESTRIKE_SOURCE_REVISION. Each package has a build of its own, so each program gets the
     features of its own package's default build.
  5. It takes, for each program, the one executable that Cargo's messages name as compiled by
     this build, inside DIRECTORY, and computes its SHA-256.
  6. It makes both reads of the checkout once more.
  7. It starts each output but the owner's by its path, with an empty environment and no
     standard input: with --version, which answers at status 0 with the program's name and
     the commit first, and with format-set, which prints a set at status 0 under the digest
     of step 5. The six sets hold equal rows. It starts the owner's output once, with
     format-set, and requires the refusal of a default build: status 2 and an empty standard
     output.
  8. It writes the record's text to a new file, DIRECTORY/build-record.writing, syncs that
     file, links it at DIRECTORY/build-record, a name at which no entry may stand, removes
     the first name, syncs DIRECTORY and prints
       build-record-sha256=DIGEST path=DIRECTORY/build-record

The record's lines, each ended by a line feed:
  build-record=1
  source-revision=COMMIT
  output=NAME executable-sha256=DIGEST set-printed-by=DIGEST
  output=kestrike-owner executable-sha256=DIGEST set-printed-by=DIGEST because=it-prints-none
and behind them each print whole: format-set=1, executable-sha256=DIGEST and its rows.
Outputs and prints stand in the order of the outputs' names. The owner's line names the
digest of the inspector, whose print stands for the owner's file: the owner prints no set of
its own, and the record states none as the owner's.

Exit 0: write wrote the record, or -h printed this text. Exit 1, with one line that opens with
refused: on standard output for each cause, and no record: the checkout has no commit; a
tracked file differs from the commit ahead of the builds or behind them, where the line names
the first entry of Git's status, which for a rename is two names, and counts the others; the
commit moved, whose line names the old commit and the last one, or none, and no entry;
Cargo's messages name no executable, or several, that this build compiled for a program, or
one outside DIRECTORY; an output is not read whole, or two have one digest; an output does
not answer --version with the commit, or prints no set under its own digest, or other rows
than the first; or the owner's output answers format-set otherwise than a default build, as a
lab build does.
Exit 2, with this text for other words than the two forms above, of which --help is the
second as well, and else with one line on standard error: a refused DIRECTORY, an ignored
SIGCHLD, a commit that pins no single toolchain, a RUSTUP_TOOLCHAIN of another, an
environment or a configuration that shapes the build; a Git or a Cargo that does not start,
where the line gives the system's error, that fails, where it gives the status and no byte
of its output, or whose answer is not read; a DIRECTORY that is not made; or a record that is
not written and synced. Of the ends of step 2's first read, the one that Git gives for a
branch with no commit, status 1 and no output, is the refusal of exit 1; every other end
without a commit's name is Git's failure, over a .git that is no repository as by a signal.
Where standard output or standard error refuses a line, the exit status is 120 in the place
of the status above.

A record shows what this run did on this host. It does not show:
  - who wrote it. The record holds no signature: a file of this form can be written by hand,
    and a reader trusts the place it took the record from.
  - the toolchain, the native install or the host of the build, none of which it names. A
    cargo on PATH that is not rustup's need not honor RUSTUP_TOOLCHAIN.
  - what the run hands Cargo from its caller's environment beyond what step 3 refuses: the
    native install that SPDK_PKG_CONFIG_PATH names and CARGO_INCREMENTAL among them.
  - Git's own configuration of the checkout, by which the two reads can compare other files
    than the build reads: a work tree named elsewhere, a file-system monitor, a clean filter.
  - a file that changed and changed back while Cargo ran, an untracked file that a build
    script reads, and an entry that the index marks assume-unchanged or skip-worktree, which
    Git's status passes over.
  - a process of the same user that changes DIRECTORY during the run.
  - what an output does. A set is what the output printed about itself under its own digest.
The run waits for the three builds and for each output it starts, with no limit of its own, so
one that hangs holds it. A build that Cargo ends with an error leaves what Cargo said in
DIRECTORY/cargo-PACKAGE.txt, a new file of mode 0600 at most: its standard error and then its
messages, in which the compiler's errors stand as JSON. The line names that file. Where an
entry stood at that name the line says so, and nothing of the entry was touched; where the
file could not be made for another reason, this run saved nothing there, and the line gives
the error; where a write failed, as on a full disk, the line gives the error, and the file
can hold a part; where the file's close failed the line gives that error and says that the
file is not known to be kept whole. What a build script printed can stand in the file, so read it ahead of
handing it on. A run that ends at status 1, or at status 2 ahead of step 8, leaves
DIRECTORY, where it was made, with what Cargo built and no record. The name build-record
stands only behind a whole write: step 8 syncs build-record.writing ahead of the link and
DIRECTORY behind the removal, so behind a run that ended 0 the record and its name are
synced, as far as the file system keeps a synced file and a synced directory. The run syncs
no output and no directory above DIRECTORY. A power loss ahead of the end of step 8 can
leave build-record.writing beside no record, or neither name, and a record that it leaves
is whole, beside build-record.writing or alone. A write that fails ends 2 and can leave
build-record.writing, with a part of the text or with all of it; where the removal alone
failed the whole record stands beside it, and where the sync of DIRECTORY alone failed the
whole record stands alone, its name not known to be synced. A run that ends at status 120
behind a written record, where standard output refused the record's line, leaves the record
whole.";

/// The directory `given` names for the build, where the run takes the path: absolute UTF-8
/// with no `.` or `..` component and no brace, at which no entry stands.
///
/// # Errors
///
/// A sentence with the path and the cause for which it is refused.
fn directory(given: &OsStr) -> Result<&Path, String> {
    let refused = |cause: &str| {
        let shown = given.to_string_lossy();
        Err(format!("the directory {shown} is refused: {cause}"))
    };
    let Some(text) = given.to_str() else {
        return refused("the path is no UTF-8");
    };
    if !text.starts_with('/') {
        return refused("the path is not absolute");
    }
    if text.split('/').any(|part| part == "." || part == "..") {
        return refused("the path holds a . or a .. component");
    }
    if text.contains(['{', '}']) {
        return refused("the path holds a brace, which Cargo reads as a template");
    }
    match fs::symlink_metadata(text) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Path::new(text)),
        Err(error) => refused(&format!("the path is not read: {error}")),
        Ok(_) => refused("an entry stands at that path"),
    }
}

/// The toolchain that `workflow`, the bytes of [`WORKFLOW`], pins by the launcher's rule, and none
/// where the launcher would refuse the file. [`Input::Pin`] is the one reader of that rule here: it
/// refuses a file without one pin and gives the digest of the pin's line, by which the line is
/// found.
fn pin(workflow: &[u8]) -> Option<&str> {
    let pinned = Input::Pin.sha256(workflow).ok()?;
    let digest = |line: &[u8]| {
        Sha256::new()
            .chain_update(line)
            .chain_update(b"\n")
            .finalize()
    };
    let mut lines = workflow.split(|byte| matches!(byte, b'\n' | b'\r'));
    let line = lines.find(|line| digest(line)[..] == pinned)?;
    let value = line.split(|byte| *byte == b'"').nth(1)?;
    std::str::from_utf8(value).ok()
}

/// `environ` with the toolchain that `commit` of the checkout at `top` pins as [`TOOLCHAIN`], so
/// that each start of a rustup `cargo` under it takes that one and not the host's default. The
/// pin is the commit's and not the disk's, since the record names the commit as the source of
/// the build.
///
/// # Errors
///
/// The sentences of [`checkout::file`] for [`WORKFLOW`], one for a file that pins no single
/// toolchain, and one for an `environ` that selects another toolchain than the pin.
fn pinned(environ: &Environ, top: &Path, commit: &str) -> Result<Environ, String> {
    let workflow = checkout::file(environ, top, commit, WORKFLOW)?;
    let Some(pin) = pin(&workflow) else {
        return Err(format!(
            "the workflow {WORKFLOW} pins no single STABLE toolchain"
        ));
    };
    if environ::get(environ, TOOLCHAIN).is_some_and(|given| given != pin) {
        return Err(format!(
            "the environment sets {TOOLCHAIN} to another toolchain than the commit's file \
             {WORKFLOW} pins"
        ));
    }
    let mut under = environ.clone();
    environ::set(&mut under, TOOLCHAIN, pin.into());
    Ok(under)
}

/// The refusal of a checkout that is no longer at `commit` with every tracked file unchanged, and
/// none where it still is. `built` says that the builds ran ahead of this read.
///
/// # Errors
///
/// The sentences of [`checkout::read`].
fn changed(
    environ: &Environ,
    top: &Path,
    commit: &str,
    built: bool,
) -> Result<Option<String>, String> {
    let (place, span) = match built {
        true => (" behind the build", "during"),
        false => ("", "ahead of"),
    };
    let now = match checkout::read(environ, top)? {
        Source::Commit(now) if now == commit => return Ok(None),
        Source::Differing { commit: now, files } if now == commit => {
            return Ok(Some(format!(
                "refused: a tracked file of the checkout differs from the commit {commit}{place}: \
                 {files}"
            )));
        }
        Source::Commit(now) | Source::Differing { commit: now, .. } => now,
        Source::Uncommitted => "none".to_owned(),
    };
    Ok(Some(format!(
        "refused: the checkout's commit moved from {commit} to {now} {span} the build"
    )))
}

/// The run of `write` for the checkout at `top` into the directory `given` names, under
/// `environ`: the line of the record it wrote, or the refusals' lines of a checkout or of
/// outputs that it refused, behind which it wrote no record.
///
/// # Errors
///
/// The sentence of the first step that failed ahead of a judgment: the directory's path, an
/// ignored SIGCHLD, Git, the pinned toolchain, a shaped build, the directory's making, Cargo or
/// the record's write.
fn write(
    top: &Path,
    given: &OsStr,
    environ: &Environ,
) -> Result<Result<String, Vec<String>>, String> {
    let directory = directory(given)?;
    refuse_ignored_sigchld()?;
    let top = fs::canonicalize(top)
        .map_err(|error| format!("the top {} is not resolved: {error}", top.display()))?;
    unshaped_variables(environ)?;
    let commit = match checkout::read(environ, &top)? {
        Source::Commit(commit) => commit,
        Source::Uncommitted => {
            return Ok(Err(vec!["refused: the checkout has no commit".to_owned()]));
        }
        Source::Differing { commit, files } => {
            return Ok(Err(vec![format!(
                "refused: a tracked file of the checkout differs from the commit {commit}: {files}"
            )]));
        }
    };
    let building = pinned(environ, &top, &commit)?;
    unshaped(&building, &top)?;
    // Cargo's configuration read starts a program in the checkout. Without this read a file that
    // changed there and was put back during the builds would pass both other reads.
    if let Some(line) = changed(environ, &top, &commit, false)? {
        return Ok(Err(vec![line]));
    }
    let made = DirBuilder::new().mode(0o700).create(directory);
    made.map_err(|error| format!("the directory {} is not made: {error}", directory.display()))?;
    let built = outputs::built(&building, &top, directory, &commit)?;
    let behind = changed(environ, &top, &commit, true)?;
    let outputs = match (behind, built) {
        (None, Ok(outputs)) => outputs,
        (behind, built) => {
            let mut lines: Vec<String> = behind.into_iter().collect();
            lines.extend(built.err().into_iter().flatten());
            return Ok(Err(lines));
        }
    };
    let prints = match prints::printed(&outputs, &commit) {
        Ok(prints) => prints,
        Err(lines) => return Ok(Err(lines)),
    };
    let path = directory.join("build-record");
    let text = record::text(&commit, &outputs, &prints);
    let digest = record::write(&Disk, &path, &text).map_err(|error| {
        format!(
            "the record {} is not written and synced: {error}",
            path.display()
        )
    })?;
    Ok(Ok(format!(
        "build-record-sha256={digest} path={}",
        path.display()
    )))
}

/// The standard output of `build-record` for `args` in the checkout at `top` under `environ`:
/// the line of a written record for `write`, and the help for `-h`. Each control character of
/// a line is escaped.
///
/// # Errors
///
/// Exit 1 with the refusals' lines on standard output; exit 2 with one sentence for a run that
/// failed ahead of a judgment; and exit 2 with [`USAGE`] for other words.
pub fn answer(top: &Path, args: &[OsString], environ: &Environ) -> Result<String, Stop> {
    match args {
        [word, option, given] if word == "write" && option == "--directory" => {
            match write(top, given, environ) {
                Ok(Ok(line)) => Ok(format!("{}\n", escaped(&line))),
                Ok(Err(lines)) => {
                    let lines: Vec<String> = lines.iter().map(|line| escaped(line)).collect();
                    Err(Stop::exit(1, "").after(lines.join("\n") + "\n"))
                }
                Err(fault) => Err(Stop {
                    code: 2,
                    stdout: String::new(),
                    stderr: escaped(&fault),
                    named: true,
                }),
            }
        }
        [word] if word == "-h" || word == "--help" => Ok(format!("{USAGE}\n")),
        _ => Err(Stop::exit(2, USAGE)),
    }
}

/// `run` answers `args` for the checkout at `top` under this process's environment.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let environ: Environ = std::env::vars_os().collect();
    finish(NAME, || answer(top, args, &environ))
}
