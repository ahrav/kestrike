//! The ignored case `characterize` of the kind `io2`: the raw volume's figures under the kind's own workload, each printed under the id of the target row it bounds. Under the class `characterization` it starts `measure-judge fio-run` on the volume's kernel node and then `measure-judge fio` with that run's receipt, both through the cell's tools runner from the sealed tools, and prints eight `MEASURE` lines and a `RECORD`. It measures no cache and binds no device: the volume stands on the kernel's driver, and the run holds the state directory's owner lock to its end, so no command of the cell binds the volume beside it.

use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::super::cell::binding::{self, Host, OwnerLock};
use super::super::cell::inputs::{Inputs, Reader, USAGE};
use super::super::cell::measure::{
    Checked, checked, clock_us, collides, device, inside, queued, regular, settled, tagged,
};
use super::super::cell::owner::FORM;
use super::super::cell::record::{Binding, Ended, LOAD_SOURCE, membered};
use super::super::cell::said;
use super::super::cell::state;
use super::super::cell::tools::{
    Clock, MEASURES, MEASURES_BYTES, Printed, Tools, children_awaited, limits_as_errors, relayed,
    sha256_of, sha256_through, tool,
};
use super::admission::admitted;
use super::measure::{AdmittedDir, GUARDED_ELSEWHERE, load, reread, stepped};
use super::relay::{CAPTURED, SUFFIX, clipped};
use super::tenure::identity;
use crate::storage::warm_cycle;

/// The raw figure that bounds each measure of the kind's rows, by the judge's names: a hit's rows take the raw read figures and a fill's the raw write figures. The rows stand in the order the case `measure` prints the arm "none"'s.
pub(super) const RAW: [(&str, &str); 5] = [
    ("hit-latency-p50", "raw-read-p50"),
    ("hit-latency-p99", "raw-read-p99"),
    ("hit-throughput", "raw-read-rate"),
    ("fill-latency-p99", "raw-write-p99"),
    ("fill-throughput", "raw-write-rate"),
];

/// The names of the three files a run leaves in the state directory, each with the run's name and cycle behind it: the fio-job text, fio's output and the receipt that binds the two to the run.
pub(super) const JOB: &str = "cell-raw-job";
pub(super) const OUTPUT: &str = "cell-raw-output";
pub(super) const RECEIPT: &str = "cell-raw-receipt";

/// The name the tools runner stages the output of `fio-run` under.
const RUN: &str = "cell-raw";

const LIMIT_NOTE: &str = "the command passed its limit: the runner ends the tools program and not the fio it started, \
                          which can still write the volume; wait for its end or end it ahead of the next command";

const NOTE: &str = "\
The shared usage text names the case of kind ebs. This entry characterizes the raw volume of the kind io2: it
measures no cache and binds no device. Run its own ignored case in place of the case that text names:
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::io2::characterize::characterize --nocapture
with that text's variables as the case measure of this module takes them, under the class characterization
and no other, so with no KESTRIKE_CELL_TARGETS, and with
  KESTRIKE_CELL_FIO          fio's program, an absolute path to a regular file with an execute bit, outside
                             the names the cell keeps in the state directory; measure-judge fio takes the
                             output of fio 3.32 alone
The shared input check runs whole, so a shape or a CPU set it refuses for the cache is refused here as well.
KESTRIKE_CELL_DEVICE is the volume's kernel node. The run is refused where the state directory records a
binding of the volume, bound or stale: the cell's stop, or its pass that empties the state directory, comes
first. The run takes the guard of this module's runs on the state directory and then its owner lock, and
holds both to its end.
The run writes the volume: fio's first job fills the first sizes.volume_gib GiB, and two more write there.
It starts two commands of the sealed tools, each under the command's limit:
  measure-judge fio-run --workload W --device D --fio F --job J --output O --receipt R
  measure-judge fio --workload W --output O --receipt R
