//! The builds of a record and their outputs. Each package of [`PACKAGES`] is built by one
//! `cargo build --locked --release --message-format=json` that names its programs by `--bin`
//! and no feature, into the run's directory as the target directory and the build directory,
//! with the commit as `KESTRIKE_SOURCE_REVISION`. An output is the one executable that Cargo's
//! messages name for a program as compiled by this build, inside that directory, and it is
//! named by the SHA-256 this module computes over its file.

use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};
use std::process;

use super::PACKAGES;
use crate::environ::Environ;
use crate::fixtures::close;
use crate::guest_binder::sha256;
use crate::tools::end_to_end_inputs::fresh::ran;
use crate::tools::lane_read::built::compiled_executables;

/// One output of the builds.
pub(super) struct Output {
    /// The program's name.
    pub(super) name: &'static str,
    /// The executable's path, as Cargo's message spells it.
    pub(super) path: PathBuf,
    /// The SHA-256 of the executable's bytes, as 64 lowercase hexadecimal digits.
    pub(super) digest: String,
}

/// Writes what Cargo said in `built` to a new file at `path`, of mode 0600 at most: its standard
/// error and then its standard output, which holds the compiler's errors as JSON messages. The
/// words it gives end a sentence on what Cargo said: the file's place, or what stands at `path`
/// where the output is not there whole. `close` closes the written file and gives the error that a
/// file system returns no earlier than there.
fn kept(
    path: &Path,
    built: &process::Output,
    close: impl FnOnce(File) -> io::Result<()>,
) -> String {
    let shown = path.display();
    let mut options = OpenOptions::new();
    let made = options.write(true).create_new(true).mode(0o600).open(path);
    let mut file = match made {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            return format!("not kept: an entry stands at {shown}, of which nothing was touched");
        }
        Err(error) => return format!("not kept: {shown} is not made: {error}"),
    };
    let wrote = file.write_all(&built.stderr);
    if let Err(error) = wrote.and_then(|()| file.write_all(&built.stdout)) {
        return format!(
            "not kept whole: the write to {shown} ended with {error}, and the file can hold a part"
        );
    }
    match close(file) {
        Ok(()) => format!("in {shown}"),
        Err(error) => {
            format!("not known to be kept whole: the close of {shown} ended with {error}")
        }
    }
}

/// Cargo's JSON messages of the release build of `programs` of `package` into `directory` at
/// the revision `commit`.
///
/// # Errors
///
/// The sentences of a Cargo that does not start, and one for a build that ends otherwise than
/// at status 0, with Cargo's status, no byte of its output and the words of [`kept`] on the file
/// `cargo-PACKAGE.txt` of `directory`.
fn messages(
    environ: &Environ,
    top: &Path,
    directory: &Path,
    commit: &str,
    (package, programs): (&str, &[&str]),
) -> Result<String, String> {
    let words = ["build", "--locked", "--release", "--message-format=json"];
    let mut words = words.map(OsStr::new).to_vec();
    words.extend(["-p", package].map(OsStr::new));
    for program in programs {
        words.extend(["--bin", program].map(OsStr::new));
    }
    words.extend([OsStr::new("--target-dir"), directory.as_os_str()]);
    let built = ran(environ, top, &words, &|cargo| {
        cargo.env("CARGO_BUILD_BUILD_DIR", directory);
        cargo.env("KESTRIKE_SOURCE_REVISION", commit);
    })?;
    if !built.status.success() {
        let path = directory.join(format!("cargo-{package}.txt"));
        let place = kept(&path, &built, close);
        return Err(format!(
            "the build of {package} failed: cargo build ended with {}, and what Cargo said is {place}",
            built.status
        ));
    }
    Ok(String::from_utf8_lossy(&built.stdout).into_owned())
}

/// The SHA-256 of the regular file at `path`. The open waits for no pipe's writer, and a file
/// of another kind is refused by the kind of the opened descriptor, ahead of the read.
fn digest(path: &Path) -> io::Result<String> {
    let mut options = OpenOptions::new();
    let file = options
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    sha256(file)
}

/// The output of `program` that the executables `named` for it give, where `named` are the
/// executables of Cargo's messages that this build compiled for the program.
///
/// # Errors
///
/// The refusal's line for another count than one of executables, for one that stands outside
/// `directory` or whose path climbs, and for a file that is not read whole.
fn output(program: &'static str, named: &[String], directory: &Path) -> Result<Output, String> {
    let path = match named {
        [] => {
            return Err(format!(
                "refused: the build compiled no output {program}: Cargo's messages name no \
                 executable of that program that this build compiled"
            ));
        }
        [path] => PathBuf::from(path),
        _ => {
            return Err(format!(
                "refused: Cargo's messages name {} compiled executables of {program}, not one",
                named.len()
            ));
        }
    };
    let climbs = path.components().any(|part| part == Component::ParentDir);
    if climbs || !path.starts_with(directory) {
        return Err(format!(
            "refused: Cargo's messages name the output {program} outside the build's directory"
        ));
    }
    match digest(&path) {
        Ok(digest) => Ok(Output {
            name: program,
            path,
            digest,
        }),
        Err(error) => Err(format!(
            "refused: the output {program} is not read whole: {error}"
        )),
    }
}

/// The outputs of the builds of the checkout at `top` into `directory` at the revision
/// `commit`, in the order of their names, or the refusals' lines where an output is refused:
/// one line for each refused program, and one for each later output whose digest an earlier
/// output holds.
///
/// # Errors
///
/// The sentences of [`messages`], and one for messages that are not read.
pub(super) fn built(
    environ: &Environ,
    top: &Path,
    directory: &Path,
    commit: &str,
) -> Result<Result<Vec<Output>, Vec<String>>, String> {
    let mut named = Vec::new();
    for (package, programs) in PACKAGES {
        let messages = messages(environ, top, directory, commit, (package, programs))?;
        for program in programs {
            // The reader's sentence can quote a text of the messages, so the line states the
            // package alone.
            let executables = compiled_executables(messages.clone(), program)
                .map_err(|_| format!("Cargo's messages of the build of {package} are not read"))?;
            named.push((*program, executables));
        }
    }
    named.sort_unstable_by_key(|(program, _)| *program);
    let (mut outputs, mut refusals) = (Vec::<Output>::new(), Vec::new());
    for (program, executables) in &named {
        match output(program, executables, directory) {
            Ok(output) => {
                if let Some(other) = outputs.iter().find(|held| held.digest == output.digest) {
                    refusals.push(format!(
                        "refused: the outputs {} and {program} have one SHA-256",
                        other.name
                    ));
                }
                outputs.push(output);
            }
            Err(line) => refusals.push(line),
        }
    }
    Ok(match refusals.is_empty() {
        true => Ok(outputs),
        false => Err(refusals),
    })
}

#[cfg(test)]
#[path = "outputs_tests.rs"]
mod tests;
