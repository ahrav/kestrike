//! `measure-raw-pair plan --workload FILE` prints the plan the raw cases run by, and
//! `measure-raw-pair lines --workload FILE --volume FILE --wire FILE [--record FILE]` checks the two raw
//! samples files against the tape and prints the kind's seven `MEASURE` lines.
//!
//! `run` returns the exit status: 0 once the plan or the lines are written whole, 1 for an input refused or
//! unread, 2 for a usage fault, 3 where the lines or the record are not written whole. A run that exits 1 or 2
//! leaves standard output empty and creates no record. A workload whose open part holds more rows than a part
//! of a raw samples file may is a refused input, for every word: no raw case's file of it would be read.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, BufReader, Write};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use super::raw::{Opened, Which};
use super::schedule::{self, Schedule};
use super::{NAME, derive, plan, record};
use crate::measure::input;
use crate::measure::workload::Workload;

const FILE_MAX_BYTES: u64 = 1 << 20;

pub const USAGE: &str = "usage: measure-raw-pair plan --workload FILE
       measure-raw-pair lines --workload FILE --volume FILE --wire FILE [--record FILE]
plan prints the figures of the workload file that the raw cases of the cache crate's test build run by, one
line each: object_bytes, metadata_bytes, population_objects, volume_gib, concurrency, steady_s, saturation_s
and raw_flush, each name and its values separated by single spaces.
lines reads the raw samples file of the volume and of the wire, builds the tape of their seed again from the
workload file, in memory, and refuses a file unless: its header names the workload's kind, its digest, one of
its seeds and a commit of 40 lowercase hexadecimal digits; both headers name one seed and one commit; its
facts follow the derivation; its open part holds the open section's first rate * steady_s rows with their
offsets, operations and classes; and its rate parts hold the depths 1 and concurrency, span saturation_s or
longer and hold their section's classes in order. A line of a file holds at most 4096 bytes and a part at
most 33554432 rows. It then prints one MEASURE line for each of the kind's seven rows. A latency line is a
nearest-rank quantile of sums: each counting row of the volume's open part that the line counts gives its
latency plus the wire's median over the counting rows of the wire's open part with the same operation, a
hit for a read and a fill for a write, and the same class, and low and high are the sums at the ranks of
the 95 percent interval. A row of the volume whose class has no counting row on the wire counts for no
line, and a sentence on standard error counts such rows. A throughput line is the smaller
of the volume's and the wire's body bytes a second at depth concurrency, with low and high the least and
greatest of ten equal parts. A rate and its ten parts are taken over a rate part's first saturation_s, the
span in which the part holds its depth: a row that ends behind it counts for no rate. A row that is not ok
counts for no line, and a sentence on standard error counts such rows; a line with no value prints no line
and one sentence on standard error.
--record FILE creates FILE, which holds no entry, with one JSON object: both headers and, for each part and
operation, the counts by outcome, the median, p90 and p99 in microseconds and the rate of a rate part, with
the large object's count, median and p99 for the open part's reads and hits and, for the hits and the fills
of the wire's open part, the count and the median of each class.
A workload file is read up to 1 MiB, and one whose open part, requests_per_second times steady_s, holds more
than 33554432 rows is refused: a part of a raw samples file holds no more. Exit 0 once the output is written
whole. Exit 1 for an input refused or unread and for a record path that holds an entry, with standard output
empty and no record created. Exit 2 for a usage fault or a target other than 64-bit Linux on x86-64 or
aarch64, ahead of the arguments. Exit 3 where a write of the lines or of the record returns an error: the
record is written ahead of the lines, so FILE can then stand, whole or in part, and a second run takes
another path.";

#[derive(Debug, PartialEq, Eq)]
pub enum Word {
    Plan,
    Lines {
        volume: PathBuf,
        wire: PathBuf,
        record: Option<PathBuf>,
    },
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
        Some((word, rest)) if word == "lines" => {
            let names = ["--workload", "--volume", "--wire", "--record"];
            let [workload, volume, wire, record] = input::flags(rest, names)?;
            let word = Word::Lines {
                volume: path(volume, "--volume")?,
                wire: path(wire, "--wire")?,
                record: record.map(PathBuf::from),
            };
            Ok((word, path(workload, "--workload")?))
        }
        Some((word, _)) => Err(format!("unknown word {word:?}")),
        None => Err("the word is missing".to_owned()),
    }
}

