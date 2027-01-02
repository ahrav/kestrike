//! The two tool runs of a characterization: `measure-judge fio-run`, which writes the volume, and `measure-judge fio` over what it left.
//!
//! - ONE-WORKLOAD: both tools are handed one sealed copy of the workload's bytes, so what is written and what is judged follow from the bytes the admission read.
//! - JUDGED-AS-STATED: the output and the receipt are read once behind `fio-run` and sealed, and the judge is handed those copies, so its lines are of the bytes whose digests the run states.
//! - WRITER-KNOWN: an end says what is known of the processes that write the volume. It is [`Writer::Ended`] only where no tool started, or where `fio-run` exited 0 and the wait of `left.rs` found no process that it left, within the bounds which that file states.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::super::cell::binding::{self, OwnerLock};
use super::super::cell::inputs::Inputs;
use super::super::cell::measure::{inside, sealing_inputs};
use super::super::cell::state;
use super::super::cell::tools::{
    Clock, Hashed, MEASURES, MEASURES_BYTES, Pinned, Tools, relayed, sha256_of, tool,
};
use super::conversion::Table;
use super::fio::executable_sha256;
use super::own_node::{Make, OwnNode};
use super::receipt::receipt_bound;
use super::sums::Sums;

/// The files a run leaves in the state directory, each with the run's name and cycle behind it: the job text, fio's output and the receipt that binds the two to the run.
const JOB: &str = "cell-raw-job";
const OUTPUT: &str = "cell-raw-output";
const RECEIPT: &str = "cell-raw-receipt";

/// The name the tools runner stages the output of `fio-run` under.
const RUN: &str = "cell-raw";

/// The most bytes a run takes of one of its files, the judge's own bound of a fio output.
const RAW_BYTES: usize = 1 << 24;

/// What a characterization runs its two tools with.
pub(super) struct Raw<'r> {
    /// The ids its lines are printed under.
    pub(super) table: Table,
    pub(super) inputs: &'r Inputs,
    pub(super) kind: &'r str,
    /// `Err` names the step of the sealed image that was refused.
    pub(super) tools: &'r Result<Tools, String>,
    pub(super) fio: &'r Path,
    /// The digest of fio's file at the admission, which the file is held to again behind `fio-run`. The two reads do not pin the image that ran between them.
    pub(super) fio_sha256: &'r str,
    /// The device number of the volume's node, which the admission holds open to the run's end. The run's own node is made with it, and the receipt's device is held to it.
    pub(super) rdev: u64,
    /// What makes the run's own node, and the owner that the state directory and that node have to have.
    pub(super) make: Make<'r>,
    pub(super) owner: u32,
    /// The admission's check of the node, made again behind `fio-run`.
    pub(super) node: &'r dyn Fn() -> Result<u64, String>,
    /// The wait behind an exit 0 of `fio-run` for each process that it left. An `Err` says that one can live on. An `Ok` stands for the writers' end only in a process that adopted what is left ahead of the run.
    pub(super) childless: &'r dyn Fn(Clock<'_>) -> Result<(), String>,
    /// The host's boot id, which the run's mark holds and `RECORD` states.
    pub(super) boot: &'r str,
    /// The host's wall clock in microseconds since the epoch, which `RECORD` states at the run's begin and at its end. No bound is held to it.
    pub(super) wall: &'r dyn Fn() -> Option<u64>,
    pub(super) workload: &'r Pinned,
    /// `None` in a case that takes no lock.
    pub(super) sealing: Option<&'r OwnerLock>,
    pub(super) limit_us: u64,
    /// The microseconds of the timed sections. A run with less left ahead of `fio-run` starts no tool.
    pub(super) timed_us: u64,
    pub(super) sums: Sums,
    pub(super) install_run: usize,
}

/// What two tool runs that held left: the judge's lines, and the digests of the copies it was handed. [`Raw::collected`] alone makes one, behind its checks.
pub(super) struct Collected {
    lines: Vec<String>,
    output_sha256: String,
    receipt_sha256: String,
}

impl Collected {
    pub(super) fn lines(&self) -> &[String] {
        &self.lines
    }

    pub(super) fn output_sha256(&self) -> &str {
        &self.output_sha256
    }

    pub(super) fn receipt_sha256(&self) -> &str {
        &self.receipt_sha256
    }
}

/// What an end knows of the run's writer, which decides whether the run's mark leaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Writer {
    /// No tool started, or `fio-run` exited 0 and the wait of `left.rs` found no process that it left. That file states the two kinds of process that the wait does not find.
    Ended,
    /// `fio-run` exited otherwise, or a process that it left can live on. A refusal ahead of fio exits so, and so does an end at which a fio still writes.
    Exited,
    /// The runner ended in an error that is not its refusal of a late start. Where that error lay behind the spawn, fio can live on.
    Left,
}

