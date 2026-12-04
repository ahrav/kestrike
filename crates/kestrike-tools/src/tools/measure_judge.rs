use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use crate::measure::fio::{self, Devices};
use crate::measure::input;
use crate::measure::judge::{self, Verdict};
use crate::measure::samples::Samples;
use crate::measure::targets::Targets;
use crate::measure::workload::{Shape, Workload};

pub const NAME: &str = "measure-judge";

const FILE_MAX_BYTES: u64 = 1 << 20;
const SAMPLES_MAX_BYTES: u64 = 1 << 33;
const OUTPUT_MAX_BYTES: u64 = 1 << 24;

const USAGE: &str = "usage: measure-judge samples --workload FILE --samples FILE [--targets FILE]
       measure-judge fio --workload FILE --output FILE [--targets FILE]
       measure-judge fio-shape --workload FILE --shape FILE --devices FILE --output FILE
The raw- figures are fio's: fio times an operation from its submission on its own clock. Under a
rate it does not count from the intended issue of an operation that starts late, and its lat_ns
holds no wait for a free slot of the queue depth. A raw latency line is fio's own percentile value,
which can stand outside the same object's lat_ns.min and lat_ns.max by a histogram bucket.
raw-read-rate and raw-write-rate take low and high from fio's bw_min and bw_max, which hold only
windows in which a byte completed. Under raw_flush, raw-write-p99 holds the write alone and
raw-write-rate holds the write and its sync; both write jobs then run at depth 1.
read is capped at requests_per_second, read-large at the share of that rate its class's weight
gives, and write at requests_per_second times rates.miss_share, each cap rounded up to at least one
request a second; a section runs below its cap where the device is slower. read-rate and write-rate
run with no cap. The two write sections of a split of several sizes hold randseed=137, so a pass
that begins again continues the draw of sizes where the pass before it ended.
In a job with a size split a block of L bytes starts only at an offset up to span - L; offsets past
that take a smaller size of the split. The write sections are paced in bytes, so the sizes that a
pass's end forces can raise their request rate above the stated cap, by at most the 1 in 100 writes
that the fit check admits. fio-job and measure-judge fio refuse a split block above
1/1024 of the span, a split whose sequential writes could hold more than 1 in 100 of a size the
span's end forced, a span above 2^63 - 1 bytes, the largest size fio reads, and a block above
2,147,418,112 bytes. They refuse a split of three or more sizes whose table for the check of a byte
total would hold more than 4,194,304 entries. The table holds (D - 1) * E + 1 entries, where D and
E are the largest and the second largest distance of a size from the least size, counted in steps
of the greatest common divisor of those distances. Every split of two sizes is taken.
The rules of measure-judge fio were measured on fio 3.32, and an output of another release is
refused: its fio version reads exactly fio-3.32. measure-judge fio refuses, each by one rule:
- a rated section that moved more than its rate plus 1 percent and its slack over its job_runtime,
  counted up to its seconds plus 1 ms, and one that moved less than its rate less 1 percent and its
  slack over its seconds. The slack is two largest blocks for a byte rate over a split of several
  sizes, one block for a byte rate over one size, and one request for a rate in requests. The
  under-rate bound refuses nothing where rate times seconds is below its slack, which is two
  largest blocks for a split of several sizes;
- a timed job whose job_runtime is below its seconds less 1 ms, or above them by more than its
  driven side's longest request (lat_ns.max, with the sync's under raw_flush) and 1 percent of its
  seconds;
- a timed job whose driven side, or whose sync under raw_flush, reports a lat_ns whose min is above
  its max, whose mean is more than 1 ns below its min or more than 1 ns above its max, or whose max
  is above N times the mean less N - 1 times the min, plus 1 ns a sample for the rounding of the
  mean, or above 0 where N is 0. lat_ns.mean is read in the six decimals that fio prints, and a
  mean in another form than digits, a point and six digits is refused. A latency maximum the judge
  uses as a grace is held to N times the mean less the minimum above the minimum, so on a side of
  many samples a runtime can be stretched inside that bound with three members of the summary
  changed; the check does not authenticate an output;
