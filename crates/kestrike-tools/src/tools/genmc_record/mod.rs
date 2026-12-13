//! The tool `genmc-record` writes the identity of a provisioned GenMC toolchain, the last step
//! of `verification/genmc/provision.sh`: `genmc-record PREFIX RECIPE COMMIT TOOLCHAIN NAME
//! LLVM_CONFIG CLANG CXX` writes `PREFIX/identity.json` and prints the same record on one line.
//! The record binds the upstream commit, the recipe and its patches, the built checker, the
//! libLLVM it loads, the shipped `genmc-std` tree, the compilers' versions and the Rust
//! toolchain, each file by its SHA-256, so the tool `judge-genmc` can hold a later run to them.
//! The record is written on Linux, where `judge-genmc` digests the `genmc-std` tree. On another
//! host the tool exits 1 with one line.

pub const NAME: &str = "genmc-record";

pub(crate) mod listing;
#[cfg(target_os = "linux")]
pub(crate) mod record;

#[cfg(target_os = "linux")]
pub use record::{Ended, Host, USAGE, answer, recorded, run, started};

/// `run` exits 1 with one line on standard error: the record's tree digest is the Linux judge's.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use crate::tools::json_field::document::{Stop, finish};

    finish(NAME, || {
        Err(Stop::refused(
            "the identity of a GenMC toolchain is recorded on a Linux host",
        ))
    })
}

#[cfg(all(test, target_os = "linux"))]
mod tests;
