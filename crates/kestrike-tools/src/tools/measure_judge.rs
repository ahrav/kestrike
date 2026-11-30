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

const USAGE: &str = "usage: measure-judge samples --workload FILE --samples FILE [--targets FILE]";

struct Paths {
    workload: PathBuf,
    input: PathBuf,
    targets: Option<PathBuf>,
}

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let mut err = io::stderr();
    let paths = match arguments(args) {
        Ok(paths) => paths,
        Err(reason) => {
            let _ = writeln!(err, "{NAME}: {reason}\n{USAGE}");
            return 2;
        }
    };
    let (verdict, kind) = match judged(&paths) {
        Ok(judged) => judged,
        Err(reason) => {
            let _ = writeln!(err, "{NAME}: {reason}");
            return 1;
        }
    };
    for note in verdict.notes() {
        let _ = writeln!(err, "{NAME}: {note}");
    }
    let lines = verdict.lines().iter();
    let text: String = lines.map(|line| format!("{}\n", line.render(&kind))).collect();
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

fn judged(paths: &Paths) -> Result<(Verdict, String), String> {
    let named = |path: &Path, reason: String| format!("{path:?}: {reason}");
    let read = |path: &Path, limit| input::file(path, limit).map_err(|reason| named(path, reason));
    let bytes = read(&paths.workload, FILE_MAX_BYTES)?;
    let workload =
        Workload::read(&bytes).map_err(|refusal| named(&paths.workload, refusal.to_string()))?;
    let targets = match &paths.targets {
        Some(path) => {
            let targets = Targets::read(&read(path, FILE_MAX_BYTES)?, &judge::MEASURES)
                .map_err(|refusal| named(path, refusal.to_string()))?;
            if targets.kind() != workload.kind() {
                let reason = "names another kind than the workload file".to_owned();
                return Err(named(path, reason));
            }
            Some(targets)
        }
        None => None,
    };
    let bytes = read(&paths.input, SAMPLES_MAX_BYTES)?;
    let samples =
        Samples::read(&bytes).map_err(|refusal| named(&paths.input, refusal.to_string()))?;
    let verdict = judge::judge(&workload, &samples)
        .map_err(|refusal| named(&paths.input, refusal.to_string()))?;
    let verdict = match &targets {
        Some(targets) => verdict.select(targets, &judge::MEASURES),
        None => verdict,
    };
    Ok((verdict, workload.kind().to_owned()))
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
