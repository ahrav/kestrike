//! The words of `lane-read` and the read each one starts.

use std::env::consts::ARCH;
use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::NAME;
use super::artifact::{artifact_rows, measured_rows, provisioned_apart};
use super::built::{library_record, target_executables, test_executable};
use super::declared::{
    INVENTORY, fuzz_seconds, isa, loom_crate, loom_modules, miri_controls, qualified,
    quint_apalache, quint_archives, quint_prefix, tlc_digests, tlc_prefix, tlc_urls, verus,
};
#[cfg(target_os = "linux")]
use super::evidence::evidence;
use super::exact::exact_names;
use super::killed::killed;
use super::listed::other_features;
use super::unheld::{kept, unheld};
use crate::text::Text;
use crate::tools::json_field::document::{Stop, finish};
use crate::verify_receipts::LANE_SCRIPT;

pub const USAGE: &str = "\
usage: lane-read loom-modules | miri-controls
       lane-read qualified LANE HARNESS
       lane-read isa LANE | loom-crate MODULE | fuzz-seconds LANE
       lane-read verus FILE | tlc-urls FILE | tlc-digests FILE | tlc-prefix FILE
       lane-read quint-archives FILE | quint-apalache FILE | quint-prefix FILE
       lane-read build-record FILE | check-record FILE | test-executable FILE
       lane-read worker-executables FILE
       lane-read other-features WHOLE PART
       lane-read unheld FILE | unheld-kept FILE SHA256
       lane-read killed NAME FILE
       lane-read evidence lane PATH [NAME ...]
       lane-read evidence run|join PATH SHARD [NAME ...]
       lane-read artifact-rows ARTIFACT ROWS SHA256
       lane-read provisioned-apart EVIDENCE INPUTS ARTIFACT KERNEL INITRD QEMU
       lane-read measured-rows ROWS SHA256
       lane-read exact-names TOP";

/// `answer` is [`answer_for`] on this host's architecture.
///
/// # Errors
///
/// `answer` returns exit 2 with the usage for a word it does not serve or a word with another
/// count of operands, and the read's own ending.
pub fn answer(args: &[OsString], inventory: &OsStr) -> Result<String, Stop> {
    answer_for(args, inventory, ARCH)
}

/// The standard output of `lane-read` for `args`, with `inventory` as the inventory's path and the
/// archives of the TLC and the Quint tools for `architecture`.
///
/// # Errors
///
/// Those of [`answer`].
pub(super) fn answer_for(
    args: &[OsString],
    inventory: &OsStr,
    architecture: &str,
) -> Result<String, Stop> {
    let word = args
        .first()
        .and_then(|word| word.to_str())
        .unwrap_or_default();
    match (word, &args[1.min(args.len())..]) {
        ("loom-modules", []) => loom_modules(inventory),
        ("miri-controls", []) => miri_controls(inventory),
        ("qualified", [lane, harness]) => {
            qualified(inventory, &Text::from_os(lane), &Text::from_os(harness))
        }
        ("isa", [lane]) => isa(inventory, &Text::from_os(lane)),
        ("loom-crate", [module]) => loom_crate(inventory, &Text::from_os(module)),
        ("fuzz-seconds", [lane]) => fuzz_seconds(inventory, &Text::from_os(lane)),
        ("verus", [file]) => verus(file),
        ("tlc-urls", [file]) => tlc_urls(file, architecture),
        ("tlc-digests", [file]) => tlc_digests(file, architecture),
        ("tlc-prefix", [file]) => tlc_prefix(file, architecture),
        ("quint-archives", [file]) => quint_archives(file, architecture),
        ("quint-apalache", [file]) => quint_apalache(file),
        ("quint-prefix", [file]) => quint_prefix(file, architecture),
        ("build-record", [file]) => match library_record(file, ".rlib")? {
            Ok(record) => Ok(record),
            Err(count) => Err(Stop::exit(1, "").after(format!(
                "the build reported {count} kestrike library artifacts\n"
            ))),
        },
        ("check-record", [file]) => library_record(file, ".rmeta")?.map_err(|count| {
            Stop::exit(
                1,
                &format!("cargo check reported {count} kestrike library artifacts"),
            )
        }),
        ("test-executable", [file]) => test_executable(file),
        ("worker-executables", [file]) => target_executables(file, "sim_worker"),
        ("other-features", [whole, part]) => other_features(whole, part),
        ("unheld", [file]) => unheld(OsStr::new(LANE_SCRIPT), file),
        ("unheld-kept", [file, digest]) => kept(file, digest),
        ("killed", [name, file]) => Ok(killed(name, file)),
        ("evidence", [kind, path, rest @ ..]) => evidence(kind, path, rest, USAGE),
        ("artifact-rows", [artifact, rows, measured]) => artifact_rows(artifact, rows, measured),
        ("provisioned-apart", [evidence, inputs, artifact, kernel, initrd, qemu]) => {
            provisioned_apart(evidence, [inputs, artifact, kernel, initrd, qemu])
        }
        ("measured-rows", [rows, measured]) => measured_rows(rows, measured),
        ("exact-names", [top]) => exact_names(Path::new(top)),
        _ => Err(Stop::exit(2, USAGE)),
    }
}

#[cfg(not(target_os = "linux"))]
fn evidence(
    _kind: &OsStr,
    _path: &OsStr,
    _rest: &[OsString],
    _usage: &str,
) -> Result<String, Stop> {
    Err(Stop::refused("the word evidence needs Linux"))
}

/// `run` ends as [`finish`] ends [`answer`] on `args` and the inventory of the working directory.
pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    finish(NAME, || answer(args, OsStr::new(INVENTORY)))
}