- a timed side whose runtime is 0, above its job_runtime plus 1 ms, or below its job_runtime by
  more than 1 percent of its seconds;
- a job with a side that reports a short or dropped transfer, or whose undriven side reports a
  request or a latency sample, a sync or a sync latency sample where it holds no fsync among them;
- a prefill whose requests do not give the span in 1 MiB blocks;
- a timed job whose driven side moved no request, and a job whose side reports a count of latency
  samples other than its requests;
- a rate job whose side holds no bandwidth sample;
- a job whose driven side lacks one of the three percentiles or holds them out of order; a driven
  side of one latency sample holds one value in its three percentiles; a sync side's percentiles
  are not judged;
- a timed side whose bytes do not fit its requests: requests times the block for a section of one
  block size, and for a split a total other than a sum of exactly as many of the split's sizes as
  the side has requests. In a section whose split holds several block sizes, a completion of 0
  bytes is not told from fio's totals;
- under raw_flush, a write job that reports a count of syncs outside its count of writes less one
  up to that count, or a count of sync latency samples other than its syncs. Where a pass of the
  writes can end short of the span's end (a size of the split is no multiple of its least size, or
  the span is no multiple of that size), fio counts one more sync at each pass that ends so, and
  the judge admits up to writes + floor(bytes / (span - least + 1)) syncs.
The job file writes the whole span of DEVICE, the prefill first; its data is lost.
The fio output is the file that fio writes under --output in
  fio --filename='DEVICE' --size=BYTES --output-format=json --output='FILE' 'JOBFILE'
where BYTES is sizes.volume_gib * 2^30 in decimal digits and JOBFILE is the path of the file that
holds the fio-job text. That path stands with ./ ahead of it, or as an absolute path, so that fio
reads no option and no standard input in it. FILE stands with ./ ahead of it, or
as an absolute path, as JOBFILE does: measure-judge fio refuses a value of its own --output that
begins with two dashes. The quotes
are the single quotes of a POSIX shell (sh, bash, dash, zsh), in which fio receives each quoted
word byte for byte, a backslash of DEVICE included. In such a shell a single quote inside a word is
written as '\\'' (the quote closed, an escaped quote, the quote opened again). JSON from
fio's standard output can hold notice lines ahead of it, which measure-judge fio refuses. Where a
size of the split is no multiple of its least size, the four split sections of the job file hold
bs_unaligned=1, and fio writes the line 'fio: bs_unaligned may not work with raw io' into that file
once for each of them, ahead of the JSON. measure-judge fio reads past exactly those four lines, or
past none, and refuses any other text ahead of the JSON. fio
truncates the file it is given under --output. Each job
of JOBFILE holds description=workload_sha256=DIGEST, the SHA-256 of the workload file, and
measure-judge fio refuses an output whose jobs hold another digest or none: an output is judged
with the workload file its job file was printed from. DEVICE
is the word fio takes as its file name, and it names one path: each colon of the path takes one
added backslash right before it, also where the path already holds a backslash there, and fio takes
out the added one alone. The word holds no colon without that backslash, no ';', '#' or control
byte, no white space at either end, and is not '-'. A '$' of DEVICE reaches fio as written: fio
replaces ${NAME} and the keywords $pagesize, $mb_memory and $ncpus in the values of a job file, and
DEVICE is a word of its command line. DEVICE is UTF-8: fio writes each byte of the
word into its JSON as it is, with one backslash added ahead of a backslash and a double quote, and
measure-judge fio refuses an output that is not UTF-8. measure-judge fio refuses an output whose
file name breaks these rules of form.
It checks that one name alone and no identity of the device behind it. DEVICE is a block device or
an existing regular file: the job file makes no file at an absent path, and the prefill extends a
regular file that is shorter than the span. DEVICE and every directory of its path exist before fio
starts: fio makes the missing directories of the path, with mode 0700 less the bits that the
process's umask clears, before it fails on an absent file, and no option of the job file prevents
that.
measure-judge fio-shape judges the output of the job file of measure-tape fio-shape-job for the same
workload, shape and devices files and prints raw-shape-read-rate and raw-shape-write-rate, each the
sum over the devices of a job's io_bytes * 1000 / runtime on its driven side, with low and high the
sums of each job's bw_min * 1024 and bw_max * 1024, widened to hold the value: sums of each job's
least and greatest window, no measured bound of the sum. Standard error holds one note for each
device of each rate section with its word and rate. JOBFILE of the command below is the path of the
file that holds the fio-shape-job text, with ./ ahead of it or as an absolute path, so that fio
reads no option and no standard input in it. fio truncates the file it is given under
--output before it reads the job file, so the operator names a new regular file in a directory the
operator controls, and no path that resolves to a device, to the workload, shape or devices file, or
to a file to keep. The output is the file fio writes under --output, with no --filename: each job
names its own device. That run overwrites every device the devices file names: the prefill writes
each device's whole span and the write rate writes over it. Each name is a disposable device with
nothing else using it, and a word whose device fio-shape leaves unchecked; fio opens a name that is
no absolute path from the directory it starts in. Before fio runs, the operator verifies on its host
each device's identity, that nothing else uses it and that no two share a block, and then runs
  fio --size=BYTES --output-format=json --output='FILE' 'JOBFILE'
