//! The Kani judge pins the Kani installation and credits each declared harness only from a complete,
//! terse, parallel `cargo kani` run of the harness's batch.
//!
//! The declaration is `verification/kani/expected.json`; [`declaration`] expands its band families
//! into harnesses and refuses a declaration whose covers, unreachable pins, CBMC arguments, batch
//! budgets, weights, comparison lists or gap closures fail its checks. A profile runs as the batches
//! [`declaration::batches`] cuts, each one `cargo kani` process with files `kani.argv`, `kani.txt` and
//! `kani.exit` for a profile of one batch and `kani-N.*` for batch N of a profile of several. The lane
//! writes the run record [`RUN_RECORD`] as the batches run ([`run::record_run`]), and
//! [`judge::derive`] judges the evidence directory: the identity, the manifests, the dependency
//! record [`built::LISTED`], the source surface, the cargo configuration, the listing, the run
//! record and each batch, in that order, and derives the
//! report and the receipt. A refusal carries the judge's exit code: 1 an outcome mismatch, 2 a tool
//! failure or drift, 3 an interrupted run.
//!
//! Every path the judge reads is under the checkout's top or the evidence directory its starter
//! names, and the judge trusts both: it reads, hashes and writes them by name.

pub mod built;
pub mod command;
pub mod compare;
pub mod counts;
pub mod declaration;
pub mod evidence;
pub mod identity;
pub mod judge;
pub mod output;
pub mod run;
pub mod surface;
pub(crate) mod top;

pub use declaration::{Declaration, Harness, batch_files, batches, declaration, profile_cases};
pub use surface::{
    COMPILED, GIT_SECONDS, MANIFESTS, PACKAGES, build_sources, compiled_sources, packages,
};

#[cfg(target_os = "linux")]
pub(crate) fn bounded(
    child: std::process::Child,
    words: &str,
) -> Result<std::process::Output, crate::genmc::refusal::Error> {
    use crate::genmc::refusal::{Error, tool_failure};
    match crate::process::captured_within(child, run::GIT_SECONDS, &crate::process::INTERRUPT) {
        Ok(Ok(Some(output))) => Ok(output),
        Ok(Ok(None)) => Err(tool_failure(format!(
            "{words} did not end within {} seconds",
            run::GIT_SECONDS.as_secs()
        ))),
        Ok(Err(error)) => Err(Error::Os(error)),
        Err(crate::process::Interrupted(signal)) => Err(Error::Os(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            format!("{words}: signal {signal} arrived"),
        ))),
    }
}

/// The declaration, relative to the checkout's top.
pub const EXPECTED: &str = "verification/kani/expected.json";
/// The Verus declaration, whose verified items close a band family's gaps.
pub const VERUS: &str = "verification/verus/expected.json";
/// The trust inventory, whose trusted rows a family's closure trusts.
pub const INVENTORY: &str = "verification/verus/inventory.json";
/// The one CBMC argument a declaration may pass through `--cbmc-args`.
pub const FIELD_SENSITIVITY: &str = "--max-field-sensitivity-array-size";
/// Each entry maps a Kani release to the CBMC version the release bundles and the
/// [`FIELD_SENSITIVITY`] size that the comparison of runs with and without the argument accepted for
/// every compared harness.
pub const COMPARED: [(&str, &str, &str); 1] = [("0.68.0", "6.11.0", "128")];
/// The lane's run record, which it writes as its batches run.
pub const RUN_RECORD: &str = "kani-run.json";
/// The largest worker count a batch's `-j N` of 1 to 6 digits can state.
pub const WORKERS: u64 = 999_999;
/// The actions of `record`, in the order the lane takes them.
pub const ACTIONS: [&str; 5] = ["begin", "remaining", "batch", "timeout", "complete"];
/// The three files each batch writes: its command, one argument per line, its output and its exit
/// code.
pub const KINDS: [&str; 3] = ["argv", "txt", "exit"];

pub const HEAD_WORDS: usize = 6;

/// `command_head` returns the first words of each `cargo kani` command the lane runs for
/// `package`: the library target, with each harness named exactly.
pub fn command_head(package: &str) -> [String; HEAD_WORDS] {
    ["cargo", "kani", "-p", package, "--lib", "--exact"].map(str::to_owned)
}

/// `stated_head` renders [`command_head`] for `package` as one line of a refusal.
pub fn stated_head(package: &dyn std::fmt::Display) -> String {
    command_head(&package.to_string()).join(" ")
}

/// A refusal of a batch's command quotes this many of its leading words.
pub const BATCH_QUOTE: usize = HEAD_WORDS + 3;

/// A refusal of a comparison arm's command quotes this many of its leading words.
pub const ARM_QUOTE: usize = HEAD_WORDS + 1;

/// `compared` gives the CBMC version and the field-sensitivity size [`COMPARED`] records for the Kani
/// release `kani`, or `None` for a release it does not record.
pub fn compared(kani: &str) -> Option<(&'static str, &'static str)> {
    COMPARED
        .iter()
        .find(|(release, _, _)| *release == kani)
        .map(|(_, cbmc, size)| (*cbmc, *size))
}

/// `is_batch_file` is true where the whole `name` is `kani`, optionally followed by `-` and zero or
/// more characters other than `\n`, then `.argv`, `.txt` or `.exit`.
pub fn is_batch_file(name: &str) -> bool {
    let Some(stem) = KINDS.iter().find_map(|kind| {
        name.strip_suffix(kind)
            .and_then(|rest| rest.strip_suffix('.'))
    }) else {
        return false;
    };
    stem == "kani"
        || stem
            .strip_prefix("kani-")
            .is_some_and(|rest| !rest.contains('\n'))
}

/// `located_batch` gives the suffix that names batch `number` in a refusal of a profile of `count`
/// batches, and the empty text for a profile of one batch.
pub fn located_batch(number: usize, count: usize) -> String {
    if count == 1 {
        String::new()
    } else {
        format!(" (batch {number} of {count})")
    }
}

#[cfg(test)]
#[path = "configuration_tests.rs"]
mod configuration;
#[cfg(test)]
#[path = "facts_tests.rs"]
mod facts;
#[cfg(test)]
mod replay_tests;
#[cfg(test)]
mod surface_tests;
