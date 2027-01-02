//! The words of `measure-compare`, the read of its three files and its exit status.
//!
//! NO SILENT PASS: [`run`] returns 0 only behind a report that holds a `clear` line for every
//! row of the record. An open standard output took that report whole; a closed one takes no
//! byte and leaves the status as the rows give it. An input that cannot be judged prints no
//! line on standard output.

use std::ffi::OsString;
use std::io;
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use super::NAME;
use super::rows::compared;
use crate::measure::input;
use crate::stream::{block_file_size_signal, catch_file_size_signal, emit};

/// The most bytes of each input file.
const FILE_MAX_BYTES: u64 = 1 << 20;

/// The three flags, in the order of the files that [`compared`] takes.
const FLAGS: [&str; 3] = ["--lines", "--baseline", "--targets"];

const USAGE: &str = "usage: measure-compare rows --lines FILE --baseline FILE --targets FILE
On the measurement road this tool stands last, behind measure-pair:
docs/agents/tools.md, section The measurement road. Section The tool measure-compare there
states the record's form.
rows holds one run of the end-to-end benchmark against the benchmark's recorded baseline.
--lines is a file of the run's MEASURE lines alone, as measure-pair lines prints them;
--baseline is the record; --targets is the targets file of the record's kind. Each file holds
at most 1 MiB. Of a line the tool reads its target, its value and the marks under members, and
nothing else: it does not show that measure-pair wrote the line. The tool names no kind: the
record's kind, the targets file's and the prefix of each target agree. No input states the
workload that the run played: the caller holds the run's workload file to the record's
workload_sha256.
For each row of the record, in the record's order, it prints on standard output
  COMPARE {\"target\": T, \"direction\": D, \"value\": V, \"figure\": F, \"noise_floor\": N,
  \"spread\": S, \"floors_read_on\": R, \"word\": W}
and then one closing line,
  COMPARED {\"rows\": n, \"clear\": n, \"worse\": n, \"no_line\": n, \"no_target\": n, \"head_lead\": n}
with each number as its file's token and null where a file gives none. A row takes the first
word that holds: no-target, the targets file holds no row of its target; no-line, the run has
no line for it; head-lead, the recorded spread stands above the row's noise floor, so the row
goes to the head lead and is not judged clear; worse, for a below row the run's value less the
figure is above the floor, for an above row the figure less the run's value is; clear, every
other row, equality among them. The comparison is exact, in decimals: a whole number is read
by its digits, and a number with a fraction or an exponent is refused where its token holds
more digits than a double carries or states a value beyond a double's range, so a record whose
row's five values lie so far apart that no such token states their spread is refused by the
spread's path. A line whose target the record lacks passes with a note on standard error. On an
input that can be judged, a line that carries the mark owner_unstated, whose run states no
patches of its owner, gets a note there too, and the mark changes no verdict.
Exit 0: every row of the record is clear. Exit 1: a row is not clear, with every line printed;
or an input that cannot be judged, with standard output empty and one diagnostic on standard
error that names the file and the reason: a file that is absent or not read, a record that
lacks a member of its form or holds one that is unknown or of another type, a figure that is
not the median of its five runs' values or a spread that is not their greatest less their
least, kinds that differ, a targets row that states no direction or no noise floor, a line
that is no MEASURE line, a value that is no number or one that is refused as above, a target
that stands twice, or a line that carries the mark no_install or no_digests; or a report that
standard output does not take whole, with one diagnostic that names the stream. A diagnostic is
written as a best effort, and a path or a member's name that holds a line feed is written as it
stands. A closed standard output takes no line and leaves the status as the rows give it.
Exit 2: a usage fault, with its cause and this text; a target other than 64-bit Linux on
x86-64 or aarch64; or a SIGXFSZ that cannot be caught.
";

/// The three files that the words `args` name, in the order of [`FLAGS`].
fn arguments(args: &[OsString]) -> Result<[PathBuf; 3], String> {
    let Some((_, rest)) = args.split_first().filter(|(word, _)| *word == "rows") else {
        return Err("the first word is not rows".to_owned());
    };
    let values = input::flags(rest, FLAGS)?;
    let mut files: [PathBuf; 3] = Default::default();
    for ((file, value), flag) in files.iter_mut().zip(values).zip(FLAGS) {
        *file = PathBuf::from(value.ok_or(format!("{flag} is missing"))?);
    }
    Ok(files)
}

/// Writes `text` behind the tool's name on standard error, as a best effort, and gives `exit`.
fn said(text: &str, exit: u8) -> u8 {
    let _ = emit(io::stderr().as_fd(), &format!("{NAME}: {text}\n"));
    exit
}

/// `run` first catches SIGXFSZ for the process, so a report that a soft file size limit stops
/// returns its error; where the signal cannot be caught it blocks it in the calling thread
/// ahead of that exit 2's one line. It then reads the words and the three files, compares and
/// writes the notes and the report, as NO SILENT PASS holds it.
pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    if let Err(error) = catch_file_size_signal() {
        let _ = block_file_size_signal();
        return said(&format!("SIGXFSZ cannot be caught: {error}"), 2);
    }
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let files = match input::admit(os, arch, args, arguments) {
        Ok(files) => files,
        Err(why) => return said(&format!("{why}\n{USAGE}"), 2),
    };
    let named = |at: usize, why: &str| said(&format!("{}: {why}", files[at].display()), 1);
    let mut read: [Vec<u8>; 3] = Default::default();
    for (at, bytes) in read.iter_mut().enumerate() {
        match input::file(&files[at], FILE_MAX_BYTES) {
            Ok(held) => *bytes = held,
            Err(why) => return named(at, &why),
        }
    }
    let report = match compared(&read[0], &read[1], &read[2]) {
        Ok(report) => report,
        Err((at, why)) => return named(at, &why),
    };
    for note in &report.notes {
        said(&format!("note: {note}"), 0);
    }
    match emit(io::stdout().as_fd(), &report.out) {
        Ok(()) => u8::from(report.failed),
        Err(error) => said(&format!("standard output: {error}"), 1),
    }
}
