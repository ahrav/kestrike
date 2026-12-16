//! `measure-raw-pair plan --workload FILE` prints the plan the raw cases run by.
//!
//! `run` returns the exit status: 0 once the plan is written whole, 1 for an input refused or unread, 2 for a
//! usage fault or a target other than 64-bit Linux on x86-64 or aarch64, 3 where the plan is not written whole:
//! standard output is not duplicated, or a write to it returns an error. A run that exits 1 or 2 leaves
//! standard output empty.
//! A workload whose open part holds more rows than a part of a raw samples file may is a refused input, for
//! every word: no raw case's file of it would be read.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use super::{NAME, plan, schedule};
use crate::measure::input;
use crate::measure::workload::Workload;

const FILE_MAX_BYTES: u64 = 1 << 20;

pub const USAGE: &str = "usage: measure-raw-pair plan --workload FILE
plan prints the figures of the workload file that the raw cases of the cache crate's test build run by, one
line each: object_bytes, metadata_bytes, population_objects, volume_gib, concurrency, steady_s, saturation_s
and raw_flush, each name and its values separated by single spaces.
A workload file is read up to 1 MiB, and one whose open part, requests_per_second times steady_s, holds more
than 33554432 rows is refused: a part of a raw samples file holds no more. A workload whose tape holds more
than 33554432 rows in a section is refused as well: requests_per_second times the longer of steady_s and
restart_span_s in its open section, or population_objects in each of its two others. The tool holds the
tape's text whole where it builds the tape again, and at that count the text of the rows is under 3 GB:
33554432 rows of at most 28, 34 and 27 bytes in the load, the open and the saturation section, in a buffer
that grows by doubling. Exit 0 once the output is written
whole. Exit 1 for an input refused or unread, with standard output empty. Exit 2 for a usage fault or a
target other than 64-bit Linux on x86-64 or aarch64, ahead of the arguments. Exit 3 where the duplication of
standard output or a write of the output returns an error.";

#[derive(Debug, PartialEq, Eq)]
pub enum Word {
    Plan,
}

/// The workload `bytes` hold, where a raw case's file of it would be read: the workload reader takes the bytes,
/// the open part holds no more rows than a part of a raw samples file may, and no section of the workload's
/// tape holds more rows than that.
///
/// # Errors
///
/// The workload reader's refusal, the count of an open part above a part's rows and the count of a section of
/// the tape above them, each as its sentence.
fn admitted(bytes: &[u8]) -> Result<Workload, String> {
    let workload = Workload::read(bytes).map_err(|refusal| refusal.to_string())?;
    schedule::open_rows(&workload).map_err(|unbuilt| unbuilt.to_string())?;
    Ok(workload)
}

pub fn arguments(args: &[OsString]) -> Result<(Word, PathBuf), String> {
    let path = |value: Option<&OsString>, flag: &str| {
        value.map(PathBuf::from).ok_or(format!("{flag} is missing"))
    };
    match args.split_first() {
        Some((word, rest)) if word == "plan" => {
            let [workload] = input::flags(rest, ["--workload"])?;
            Ok((Word::Plan, path(workload, "--workload")?))
        }
        Some((word, _)) => Err(format!("unknown word {word:?}")),
        None => Err("the word is missing".to_owned()),
    }
}

/// Reads the arguments and the workload file for the target `os` and `arch` and derives the text the run writes
/// to standard output.
///
/// # Errors
///
/// The exit status with its sentence: 2 for a usage fault or another target, 1 for an input unread or refused,
/// a workload whose open part holds more rows than a part may among them.
pub fn decided(os: &str, arch: &str, args: &[OsString]) -> Result<String, (u8, String)> {
    let (word, path) = input::admit(os, arch, args, arguments).map_err(|reason| (2, reason))?;
    let workload = input::file(&path, FILE_MAX_BYTES).and_then(|bytes| admitted(&bytes));
    let workload = workload.map_err(|reason| (1, format!("{path:?}: {reason}")))?;
    match word {
        Word::Plan => Ok(plan::text(&workload)),
    }
}

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let mut err = io::stderr();
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let text = match decided(os, arch, args) {
        Ok(text) => text,
        Err((status, reason)) => {
            let _ = writeln!(err, "{NAME}: {reason}");
            if status == 2 {
                let _ = writeln!(err, "{USAGE}");
            }
            return status;
        }
    };
    let out = io::stdout().as_fd().try_clone_to_owned();
    match out.and_then(|out| File::from(out).write_all(text.as_bytes())) {
        Ok(()) => 0,
        Err(error) => {
            let _ = writeln!(err, "{NAME}: the output is not written whole: {error}");
            3
        }
    }
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
