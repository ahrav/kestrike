//! The tool `end-to-end-inputs`: the boundary of the binary `kestrike-end-to-end`, whose root and
//! files stand under `crates/kestrike/benches/end_to_end/` behind one bin table of the cache crate's
//! manifest. `check` reads the compiler's own record of a fresh build of that binary and refuses a
//! library source among the binary's inputs. [`command`] holds the words and the help, which
//! states what a pass shows and what it leaves unread; [`targets`] reads Cargo's list of the
//! package's binary targets; [`fresh`] drives the build and finds its record; [`inputs`] judges
//! the record's files.
//!
//! Invariants owned by this tool:
//!
//! - NO FAULT READS AS A PASS: `check` exits 0 only where Cargo's list held the one root, the
//!   build compiled the binary's unit in a directory this run made, that directory held the
//!   unit's one record, the record listed the root, every listed file was judged and
//!   `crates/kestrike/src` was walked whole. Each other end is exit 1 with a refusal's line or
//!   exit 2 with a fault's line.
//! - THE FILE DECIDES, NOT ITS SPELLING: an input is judged by the place its path leads to with
//!   each link followed, and by the device and inode of the file there.

pub const NAME: &str = "end-to-end-inputs";

#[cfg(target_os = "linux")]
mod command;
#[cfg(target_os = "linux")]
pub(crate) mod fresh;
#[cfg(target_os = "linux")]
mod inputs;
#[cfg(target_os = "linux")]
mod targets;

#[cfg(target_os = "linux")]
pub use command::{USAGE, answer, run};
#[cfg(target_os = "linux")]
pub use inputs::candidates;

/// The package whose binary the check builds.
#[cfg(target_os = "linux")]
const PACKAGE: &str = "kestrike";

/// The binary target, by the name its bin table gives it.
#[cfg(target_os = "linux")]
const BINARY: &str = "kestrike-end-to-end";

/// The root that the one bin table names, from the checkout's top.
#[cfg(target_os = "linux")]
const ROOT: &str = "crates/kestrike/benches/end_to_end/kestrike-end-to-end.rs";

/// The directory of the library's sources, which the orderings check and the atomics check
/// classify, from the checkout's top.
pub const SOURCES: &str = "crates/kestrike/src";

/// `run` refuses the check on a host other than Linux, where the reader of Cargo's configuration
/// is built.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"end-to-end-inputs: error: the check needs Linux\n");
    2
}
