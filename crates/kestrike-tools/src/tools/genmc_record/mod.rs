//! The tool `genmc-record` writes the identity of a provisioned GenMC toolchain, the last step
//! of `verification/genmc/provision.sh`: `genmc-record PREFIX RECIPE COMMIT TOOLCHAIN NAME
//! LLVM_CONFIG CLANG CXX` writes `PREFIX/identity.json` and prints the same record on one line.
//! The record binds the upstream commit, the recipe and its patches, the built checker, the
//! libLLVM it loads, the shipped `genmc-std` tree, the compilers' versions and the Rust
//! toolchain, each file by its SHA-256, so the tool `judge-genmc` can hold a later run to them.

pub const NAME: &str = "genmc-record";

pub(crate) mod record;

pub use record::{Ended, Host, USAGE, answer, recorded, run, started};

#[cfg(test)]
mod tests;