J, O and R are cell-raw-job, cell-raw-output and cell-raw-receipt in the state directory, each with a dot,
the run's name, a dot and the cycle behind it. fio-run takes new names: where one of them stands, the run
ends with exit 1 and removes nothing, so a second run of one run and cycle needs the first one's files moved
away. The three files stay in the state directory behind the run.
The run prints eight MEASURE lines, each a raw line of measure-judge fio under the id of the target row it
bounds, with that line's value, low and high and with members.warm_install_run: raw-read-p50 as
hit-latency-p50 and hit-latency-p50-capture, raw-read-p99 as hit-latency-p99 and hit-latency-p99-capture,
raw-read-rate as hit-throughput and hit-throughput-capture, raw-write-p99 as fill-latency-p99 and
raw-write-rate as fill-throughput. The raw figures are fio's own, as the tool's usage text states them.
RECORD states the run, the cycle, the kind, the seed, the class, the commit, the digests of the test
executable, of the sealed tools and of the workload file, the load averages at the start and the end, the
device's node and serial, fio's path and the digest of its file at the input check, and under raw the three
files' names, the digests of the output and of the receipt as they stand behind the judge's run, and the
seven lines the judge printed. cut states what ended a run early, limit that it passed its limit, and exit
its status. The record is printed and not published in the state directory.
Exit 0 with the eight lines and RECORD; exit 1 with RECORD and no MEASURE line for a run that a tool, a
check or the limit ended; exit 2 with this text for a refused variable, class, kind, state or device.";

fn usage(why: &str) -> i32 {
    said::said(format_args!("characterize: {why}\n{USAGE}\n{NOTE}"));
    2
}

/// The class this case runs under: `characterization` alone, the raw volume's. Every other class is the cache's, which the case `measure` takes.
pub(super) fn class_admitted(class: &str) -> Result<(), String> {
    match class {
        "characterization" => Ok(()),
        _ => Err(
            "KESTRIKE_CELL_CLASS: this entry characterizes the raw volume, under the class characterization alone"
                .to_owned(),
        ),
    }
}

/// fio's program: the absolute path `KESTRIKE_CELL_FIO` names and the SHA-256 of the file there, read once through one descriptor. The variable is refused by its name where it is unset or no absolute path in UTF-8, where the path stands at or below a name the cell's run writes in the state directory `state` or that check cannot read, and where the entry is no regular file with an execute bit or cannot be read.
pub(super) fn fio_of(
    var: &dyn Fn(&str) -> Option<OsString>,
    state: &Path,
) -> Result<(PathBuf, String), String> {
    let refused = || Reader::name("FIO");
    let path = Reader(var).path("FIO")?;
    let state = std::fs::canonicalize(state).map_err(|_| Reader::name("STATE"))?;
    if collides(&state, &path).unwrap_or(true) {
        return Err(refused());
    }
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&path);
    let file = opened.map_err(|_| refused())?;
    let meta = file.metadata().map_err(|_| refused())?;
    if !meta.is_file() || meta.mode() & 0o111 == 0 {
        return Err(refused());
    }
    let sha256 = sha256_through(&file).map_err(|_| refused())?;
    Ok((path, sha256))
}

/// Whether the volume stands with no binding on record: the one step of the cell's probe under which this case runs. Every other step reads a mappings record in the state directory, of a bound volume or a stale one, and the case is refused there by the device's variable: it changes no record and returns no device.
pub(super) fn unbound(step: Binding) -> Result<(), String> {
    match step {
        Binding::Bind => Ok(()),
        Binding::Reuse | Binding::RemoveThenBind | Binding::Refuse => Err(
            "KESTRIKE_CELL_DEVICE: the state directory records a binding of the volume, and this entry runs on the kernel node of a volume with none on record"
                .to_owned(),
        ),
    }
}

/// The eight lines of a run from `raw`, the judge's raw lines of `kind`: each row of the arm "none" and then each row of the capture arm, under its target's id, with the value, low and high of its raw counterpart in [`RAW`] and the member `install_run`. A capture row takes the figure of its twin, since both arms meet one device. A raw line that no row takes is dropped, and a row whose counterpart the judge did not print refuses every line.
pub(super) fn under_targets(
    raw: &[String],
    kind: &str,
    install_run: usize,
) -> Result<Vec<String>, String> {
    let line = |(measure, counterpart): &(&str, &str), suffix: &str| {
        let head = format!("MEASURE {{\"target\": \"{kind}.{counterpart}\", ");
        let rest = raw.iter().find_map(|line| line.strip_prefix(&head));
        let rest = rest.ok_or_else(|| format!("measure-judge printed no line of {counterpart}"))?;
        let renamed = format!("MEASURE {{\"target\": \"{kind}.{measure}{suffix}\", {rest}");
        Ok(membered(&renamed, install_run))
    };
    let captured = RAW.iter().filter(|(measure, _)| CAPTURED.contains(measure));
    (RAW.iter().map(|row| line(row, "")))
        .chain(captured.map(|row| line(row, SUFFIX)))
        .collect()
}