/// What `lines` writes: the lines' text, the sentences for standard error and the record's text.
#[derive(Debug, PartialEq, Eq)]
pub struct Output {
    pub lines: String,
    pub notes: Vec<String>,
    pub record: String,
}

/// Reads the volume's and the wire's samples files against `workload` and derives the output.
///
/// # Errors
///
/// A file that is unread or refused, with its path, and two headers of two seeds or of two commits.
pub fn judged(workload: &Workload, volume: &Path, wire: &Path) -> Result<Output, String> {
    let opened = |which: Which, path: &Path| {
        let file = input::open_regular(path).map_err(|error| format!("{path:?}: {error}"))?;
        let opened = Opened::open(which, BufReader::new(file), workload);
        opened.map_err(|refused| format!("{path:?}: {refused}"))
    };
    let (device, transport) = (opened(Which::Volume, volume)?, opened(Which::Wire, wire)?);
    let seed = device.seed();
    if transport.seed() != seed {
        let other = transport.seed();
        return Err(format!(
            "{volume:?} names the seed {seed} and {wire:?} the seed {other}"
        ));
    }
    if device.commit() != transport.commit() {
        let (built, other) = (device.commit(), transport.commit());
        return Err(format!(
            "{volume:?} names the commit {built} and {wire:?} the commit {other}"
        ));
    }
    let schedule = Schedule::of(workload, seed);
    let schedule = schedule.map_err(|unbuilt| format!("the tape of the seed {seed}: {unbuilt}"))?;
    let device = device.read(&schedule);
    let device = device.map_err(|refused| format!("{volume:?}: {refused}"))?;
    let transport = transport.read(&schedule);
    let transport = transport.map_err(|refused| format!("{wire:?}: {refused}"))?;
    let verdict = derive::derive(workload, &device, &transport);
    Ok(Output {
        lines: verdict.text(),
        notes: verdict.notes().to_vec(),
        record: record::text(workload, &device, &transport),
    })
}

/// What a run writes: the text for standard output, the sentences for standard error and, for `lines` with
/// `--record`, the record's path and text.
pub type Written = (String, Vec<String>, Option<(PathBuf, String)>);

/// Reads the arguments and the inputs for the target `os` and `arch` and derives what the run writes.
///
/// # Errors
///
/// The exit status with its sentence: 2 for a usage fault or another target, 1 for an input unread or refused,
/// a workload whose open part holds more rows than a part may among them.
pub fn decided(os: &str, arch: &str, args: &[OsString]) -> Result<Written, (u8, String)> {
    let (word, path) = input::admit(os, arch, args, arguments).map_err(|reason| (2, reason))?;
    let workload = input::file(&path, FILE_MAX_BYTES)
        .and_then(|bytes| Workload::read(&bytes).map_err(|refusal| refusal.to_string()));
    let workload = workload.map_err(|reason| (1, format!("{path:?}: {reason}")))?;
    schedule::open_rows(&workload).map_err(|unbuilt| (1, format!("{path:?}: {unbuilt}")))?;
    match word {
        Word::Plan => Ok((plan::text(&workload), Vec::new(), None)),
        Word::Lines {
            volume,
            wire,
            record,
        } => {
            let output = judged(&workload, &volume, &wire).map_err(|reason| (1, reason))?;
            let record = record.map(|path| (path, output.record));
            Ok((output.lines, output.notes, record))
        }
    }
}

/// Creates the record at `path`, which holds no entry, and writes `text` to it.
///
/// # Errors
///
/// 1 where the record is not created, a path that holds an entry among the causes, and 3 where it is not
/// written whole, each with its sentence.
pub fn recorded(path: &Path, text: &str) -> Result<(), (u8, String)> {
    let created = OpenOptions::new().write(true).create_new(true).open(path);
    let mut file =
        created.map_err(|error| (1, format!("{path:?}: the record is not created: {error}")))?;
    let written = file.write_all(text.as_bytes());
    written.map_err(|error| {
        (
            3,
            format!("{path:?}: the record is not written whole: {error}"),
        )
    })
}

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let mut err = io::stderr();
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let written = decided(os, arch, args).and_then(|(text, notes, record)| {
        for note in &notes {
            let _ = writeln!(err, "{NAME}: {note}");
        }
        match &record {
            Some((path, record)) => recorded(path, record).map(|()| text),
            None => Ok(text),
        }
    });
    let text = match written {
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
