//! The tool `build-record`: `write` makes one release build of the seven programs a release
//! ships and writes one record of it, which names each output by the SHA-256 of its file, with
//! the commit the build was made from and the format set that each output but the owner's
//! printed. [`command`] holds the words, the help and the order of the checks; [`checkout`]
//! reads the commit and the tracked files; [`outputs`] drives the builds and takes each output
//! from Cargo's messages; [`prints`] starts each output for its revision and its set;
//! [`record`] writes the record's text. The inspector's word `kestrike-inspect formats built`
//! reads the record and holds laid files to it.
//!
//! Invariants owned by this tool:
//!
//! - ONE BUILD OF ONE COMMIT: a record is written only where the checkout's tracked files were
//!   those of one commit ahead of the builds and behind them, each build was given that commit
//!   as its revision and the toolchain that the commit's own workflow file pins, and Cargo's
//!   messages named one executable for each program that the
//!   build itself compiled, inside the directory this run made.
//! - THE WRITER'S OWN DIGEST: an output is named by the SHA-256 this tool computed over its
//!   file. A set stands under that digest only where the output, started by its path, printed
//!   the same digest.
//! - NO RECORD FOR A PART: where one output is refused, or prints no set that is bound to it,
//!   the run writes no record. The default owner prints no set and is seen to refuse the
//!   word; the record gives it the inspector's print under both digests and says so.
//! - NO BYTE OF CARGO'S OUTPUT: no line of the tool holds a byte that Cargo, Git or an output
//!   printed, apart from a commit's name, from the pin that the commit states, from an entry of
//!   Git's status, whose name a commit need
//!   not hold yet, and from the lines of the screen of a shaped build,
//!   which name the variables and the entries of Cargo's configuration that it refuses. What
//!   Cargo said of a build that failed stands in a file of the run's directory, which gives no
//!   other user access, and the line names the file. Where the file was not made, or not written
//!   whole, the line says so.

pub const NAME: &str = "build-record";

#[cfg(target_os = "linux")]
mod checkout;
#[cfg(target_os = "linux")]
mod command;
#[cfg(target_os = "linux")]
mod outputs;
#[cfg(target_os = "linux")]
mod prints;
#[cfg(target_os = "linux")]
mod record;

#[cfg(target_os = "linux")]
pub use command::{USAGE, answer, run};

/// The packages of a release with the programs each builds, a program by the name of its bin
/// target. Each package is built by a command of its own, so each program gets the features
/// of its own package's default build: one build of the three turns on `mac` of the crate
/// `digest` for the cache package and `result` of `serde_core` for the owner's.
#[cfg(target_os = "linux")]
const PACKAGES: [(&str, &[&str]); 3] = [
    (
        "kestrike",
        &[
            "kestrike-bind",
            "kestrike-client",
            "kestrike-inspect",
            "kestrike-record",
            "kestrike-soak",
        ],
    ),
    ("kestrike-aws", &[OWNER]),
    ("kestrike-reconciler", &["kestrike-reconciler"]),
];

/// The program whose default build refuses every command line and so prints no set.
#[cfg(target_os = "linux")]
const OWNER: &str = "kestrike-owner";

/// The program whose print stands in the record for the owner's file.
#[cfg(target_os = "linux")]
const INSPECTOR: &str = "kestrike-inspect";

/// `run` refuses the tool on a host other than Linux, where the reader of Cargo's configuration
/// is built.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"build-record: error: the tool needs Linux\n");
    2
}