/// What a characterization runs its two tools with: the run's inputs and kind, the sealed tools, fio's program, the owner lock the run holds, the run's limit and the member its lines carry.
pub(super) struct Raw<'r> {
    pub(super) inputs: &'r Inputs,
    pub(super) kind: &'r str,
    /// `Err` names the step of the sealed image that was refused.
    pub(super) tools: &'r Result<Tools, String>,
    pub(super) fio: &'r Path,
    /// The owner lock of the state directory, which the run holds to its end; `None` in a case that takes none.
    pub(super) sealing: Option<&'r OwnerLock>,
    pub(super) limit_us: u64,
    pub(super) install_run: usize,
}

/// What the two tool runs left: the judge's raw lines and the digests of fio's output and of the receipt.
pub(super) struct Judged {
    pub(super) lines: Vec<String>,
    pub(super) output_sha256: String,
    pub(super) receipt_sha256: String,
}

impl Raw<'_> {
    /// The names of the run's three files in the state directory: [`JOB`], [`OUTPUT`] and [`RECEIPT`], each with the run's name and the cycle behind it.
    pub(super) fn names(&self) -> [String; 3] {
        let (run, cycle) = (&self.inputs.run, self.inputs.cycle);
        [JOB, OUTPUT, RECEIPT].map(|name| format!("{name}.{run}.{cycle}"))
    }

    /// The SHA-256 of the regular file `name` in the directory the run's lock holds, read through one descriptor with no link followed at the name.
    fn digest(&self, name: &str) -> Result<String, String> {
        let held = match self.sealing {
            Some(lock) => binding::held_state(lock),
            None => self.inputs.state.clone(),
        };
        let unread = |error: std::io::Error| format!("{name}: {:?}", error.kind());
        let file = state::unfollowed(&held, name).map_err(unread)?;
        let file = file.ok_or_else(|| format!("{name}: no such file behind the judge's run"))?;
        if !file.metadata().map_err(unread)?.is_file() {
            return Err(format!("{name}: no regular file"));
        }
        sha256_through(&file).map_err(unread)
    }

    /// The two tool runs: `fio-run` on the device's kernel node, which writes the job text, fio's output and the receipt under the run's three names, and then `fio` over that output with the receipt, whose lines are held to the judge's form of a line of the run's kind. Each run starts only where the state directory's name leads to the directory the lock holds, and behind each the name is read again and the tools are held to their sealed image. The three names go to the tools by the state directory's name, since `fio-run` refuses a path through a descriptor's link.
    fn judged(&self, clock: &mut dyn FnMut() -> Option<u64>) -> Result<Judged, String> {
        let (inputs, limit_us) = (self.inputs, self.limit_us);
        let tools = self.tools.as_ref().map_err(Clone::clone)?;
        let names = self.names();
        let [job, output, receipt] = names.each_ref().map(|name| inputs.state.join(name));
        let held = |clock: &mut dyn FnMut() -> Option<u64>| {
            binding::state_held(self.sealing, &inputs.state)?;
            tools.unchanged((clock, limit_us))
        };
        binding::state_held(self.sealing, &inputs.state)?;
        let words: [&OsStr; 14] = [
            "measure-judge".as_ref(),
            "fio-run".as_ref(),
            "--workload".as_ref(),
            inputs.workload.as_os_str(),
            "--device".as_ref(),
            inputs.device.as_os_str(),
            "--fio".as_ref(),
            self.fio.as_os_str(),
            "--job".as_ref(),
            job.as_os_str(),
            "--output".as_ref(),
            output.as_os_str(),
            "--receipt".as_ref(),
            receipt.as_os_str(),
        ];
        let run: Clock<'_> = (&mut *clock, limit_us);
        let (code, _) = tool((inputs, tools), &words, (RUN, MEASURES_BYTES), run)?;
        if code != 0 {
            return Err(format!("measure-judge fio-run exited {code}"));
        }
        held(&mut *clock)?;
        let words: [&OsStr; 8] = [
            "measure-judge".as_ref(),
            "fio".as_ref(),
            "--workload".as_ref(),
            inputs.workload.as_os_str(),
            "--output".as_ref(),
            output.as_os_str(),
            "--receipt".as_ref(),
            receipt.as_os_str(),
        ];
        let judge: Clock<'_> = (&mut *clock, limit_us);
        let (code, text) = tool((inputs, tools), &words, (MEASURES, MEASURES_BYTES), judge)?;
        if code != 0 {
            return Err(format!("measure-judge fio exited {code}"));
        }
        let lines = relayed(&text, self.kind)?;
        held(&mut *clock)?;
        Ok(Judged {
            lines,
            output_sha256: self.digest(&names[1])?,
            receipt_sha256: self.digest(&names[2])?,
        })
    }

    /// The run's end: the two tool runs, a reading of `clock` behind them, and what [`concluded`](Self::concluded) makes of both.
    pub(super) fn ended(&self, stated: Value, clock: &mut dyn FnMut() -> Option<u64>) -> Ended {
        let judged = self.judged(clock);
        let late = !inside(clock(), self.limit_us);
        self.concluded(stated, judged, late)
    }

    /// The run's end from `judged`, what the two tool runs left or what ended them, and `late`, whether the reading behind them lies at or past the limit. The run prints the eight lines where both tools ended with exit 0, the judge's lines hold a counterpart of every row, and the run is not late. `stated` holds what the driver states of the run; the end adds `raw`, the three files' names with the digests and the judge's lines where the judge ran, and `measures`, `cut`, `limit`, `load_end` and `exit`. A run that prints no line ends with exit 1 and states in `cut` what ended it.
    pub(super) fn concluded(
        &self,
        mut stated: Value,
        judged: Result<Judged, String>,
        late: bool,
    ) -> Ended {
        let lines = match (&judged, late) {
            (Err(why), _) => Err(why.clone()),
            (Ok(_), true) => Err("the limit passed behind the judge's run".to_owned()),
            (Ok(judged), false) => under_targets(&judged.lines, self.kind, self.install_run),
        };
        let [job, output, receipt] = self.names();
        let judged = judged.ok();
        stated["raw"] = json!({
            "job": job,
            "output": output,
            "receipt": receipt,
            "output_sha256": judged.as_ref().map(|judged| &judged.output_sha256),
            "receipt_sha256": judged.as_ref().map(|judged| &judged.receipt_sha256),
            "lines": judged.as_ref().map(|judged| &judged.lines),
        });
        let measures = lines.as_ref().map_or(Vec::new(), Clone::clone);
        let exit = i32::from(lines.is_err());
        stated["measures"] = measures.len().into();
        stated["cut"] = json!(lines.as_ref().err().map(|why| clipped(why)));
        stated["limit"] = json!(late.then_some(LIMIT_NOTE));
        stated["load_end"] = json!(load());
        stated["exit"] = exit.into();
        Ended {
            exit,
            measures,
            record: stated,
        }
    }
}

