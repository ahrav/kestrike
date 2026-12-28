//! `Seats` binds the command's drives for SPDK's NVMe driver, runs fio on them and releases them.
//! `Seats` limits signaling to at most one SIGINT per fio run: on a host without an IOMMU, a drive
//! can keep writing to reassigned memory after its process is killed.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Seek};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::super::bounded::until;
use super::asked::{MIB, Spdk};
use super::climb::ClimbLimits;
use super::command::stated;
use super::drive::{Controller, Drive, Host};
use super::rung::{Engine, Group, Job, groups_on};
use crate::measure::input;
use crate::measure::sha256;
use crate::measure::tape::quoted;
use crate::process::{self, Interrupt, exited_within};
use crate::tools::measure_judge;

const ENTRIES_MAX: u64 = 256;
const PAGE_MIB: u64 = 2;
const MEMORY_SPARE_MIB: u64 = 512;
const PAGE_SIZES: &str = "sys/kernel/mm/hugepages";
const PAGES: &str = "sys/kernel/mm/hugepages/hugepages-2048kB";
const ASK_AGAIN: Duration = Duration::from_millis(200);
const SAID_MAX_BYTES: u64 = 4096;
const MAPPINGS: &str = "mappings";
const EBS_MODEL: &str = "Amazon Elastic Block Store";
const ENV: &str = "/usr/bin/env";
const PLUGIN_MAX_BYTES: u64 = 1 << 30;
const RECORD_MAX_BYTES: u64 = 1 << 20;
const REBOOT: &str = "reboot the host ahead of the next bind";
const REFUSALS: [&str; 3] = [
    "kestrike-bind: identity: kind-model",
    "kestrike-bind: identity: kind-pci",
    "kestrike-bind: identity: namespaces",
];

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stands {
    Kernel,
    Bound,
    Unheld,
    Unknown(u32),
}

struct Seat {
    controller: Controller,
    entries: u64,
    volume: String,
    serial: Option<String>,
    state: PathBuf,
    stands: Stands,
    refused: Option<String>,
    asks: u32,
}

impl Drop for Seat {
    fn drop(&mut self) {
        if !matches!(self.stands, Stands::Unknown(_)) && matches!(self.recorded(), Ok(false)) {
            let _ = fs::remove_dir_all(&self.state);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Refused,
    InUse,
    Silent,
    Unknown(u32),
}

pub(super) struct Seats<'c> {
    host: &'c Host,
    asked: &'c Spdk,
    plugin: Stamp,
    plugin_sha256: String,
    seats: Vec<Seat>,
    overstayed: Option<u32>,
    killed_by: Option<i32>,
    interrupt: &'c Interrupt,
}

type Stamp = (u64, u64, i64, i64);

fn stamp(path: &str) -> Result<Stamp, String> {
    let status = fs::metadata(path).map_err(|error| format!("--plugin {path:?}: {error}"))?;
    Ok((
        status.dev(),
        status.ino(),
        status.ctime(),
        status.ctime_nsec(),
    ))
}

/// `Seats::run` requires `pooled` to succeed before it binds drives when `allow_no_iommu` is set.
fn pooled(host: &Host) -> Result<(), String> {
    let none = |name: &str| match host.line(name)?.as_str() {
        "0" => Ok(()),
        count => Err(format!("--allow-no-iommu: {name} reads {count} and not 0")),
    };
    none("proc/sys/vm/nr_overcommit_hugepages")?;
    let sizes = host.root.join(PAGE_SIZES);
    let unread = |error: io::Error| format!("{sizes:?} does not read: {error}");
    for size in fs::read_dir(&sizes).map_err(unread)? {
        let size = size.map_err(unread)?.file_name();
        let size = format!("{PAGE_SIZES}/{}", size.to_string_lossy());
        none(&format!("{size}/nr_overcommit_hugepages"))?;
        none(&format!("{size}/surplus_hugepages"))?;
    }
    Ok(())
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
        process::session(&mut command);
        let child = command
            .stdin(Stdio::null())
            .stdout(out.try_clone().map_err(failed)?)
            .stderr(err.try_clone().map_err(failed)?)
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
        let state = host.root.join("run").join(name);
        let made = DirBuilder::new().mode(0o700).create(&state);
        made.map_err(|error| format!("the state directory {state:?} is not made: {error}"))?;
        Ok(Seat {
            controller,
            entries,
            serial: stated,
            state,
            volume,
            stands: Stands::Kernel,
            refused: None,
            asks: 0,
        })
    }

