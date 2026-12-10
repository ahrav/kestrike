//! A harness receipt identifies the executable by the digest of its build inputs.

use sha2::{Digest as _, Sha256};

use crate::chaos_contract::values::under;
use crate::json::Text;
use crate::python::hex;
use crate::tools;

/// The package's directory below the repository's top; a build digest's paths are relative to it.
pub const PACKAGE: &str = "crates/kestrike-tools";

/// `kept` returns `false` when `judges::files(library)` returns `None`; otherwise it checks `frozen`
/// against each hashed path below the repository's top, as `judges::below_top` gives it.
pub fn kept(library: &str, frozen: &[Text]) -> bool {
    crate::judges::files(library).is_some_and(|files| {
        files
            .iter()
            .all(|path| under(&Text::from(crate::judges::below_top(path)), frozen))
    })
}

pub fn library(tool: &Text) -> Option<&'static str> {
    (*tool == tools::chaos_run_scenario::NAME).then_some("chaos_harness")
}

/// `digest_line` gives one line of a build digest's input: the SHA-256 of `data` in lowercase
/// hexadecimal, two spaces, `path` relative to the package's directory and a line feed.
pub fn digest_line(path: &str, data: &[u8]) -> String {
    format!("{}  {path}\n", hex(&Sha256::digest(data)))
}
