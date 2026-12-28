//! `Seats` binds the command's drives for SPDK's NVMe driver, runs fio on them and releases them.
//! `Seats` limits signaling to at most one SIGINT per fio run: on a host without an IOMMU, a drive
//! can keep writing to reassigned memory after its process is killed.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Seek};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::super::bounded::until;
use super::asked::{MIB, Spdk};
use super::climb::Limits;
use super::drive::{Controller, Drive, Host};
use super::rung::{Engine, Group, Job, groups_on};
use crate::measure::input;
use crate::measure::sha256;
use crate::measure::tape::quoted;
use crate::process::{Interrupt, exited_within};
use crate::tools::measure_judge;

const ENTRIES_MAX: u64 = 256;
const PAGE_MIB: u64 = 2;
const MEMORY_SPARE_MIB: u64 = 512;
const PAGES: &str = "sys/kernel/mm/hugepages/hugepages-2048kB";
const BINDER_WITHIN: Duration = Duration::from_secs(600);
const ASK_AGAIN: Duration = Duration::from_millis(200);
const SAID_MAX_BYTES: u64 = 4096;
const EBS_MODEL: &str = "Amazon Elastic Block Store";
const ENV: &str = "/usr/bin/env";
const PLUGIN_MAX_BYTES: u64 = 1 << 30;
const REBOOT: &str = "reboot the host ahead of the next bind";

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Stop {
    Pages { needed: u64, free: u64 },
    Refused(String),
    Failed(String),
}

impl From<String> for Stop {
    fn from(reason: String) -> Stop {
        Stop::Failed(reason)
    }
}

impl From<Stop> for String {
    fn from(stop: Stop) -> String {
        match stop {
            Stop::Pages { needed, free } => {
                format!("the run needs {needed} free pages of 2 MiB, and the host has {free}")
            }
            Stop::Refused(reason) => format!("kestrike-bind refuses the drive: {reason}"),
            Stop::Failed(reason) => reason,
        }
    }
}

/// `StateDir` attempts cleanup only after confirming that `mappings` is absent.
struct StateDir(PathBuf);

impl StateDir {
    fn new(path: PathBuf) -> Result<StateDir, String> {
        let made = DirBuilder::new().mode(0o700).create(&path);
        made.map_err(|error| format!("the state directory {path:?} is not made: {error}"))?;
        Ok(StateDir(path))
    }

    fn records(&self) -> io::Result<bool> {
        self.0.join("mappings").try_exists()
    }
}

