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
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use crate::measure::tape::{self, TapeError};
use crate::measure::workload::Workload;

pub const NAME: &str = "measure-tape";

const FILE_MAX_BYTES: u64 = 1 << 20;

/// Opening a FIFO read-only with `O_NONBLOCK` lets `run` check the file type before a writer
/// connects.
const O_NONBLOCK: i32 = 0o4000;

/// Opening a terminal device with `O_NOCTTY` preserves the process's controlling-terminal state.
const O_NOCTTY: i32 = 0o400;

const USAGE: &str = "usage: measure-tape tape --workload FILE --seed N";

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let mut err = io::stderr();
    let (path, seed) = match admit(std::env::consts::OS, std::env::consts::ARCH, args) {
        Ok(found) => found,
        Err(reason) => {
            let _ = writeln!(err, "{NAME}: {reason}\n{USAGE}");
            return 2;
        }
    };
    let mut bytes = Vec::new();
    let read = fs::metadata(&path)
        .and_then(|meta| regular(meta, "the path names no regular file"))
        .and_then(|()| open_regular(&path))
        .and_then(|file| file.take(FILE_MAX_BYTES + 1).read_to_end(&mut bytes));
    let workload = match read {
        Ok(length) if length as u64 > FILE_MAX_BYTES => {
            Err(format!("the file is longer than {FILE_MAX_BYTES} bytes"))
        }
        Ok(_) => Workload::read(&bytes).map_err(|refusal| refusal.to_string()),
        Err(error) => Err(error.to_string()),
    };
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

fn regular(meta: fs::Metadata, refusal: &'static str) -> io::Result<()> {
    match meta.is_file() {
        true => Ok(()),
        false => Err(io::Error::other(refusal)),
    }
}

/// `O_NONBLOCK` lets `open_regular` check a FIFO before a writer connects.
pub fn open_regular(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    let flags = O_NONBLOCK | O_NOCTTY;
    let file = options.read(true).custom_flags(flags).open(path)?;
    let opened = file.metadata();
    opened
        .and_then(|meta| regular(meta, "the opened file is no regular file"))
        .map(|()| file)
}

pub fn supported(os: &str, arch: &str) -> bool {
    os == "linux" && matches!(arch, "x86_64" | "aarch64")
}

pub fn admit(os: &str, arch: &str, args: &[OsString]) -> Result<(PathBuf, Option<u64>), String> {
    match supported(os, arch) {
        true => arguments(args),
        false => Err("the tool runs on Linux for x86-64 and aarch64 alone".to_owned()),
    }
}

fn arguments(args: &[OsString]) -> Result<(PathBuf, Option<u64>), String> {
    let mut args = args.iter();
    match args.next() {
        Some(word) if word == "tape" => {}
        Some(word) => return Err(format!("unknown word {word:?}")),
        None => return Err("the word is missing".to_owned()),
    }
    let (mut workload, mut seed) = (None, None);
    while let Some(flag) = args.next() {
        let slot = match flag.to_str() {
            Some("--workload") => &mut workload,
            Some("--seed") => &mut seed,
            _ => return Err(format!("unknown argument {flag:?}")),
        };
        if slot.is_some() {
            return Err(format!("{flag:?} repeats"));
        }
        let value = args
            .next()
            .filter(|value| !value.to_string_lossy().starts_with("--"));
        *slot = Some(value.ok_or(format!("{flag:?} takes a value"))?);
    }
    let workload = workload.ok_or("--workload is missing")?;
    let seed = seed.ok_or("--seed is missing")?;
    let digits = seed
        .to_str()
        .filter(|text| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
        .ok_or(format!("the seed {seed:?} is no integer"))?;
    Ok((PathBuf::from(workload), digits.parse().ok()))
}
