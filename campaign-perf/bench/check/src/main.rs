//! `check build` and `check verify` expect the checkout root as their working directory.

mod building;
mod custody;
#[path = "../../src/inputs.rs"]
mod inputs;
#[path = "../../src/json.rs"]
#[expect(
    dead_code,
    reason = "the check reads a workload's kind, a run's record and a samples file's whole numbers"
)]
mod json;
mod measuring;
mod recipe;
#[path = "../../src/record.rs"]
#[expect(dead_code, reason = "the driver alone reads the generator")]
mod record;
mod samples;
#[path = "../../src/sha256.rs"]
mod sha256;
mod system;
mod tree;

#[cfg(test)]
mod building_tests;
#[cfg(test)]
mod contract_tests;
#[cfg(test)]
mod custody_tests;
#[cfg(test)]
mod main_tests;
#[cfg(test)]
mod measuring_tests;
#[cfg(test)]
mod recipe_tests;
#[cfg(test)]
mod samples_tests;
#[cfg(test)]
mod system_tests;
#[cfg(test)]
mod tree_tests;

use std::ffi::OsString;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "\
usage: check build [--survey] <recipe>
       check verify --inputs <dir> --bytes <n> --seed <n> --limit-s <n> [--compare whole]
Run from the root of the checkout as root on the cell.
`build` reads the measure build line of the recipe's section \"A later build of the kind\", builds the
binary kestrike-measure with that line's arguments and holds it to the tool measure-symbols. It builds
through the link CAMPAIGN_PERF_BUILD_LINK names, an absolute path in normal form in a directory that
its owner alone writes; it keeps <link>.lock beside the link, renames <link>.staged into the link's
place, and holds target/campaign-perf.lock of the checkout while it runs. It refuses a checkout whose
Cargo configuration changes the compiler, its flags, the profile or the lock file. It publishes the
measure executable, kestrike-tools and this check under target/campaign-perf/ once measure-symbols
has passed the measure, and none of the three otherwise. The check it publishes is the program that
runs it: behind a change of the check's sources, start it through the contract's build command, which
builds it from the tree. It then builds and publishes the driver, and
stops ahead of it with --survey. It exits 1 for a refused build, and a refused driver step leaves the
first three published.
`verify` makes one measure run of the workload.json and the shape.json of the directory --inputs names,
a path of plain names from the root of the checkout. It starts the measure's word `measure` for a
workload of kind ebs, and `kinds-measure` with the disk's serial and a constant cache name for one of
kind nvme. For one of kind hdd it starts `kinds-measure` with the volume's ID and no serial where the
serial is `vol` and hexadecimal digits, as an st1 volume's is, and with any other serial as it does for
kind nvme. A run of kind nvme takes the measure's compare `edges`, and with --compare whole the compare
`whole`, which every run of kind ebs or hdd takes. The run stands on the volume or the disk CAMPAIGN_PERF_DEVICE names and overwrites its
metadata units and the workload's objects inside --bytes: name a disposable one of this cell alone,
with its serial as /sys/block/<name>/device/serial states it in CAMPAIGN_PERF_VOLUME. It reads
CAMPAIGN_PERF_WC_MANIFEST and CAMPAIGN_PERF_STATE_ROOT too. It waits up to 120 seconds, or up to
--limit-s (1 to 604800) where that is shorter, for <state root>/device.lock, and holds it for the run;
the caller's kill bound stays at or above --limit-s plus 300 seconds. Under the lock it refuses to
start while the state root holds an entry other than run directories and device.lock, while a run
directory holds a cell-unstopped mark or a mappings record of this boot or of no boot, the record
at mappings, in cell-release or at cell-discard, while the
serial names another volume, or while the state root's file system holds under 9 GiB free. It hands
the measure as KESTRIKE_CELL_COMMIT the commit CAMPAIGN_PERF_BASE_COMMIT names, or else the Git tree
id of the checkout's files, and names it with its source on its first line and in check-commit of
the run directory. It exits 0 for a verified run, 101 by an assertion for a refused result, and 128
where it started no measure, where a signal ended the measure, where the measure exited 2 ahead of a
run, with a status above 2 beside no record of this launch that states exit 1, or with 1 over a record
of this launch that states exit 0, where behind
the measure's exit 0 the run's record or its samples are absent, unreadable, of another launch or of
other bytes than the record states, or where it
could not write one of its lines to standard output. An exit 1 of the measure reads 101 whatever its
record shows, but for a record of this launch that states exit 0, so a failure ahead of a run that
ends with exit 1 reads 101 as a refused result does. A status above 2 beside a record of this launch
that states exit 1 reads 101 too. Samples that a record of exit 0 holds by its digest beside an exit of 1
or above 2, and that fail an assertion on their rows, read 101 as well.";

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Parsed {
    Build { recipe: PathBuf, survey: bool },
    Verify(measuring::Options),
}

fn main() -> ExitCode {
    let top = match std::env::current_dir() {
        Ok(top) => top,
        Err(error) => return usage(&format!("the working directory cannot be read: {error}")),
    };
    match parsed(std::env::args_os().skip(1).collect()) {
        Ok(Parsed::Build { recipe, survey }) => building::build(&top, &recipe, survey),
        Ok(Parsed::Verify(options)) => measuring::verify(&top, &options),
        Err(reason) => usage(&reason),
    }
}

/// `build` accepts the recipe path in the platform's native encoding. Every other token must be UTF-8.
pub(crate) fn parsed(arguments: Vec<OsString>) -> Result<Parsed, String> {
    let mut rest = arguments.into_iter();
    let command = rest.next().map(OsString::into_string);
    match command {
        Some(Ok(command)) if command == "build" => match rest.as_slice() {
            [recipe] => Ok(Parsed::Build {
                recipe: PathBuf::from(recipe),
                survey: false,
            }),
            [flag, recipe] if flag == "--survey" => Ok(Parsed::Build {
                recipe: PathBuf::from(recipe),
                survey: true,
            }),
            _ => Err("build takes one recipe, behind --survey or alone".to_owned()),
        },
        Some(Ok(command)) if command == "verify" => {
            let words: Vec<String> = rest
                .map(|word| {
                    word.into_string()
                        .map_err(|word| format!("verify takes UTF-8 arguments, not {word:?}"))
                })
                .collect::<Result<_, _>>()?;
            measuring::Options::parse(&words).map(Parsed::Verify)
        }
        _ => Err("a command of build or verify".to_owned()),
    }
}

fn usage(reason: &str) -> ExitCode {
    let _ = writeln!(std::io::stderr().lock(), "check: {reason}\n{USAGE}");
    ExitCode::from(measuring::UNKNOWN)
}
