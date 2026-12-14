use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::NAME;
use super::children;
use super::inputs::Inputs;
use super::record::{self, Judged, RECORD_MAX_BYTES};
use super::state::{JOB, RECEIPT, RECORD, SAMPLES, State};
use crate::measure::fio;
use crate::measure::input;
use crate::measure::targets::Targets;
use crate::measure::workload::Workload;
use crate::tools::lane_supervise::TIMED_OUT;

const FILE_MAX_BYTES: u64 = 1 << 20;
const OUTPUT_MAX_BYTES: u64 = 1 << 24;
const TOOLS_MAX_BYTES: u64 = 1 << 30;
const RESERVE_S: u64 = 120;
const JUDGE_S: u64 = 60;
const MARGIN_S: u64 = 50;
const SWEEP: Duration = Duration::from_secs(10);

const USAGE: &str = "usage: measure-raw
One raw-mode measure of a cell: the steps of measure-judge fio-run, then the judgement of
measure-judge fio over the receipt that run published. The command takes no argument and reads
these variables, each UTF-8:
  KESTRIKE_CELL_RUN       the run's name: 1 to 64 of A-Z a-z 0-9 . _ -
  KESTRIKE_CELL_CLASS     baseline, noise, characterization or candidate
  KESTRIKE_CELL_COMMIT    the commit the tools binary was built from, 40 lowercase hexadecimal
                          digits
  KESTRIKE_CELL_DEVICE    the device fio writes, an absolute path: a block device or a regular
                          file. Its data is lost: fio's prefill writes the whole span
  KESTRIKE_CELL_BYTES     the workload's span, sizes.volume_gib * 2^30, in decimal digits
  KESTRIKE_CELL_STATE     the state directory, an absolute path: a directory of the command's
                          user that its group and others cannot write, with no entry
  KESTRIKE_CELL_LIMIT_S   seconds of CLOCK_MONOTONIC the command may take, 1 to 604800
  KESTRIKE_CELL_WORKLOAD  the workload file, an absolute path
  KESTRIKE_CELL_FIO       the fio program, an absolute path: an executable regular file
  KESTRIKE_CELL_TOOLS     the kestrike-tools binary whose measure-judge runs, an absolute path:
                          an executable regular file of at most 1 GiB
  KESTRIKE_CELL_TARGETS   the targets file, an absolute path, with the class candidate and no
                          other
