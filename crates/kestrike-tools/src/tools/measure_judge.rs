use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::measure::fio::{self, Devices};
use crate::measure::input;
use crate::measure::judge::{self, Verdict};
use crate::measure::reader::{self, Value};
use crate::measure::samples::Samples;
use crate::measure::sha256;
use crate::measure::tape::quoted;
use crate::measure::targets::Targets;
use crate::measure::workload::{Shape, Workload};

pub const NAME: &str = "measure-judge";

const FILE_MAX_BYTES: u64 = 1 << 20;
const SAMPLES_MAX_BYTES: u64 = 1 << 33;
const OUTPUT_MAX_BYTES: u64 = 1 << 24;
const RECEIPT_MAX_BYTES: u64 = 1 << 20;
const FORM: u64 = 1;

/// Opening a FIFO read-only with `O_NONBLOCK` lets the caller check its type before a writer
/// connects, and `O_NOCTTY` keeps a terminal from becoming the controlling terminal.
const O_NONBLOCK: i32 = 0o4000;
const O_NOCTTY: i32 = 0o400;

const USAGE: &str = "usage: measure-judge samples --workload FILE --samples FILE [--targets FILE]
       measure-judge fio --workload FILE --output FILE [--receipt FILE] [--targets FILE]
       measure-judge fio-run --workload FILE --device PATH --fio PATH --job FILE --output FILE
                             --receipt FILE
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
request a second; a section runs below its cap where the device is slower. Every rated section with
a size split, read and write, is paced in bytes, at its request cap times the split's weighted mean
size rounded up, so the cap is a nominal request rate: the sizes drawn, the rounding and the device
decide any one second's requests. read-rate and write-rate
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
measure-judge fio-run collects an output that a targets file can take. In order, it reads and fits
the workload file as measure-judge fio does; takes the fio-job text and its SHA-256; opens --device
once with no create, requires a block device or a regular file, and reads its device number,
inode, device type and file type through that descriptor; takes DEVICE from the path by the colon
rule above and holds it to the rules of form above; refuses where two of --job, --output, --receipt
and the name of --receipt with .part behind it name one file of one directory, compared by the
directory's resolved path and the last name, or where one of them exists, and writes the fio-job
text to --job by an exclusive create; starts --fio, an absolute path, with exactly the arguments of
the command above, standard input null and its standard output on the tool's standard error, and
waits for its exit with no timeout and no retry, so a caller bounds the run; reads the identity of
--device again and requires the first; opens the output once, requires a regular file, syncs it
and its directory and reads it under its 16 MiB bound through that descriptor; and writes the
receipt whole, syncs it and its directory and exits 0. --job and --output stand with ./ ahead of
them or as absolute paths, and each path is UTF-8. A failed start, a status other than 0, an end by
a signal or a refused step leaves no receipt and exits 1, and fio-run writes nothing to standard
output. A refusal behind the job file's create leaves the job file, and one behind fio's start
leaves the output, so a run after it names new paths. The receipt is one JSON object of form 1: the
workload file's SHA-256, the fio-job text's, the argument vector, the device (the path given,
DEVICE, device number, inode, device type, file type and the byte length read behind fio's exit),
the output's SHA-256 and fio's exit status. It is written to a new file beside --receipt whose name
ends in .part, synced, linked to --receipt, which the link makes only where no file stands there,
and the .part name is removed. fio opens DEVICE by name itself, so the two reads of the identity
bracket its open and do not pin it: a replacement during the run that leaves the same identity at
the second read is not seen, and the length, which the prefill extends for a short regular file, is
no part of the identity compared. A receipt is the runner's record of one fio process and no proof
against a forged receipt or output.
measure-judge fio takes --receipt FILE, read up to 1 MiB. With --targets and no receipt it refuses
the output as unbound. With a receipt it refuses, each by its own reason and in this order, a
receipt that is malformed or of another form than 1, one of another workload file, one of another
fio-job text than the workload file derives, one whose argument vector is not the command above
for its DEVICE and the span, one of another output than the bytes read under --output, and an
output whose global file name is not the receipt's DEVICE; then it judges the output as above.
With no --targets and no receipt it prints the seven lines, and standard error calls them
diagnostic: the judge then checks the one name above and nothing of the run that wrote it.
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
    Fio { receipt: Option<PathBuf> },
    FioShape { shape: PathBuf, devices: PathBuf },
}

