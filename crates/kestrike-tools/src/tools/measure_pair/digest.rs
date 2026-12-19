//! [`hex`] gives the SHA-256 of a samples file's bytes, the digest that the record names as
//! `samples_sha256` and that `--samples-sha256` holds a file to.
//!
//! The digest is the `sha2` crate's. The workspace's manifest builds that crate optimized in the
//! dev profile, the profile the launcher builds the tools in, and a samples file holds up to
//! 8 GiB, so its one pass runs at the hasher's optimized speed. The workload file's digest, of a
//! file of at most 1 MiB, is `measure::sha256`'s, which `Workload::read` takes; the decision
//! record states the reason for the two routes, and the module's case holds this one to the
//! other's answer.

use sha2::{Digest as _, Sha256};

/// The SHA-256 of `bytes` as 64 lowercase hexadecimal digits, the form `measure::sha256::is_hex`
/// takes.
pub(super) fn hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
#[path = "digest_tests.rs"]
mod tests;