In order, the command reads the variables; refuses a KESTRIKE_CELL_LIMIT_S of 120 or less, which
leaves fio no second; reads and fits the workload file; refuses a KESTRIKE_CELL_BYTES other than
the span; opens KESTRIKE_CELL_TOOLS once, requires an executable regular file and takes its
SHA-256 through that descriptor; requires the fio program and the device to stand; reads the
targets file where one is given; opens the state directory once and requires it empty; and asks
the kernel to hand it the run's orphaned processes (PR_SET_CHILD_SUBREAPER). Each of these
refusals writes no file.
It then starts measure-judge fio-run under lane-supervise --drain with the seconds left of
KESTRIKE_CELL_LIMIT_S less 120. Both run from the tools binary: the command starts the
supervisor through the descriptor it holds, and the supervisor starts the step from its own
image. fio-run writes cell-job, the job file, and cell-samples, fio's JSON output, and publishes
cell-receipt, the run's receipt. fio's own output goes to standard error. Behind fio-run the
command reaps every process the kernel handed it and ends each one that still runs with SIGKILL;
a run that left such a process is refused. It then starts measure-judge fio the same way with the
workload, cell-samples and cell-receipt, and the targets file where one is given, for at most 60
seconds and no more than the seconds then left less 50, and keeps the judge's lines. It reads
cell-samples and cell-receipt, requires the receipt's output_sha256 and workload_sha256 to be
the digests of the samples and of the workload it read, reads the tools binary again through the
descriptor it holds and requires the first digest, and requires the limit unspent.
It then publishes cell-record: one line of JSON and a line feed of at most 65,536 bytes, created
as cell-record.tmp at mode 0600, synced, and renamed to cell-record where no entry stands there.
The record holds form (1), run, kind (the workload's), class, commit, tools_sha256,
workload_sha256, samples_sha256 (the SHA-256 of cell-samples), the receipt's job_sha256,
arguments, device, output_sha256 and status, fio_version (the samples' fio version), measures
(the count of the judge's lines) and exit. A run refused behind its admission publishes the
record with exit 1, measures 0 and null for samples_sha256, the receipt's five members and
fio_version.
Behind a record of exit 0 the command writes the judge's MEASURE lines to standard output, as
the judge printed them.
Exit 0 once the lines are written whole. Exit 1 for a refusal, with standard output empty, and
where a write of the lines returns an error: standard output may then hold part of the lines, and
cell-record states exit 0. Exit 2 for a command line of another form, a variable that is unset
or of another form, or a target other than 64-bit Linux on x86-64 or aarch64, with this text.
The command sends SIGKILL to the processes the kernel handed it and no other signal.
lane-supervise stops a step at its limit: SIGTERM to the step's process group, up to 30 seconds,
SIGKILL. A signal's default action ends the command itself; the supervisor it started then runs
to its own limit. The command makes no cell-unstopped and no bind.lock.";

struct Admitted {
    kind: String,
    workload_sha256: String,
    tools: File,
    tools_sha256: String,
    state: State,
}

fn digested(mut file: &File, length: u64) -> Result<String, String> {
    let unread = |error: io::Error| format!("KESTRIKE_CELL_TOOLS is unread: {error}");
    file.seek(SeekFrom::Start(0)).map_err(unread)?;
    let mut reader = file.take(TOOLS_MAX_BYTES.saturating_add(1));
    let mut hash = Sha256::new();
    let mut block = vec![0; 1 << 20];
    let mut total = 0_u64;
    loop {
        let count = match reader.read(&mut block) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(unread(error)),
        };
        total = total.saturating_add(count as u64);
        hash.update(&block[..count]);
    }
    match total == length {
        true => Ok(crate::python::hex(&hash.finalize())),
        false => Err(format!(
            "KESTRIKE_CELL_TOOLS yields {total} bytes where it reported {length}"
        )),
    }
}

fn opened(path: &Path) -> Result<(File, u64, String), String> {
    let named = |error: io::Error| format!("KESTRIKE_CELL_TOOLS {path:?}: {error}");
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .map_err(named)?;
    let meta = file.metadata().map_err(named)?;
    if !meta.is_file() || meta.len() > TOOLS_MAX_BYTES {
        return Err(format!(
            "KESTRIKE_CELL_TOOLS {path:?} is no regular file of at most {TOOLS_MAX_BYTES} bytes"
        ));
    }
    if meta.mode() & 0o111 == 0 {
        return Err(format!(
            "KESTRIKE_CELL_TOOLS {path:?} is no executable file"
        ));
    }
    let digest = digested(&file, meta.len())?;
    Ok((file, meta.len(), digest))
}

fn admitted(inputs: &Inputs) -> Result<(Admitted, u64), String> {
    if inputs.limit_s() <= RESERVE_S {
        return Err(format!(
            "KESTRIKE_CELL_LIMIT_S of {} leaves fio no second: fio-run gets the seconds left of \
             it less {RESERVE_S}",
            inputs.limit_s()
        ));
    }
    let named = |path: &str, reason: String| format!("{path:?}: {reason}");
    let workload = inputs.workload();
    let bytes = input::file(Path::new(workload), FILE_MAX_BYTES)
        .map_err(|reason| named(workload, reason))?;
    let read = Workload::read(&bytes).map_err(|refusal| named(workload, refusal.to_string()))?;
    fio::fit(&read).map_err(|refusal| named(workload, refusal.to_string()))?;
    let span = u128::from(read.volume_gib()) << 30;
    if u128::from(inputs.bytes()) != span {
        return Err(format!(
            "KESTRIKE_CELL_BYTES is {} and the span of {workload:?}, sizes.volume_gib * 2^30, is \
             {span}: fio's prefill writes the whole span",
            inputs.bytes()
        ));
    }
    let (tools, length, tools_sha256) = opened(Path::new(inputs.tools()))?;
    let program = fs::metadata(inputs.fio())
        .map_err(|error| format!("KESTRIKE_CELL_FIO {:?}: {error}", inputs.fio()))?;
    if !program.is_file() || program.mode() & 0o111 == 0 {
        return Err(format!(
            "KESTRIKE_CELL_FIO {:?} is no executable regular file",
            inputs.fio()
        ));
    }
    let device = fs::metadata(inputs.device())
        .map_err(|error| format!("KESTRIKE_CELL_DEVICE {:?}: {error}", inputs.device()))?;
    if !device.is_file() && !device.file_type().is_block_device() {
        return Err(format!(
            "KESTRIKE_CELL_DEVICE {:?} names neither a block device nor a regular file",
            inputs.device()
        ));
    }
    if let Some(targets) = inputs.targets() {
        let bytes = input::file(Path::new(targets), FILE_MAX_BYTES)
            .map_err(|reason| named(targets, reason))?;
        Targets::read(&bytes, read.kind())
            .map_err(|refusal| named(targets, refusal.to_string()))?;
    }
    let state = State::admitted(Path::new(inputs.state()))?;
    children::adopting()
        .map_err(|error| format!("the run's orphaned processes are not handed over: {error}"))?;
    let admitted = Admitted {
        kind: read.kind().to_owned(),
        workload_sha256: read.sha256().to_owned(),
        tools,
        tools_sha256,
        state,
    };
    Ok((admitted, length))
}

fn left(deadline: Instant) -> u64 {
    deadline.saturating_duration_since(Instant::now()).as_secs()
}

fn swept(step: &str) -> Result<(), String> {
    match children::swept(SWEEP)? {
        0 => Ok(()),
        count => Err(format!(
            "{count} processes outlived {step} and were ended with SIGKILL: the device may hold \
             writes behind fio's exit"
        )),
    }
}

fn measured(
    top: &Path,
    inputs: &Inputs,
    admitted: &Admitted,
    length: u64,
    deadline: Instant,
) -> Result<(Judged, Vec<u8>), String> {
    let state = &admitted.state;
    let (job, samples, receipt) = (state.file(JOB), state.file(SAMPLES), state.file(RECEIPT));
    let seconds = left(deadline).saturating_sub(RESERVE_S);
    if seconds == 0 {
        return Err(format!(
            "the checks ahead of fio left it no second of KESTRIKE_CELL_LIMIT_S: fio-run gets \
             the seconds left less {RESERVE_S}"
        ));
    }
    let run: [&OsStr; 13] = [
        "fio-run".as_ref(),
        "--workload".as_ref(),
        inputs.workload().as_ref(),
        "--device".as_ref(),
        inputs.device().as_ref(),
        "--fio".as_ref(),
        inputs.fio().as_ref(),
        "--job".as_ref(),
        job.as_os_str(),
        "--output".as_ref(),
        samples.as_os_str(),
        "--receipt".as_ref(),
        receipt.as_os_str(),
    ];
    let ran = children::supervised(&admitted.tools, top, seconds, &run, false);
    let swept_run = swept("fio-run");
    match ran?.code {
        0 => {}
        TIMED_OUT => {
            return Err(format!("fio-run passed its {seconds} s and was stopped"));
        }
        code => return Err(format!("fio-run ended with exit {code}")),
    }
    swept_run?;
    let seconds = left(deadline).saturating_sub(MARGIN_S).min(JUDGE_S);
    if seconds == 0 {
        return Err("KESTRIKE_CELL_LIMIT_S leaves the judge no second".to_owned());
    }
    let mut judge: Vec<&OsStr> = vec![
        "fio".as_ref(),
        "--workload".as_ref(),
        inputs.workload().as_ref(),
        "--output".as_ref(),
        samples.as_os_str(),
        "--receipt".as_ref(),
        receipt.as_os_str(),
    ];
    if let Some(targets) = inputs.targets() {
        judge.extend(["--targets".as_ref(), OsStr::new(targets)]);
    }
    let judged = children::supervised(&admitted.tools, top, seconds, &judge, true);
    let swept_judge = swept("the judge");
    let judged = judged?;
    match judged.code {
        0 => {}
        TIMED_OUT => return Err(format!("the judge passed its {seconds} s and was stopped")),
        code => return Err(format!("the judge ended with exit {code}")),
    }
    swept_judge?;
    let lines = judged.output;
    let whole = std::str::from_utf8(&lines).is_ok_and(|text| {
        text.split_inclusive('\n')
            .all(|line| line.starts_with("MEASURE {") && line.ends_with("}\n"))
    });
    if !whole {
        return Err(
            "the judge's standard output holds another line than a MEASURE line".to_owned(),
        );
    }
    let named = |path: &Path, reason: String| format!("{path:?}: {reason}");
    let output =
        input::file(&samples, OUTPUT_MAX_BYTES).map_err(|reason| named(&samples, reason))?;
    let bound = input::file(&receipt, FILE_MAX_BYTES).map_err(|reason| named(&receipt, reason))?;
    let measures = lines.iter().filter(|byte| **byte == b'\n').count();
    let record = Judged::read(&output, &bound, &admitted.workload_sha256, measures)?;
    let text = record::text(
        inputs,
        &admitted.kind,
        &admitted.tools_sha256,
        &admitted.workload_sha256,
        Some(&record),
    );
    if text.len() > RECORD_MAX_BYTES {
        return Err(format!(
            "the record of the run holds {} bytes, above {RECORD_MAX_BYTES}",
            text.len()
        ));
    }
    if digested(&admitted.tools, length)? != admitted.tools_sha256 {
        return Err(
            "KESTRIKE_CELL_TOOLS holds other bytes behind the run than ahead of it".to_owned(),
        );
    }
    if Instant::now() >= deadline {
        return Err("the command passed KESTRIKE_CELL_LIMIT_S ahead of its record".to_owned());
    }
    Ok((record, lines))
}

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let begun = Instant::now();
    let mut err = io::stderr();
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let read = match (args.is_empty(), input::supported(os, arch)) {
        (true, true) => Inputs::read(&|name| std::env::var_os(name)),
        (false, _) => Err("the command takes no argument".to_owned()),
        (true, false) => {
            Err("the tool runs on 64-bit Linux for x86-64 and aarch64 alone".to_owned())
        }
    };
    let inputs = match read {
        Ok(inputs) => inputs,
        Err(reason) => {
            let _ = writeln!(err, "{NAME}: {reason}\n{USAGE}");
            return 2;
        }
    };
    let (admitted, length) = match admitted(&inputs) {
        Ok(admitted) => admitted,
        Err(reason) => {
            let _ = writeln!(err, "{NAME}: {reason}");
            return 1;
        }
    };
    let deadline = begun + Duration::from_secs(inputs.limit_s());
    let outcome = measured(top, &inputs, &admitted, length, deadline);
    if let Err(reason) = &outcome {
        let _ = writeln!(err, "{NAME}: {reason}");
    }
    let text = record::text(
        &inputs,
        &admitted.kind,
        &admitted.tools_sha256,
        &admitted.workload_sha256,
        outcome.as_ref().ok().map(|(judged, _)| judged),
    );
    if let Err(reason) = admitted.state.publish(RECORD, text.as_bytes()) {
        let _ = writeln!(err, "{NAME}: {RECORD} is not published: {reason}");
        return 1;
    }
    let Ok((_, lines)) = outcome else {
        return 1;
    };
    let written = io::stdout()
        .as_fd()
        .try_clone_to_owned()
        .and_then(|out| File::from(out).write_all(&lines));
    match written {
        Ok(()) => 0,
        Err(error) => {
            let _ = writeln!(
                err,
                "{NAME}: the lines are not written whole: {error}; {RECORD} states exit 0"
            );
            1
        }
    }
}