/// What ended the two tool runs early. This file alone makes one, since its writer decides whether the mark leaves.
pub(super) struct Stopped {
    why: String,
    writer: Writer,
}

impl Stopped {
    pub(super) fn why(&self) -> &str {
        &self.why
    }

    pub(super) fn writer(&self) -> Writer {
        self.writer
    }

    fn unstarted(why: String) -> Self {
        let writer = Writer::Ended;
        Self { why, writer }
    }

    fn behind_exit_0(why: String) -> Self {
        let writer = Writer::Ended;
        Self { why, writer }
    }
}

/// What the two tool runs left, behind the removal of `node`, the run's own. A removal that failed ends a run that held, and stands behind the reason of one that did not.
pub(super) fn node_removed(
    collected: Result<Collected, Stopped>,
    node: OwnNode,
) -> Result<Collected, Stopped> {
    match (collected, node.removed()) {
        (collected, Ok(())) => collected,
        (Ok(_), Err(stays)) => Err(Stopped::behind_exit_0(stays)),
        (Err(Stopped { why, writer }), Err(stays)) => Err(Stopped {
            why: format!("{why}; {stays}"),
            writer,
        }),
    }
}

impl Raw<'_> {
    /// The names of the run's three files.
    pub(super) fn names(&self) -> [String; 3] {
        let (run, cycle) = (&self.inputs.run, self.inputs.cycle);
        [JOB, OUTPUT, RECEIPT].map(|name| format!("{name}.{run}.{cycle}"))
    }

    /// The directory the run's lock holds, or the state directory of a case that takes no lock.
    pub(super) fn held(&self) -> PathBuf {
        match self.sealing {
            Some(lock) => binding::held_state(lock),
            None => self.inputs.state.clone(),
        }
    }

    /// The bytes of the regular file `name` in the held directory, with no link followed at the name.
    fn read(&self, name: &str) -> Result<Vec<u8>, String> {
        let read = state::read_bounded(&self.held(), name, RAW_BYTES);
        match read.map_err(|error| format!("{name}: {:?}", error.kind()))? {
            Some(bytes) if bytes.len() <= RAW_BYTES => Ok(bytes),
            Some(_) => Err(format!("{name}: above {RAW_BYTES} bytes")),
            None => Err(format!("{name}: no such file behind fio-run")),
        }
    }

    /// The two tool runs and the checks around them. `fio-run` is handed `node`, the run's own node, as its device, and the receipt has to name it. Behind an exit 0 of `fio-run`, in this order: no process that it left runs; the state path still names the locked directory and the tools their sealed image; the node and fio's file are the ones admitted; and the receipt is of this run's bytes, device and names. `fio-run` takes its three names and the node's by the state path, since it refuses a path through a descriptor's link, and everything else goes through the lock's descriptor: the operator keeps the state path, the three files, the run's own node and the `.part` file beside the receipt unchanged until the command has returned and every fio of the run has exited.
    pub(super) fn collected(
        &self,
        node: &OwnNode,
        clock: &mut dyn FnMut() -> Option<u64>,
    ) -> Result<Collected, Stopped> {
        let (inputs, limit_us) = (self.inputs, self.limit_us);
        let tools = (self.tools.as_ref()).map_err(|refused| Stopped::unstarted(refused.clone()))?;
        // With a lock, the runner stages each tool's output in the locked directory, whatever the state path names by then.
        let staged = sealing_inputs(inputs, self.sealing);
        let names = self.names();
        let [job, output, receipt] = names.each_ref().map(|name| inputs.state.join(name));
        let workload = self.workload.path();
        let held = |clock: &mut dyn FnMut() -> Option<u64>| {
            binding::state_held(self.sealing, &inputs.state)?;
            tools.unchanged((clock, limit_us))
        };
        binding::state_held(self.sealing, &inputs.state).map_err(Stopped::unstarted)?;
        // A run with too little time left would fill the span and then be ended, so it starts no tool and writes nothing.
        let left = (clock().filter(|now| *now < limit_us)).map(|now| limit_us - now);
        match left {
            None => {
                let passed = "the limit passed ahead of fio-run".to_owned();
                return Err(Stopped::unstarted(passed));
            }
            Some(left) if left < self.timed_us => {
                let timed_s = self.timed_us / 1_000_000;
                let short = format!(
                    "the limit leaves less than the {timed_s} seconds of the raw run's timed jobs ahead of fio-run"
                );
                return Err(Stopped::unstarted(short));
            }
            Some(_) => {}
        }
        let fio = self.fio;
        let words: [&OsStr; 14] = [
            "measure-judge".as_ref(),
            "fio-run".as_ref(),
            "--workload".as_ref(),
            workload.as_os_str(),
            "--device".as_ref(),
            node.handed().as_os_str(),
            "--fio".as_ref(),
            fio.as_os_str(),
            "--job".as_ref(),
            job.as_os_str(),
            "--output".as_ref(),
            output.as_os_str(),
            "--receipt".as_ref(),
            receipt.as_os_str(),
        ];
        let run: Clock<'_> = (&mut *clock, limit_us);
        let ran = tool((&staged, tools), &words, (RUN, MEASURES_BYTES), run);
        let (code, _) = ran.map_err(|why| {
            // This one refusal lies ahead of the start. No other error of the runner says on which side of it it lies.
            let unstarted = why == format!("{RUN}: the limit passed ahead of its start");
            let writer = match unstarted {
                true => Writer::Ended,
                false => Writer::Left,
            };
            Stopped { why, writer }
        })?;
        if code != 0 {
            return Err(Stopped {
                why: format!("measure-judge fio-run exited {code}"),
                writer: Writer::Exited,
            });
        }
        (self.childless)((&mut *clock, limit_us)).map_err(|why| {
            let writer = Writer::Exited;
            Stopped { why, writer }
        })?;
        held(&mut *clock).map_err(Stopped::behind_exit_0)?;
        // The name is held again to the number and the serial of the admission, ahead of every read of the run's files.
        match (self.node)() {
            Ok(rdev) if rdev == self.rdev => {}
            Ok(_) => {
                let other = "the node at the device's name shows another device number behind fio-run, so the writes may have reached another device";
                return Err(Stopped::behind_exit_0(other.to_owned()));
            }
            Err(refused) => {
                let behind = format!(
                    "{refused}, behind fio-run, so the writes may have reached another device"
                );
                return Err(Stopped::behind_exit_0(behind));
            }
        }
        (self.fio_unchanged(&mut *clock)).map_err(Stopped::behind_exit_0)?;
        let sealed = |name: &str| {
            let failed = |error: std::io::Error| format!("{name}: {:?}", error.kind());
            Pinned::of(&self.read(name)?).map_err(failed)
        };
        let ran = sealed(&names[1]).map_err(Stopped::behind_exit_0)?;
        let receipt_read = (self.read(&names[2])).map_err(Stopped::behind_exit_0)?;
        let job_text = (self.read(&names[0])).map_err(Stopped::behind_exit_0)?;
        let job_sha256 = sha256_of(&job_text);
        receipt_bound(
            &receipt_read,
            (self.workload.sha256(), &job_sha256, ran.sha256()),
            self.rdev,
            [fio, node.handed(), &job, &output],
        )
        .map_err(Stopped::behind_exit_0)?;
        let stated = Pinned::of(&receipt_read)
            .map_err(|error| Stopped::behind_exit_0(format!("{}: {:?}", names[2], error.kind())))?;
        let (ran_at, stated_at) = (ran.path(), stated.path());
        let words: [&OsStr; 8] = [
            "measure-judge".as_ref(),
            "fio".as_ref(),
            "--workload".as_ref(),
            workload.as_os_str(),
            "--output".as_ref(),
            ran_at.as_os_str(),
            "--receipt".as_ref(),
            stated_at.as_os_str(),
        ];
        let judge: Clock<'_> = (&mut *clock, limit_us);
        let judged = tool((&staged, tools), &words, (MEASURES, MEASURES_BYTES), judge);
        let (code, text) = judged.map_err(Stopped::behind_exit_0)?;
        if code != 0 {
            let exited = format!("measure-judge fio exited {code}");
            return Err(Stopped::behind_exit_0(exited));
        }
        let lines = relayed(&text, self.kind).map_err(Stopped::behind_exit_0)?;
        held(&mut *clock).map_err(Stopped::behind_exit_0)?;
        Ok(Collected {
            lines,
            output_sha256: ran.sha256().to_owned(),
            receipt_sha256: stated.sha256().to_owned(),
        })
    }

    /// Holds the file at fio's path to its digest at the admission, under `clock`. A read that the limit ends is told from a changed file.
    fn fio_unchanged(&self, clock: &mut dyn FnMut() -> Option<u64>) -> Result<(), String> {
        match executable_sha256(self.fio, &mut || inside(clock(), self.limit_us)) {
            Some(Hashed::Whole(digest)) if digest == self.fio_sha256 => Ok(()),
            Some(Hashed::Late) => Err("fio's program: its recheck reached the limit".to_owned()),
            _ => Err("fio's program changed behind its digest".to_owned()),
        }
    }
}
