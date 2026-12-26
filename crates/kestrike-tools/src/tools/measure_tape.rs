//! `measure-tape tape --workload FILE --seed N` writes one measured run's tape to standard output.
//! `run` follows symbolic links and requires FILE to resolve to a regular file.
//! `run` refuses a FILE longer than `FILE_MAX_BYTES`, which is 1 MiB.
//!
//! `run` returns the exit status: 0 once `tape::write` has written and flushed the whole tape.
//! `--help` returns 0 behind its text on standard output, and 3 where that write returns an error.
//! The status is 1 for a workload file `run` cannot read or refuses, and for a seed outside `seeds`.
//! A run that exits 1 or 2 leaves standard output empty.
//! The status is 3 where writing the tape or duplicating standard output returns an error; standard
//! output may then hold a partial tape.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use crate::measure::fio::{self, Devices};
use crate::measure::input;
use crate::measure::tape::{self, TapeError};
use crate::measure::workload::{Shape, Workload};

pub const NAME: &str = "measure-tape";

const FILE_MAX_BYTES: u64 = 1 << 20;

const USAGE: &str = "usage: measure-tape tape --workload FILE --seed N
       measure-tape fio-job --workload FILE
       measure-tape fio-shape-job --workload FILE --shape FILE --devices FILE
       measure-tape --help
--help prints this text on standard output and exits 0, or 3 where that write returns an error.
A usage fault prints its cause and the usage lines of its subcommand on standard error.
On the measurement road this tool stands first, ahead of measure-composed:
docs/agents/tools.md, section The measurement road.
A workload, shape or devices file is read up to 1 MiB; a larger file is refused with exit 1.
Exit 0 once the tape is written whole. Exit 1 for a workload file refused or unread and for a seed
outside the file's seeds, with standard output empty. Exit 2 for a usage fault or a target other
than 64-bit Linux on x86-64 or aarch64, ahead of the arguments, with standard output empty. Exit 3
where a write of the tape or the duplication of standard output returns an error; standard output
may then hold part of the tape.
fio-job exits with the same statuses for its job file, and with 1 also for a workload whose job file
cannot run as stated. The job file writes the whole span of DEVICE, the prefill first; its data is
lost. fio truncates the file it is given under --output. fio runs the job file on DEVICE as
  fio --filename='DEVICE' --size=BYTES --output-format=json --output='OUTPUT' 'JOBFILE'