struct Paths {
    word: Word,
    workload: PathBuf,
    input: PathBuf,
    targets: Option<PathBuf>,
}

struct FioRun {
    workload: PathBuf,
    device: PathBuf,
    fio: PathBuf,
    job: PathBuf,
    output: PathBuf,
    receipt: PathBuf,
}

enum Invoked {
    Judge(Paths),
    Collect(FioRun),
}

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let mut err = io::stderr();
    let paths = match input::admit(
        std::env::consts::OS,
        std::env::consts::ARCH,
        args,
        arguments,
    ) {
        Ok(Invoked::Judge(paths)) => paths,
        Ok(Invoked::Collect(run)) => {
            return match collected(&run) {
                Ok(()) => 0,
                Err(reason) => {
                    let _ = writeln!(err, "{NAME}: fio-run: {reason}");
                    1
                }
            };
        }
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
    if let Word::Fio { receipt: None } = paths.word {
        let diagnostic = "the output has no receipt, so its lines are diagnostic";
        let _ = writeln!(err, "{NAME}: {:?}: {diagnostic}", paths.input);
    }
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
        Word::Fio { receipt } => {
            fio::fit(&workload).map_err(|refusal| named(&paths.workload, refusal.to_string()))?;
            if receipt.is_none() && targets.is_some() {
                let unbound = "the output has no receipt, so it meets no targets file: unbound";
                return Err(named(&paths.input, unbound.to_owned()));
            }
            let bytes = read(&paths.input, OUTPUT_MAX_BYTES)?;
            if let Some(path) = receipt {
                RunReceipt::read(&read(path, RECEIPT_MAX_BYTES)?)
                    .and_then(|record| bound(&workload, &record, &bytes))
                    .map_err(|reason| named(path, reason))?;
            }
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

fn arguments(args: &[OsString]) -> Result<Invoked, String> {
    let required = |value: Option<&OsString>, flag: &str| {
        value.map(PathBuf::from).ok_or(format!("{flag} is missing"))
    };
    let Some((word, rest)) = args.split_first() else {
        return Err("the word is missing".to_owned());
    };
    let judged = match word.to_str() {
        Some("fio-run") => {
            let names = [
                "--workload",
                "--device",
                "--fio",
                "--job",
                "--output",
                "--receipt",
            ];
            let [workload, device, fio, job, output, receipt] = input::flags(rest, names)?;
            return Ok(Invoked::Collect(FioRun {
                workload: required(workload, "--workload")?,
                device: required(device, "--device")?,
                fio: required(fio, "--fio")?,
                job: required(job, "--job")?,
                output: required(output, "--output")?,
                receipt: required(receipt, "--receipt")?,
            }));
        }
        Some("fio") => {
            let names = ["--workload", "--output", "--receipt", "--targets"];
            let [workload, output, receipt, targets] = input::flags(rest, names)?;
            Paths {
                word: Word::Fio {
                    receipt: receipt.map(PathBuf::from),
                },
                workload: required(workload, "--workload")?,
                input: required(output, "--output")?,
                targets: targets.map(PathBuf::from),
            }
        }
        Some("fio-shape") => {
            let names = ["--workload", "--shape", "--devices", "--output"];
            let [workload, shape, devices, output] = input::flags(rest, names)?;
            Paths {
                word: Word::FioShape {
                    shape: required(shape, "--shape")?,
                    devices: required(devices, "--devices")?,
                },
                workload: required(workload, "--workload")?,
                input: required(output, "--output")?,
                targets: None,
            }
        }
        Some("samples") => {
            let names = ["--workload", "--samples", "--targets"];
            let [workload, samples, targets] = input::flags(rest, names)?;
            Paths {
                word: Word::Samples,
                workload: required(workload, "--workload")?,
                input: required(samples, "--samples")?,
                targets: targets.map(PathBuf::from),
            }
        }
        _ => return Err(format!("unknown word {word:?}")),
    };
    Ok(Invoked::Judge(judged))
}

const RECEIPT_KEYS: [&str; 7] = [
    "form",
    "workload_sha256",
    "job_sha256",
    "arguments",
    "device",
    "output_sha256",
    "status",
];
const DEVICE_KEYS: [&str; 7] = ["path", "word", "dev", "ino", "rdev", "type", "length"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DeviceKind {
    Block,
    Regular,
}

impl DeviceKind {
    fn word(self) -> &'static str {
        match self {
            DeviceKind::Block => "block",
            DeviceKind::Regular => "regular",
        }
    }
}

/// `DeviceIdentity` identifies the file at a path by `st_dev`, `st_ino`, `st_rdev` and file type. The
/// length stands apart from it, since the prefill extends a short regular file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DeviceIdentity {
    dev: u64,
    ino: u64,
    rdev: u64,
    kind: DeviceKind,
}

/// `workload`, `job` and `output` are SHA-256 digests in hexadecimal, and `length` is the
/// device's length in bytes. Form 1 records a fio exit status of 0.
#[derive(Debug)]
struct RunReceipt {
    workload: String,
    job: String,
    arguments: Vec<String>,
    path: String,
    word: String,
    identity: DeviceIdentity,
    length: u64,
    output: String,
}

impl RunReceipt {
    fn text(&self) -> String {
        let arguments: Vec<String> = self.arguments.iter().map(|word| quoted(word)).collect();
        let DeviceIdentity {
            dev,
            ino,
            rdev,
            kind,
        } = self.identity;
        format!(
            "{{\"form\": {FORM}, \"workload_sha256\": {}, \"job_sha256\": {}, \"arguments\": [{}], \
             \"device\": {{\"path\": {}, \"word\": {}, \"dev\": {dev}, \"ino\": {ino}, \"rdev\": \
             {rdev}, \"type\": {}, \"length\": {}}}, \"output_sha256\": {}, \"status\": 0}}\n",
            quoted(&self.workload),
            quoted(&self.job),
            arguments.join(", "),
            quoted(&self.path),
            quoted(&self.word),
            quoted(kind.word()),
            self.length,
            quoted(&self.output),
        )
    }

    /// `read` reports an unsupported form before it validates the receipt's and the device's
    /// member lists.
    fn read(bytes: &[u8]) -> Result<RunReceipt, String> {
        let value =
            reader::parse(bytes).map_err(|fault| format!("the receipt is unreadable: {fault}"))?;
        let Value::Object(members) = &value else {
            return Err("the receipt is no JSON object".to_owned());
        };
        match members.iter().find(|(key, _)| key == "form") {
            Some((_, Value::Integer(FORM))) => {}
            Some((_, Value::Integer(form))) => {
                return Err(format!("the receipt is of form {form}, not {FORM}"));
            }
            _ => return Err("the receipt holds no integer form".to_owned()),
        }
        let [_, workload, job, arguments, device, output, status] =
            exactly(&value, RECEIPT_KEYS, "the receipt")?;
        let [path, word, dev, ino, rdev, kind, length] =
            exactly(device, DEVICE_KEYS, "the receipt's device")?;
        if *status != Value::Integer(0) {
            return Err("the receipt's status is not fio's exit status 0".to_owned());
        }
        let Value::Array(words) = arguments else {
            return Err("the receipt's arguments are no array".to_owned());
        };
        let arguments = words
            .iter()
            .map(|word| text(word, "an argument"))
            .collect::<Result<Vec<String>, String>>()?;
        let kind = match text(kind, "device.type")?.as_str() {
            "block" => DeviceKind::Block,
            "regular" => DeviceKind::Regular,
            _ => return Err("the receipt's device.type is neither block nor regular".to_owned()),
        };
        let (path, word) = (text(path, "device.path")?, text(word, "device.word")?);
        if fio::device_word(&path).as_ref() != Some(&word) {
            return Err("the receipt's device.word is not the word of its device.path".to_owned());
        }
        Ok(RunReceipt {
            workload: digest(workload, "workload_sha256")?,
            job: digest(job, "job_sha256")?,
            arguments,
            path,
            word,
            identity: DeviceIdentity {
                dev: number(dev, "device.dev")?,
                ino: number(ino, "device.ino")?,
                rdev: number(rdev, "device.rdev")?,
                kind,
            },
            length: number(length, "device.length")?,
            output: digest(output, "output_sha256")?,
        })
    }
}

fn exactly<'v, const N: usize>(
    value: &'v Value,
    keys: [&str; N],
    at: &str,
) -> Result<[&'v Value; N], String> {
    let Value::Object(members) = value else {
        return Err(format!("{at} is no object"));
    };
    let names: Vec<&str> = members.iter().map(|(key, _)| key.as_str()).collect();
    if names != keys {
        return Err(format!("{at} holds the members {names:?}, not {keys:?}"));
    }
    Ok(std::array::from_fn(|at| &members[at].1))
}