impl Drop for StateDir {
    fn drop(&mut self) {
        if matches!(self.records(), Ok(false)) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

struct Seat {
    controller: Controller,
    entries: u64,
    volume: String,
    serial: Option<String>,
    state: StateDir,
    bound: bool,
    refused: Option<String>,
    asks: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Refused,
    InUse,
    Silent,
}

pub(super) struct Seats<'c> {
    host: &'c Host,
    asked: &'c Spdk,
    plugin_sha256: String,
    seats: Vec<Seat>,
    overstayed: Option<u32>,
    interrupt: &'c Interrupt,
}

fn interrupted(child: &Child) -> io::Result<()> {
    let id = libc::pid_t::try_from(child.id()).map_err(io::Error::other)?;
    // SAFETY: `kill` takes two integers and touches no memory of the caller. The caller has not
    // reaped `child`, so `id` names that process or its zombie.
    match unsafe { libc::kill(id, libc::SIGINT) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn depth_max(entries: u64) -> u64 {
    let held = entries * 3 / 4;
    held.checked_ilog2().map_or(0, |power| 1 << power)
}

struct Started {
    child: Child,
    out: File,
    err: File,
}

impl Started {
    fn new(mut command: Command, directory: &Path, name: &str) -> Result<Started, String> {
        let failed = |error: io::Error| format!("{name} does not start: {error}");
        let unnamed = || {
            let mut options = OpenOptions::new();
            options.read(true).write(true).mode(0o600);
            options.custom_flags(libc::O_TMPFILE).open(directory)
        };
        let (out, err) = (unnamed().map_err(failed)?, unnamed().map_err(failed)?);
        let child = command
            .stdin(Stdio::null())
            .stdout(out.try_clone().map_err(failed)?)
            .stderr(err.try_clone().map_err(failed)?)
            .process_group(0)
            .spawn()
            .map_err(failed)?;
        Ok(Started { child, out, err })
    }

    fn said(&mut self) -> String {
        let mut said = Vec::new();
        let read = self.err.rewind();
        let read = read.and_then(|()| (&self.err).take(SAID_MAX_BYTES).read_to_end(&mut said));
        match read {
            Ok(_) => {
                let said = String::from_utf8_lossy(&said);
                said.lines().map(str::trim).collect::<Vec<_>>().join("; ")
            }
            Err(error) => format!("its standard error is not read: {error}"),
        }
    }
}

impl Seat {
    fn of(host: &Host, drive: &Drive) -> Result<Seat, String> {
        let controller = drive.controller()?;
        let serial = &drive.facts.serial;
        let entries = drive.facts.queue_entries.min(ENTRIES_MAX);
        if depth_max(entries) < 2 {
            return Err(format!(
                "{:?} has queues of {entries} entries, too few for SPDK's driver",
                drive.path
            ));
        }
        let (volume, stated) = match controller.model == EBS_MODEL {
            true => {
                let id = serial.strip_prefix("vol");
                let id = id.ok_or_else(|| format!("the EBS volume {serial:?} states no ID"))?;
                (format!("vol-{}", id.trim_start_matches('-')), None)
            }
            false => {
                let digest = sha256::hex(serial.as_bytes());
                (format!("vol-{}", &digest[..17]), Some(serial.clone()))
            }
        };
        let name = format!("kestrike-measure-raw-{}-{volume}", std::process::id());
        Ok(Seat {
            controller,
            entries,
            serial: stated,
            state: StateDir::new(host.root.join("run").join(name))?,
            volume,
            bound: false,
            refused: None,
            asks: 0,
        })
    }

    fn bind(&mut self, asked: &Spdk, ended: &dyn Fn() -> bool) -> Result<(), (Answer, String)> {
        let cutoff = Instant::now() + asked.settle;
        loop {
            self.asks += 1;
            let bound = self.bind_once(asked);
            let in_use = matches!(bound, Err((Answer::InUse, _)));
            if !in_use || Instant::now() >= cutoff || ended() {
                return bound;
            }
            thread::sleep(ASK_AGAIN);
        }
    }

    fn bind_once(&self, asked: &Spdk) -> Result<(), (Answer, String)> {
        let mut command = Command::new(&asked.bind);
        command.arg("--wc-manifest").arg(&asked.manifest);
        command.args(["--volume", &self.volume, "--kind", &asked.kind]);
        if let Some(serial) = &self.serial {
            command.args(["--serial", serial]);
        }
        if asked.allow_no_iommu {
            command.arg("--allow-no-iommu");
        }
        self.answered(command)
    }

    fn release(&self, asked: &Spdk) -> Result<(), String> {
        let mut command = Command::new(&asked.bind);
        command.args(["--release", "--volume", &self.volume]);
        self.answered(command).map_err(|(_, reason)| reason)
    }

    fn answered(&self, mut command: Command) -> Result<(), (Answer, String)> {
        command.arg("--state-dir").arg(&self.state.0);
        let started = Started::new(command, &self.state.0, "kestrike-bind");
        let mut binder = started.map_err(|reason| (Answer::Silent, reason))?;
        let reason = match exited_within(&mut binder.child, BINDER_WITHIN, None) {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => {
                let said = binder.said();
                let says = |code: &str| said.contains(code);
                let answer = match status.code() {
                    Some(1) if says("identity: in-use") || says("Identity(OpenFile(") => {
                        Answer::InUse
                    }
                    Some(1) if !says("identity: unverifiable") => Answer::Refused,
                    _ => Answer::Silent,
                };
                return Err((answer, format!("{status}: {said}")));
            }
            Ok(None) => format!(
                "kestrike-bind runs on as process {} behind {} s",
                binder.child.id(),
                BINDER_WITHIN.as_secs()
            ),
            Err(error) => format!("the exit of kestrike-bind is not read: {error}"),
        };
        Err((Answer::Silent, reason))
    }

    fn text(&self) -> String {
        format!(
            "{{\"address\": {}, \"model\": {}, \"volume\": {}, \"state_dir\": {}, \
             \"queue_entries\": {}, \"io_queues\": {}, \"bind_asks\": {}, \"stands\": {}, \
             \"refused\": {}}}",
            quoted(&self.controller.address),
            quoted(&self.controller.model),
            quoted(&self.volume),
            quoted(&self.state.0.to_string_lossy()),
            self.entries,
            self.controller.io_queues,
            self.asks,
            quoted(if self.bound { "bound" } else { "kernel" }),
            self.refused.as_deref().map_or("null".to_owned(), quoted)
        )
    }
}

impl<'c> Seats<'c> {
    pub(super) fn admitted(
        host: &'c Host,
        asked: &'c Spdk,
        drives: &[Drive],
        interrupt: &'c Interrupt,
    ) -> Result<Seats<'c>, String> {
        for (flag, path) in [("--bind", &asked.bind), ("--wc-manifest", &asked.manifest)] {
            let status = fs::metadata(path).map_err(|error| format!("{flag} {path:?}: {error}"))?;
            if !status.is_file() {
                return Err(format!("{flag} {path:?} is no regular file"));
            }
        }
        let plugin = input::file(Path::new(&asked.plugin), PLUGIN_MAX_BYTES);
        let plugin = plugin.map_err(|reason| format!("--plugin {:?}: {reason}", asked.plugin))?;
        let seats = drives.iter().map(|drive| Seat::of(host, drive));
        Ok(Seats {
            host,
            asked,
            plugin_sha256: sha256::hex(&plugin),
            seats: seats.collect::<Result<_, _>>()?,
            overstayed: None,
            interrupt,
        })
    }

    pub(super) fn alone(&self) -> bool {
        self.asked.alone
    }

    pub(super) fn refused(&self) -> bool {
        self.seats.iter().any(|seat| seat.refused.is_some())
    }

    pub(super) fn grants(&self, queues: u64) -> Result<(), String> {
        let least = self
            .seats
            .iter()
            .map(|seat| seat.controller.io_queues)
            .min();
        match least.filter(|least| *least < queues) {
            Some(least) => Err(format!(
                "the point takes {queues} I/O queues of a drive, and one grants {least}"
            )),
            None => Ok(()),
        }
    }

    pub(super) fn limits(&self, processors: u64) -> Limits {
        let kernel = Limits::from(processors);
        self.seats.iter().fold(kernel, |limits, seat| {
            let depth = limits.depth.min(depth_max(seat.entries));
            match seat.controller.io_queues <= limits.queues {
                true => Limits {
                    depth,
                    queues: seat.controller.io_queues,
                    ran_out: ["queues", "queues and depth"],
                },
                false => Limits { depth, ..limits },
            }
        })
    }

    pub(super) fn in_flight(&self, at: usize, depth: u64) -> u64 {
        depth.min(self.seats[at].entries * 3 / 4)
    }

    fn free_pages(&self) -> Result<u64, String> {
        let count = |name: &str| {
            let text = self.host.line(&format!("{PAGES}/{name}"))?;
            let read = text.parse::<u64>();
            read.map_err(|_| format!("{PAGES}/{name} reads {text:?}, which is no count"))
        };
        Ok(count("free_hugepages")?.saturating_sub(count("resv_hugepages")?))
    }

    fn bind(&mut self, drives: &mut [Drive], ended: &dyn Fn() -> bool) -> Result<(), Stop> {
        for at in 0..self.seats.len() {
            if self.seats[at].bound {
                continue;
            }
            drives[at].let_go();
            self.seats[at].bound = true;
            let bound = self.seats[at].bind(self.asked, ended);
            let Err((answer, reason)) = bound else {
                continue;
            };
            let stop = match answer {
                Answer::Refused => {
                    self.seats[at].refused = Some(reason.clone());
                    Stop::Refused(reason)
                }
                Answer::InUse | Answer::Silent => Stop::Failed(format!(
                    "kestrike-bind gives no answer on the drive: {reason}"
                )),
            };
            return Err(match self.release(drives) {
                Ok(_) => stop,
                Err(left) => Stop::Failed(format!("{}; {left}", String::from(stop))),
            });
        }
        Ok(())
    }

    pub(super) fn run(
        &mut self,
        drives: &mut [Drive],
        fio: &str,
        jobs: &[Job],
        buffers: u64,
        allowed: impl Fn() -> Result<(Duration, String), String>,
    ) -> Result<Vec<Group>, Stop> {
        let memory_mib = buffers.div_ceil(MIB).saturating_add(MEMORY_SPARE_MIB);
        let (needed, free) = (memory_mib.div_ceil(PAGE_MIB), self.free_pages()?);
        if free < needed {
            return Err(Stop::Pages { needed, free });
        }
        self.bind(drives, &|| allowed().is_err())?;
        let engine = Engine::Spdk { memory_mib };
        let plugin = format!("LD_PRELOAD={}", self.asked.plugin);
        let mut arguments = vec![plugin, fio.to_owned(), "--output-format=json+".to_owned()];
        arguments.extend(jobs.iter().flat_map(|job| job.arguments_on(engine)));
        let command = measure_judge::launch(ENV, &arguments)?;
        let (limit, reached) = allowed()?;
        let begun = Instant::now();
        let mut run = Started::new(command, &self.seats[0].state.0, "fio")?;
        let status = self.watched(&mut run.child, limit, reached)?;
        let elapsed = begun.elapsed();
        if !status.success() {
            let reboot = status
                .signal()
                .map_or(String::new(), |_| format!("; {REBOOT}"));
            let said = run.said();
            return Err(Stop::Failed(format!(
                "fio ended with {status}: {said}{reboot}"
            )));
        }
        let mut output = Vec::new();
        let read = run.out.rewind();
        read.and_then(|()| run.out.read_to_end(&mut output))
            .map_err(|error| format!("fio's output is not read: {error}"))?;
        Ok(groups_on(engine, &output, jobs, elapsed)?)
    }

    fn watched(
        &mut self,
        fio: &mut Child,
        limit: Duration,
        reached: String,
    ) -> Result<ExitStatus, String> {
        let grace = self.asked.grace;
        let cause = match exited_within(fio, limit, Some(self.interrupt)) {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {
                let signal = self.interrupt.recorded();
                let cause = signal.map_or(reached, |signal| format!("signal {signal} arrived"));
                match interrupted(fio).and_then(|()| exited_within(fio, grace, None)) {
                    Ok(Some(_)) => return Err(format!("{cause}, and SIGINT ended fio")),
                    Ok(None) => format!("{cause}, and SIGINT did not end fio in {grace:?}"),
                    Err(error) => format!("{cause}, and fio's end is not known: {error}"),
                }
            }
            Err(error) => format!("fio's exit is not read: {error}"),
        };
        let id = fio.id();
        self.overstayed = Some(id);
        Err(format!(
            "{cause}; fio may run as process {id} on its bound drives: {REBOOT}"
        ))
    }

    pub(super) fn release(&mut self, drives: &mut [Drive]) -> Result<bool, String> {
        if self.overstayed.is_some() {
            return Ok(false);
        }
        let mut left = Vec::new();
        for (seat, drive) in self.seats.iter_mut().zip(drives) {
            if !seat.bound {
                continue;
            }
            let released = match seat.state.records() {
                Ok(false) => Ok(()),
                Ok(true) | Err(_) => seat.release(self.asked),
            };
            let mut absent = String::new();
            let back = until(Instant::now() + self.asked.grace, &|| false, || match drive
                .retake(self.host, &seat.controller.address)
            {
                Ok(()) => Ok(Some(())),
                Err(reason) => {
                    absent = reason;
                    Ok(None)
                }
            });
            seat.bound = !matches!(back, Ok(Some(())));
            if let Err(reason) = released {
                left.push(format!(
                    "the release of {:?} failed: {reason}",
                    seat.state.0
                ));
            }
            if seat.bound {
                left.push(format!(
                    "the drive of serial {:?} stands bound in {:?}: {absent}",
                    drive.facts.serial, seat.state.0
                ));
            }
        }
        match left.is_empty() {
            true => Ok(true),
            false => Err(left.join("; ")),
        }
    }

    pub(super) fn word(&self, at: usize, drive: &Drive) -> String {
        let address = self.seats[at].controller.address.replace(':', ".");
        format!("trtype=PCIe traddr={address} ns={}", drive.facts.nsid)
    }

    pub(super) fn drive_text(&self, at: usize) -> String {
        self.seats[at].text()
    }

    pub(super) fn text(&self) -> String {
        format!(
            "{{\"kind\": {}, \"plugin_sha256\": {}, \"overstayed_fio\": {}}}",
            quoted(&self.asked.kind),
            quoted(&self.plugin_sha256),
            self.overstayed
                .map_or("null".to_owned(), |id| id.to_string())
        )
    }
}
