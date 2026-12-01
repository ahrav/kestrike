//! `measure-tape tape --workload FILE --seed N` writes one measured run's tape to standard output.
//! `run` follows symbolic links and requires FILE to resolve to a regular file.
//! `run` refuses a FILE longer than `FILE_MAX_BYTES`, which is 1 MiB.
//!
//! `run` returns the exit status: 0 once `tape::write` has written and flushed the whole tape.
//! The status is 1 for a workload file `run` cannot read or refuses, and for a seed outside `seeds`.
//! `run` supports Linux on x86-64 and aarch64. A usage fault or an unsupported target yields status 2.
//! A run that exits 1 or 2 leaves standard output empty.
//! The status is 3 where writing the tape or duplicating standard output returns an error; standard
//! output may then hold a partial tape.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use crate::measure::input;
use crate::measure::tape::{self, TapeError};
use crate::measure::workload::Workload;

pub const NAME: &str = "measure-tape";

const FILE_MAX_BYTES: u64 = 1 << 20;

const USAGE: &str = "usage: measure-tape tape --workload FILE --seed N
A workload file is read up to 1 MiB; a larger file is refused with exit 1.
Exit 0 once the tape is written whole. Exit 1 for a workload file refused or unread and for a seed
outside the file's seeds, with standard output empty. Exit 2 for a usage fault or a target other
than 64-bit Linux on x86-64 or aarch64, ahead of the arguments, with standard output empty. Exit 3
where a write of the tape or the duplication of standard output returns an error; standard output
may then hold part of the tape.
These statuses hold for the faults the tool detects. A signal's default action ends the run with no
exit status of the tool's, which a caller reads as a failure: a write past a file size limit raises
SIGXFSZ, and an allocation the allocator refuses ends the process by a signal. The tool streams its
rows, so standard output may hold part of the tape when a signal ends the run.";

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let mut err = io::stderr();
    let (path, seed) = match input::admit(
        std::env::consts::OS,
        std::env::consts::ARCH,
        args,
        arguments,
    ) {
        Ok(found) => found,
        Err(reason) => {
            let _ = writeln!(err, "{NAME}: {reason}\n{USAGE}");
            return 2;
        }
    };
    let workload = input::file(&path, FILE_MAX_BYTES)
        .and_then(|bytes| Workload::read(&bytes).map_err(|refusal| refusal.to_string()));
    let workload = match workload {
        Ok(workload) => workload,
        Err(reason) => {
            let _ = writeln!(err, "{NAME}: {path:?}: {reason}");
            return 1;
        }
    };
    let written = match seed.filter(|seed| workload.seeds().contains(seed)) {
        Some(seed) => io::stdout()
            .as_fd()
            .try_clone_to_owned()
            .map_err(TapeError::from)
            .and_then(|out| tape::write(&workload, seed, &mut io::BufWriter::new(File::from(out)))),
        None => Err(TapeError::Seed),
    };
    match written {
        Ok(()) => 0,
        Err(TapeError::Seed) => {
            let _ = writeln!(err, "{NAME}: the seed is none of the workload file's seeds");
            1
        }
        Err(TapeError::Write(error)) => {
            let _ = writeln!(err, "{NAME}: the tape is not written whole: {error}");
            3
        }
    }
}

pub fn arguments(args: &[OsString]) -> Result<(PathBuf, Option<u64>), String> {
    let rest = match args.split_first() {
        Some((word, rest)) if word == "tape" => rest,
        Some((word, _)) => return Err(format!("unknown word {word:?}")),
        None => return Err("the word is missing".to_owned()),
    };
    let [workload, seed] = input::flags(rest, ["--workload", "--seed"])?;
    let workload = workload.ok_or("--workload is missing")?;
    let seed = seed.ok_or("--seed is missing")?;
    let digits = seed
        .to_str()
        .filter(|text| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
        .ok_or(format!("the seed {seed:?} is no integer"))?;
    Ok((PathBuf::from(workload), digits.parse().ok()))
}
