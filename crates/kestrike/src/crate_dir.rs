//! The package directory from which a test reads the checkout it judges, by one rule for the crates
//! whose tests include this file.

use std::path::PathBuf;

/// The package's directory in the checkout under test: the one Cargo names to the test process it
/// starts, and the one the test was compiled in where the executable is started by hand. Checkouts
/// that share one target directory can run a test executable that another of them built, since
/// Cargo keys a workspace member by its path below the workspace, so the compile-time value alone
/// could name another checkout.
pub fn crate_dir() -> PathBuf {
    std::env::var_os("CARGO_MANIFEST_DIR")
        .map_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")), PathBuf::from)
}