where BYTES is sizes.volume_gib * 2^30 in decimal digits, OUTPUT is the file measure-judge fio reads
and JOBFILE is the path of the file that holds the fio-job text. That path stands with ./ ahead of
it, or as an absolute path, so that fio reads no option and no standard input in it.
OUTPUT stands with ./ ahead of it, or as an absolute path, as JOBFILE does: measure-judge fio
refuses a value of its own --output that begins with two dashes.
The quotes are the single quotes of a POSIX shell (sh, bash, dash, zsh), in which fio receives each
quoted word byte for byte, a backslash of DEVICE included. In such a shell a single quote inside a
word is written as '\\'' (the quote closed, an escaped quote, the quote opened again). DEVICE
is the word fio takes as its file name, and it names one path: each colon of the path takes one
added backslash right before it, also where the path already holds a backslash there, and fio takes
out the added one alone. The word holds no colon without that backslash, no ';', '#' or control
byte, no white space at either end, and is not '-'. A '$' of DEVICE reaches fio as written: fio
replaces ${NAME} and the keywords $pagesize, $mb_memory and $ncpus in the values of a job file, and
DEVICE is a word of its command line. DEVICE is UTF-8: fio writes each byte of the
word into its JSON as it is, with one backslash added ahead of a backslash and a double quote, and
measure-judge fio refuses an output that is not UTF-8. measure-judge fio refuses an output whose
file name breaks these rules of form. It checks that one name alone and no identity of the device
behind it. DEVICE is a block device or an existing regular file: the job file makes no file at an
absent path, and the prefill extends a regular file that is shorter than the span. measure-judge fio
judges the output of fio 3.32 alone: its fio version reads exactly fio-3.32. DEVICE and every
directory of its path exist before fio starts: fio makes the missing directories of the path, with
mode 0700 less the bits that the process's umask clears, before it fails on an absent file, and no
option of the job file prevents that.
An output that fio writes under that command run by hand has no receipt, so measure-judge fio calls
its lines diagnostic and refuses it with --targets; measure-judge fio-run writes the job file,
starts fio with that command and writes the receipt that measure-judge fio --targets requires.
A run by hand starts that command with SIGUSR1 blocked, as behind env --block-signal=USR1, or sends
fio no SIGUSR1 while it runs: the usage text of measure-judge states the rule, and measure-judge
fio-run starts fio with SIGUSR1 blocked.
fio-shape-job prints the job file of the raw mode at a shape, and exits as fio-job does. The shape
file is one JSON object of exactly read_ops, read_commands, read_ahead, buffer_bytes, table_depth
and metadata_commands, each an integer inside its type (u32, u32, u8, u32, u16, u32). The devices
file begins with no byte order mark and holds 1 to 64 names, one a line, each ended by a line feed,
each once, of at most 4,095 bytes and a word the rules of DEVICE admit with no '$' and no byte
order mark: in an option's value of a job file fio replaces ${NAME} with the environment's value of
NAME, the empty string where NAME is unset, and the keywords $pagesize, $mb_memory and $ncpus with
the system's values. The job file holds the prefill, the read rate and the
write rate, each one job a device, named by its section and the device's index; the first job of a
section alone holds stonewall=1, so fio runs a section's jobs at once and the sections in turn; each
job holds filename=DEVICE and description=workload_sha256=DIGEST shape_sha256=DIGEST, the SHA-256 of
the workload file and of the shape file. The prefill writes each device's span
in 1 MiB requests; its data is lost. The read rate reads at random at depth read_commands, the write
rate in sequence at table_depth - read_commands, both in requests of buffer_bytes for
durations.saturation_s uncapped. It exits 1 for a shape or devices file refused or unread, a span
above 2^63 - 1 bytes, the largest size fio reads, a buffer_bytes that is 0, no multiple of 4,096,
above 2,147,418,112 bytes or no divisor of the span, a
read_commands of 0, a table_depth - read_commands below 1, and a workload whose raw_flush is true.
fio-shape-job prints that job file with each device's name as its filename, for reading. One
program starts the job: measure-judge fio-run with --shape and --devices in the place of --device
opens each device, holds it, writes the job file with the name of each held descriptor in the
place of the device's name and starts fio, so fio opens the devices that fio-run admitted; the
usage text of measure-judge states that run and its receipt. The run overwrites every device the
devices file names: the prefill writes each device's whole span and the write rate writes over it.
Each name is a disposable device with nothing else using it.
These statuses hold for the faults the tool detects. A signal's default action ends the run with no
exit status of the tool's, which a caller reads as a failure: a write past a file size limit raises
SIGXFSZ, and an allocation the allocator refuses ends the process by a signal. The reservation of
each input file's buffer is the one allocation whose refusal the tool detects, as exit 1. The tool
streams its rows, so standard output may hold part of the tape when a signal ends the run.";

