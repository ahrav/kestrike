use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use crate::measure::input;
use crate::measure::judge::{self, Verdict};
use crate::measure::samples::Samples;
use crate::measure::targets::Targets;
use crate::measure::workload::Workload;

pub const NAME: &str = "measure-judge";

const FILE_MAX_BYTES: u64 = 1 << 20;
const SAMPLES_MAX_BYTES: u64 = 1 << 33;

const USAGE: &str = "usage: measure-judge samples --workload FILE --samples FILE [--targets FILE]
A samples file is read up to 8 GiB, each of its lines up to 4,096 bytes, and a workload or targets
file up to 1 MiB; a larger file or line is refused with exit 1. So is a file that yields more bytes
than the length it reported, whether it grew or its file system reports no length.
Exit 0 once the lines are written whole. Exit 1 for an input refused or unread, with standard output
empty. Exit 2 for a usage fault or a target other than 64-bit Linux on x86-64 or aarch64, ahead of
the arguments, with standard output empty. Exit 3 where a write of the lines or the duplication of
standard output returns an error; standard output may then hold part of the lines.
These statuses hold for the faults the tool detects. A signal's default action ends the run with no
exit status of the tool's, which a caller reads as a failure: a write past a file size limit raises
SIGXFSZ, and an allocation the allocator refuses ends the process by a signal. The reservation of
an input file's buffer is the one allocation whose refusal the tool detects, as exit 1.
Where the restart span holds no recovered hit, first-recovered-hit reads restart_span_s on its line,
and standard error says so.";

struct Paths {
    workload: PathBuf,
    input: PathBuf,
    targets: Option<PathBuf>,
}

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let mut err = io::stderr();
    let paths = match input::admit(
        std::env::consts::OS,
        std::env::consts::ARCH,
        args,
        arguments,
    ) {
        Ok(paths) => paths,
        Err(reason) => {
            let _ = writeln!(err, "{NAME}: {reason}\n{USAGE}");
            return 2;
        }
    };
    let verdict = match judged(&paths) {
        Ok(judged) => judged,
        Err(reason) => {
            let _ = writeln!(err, "{NAME}: {reason}");
            return 1;
        }
    };
    for note in verdict.notes() {
        let _ = writeln!(err, "{NAME}: {note}");
    }
    let text = verdict.text();
    let written = io::stdout()
        .as_fd()
        .try_clone_to_owned()
        .and_then(|out| File::from(out).write_all(text.as_bytes()));
    match written {
        Ok(()) => 0,
        Err(error) => {
            let _ = writeln!(err, "{NAME}: the lines are not written whole: {error}");
            3
        }
    }
}

fn judged(paths: &Paths) -> Result<Verdict, String> {
    let named = |path: &Path, reason: String| format!("{path:?}: {reason}");
    let read = |path: &Path, limit| input::file(path, limit).map_err(|reason| named(path, reason));
    let bytes = read(&paths.workload, FILE_MAX_BYTES)?;
    let workload =
        Workload::read(&bytes).map_err(|refusal| named(&paths.workload, refusal.to_string()))?;
    let targets = match &paths.targets {
        Some(path) => Some(
            Targets::read(&read(path, FILE_MAX_BYTES)?, workload.kind())
                .map_err(|refusal| named(path, refusal.to_string()))?,
        ),
        None => None,
    };
    let bytes = read(&paths.input, SAMPLES_MAX_BYTES)?;
    let samples =
        Samples::read(&bytes).map_err(|refusal| named(&paths.input, refusal.to_string()))?;
    drop(bytes);
    let verdict = judge::judge(&workload, &samples)
        .map_err(|refusal| named(&paths.input, refusal.to_string()))?;
    let verdict = match &targets {
        Some(targets) => verdict
            .select(targets)
            .map_err(|refusal| named(&paths.input, refusal.to_string()))?,
        None => verdict,
    };
    Ok(verdict)
}

fn arguments(args: &[OsString]) -> Result<Paths, String> {
    let rest = match args.split_first() {
        Some((word, rest)) if word == "samples" => rest,
        Some((word, _)) => return Err(format!("unknown word {word:?}")),
        None => return Err("the word is missing".to_owned()),
    };
    let [workload, samples, targets] =
        input::flags(rest, ["--workload", "--samples", "--targets"])?;
    Ok(Paths {
        workload: PathBuf::from(workload.ok_or("--workload is missing")?),
        input: PathBuf::from(samples.ok_or("--samples is missing")?),
        targets: targets.map(PathBuf::from),
    })
}