    fn bind(&mut self, asked: &Spdk, ended: &dyn Fn() -> bool) -> Result<(), (Answer, String)> {
        let cutoff = Instant::now() + asked.settle;
        loop {
            self.asks += 1;
            let bound = self.bind_once(asked);
            if !matches!(bound, Err((Answer::InUse, _))) {
                return bound;
            }
            thread::sleep(ASK_AGAIN);
            if Instant::now() >= cutoff || ended() {
                return bound;
            }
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
        self.answered(command, asked.answer)
    }

    fn release(&self, asked: &Spdk) -> Result<(), (Answer, String)> {
        let mut command = Command::new(&asked.bind);
        command.args(["--release", "--volume", &self.volume]);
        self.answered(command, asked.answer)
    }

    fn answered(&self, mut command: Command, within: Duration) -> Result<(), (Answer, String)> {
        command.arg("--state-dir").arg(&self.state);
        let started = Started::new(command, &self.state, "kestrike-bind");
        let mut binder = started.map_err(|reason| (Answer::Silent, reason))?;
        let unseen = match exited_within(&mut binder.child, within, None) {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => {
                let said = binder.said();
                let says = |codes: &[&str]| codes.iter().any(|code| said.contains(code));
                let answer = match status.code() {
                    Some(1) if says(&["identity: in-use", "Identity(OpenFile("]) => Answer::InUse,
                    Some(1) if says(&REFUSALS) && !says(&["=unreadable"]) => Answer::Refused,
                    _ => Answer::Silent,
                };
                return Err((answer, format!("{status}: {said}")));
            }
            Ok(None) => format!("it did not end in {within:?}"),
            Err(error) => format!("its exit is not read: {error}"),
        };
        let id = binder.child.id();
        let reason = format!("kestrike-bind may still move the drive as process {id}: {unseen}");
        Err((Answer::Unknown(id), reason))
    }

    fn recorded(&self) -> io::Result<bool> {
        match fs::symlink_metadata(self.state.join(MAPPINGS)) {
            Ok(_) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn holds(&self, drive: &Drive) -> Result<(), String> {
        let record = input::file(&self.state.join(MAPPINGS), RECORD_MAX_BYTES);
        let record = record.map_err(|reason| format!("the record of the bind: {reason}"))?;
        let record = String::from_utf8_lossy(&record);
        let (address, serial) = (&self.controller.address, &drive.facts.serial);
        for (key, own) in [
            ("nvme.bdf=", address),
            ("nvme.nsid=", &drive.facts.nsid.to_string()),
            ("nvme.serial=", serial),
            ("nvme.capacity=", &drive.bytes.to_string()),
        ] {
            let lines = record.lines().filter_map(|line| line.strip_prefix(key));
            let stated: Vec<&str> = lines.collect();
            if stated != [own.as_str()] {
                return Err(format!(
                    "kestrike-bind bound another drive: its record states {key}{stated:?} and the \
                     marked drive has {own:?}"
                ));
            }
        }
        Ok(())
    }

    fn text(&self) -> String {
        let (stands, binder) = match self.stands {
            Stands::Kernel => ("kernel", None),
            Stands::Bound => ("bound", None),
            Stands::Unheld => ("unheld", None),
            Stands::Unknown(id) => ("unknown", Some(id)),
        };
        format!(
            "{{\"address\": {}, \"model\": {}, \"volume\": {}, \"state_dir\": {}, \
             \"queue_entries\": {}, \"io_queues\": {}, \"bind_asks\": {}, \"stands\": {}, \
             \"running_bind\": {}, \"refused\": {}}}",
            quoted(&self.controller.address),
            quoted(&self.controller.model),
            quoted(&self.volume),
            quoted(&self.state.to_string_lossy()),
            self.entries,
            self.controller.io_queues,
            self.asks,
            quoted(stands),
            stated(binder),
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
        if asked.allow_no_iommu {
            pooled(host)?;
        }
        let stamp = stamp(&asked.plugin)?;
        let plugin = input::file(Path::new(&asked.plugin), PLUGIN_MAX_BYTES);
        let plugin = plugin.map_err(|reason| format!("--plugin {:?}: {reason}", asked.plugin))?;
        let seats = drives.iter().map(|drive| Seat::of(host, drive));
        Ok(Seats {
            host,
            asked,
            plugin: stamp,
            plugin_sha256: sha256::hex(&plugin),
            seats: seats.collect::<Result<_, _>>()?,
            overstayed: None,
            killed_by: None,
            interrupt,
        })
    }

    pub(super) fn alone(&self) -> bool {
        self.asked.alone
    }

    pub(super) fn refused(&self) -> bool {
        let mut seats = self.seats.iter();
        seats.any(|seat| seat.refused.is_some() && seat.stands == Stands::Kernel)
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

    pub(super) fn limits(&self, processors: u64) -> ClimbLimits {
        let kernel = ClimbLimits::from(processors);
        self.seats.iter().fold(kernel, |limits, seat| {
            let depth = limits.depth.min(depth_max(seat.entries));
            match seat.controller.io_queues <= limits.queues {
                true => ClimbLimits {
                    depth,
                    queues: seat.controller.io_queues,
                    ran_out: ["queues", "queues and depth"],
                },
                false => ClimbLimits { depth, ..limits },
            }
        })
    }

    pub(super) fn memory_mib(&self, buffers: u64) -> Result<u64, Stop> {
        let count = |name: &str| {
            let text = self.host.line(&format!("{PAGES}/{name}"))?;
            let read = text.parse::<u64>();
            read.map_err(|_| format!("{PAGES}/{name} reads {text:?}, which is no count"))
        };
        let memory_mib = buffers.div_ceil(MIB).saturating_add(MEMORY_SPARE_MIB);
        let needed = memory_mib.div_ceil(PAGE_MIB);
        let free = count("free_hugepages")?.saturating_sub(count("resv_hugepages")?);
        match free < needed {
            true => Err(Stop::Pages { needed, free }),
            false => Ok(memory_mib),
        }
    }

    fn pages(&self, buffers: u64) -> Result<u64, Stop> {
        if self.asked.allow_no_iommu {
            pooled(self.host)?;
        }
        self.memory_mib(buffers)
    }

    fn bind(
        &mut self,
        drives: &mut [Drive],
        allowed: &dyn Fn() -> Result<(), String>,
    ) -> Result<(), Stop> {
        for (seat, drive) in self.seats.iter_mut().zip(drives) {
            if seat.stands == Stands::Bound {
                continue;
            }
            allowed()?;
            drive.let_go();
            seat.stands = Stands::Bound;
            let Err((answer, reason)) = seat.bind(self.asked, &|| allowed().is_err()) else {
                seat.holds(drive)?;
                continue;
            };
            return Err(match answer {
                Answer::Refused => {
                    seat.refused = Some(reason.clone());
                    Stop::Refused(reason)
                }
                Answer::Unknown(id) => {
                    seat.stands = Stands::Unknown(id);
                    Stop::Failed(reason)
                }
                Answer::InUse | Answer::Silent => Stop::Failed(format!(
                    "kestrike-bind gives no answer on the drive: {reason}"
                )),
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
        self.pages(buffers)?;
        self.bind(drives, &|| allowed().map(drop))?;
        let memory_mib = self.pages(buffers)?;
        let engine = Engine::Spdk { memory_mib };
        let mut arguments = vec![
            "--ignore-signal=XFSZ".to_owned(),
            format!("LD_PRELOAD={}", self.asked.plugin),
            fio.to_owned(),
            "--output-format=json+".to_owned(),
        ];
        arguments.extend(jobs.iter().flat_map(|job| job.arguments_on(engine)));
        let command = measure_judge::launch(ENV, &arguments)?;
        let (limit, reached) = allowed()?;
        let begun = Instant::now();
        let mut run = Started::new(command, &self.seats[0].state, "fio")?;
        let status = self.watched(&mut run.child, limit, reached)?;
        let elapsed = begun.elapsed();
        if !status.success() {
            let killed = self.killed(status);
            let ended = killed.unwrap_or_else(|| format!("fio ended with {status}"));
            return Err(Stop::Failed(format!("{ended}: {}", run.said())));
        }
        if stamp(&self.asked.plugin)? != self.plugin {
            let plugin = &self.asked.plugin;
            let changed = format!("--plugin {plugin:?} is another file than the one digested");
            return Err(Stop::Failed(changed));
        }
        let mut output = Vec::new();
        let read = run.out.rewind();
        read.and_then(|()| run.out.read_to_end(&mut output))
            .map_err(|error| format!("fio's output is not read: {error}"))?;
        Ok(groups_on(engine, &output, jobs, elapsed)?)
    }

    fn killed(&mut self, status: ExitStatus) -> Option<String> {
        self.killed_by = status.signal();
        self.killed_by
            .map(|_| format!("fio ended with {status}, so its drives stay bound: {REBOOT}"))
    }

    pub(super) fn watched(
        &mut self,
        fio: &mut Child,
        limit: Duration,
        reached: String,
    ) -> Result<ExitStatus, String> {
        let grace = self.asked.grace;
        let cause = match exited_within(fio, limit, Some(self.interrupt)) {
            Ok(Some(status)) => {
                let signal = self.interrupt.recorded().filter(|_| status.success());
                return signal.map_or(Ok(status), |signal| {
                    Err(format!("signal {signal} arrived ahead of fio's end"))
                });
            }
            Ok(None) => {
                let signal = self.interrupt.recorded();
                let cause = signal.map_or(reached, |signal| format!("signal {signal} arrived"));
                match interrupted(fio).and_then(|()| exited_within(fio, grace, None)) {
                    Ok(Some(status)) => {
                        let killed = self.killed(status);
                        let ended = killed.unwrap_or_else(|| "SIGINT ended fio".to_owned());
                        return Err(format!("{cause}, and {ended}"));
                    }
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
        if self.overstayed.is_some() || self.killed_by.is_some() {
            return Ok(false);
        }
        let (mut returned, mut left) = (false, Vec::new());
        for (seat, drive) in self.seats.iter_mut().zip(drives) {
            if seat.stands != Stands::Bound {
                continue;
            }
            let released = match seat.recorded() {
                Ok(false) => Ok(()),
                Ok(true) | Err(_) => seat.release(self.asked),
            };
            if let Err((answer, reason)) = released {
                let state = &seat.state;
                left.push(format!("the release of {state:?} failed: {reason}"));
                if let Answer::Unknown(id) = answer {
                    seat.stands = Stands::Unknown(id);
                    continue;
                }
            }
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
            let (serial, state) = (&drive.facts.serial, &seat.state);
            seat.stands = match (back, seat.recorded()) {
                (Ok(Some(())), _) => {
                    returned = true;
                    Stands::Kernel
                }
                (_, Ok(false)) => {
                    left.push(format!(
                        "no bind of the drive of serial {serial:?} is on record, and the command \
                         cannot hold it again: {absent}"
                    ));
                    Stands::Unheld
                }
                _ => {
                    left.push(format!(
                        "the drive of serial {serial:?} stands bound in {state:?}: {absent}"
                    ));
                    Stands::Bound
                }
            };
        }
        match left.is_empty() {
            true => Ok(returned),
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
            "{{\"kind\": {}, \"plugin_sha256\": {}, \"overstayed_fio\": {}, \
             \"fio_killed_by\": {}}}",
            quoted(&self.asked.kind),
            quoted(&self.plugin_sha256),
            stated(self.overstayed),
            stated(self.killed_by)
        )
    }
}
