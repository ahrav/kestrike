//! The one reader of a file's SHA-256 for the targets that state one: the
//! `abi` target, which prints the digest of the library it read, and the
//! `c_client` target, which forms the digest a get's fact holds and names
//! its finished directory by the digests of that directory's files.

mod sha256;

pub use sha256::sha256;