/// Prints a run's end on `out`: each line and then `RECORD`, each behind a line feed as the cell's commands print theirs. A write that fails ends the run with exit 1.
pub(super) fn printed(ended: &Ended, out: &mut impl Write) -> i32 {
    let lines = ended.measures.iter().try_for_each(|measure| {
        let (tag, text) = measure.split_once(' ').unwrap_or((measure, ""));
        tagged(out, tag, text)
    });
    match lines.and_then(|()| tagged(out, "RECORD", &ended.record.to_string())) {
        Ok(()) => ended.exit,
        Err(error) => {
            said::said(format_args!(
                "characterize: standard output: {:?}",
                error.kind()
            ));
            1
        }
    }
}

fn characterized(var: &dyn Fn(&str) -> Option<OsString>) -> i32 {
    if let Err(reason) = limits_as_errors().and_then(|()| children_awaited()) {
        return usage(&reason);
    }
    if let Some(refusal) = stepped(var) {
        return usage(refusal);
    }
    let first = var("KESTRIKE_CELL_WORKLOAD").and_then(|path| regular(Path::new(&path)).ok());
    let checked = match checked(var) {
        Ok(checked) => checked,
        Err(reason) => return usage(&reason),
    };
    let Checked {
        inputs,
        workload,
        plan,
        executable_sha256,
        tools,
        ..
    } = checked;
    if let Err(reason) = class_admitted(&inputs.class) {
        return usage(&reason);
    }
    let bytes = match reread(&inputs, &workload, first.as_deref()) {
        Ok(bytes) => bytes,
        Err(reason) => return usage(&reason),
    };
    let host = Host::system();
    // SAFETY: The `geteuid` contract permits an unconditional call.
    if unsafe { libc::geteuid() } != 0 || !host.in_initial_pid_namespace().is_ok_and(|own| own) {
        return usage("characterize runs as root in the host's PID namespace");
    }
    let binder = match admitted(var, host, &inputs.state, &workload.kind) {
        Ok(binder) => binder,
        Err(reason) => return usage(&reason),
    };
    if let Err(reason) = settled(&inputs.state, 0) {
        return usage(&reason);
    }
    let (fio, fio_sha256) = match fio_of(var, &inputs.state) {
        Ok(fio) => fio,
        Err(reason) => return usage(&reason),
    };
    // The guard of this module's runs is taken ahead of the owner lock, as the case `measure` takes it, so a run of either case that lives in the directory refuses this one with no lock taken. The lock is held to the run's end and to the guarded directory: no command of the cell binds the volume while fio runs on its kernel node.
    let guard = match AdmittedDir::at(&inputs.state) {
        Ok(guard) => guard,
        Err(reason) => return usage(&reason),
    };
    let lock = match OwnerLock::acquire(&inputs.state) {
        Ok(lock) => lock,
        Err(error) => {
            return usage(&format!(
                "KESTRIKE_CELL_STATE: the owner lock: {:?}",
                error.kind()
            ));
        }
    };
    if guard.identity().is_none() || identity(&lock) != guard.identity() {
        return usage(GUARDED_ELSEWHERE);
    }
    // The cell's own probe reads the volume under the lock: its node, its serial and what the state directory records of a binding.
    let probed = device(&inputs.base(), &binder, &lock)
        .map_err(|why| format!("KESTRIKE_CELL_DEVICE: {why}"))
        .and_then(|device| unbound(device.step).map(|()| device));
    let device = match probed {
        Ok(device) => device,
        Err(reason) => return usage(&reason),
    };
    let install_run = warm_cycle::install_run();
    let stated = json!({
        "form": FORM,
        "run": inputs.run,
        "cycle": inputs.cycle,
        "kind": workload.kind,
        "seed": inputs.seed,
        "class": inputs.class,
        "commit": inputs.commit,
        "executable_sha256": executable_sha256,
        "tools_sha256": tools.as_ref().ok().map(Tools::sha256),
        "rustc": env!("KESTRIKE_RUSTC_VERSION"),
        "load_source": LOAD_SOURCE,
        "load_start": load(),
        "workload_sha256": sha256_of(&bytes),
        "device": {"node": inputs.device, "serial": device.serial},
        "fio": {"path": fio, "sha256": fio_sha256},
        "warm": {"install_run": install_run},
    });
    let raw = Raw {
        inputs: &inputs,
        kind: &workload.kind,
        tools: &tools,
        fio: &fio,
        sealing: Some(&lock),
        limit_us: plan.limit_us,
        install_run,
    };
    let ended = raw.ended(stated, &mut clock_us);
    printed(&ended, &mut Printed)
}

/// The characterization of the raw volume on its kernel node; it ends the process with the command's status, since libtest's own failure status is 101.
#[test]
#[ignore = "needs a cell: root, a disposable Multi-Attach io2 volume on its kernel node with no binding on record, fio, a state directory of this cell alone and the KESTRIKE_CELL_* variables of the usage text"]
fn characterize() {
    said::entered();
    std::process::exit(queued(|| characterized(&|name| std::env::var_os(name))));
}