Each name stays bound to the same verified disposable device, with nothing else using it, until fio
exits. Of an output, fio-shape alone refuses a filename among the global options and a job whose
groupid is not its section's. It reads past no notice line ahead of the JSON, where measure-judge
fio reads past those of an unaligned split, since no shape job holds bs_unaligned, and it shares
its other refusals of an output with measure-judge fio, these among them: another release than
fio-3.32, a global option other than size and filename, a size other than the span, jobs other than
the job file's in count, order or name, a job whose error is not 0 or whose options differ from the
job file's in count, order, key or value, a short or dropped transfer, an undriven side that moved,
a driven side whose lat_ns.N is not its total_ios, a prefill whose bytes are not the span and a
timed job outside the run-time bounds of measure-judge fio. It takes no --targets, exits as
measure-judge fio does, reads the shape and devices files up to 1 MiB, and exits 1 for what
measure-tape fio-shape-job refuses, a table_depth - read_commands below 1, and a workload whose
raw_flush is true among them.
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
SIGXFSZ, and an allocation the allocator refuses ends the process by a signal. The reservations of
an input file's buffer and of the table for a split's byte total are the allocations whose refusal
the tool detects, as exit 1.
Where the restart span holds no recovered hit, first-recovered-hit reads restart_span_s on its line,
and standard error says so.";

enum Word {
    Samples,
    Fio,
    FioShape { shape: PathBuf, devices: PathBuf },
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
    let verdict = match &paths.word {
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
        Word::FioShape { shape, devices } => {
            let record = Shape::read(&read(shape, FILE_MAX_BYTES)?)
                .map_err(|refusal| named(shape, refusal.to_string()))?;
            let names = Devices::read(&read(devices, FILE_MAX_BYTES)?)
                .map_err(|refusal| named(devices, refusal.to_string()))?;
            fio::shape_fit(&workload, &record)
                .map_err(|refusal| format!("{:?} with {shape:?}: {refusal}", paths.workload))?;
            let bytes = read(&paths.input, OUTPUT_MAX_BYTES)?;
            fio::shape_judge(&workload, &record, &names, &bytes)
                .map_err(|refusal| named_input(refusal.to_string()))?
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
    if let Some((word, rest)) = args.split_first()
        && word == "fio-shape"
    {
        let names = ["--workload", "--shape", "--devices", "--output"];
        let [workload, shape, devices, output] = input::flags(rest, names)?;
        return Ok(Paths {
            word: Word::FioShape {
                shape: PathBuf::from(shape.ok_or("--shape is missing")?),
                devices: PathBuf::from(devices.ok_or("--devices is missing")?),
            },
            workload: PathBuf::from(workload.ok_or("--workload is missing")?),
            input: PathBuf::from(output.ok_or("--output is missing")?),
            targets: None,
        });
    }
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
