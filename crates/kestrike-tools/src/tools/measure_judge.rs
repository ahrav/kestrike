use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use crate::measure::fio;
use crate::measure::input;
use crate::measure::judge::{self, Verdict};
use crate::measure::samples::Samples;
use crate::measure::targets::Targets;
use crate::measure::workload::Workload;

pub const NAME: &str = "measure-judge";

const FILE_MAX_BYTES: u64 = 1 << 20;
const SAMPLES_MAX_BYTES: u64 = 1 << 33;
const OUTPUT_MAX_BYTES: u64 = 1 << 24;

const USAGE: &str = "usage: measure-judge samples --workload FILE --samples FILE [--targets FILE]
       measure-judge fio --workload FILE --output FILE [--targets FILE]
The raw- figures are fio's: fio times an operation from its submission on its own clock. Under a
rate it does not count from the intended issue of an operation that starts late, and its lat_ns
holds no wait for a free slot of the queue depth. Under raw_flush, raw-write-p99 holds the write
alone and raw-write-rate holds the write and its sync; both write jobs then run at depth 1, and
measure-judge fio requires each of them to report a count of syncs from its count of writes less
one up to that count. Where a pass of the writes can end short of the span's end (a size of the
split is no multiple of its least size, or the span is no multiple of that size), fio counts one
more sync at each pass that ends so, and the judge admits up to
writes + floor(bytes / (span - least + 1)) syncs.
read is capped at requests_per_second, read-large at the share of that rate its class's weight
gives, and write at requests_per_second times rates.miss_share, each cap rounded up to at least one
request a second; a section runs below its cap where the device is slower. read-rate and write-rate
run with no cap.
In a job with a size split fio draws the
offset before the size, so a block of L bytes starts only at an offset up to span - L; offsets past
that take a smaller block. fio-job and measure-judge fio refuse a split block above 1/1024 of the
span, so in the random reads a class loses under 1/1024 of its whole-percent share to that. In write
and write-rate at most 1 in 100 of a pass's sequential writes is of a size the span's end forced;
both words refuse a split that could pass that bound. The two write sections of a split of several
sizes hold randseed=137, so a pass that begins again continues the draw of sizes where the pass
before it ended; a pass's share of each size still differs from the weights by its draws. A rated job with a size split is paced in
bytes: fio starts a request once the bytes before it fit the rate and one more at its deadline, so
a section's bytes can pass rate times its runtime by two requests, the gap after a request grows with its size, and the
requests a second stay at or under requests_per_second on average. measure-judge fio refuses a rated
section that moved more than its rate plus 1 percent and its slack over its job_runtime, counted
up to its seconds plus 1 ms, and one that moved less than its rate less 1 percent and its slack
over its seconds. The slack is two largest blocks for a byte rate over a split of several sizes,
one block for a byte rate over one size, and one request for a rate in requests.
Both words refuse a span above 2^63 - 1 bytes, the largest size fio reads, and a block above
2,147,418,112 bytes. measure-judge fio refuses a timed job whose job_runtime is below its seconds
less 1 ms or above them by more than its driven side's longest request (lat_ns.max, with the
sync's under raw_flush) and 1 ms, or whose side's runtime is 0, above its job_runtime plus 1 ms or
below its job_runtime by more than 1 percent of its seconds, a job with a side that
reports a short or dropped transfer or whose undriven side reports a request, a prefill whose requests do not
give the span in 1 MiB blocks, a job whose driven side moved no request where it is timed or reports a count of
latency samples other than its requests, a rate job whose side holds no bandwidth sample, a job whose sampled side lacks one
of the three percentiles or holds them out of order, and a timed side whose bytes do not fit its
requests: requests times the
block for a section of one block size, and for a split a total from requests times the least
block to requests times the largest that lies whole steps above its low end, a step being the
greatest common divisor of the sizes' distances from the least. A flushed job holds as many sync
samples as syncs. A side of one latency sample holds one value in its three percentiles.
The job file writes the whole span of DEVICE, the prefill first; its data is lost.
raw-read-rate and raw-write-rate take low and high from fio's bw_min and bw_max, which hold only
windows in which a byte completed.
The fio output is the file that fio writes under --output in
  fio --filename=DEVICE --size=BYTES --output-format=json --output=FILE JOBFILE
where BYTES is sizes.volume_gib * 2^30 in decimal digits and JOBFILE is the fio-job text. JSON from
fio's standard output can hold notice lines ahead of it, which measure-judge fio refuses. fio
truncates the file it is given under --output. Each job
of JOBFILE holds description=workload_sha256=DIGEST, the SHA-256 of the workload file, and
measure-judge fio refuses an output whose jobs hold another digest or none: an output is judged
with the workload file its job file was printed from. DEVICE
is one path: no colon unless a backslash stands right before it, no ';', '#' or control byte, no
white space at either end, and not '-'; measure-judge fio refuses an output that names another.
It checks that one name alone and no identity of the device behind it. DEVICE is a block device or
an existing regular file: the job file makes no file at an absent path, and the prefill extends a
regular file that is shorter than the span. DEVICE and every directory of its path exist before fio
starts: fio makes the missing directories of the path, with mode 0700, before it fails on an absent
file, and no option of the job file prevents that.
A samples file is read up to 8 GiB, each of its lines up to 4,096 bytes, an fio output up to 16 MiB
and a workload or targets file up to 1 MiB; a larger file or line is refused with exit 1. So is a
file that yields more bytes than the length it reported, whether it grew or its file system reports
no length.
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Word {
    Samples,
    Fio,
}

struct Paths {
    word: Word,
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
    let named_input = |reason: String| named(&paths.input, reason);
    let verdict = match paths.word {
        Word::Samples => {
            let bytes = read(&paths.input, SAMPLES_MAX_BYTES)?;
            let samples =
                Samples::read(&bytes).map_err(|refusal| named_input(refusal.to_string()))?;
            drop(bytes);
            judge::judge(&workload, &samples).map_err(|refusal| named_input(refusal.to_string()))?
        }
        Word::Fio => {
            fio::fit(&workload).map_err(|refusal| named(&paths.workload, refusal.to_string()))?;
            let bytes = read(&paths.input, OUTPUT_MAX_BYTES)?;
            fio::judge(&workload, &bytes).map_err(|refusal| named_input(refusal.to_string()))?
        }
    };
    let verdict = match &targets {
        Some(targets) => {
            let path = paths.targets.as_deref().unwrap_or(&paths.input);
            verdict
                .select(targets)
                .map_err(|refusal| named(path, refusal.to_string()))?
        }
        None => verdict,
    };
    Ok(verdict)
}

fn arguments(args: &[OsString]) -> Result<Paths, String> {
    let (word, input, rest) = match args.split_first() {
        Some((word, rest)) if word == "samples" => (Word::Samples, "--samples", rest),
        Some((word, rest)) if word == "fio" => (Word::Fio, "--output", rest),
        Some((word, _)) => return Err(format!("unknown word {word:?}")),
        None => return Err("the word is missing".to_owned()),
    };
    let [workload, given, targets] = input::flags(rest, ["--workload", input, "--targets"])?;
    Ok(Paths {
        word,
        workload: PathBuf::from(workload.ok_or("--workload is missing")?),
        input: PathBuf::from(given.ok_or(format!("{input} is missing"))?),
        targets: targets.map(PathBuf::from),
    })
}