fn text(value: &Value, at: &str) -> Result<String, String> {
    match value {
        Value::Text(text) => Ok(text.clone()),
        _ => Err(format!("the receipt's {at} is no string")),
    }
}

fn number(value: &Value, at: &str) -> Result<u64, String> {
    match value {
        Value::Integer(number) => Ok(*number),
        _ => Err(format!("the receipt's {at} is no integer")),
    }
}

fn digest(value: &Value, at: &str) -> Result<String, String> {
    match value {
        Value::Text(text) if sha256::is_hex(text) => Ok(text.clone()),
        _ => Err(format!("the receipt's {at} is no SHA-256 in hexadecimal")),
    }
}

fn span(workload: &Workload) -> u128 {
    u128::from(workload.volume_gib()) << 30
}

fn invocation(fio: &str, word: &str, span: u128, output: &str, job: &str) -> Vec<String> {
    vec![
        fio.to_owned(),
        format!("--filename={word}"),
        format!("--size={span}"),
        "--output-format=json".to_owned(),
        format!("--output={output}"),
        job.to_owned(),
    ]
}

fn placed(path: &str) -> bool {
    path.starts_with('/') || path.starts_with("./")
}

fn placed_invocation(fio: &str, output: &str, job: &str) -> bool {
    fio.starts_with('/') && placed(output) && placed(job)
}