#[derive(Debug, PartialEq, Eq)]
pub enum Word {
    Tape(Option<u64>),
    FioJob,
    FioShapeJob { shape: PathBuf, devices: PathBuf },
}

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let mut err = io::stderr();
    let (word, path) = match input::admit(
        std::env::consts::OS,
        std::env::consts::ARCH,
        args,
        arguments,
    ) {
        Ok(found) => found,
        Err(_) if input::helps(std::env::consts::OS, std::env::consts::ARCH, args) => {
            return match writeln!(io::stdout(), "{USAGE}") {
                Ok(()) => 0,
                Err(error) => {
                    let _ = writeln!(err, "{NAME}: the usage text is not written whole: {error}");
                    3
                }
            };
        }
        Err(reason) => {
            let _ = write!(err, "{}", input::fault(NAME, USAGE, args, &reason));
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
    let out = io::stdout()
        .as_fd()
        .try_clone_to_owned()
        .map_err(TapeError::from);
    let what = match word {
        Word::Tape(_) => "tape",
        Word::FioJob | Word::FioShapeJob { .. } => "job file",
    };
    let written = match word {
        Word::Tape(seed) => match seed.filter(|seed| workload.seeds().contains(seed)) {
            Some(seed) => out.and_then(|out| {
                tape::write(&workload, seed, &mut io::BufWriter::new(File::from(out)))
            }),
            None => Err(TapeError::Seed),
        },
        Word::FioJob | Word::FioShapeJob { .. } => match job_text(&word, &workload, &path) {
            Ok(text) => out.and_then(|out| {
                let mut out = File::from(out);
                out.write_all(text.as_bytes()).map_err(TapeError::from)
            }),
            Err(reason) => {
                let _ = writeln!(err, "{NAME}: {reason}");
                return 1;
            }
        },
    };
    match written {
        Ok(()) => 0,
        Err(TapeError::Seed) => {
            let _ = writeln!(err, "{NAME}: the seed is none of the workload file's seeds");
            1
        }
        Err(TapeError::Write(error)) => {
            let _ = writeln!(err, "{NAME}: the {what} is not written whole: {error}");
            3
        }
    }
}

fn job_text(word: &Word, workload: &Workload, path: &Path) -> Result<String, String> {
    let Word::FioShapeJob { shape, devices } = word else {
        return fio::job_file(workload).map_err(|refusal| format!("{path:?}: {refusal}"));
    };
    let named = |path: &Path, reason: String| format!("{path:?}: {reason}");
    let read = |path: &Path| input::file(path, FILE_MAX_BYTES).map_err(|why| named(path, why));
    let record = Shape::read(&read(shape)?).map_err(|why| named(shape, why.to_string()))?;
    let names = Devices::read(&read(devices)?).map_err(|why| named(devices, why.to_string()))?;
    fio::shape_job_file(workload, &record, &names)
        .map_err(|why| format!("{path:?} with {shape:?}: {why}"))
}

pub fn arguments(args: &[OsString]) -> Result<(Word, PathBuf), String> {
    match args.split_first() {
        Some((word, rest)) if word == "fio-shape-job" => {
            let names = ["--workload", "--shape", "--devices"];
            let [workload, shape, devices] = input::flags(rest, names)?;
            let workload = PathBuf::from(workload.ok_or("--workload is missing")?);
            let shape = PathBuf::from(shape.ok_or("--shape is missing")?);
            let devices = PathBuf::from(devices.ok_or("--devices is missing")?);
            Ok((Word::FioShapeJob { shape, devices }, workload))
        }
        Some((word, rest)) if word == "fio-job" => {
            let [workload] = input::flags(rest, ["--workload"])?;
            let workload = workload.ok_or("--workload is missing")?;
            Ok((Word::FioJob, PathBuf::from(workload)))
        }
        Some((word, rest)) if word == "tape" => {
            let [workload, seed] = input::flags(rest, ["--workload", "--seed"])?;
            let workload = workload.ok_or("--workload is missing")?;
            let seed = seed.ok_or("--seed is missing")?;
            let digits = seed
                .to_str()
                .filter(|text| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
                .ok_or(format!("the seed {seed:?} is no integer"))?;
            Ok((Word::Tape(digits.parse().ok()), PathBuf::from(workload)))
        }
        Some((word, _)) => Err(format!("unknown word {word:?}")),
        None => Err("the word is missing".to_owned()),
    }
}