fn prescribed(arguments: &[String], word: &str, span: u128) -> bool {
    let [fio, _, _, _, output, job] = arguments else {
        return false;
    };
    let Some(output) = output.strip_prefix("--output=") else {
        return false;
    };
    placed_invocation(fio, output, job) && invocation(fio, word, span, output, job) == arguments
}

fn bound(workload: &Workload, receipt: &RunReceipt, output: &[u8]) -> Result<(), String> {
    if receipt.workload != workload.sha256() {
        return Err("the receipt is of another workload file".to_owned());
    }
    let job = fio::job_file(workload).map_err(|refusal| refusal.to_string())?;
    if receipt.job != sha256::hex(job.as_bytes()) {
        return Err("the receipt is of another fio-job text".to_owned());
    }
    if !prescribed(&receipt.arguments, &receipt.word, span(workload)) {
        return Err(
            "the receipt's arguments are not fio's command for its device word and the span"
                .to_owned(),
        );
    }
    if receipt.output != sha256::hex(output) {
        return Err("the receipt is of another output".to_owned());
    }
    match fio::global_name(workload, output) {
        Some(name) if name != receipt.word => Err(format!(
            "the output's global file name {name:?} is not the receipt's device word {:?}",
            receipt.word
        )),
        _ => Ok(()),
    }
}

fn collected(run: &FioRun) -> Result<(), String> {
    let program = utf8(&run.fio, "--fio")?;
    let (job, output) = (utf8(&run.job, "--job")?, utf8(&run.output, "--output")?);
    if !placed_invocation(program, output, job) {
        return Err(
            "--fio stands as an absolute path, and --job and --output with ./ ahead of them or \
             as absolute paths"
                .to_owned(),
        );
    }
    let mut part = run.receipt.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let names = [&run.job, &run.output, &run.receipt, &part];
    let places = names
        .iter()
        .map(|name| place(name))
        .collect::<Result<Vec<(PathBuf, OsString)>, String>>()?;
    if (1..places.len()).any(|at| places[..at].contains(&places[at])) {
        return Err(
            "two of --job, --output, --receipt and the receipt's .part name are one file"
                .to_owned(),
        );
    }
    let named = |path: &Path, reason: String| format!("{path:?}: {reason}");
    let bytes = input::file(&run.workload, FILE_MAX_BYTES)
        .map_err(|reason| named(&run.workload, reason))?;
    let workload =
        Workload::read(&bytes).map_err(|refusal| named(&run.workload, refusal.to_string()))?;
    let text =
        fio::job_file(&workload).map_err(|refusal| named(&run.workload, refusal.to_string()))?;
    let path = utf8(&run.device, "--device")?;
    let word = fio::device_word(path).ok_or(format!(
        "--device {path:?} gives fio no word that names one device"
    ))?;
    let (before, _) = identity(&run.device)?;
    for name in names {
        absent(name)?;
    }
    made(&run.job, text.as_bytes()).map_err(|error| named(&run.job, error.to_string()))?;
    for name in [&run.output, &run.receipt, &part] {
        absent(name)?;
    }
    let arguments = invocation(program, &word, span(&workload), output, job);
    let status = Command::new(program)
        .args(&arguments[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::from(io::stderr()))
        .status()
        .map_err(|error| format!("fio {program:?} does not start: {error}"))?;
    if status.code() != Some(0) {
        return Err(format!("fio ended with {status}"));
    }
    let (after, length) = identity(&run.device)?;
    if after != before {
        return Err(format!(
            "{:?} names another file behind fio's exit: {before:?} ahead of it, {after:?} behind it",
            run.device
        ));
    }
    let bytes = settled(&run.output).map_err(|reason| named(&run.output, reason))?;
    let receipt = RunReceipt {
        workload: workload.sha256().to_owned(),
        job: sha256::hex(text.as_bytes()),
        arguments,
        path: path.to_owned(),
        word,
        identity: before,
        length,
        output: sha256::hex(&bytes),
    };
    published(&run.receipt, &part, receipt.text().as_bytes())
}

fn utf8<'p>(path: &'p Path, flag: &str) -> Result<&'p str, String> {
    path.to_str().ok_or(format!("{flag} {path:?} is not UTF-8"))
}

fn directory(path: &Path) -> &Path {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty());
    parent.unwrap_or(Path::new("."))
}

fn place(path: &Path) -> Result<(PathBuf, OsString), String> {
    let name = path
        .file_name()
        .ok_or(format!("{path:?} ends in no file name"))?;
    let resolved =
        fs::canonicalize(directory(path)).map_err(|error| format!("{path:?}: {error}"))?;
    Ok((resolved, name.to_owned()))
}

fn settled(path: &Path) -> Result<Vec<u8>, String> {
    let mut file = input::open_regular(path).map_err(|error| error.to_string())?;
    file.sync_all().map_err(|error| error.to_string())?;
    File::open(directory(path))
        .and_then(|directory| directory.sync_all())
        .map_err(|error| format!("its directory is not synced: {error}"))?;
    let longer = || format!("the file is longer than {OUTPUT_MAX_BYTES} bytes");
    let length = file.metadata().map_err(|error| error.to_string())?.len();
    if length > OUTPUT_MAX_BYTES {
        return Err(longer());
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length as usize + 1)
        .map_err(|_| longer())?;
    let read = (&mut file)
        .take(length + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    match read as u64 > length {
        true => Err("the file yields more bytes than the length it reported".to_owned()),
        false => Ok(bytes),
    }
}

fn identity(path: &Path) -> Result<(DeviceIdentity, u64), String> {
    let named = |error: io::Error| format!("{path:?}: {error}");
    let neither = || format!("{path:?} names neither a block device nor a regular file");
    let kind = |meta: &fs::Metadata| match meta.file_type() {
        kind if kind.is_block_device() => Some(DeviceKind::Block),
        kind if kind.is_file() => Some(DeviceKind::Regular),
        _ => None,
    };
    kind(&fs::metadata(path).map_err(named)?).ok_or_else(neither)?;
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(O_NONBLOCK | O_NOCTTY)
        .open(path)
        .map_err(named)?;
    let meta = file.metadata().map_err(named)?;
    let kind = kind(&meta).ok_or_else(neither)?;
    let length = file.seek(SeekFrom::End(0)).map_err(named)?;
    let identity = DeviceIdentity {
        dev: meta.dev(),
        ino: meta.ino(),
        rdev: meta.rdev(),
        kind,
    };
    Ok((identity, length))
}

fn absent(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Err(format!("{path:?} exists, and fio-run takes a new name")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("{path:?}: {error}")),
    }
}

fn made(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(bytes)
}

fn published(path: &Path, part: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(part)
        .map_err(|error| format!("{part:?}: {error}"))?;
    let linked = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::hard_link(part, path));
    drop(file);
    let removed = fs::remove_file(part);
    linked.map_err(|error| format!("{path:?}: the receipt is not written: {error}"))?;
    removed.map_err(|error| withdrawn(path, format!("{part:?} is not removed: {error}")))?;
    let parent = directory(path);
    File::open(parent)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| withdrawn(path, format!("{parent:?} is not synced: {error}")))
}

fn withdrawn(path: &Path, reason: String) -> String {
    let receipt = match fs::remove_file(path) {
        Ok(()) => "removed".to_owned(),
        Err(left) => format!("left in place: {left}"),
    };
    format!("{reason}; the receipt is {receipt}")
}
