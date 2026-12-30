//! `Seats` binds the command's drives for SPDK's NVMe driver, runs fio on them and releases them.
//! `Seats` limits signaling to at most one SIGINT per fio run: on a host without an IOMMU, a drive
//! can keep writing to reassigned memory after its process is killed.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io;
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::super::bounded::{unfinished, until, within};
use super::super::state;
use super::asked::{MIB, REBOOT, Spdk};
use super::boot_mark::{self, STATES};
use super::climb::{ClimbLimits, doubled};
use super::command::{own_s, stated};
use super::drive::{Away, Controller, Drive, Host};
use super::rung::{Engine, Group, Job, groups_on};
use crate::measure::input;
use crate::measure::sha256;
use crate::measure::tape::quoted;
use crate::process::{self, Interrupt, exited_within};
use crate::tools::measure_judge;

#[path = "../../../../../kestrike/src/bind/kind.rs"]
#[allow(dead_code)]
mod kind;
#[path = "../../../../../kestrike/src/bind/local_fs.rs"]
mod local_fs;

const ENTRIES_MAX: u64 = 256;
const VOLUME_DIGITS: usize = 14;
const PAGE_MIB: u64 = 2;
const MEMORY_SPARE_MIB: u64 = 512;
const PAGE_SIZES: &str = "sys/kernel/mm/hugepages";
const PAGES: &str = "sys/kernel/mm/hugepages/hugepages-2048kB";
const ASK_AGAIN: Duration = Duration::from_millis(200);
pub(super) const MAPPINGS: &str = "mappings";
pub(super) const EBS_MODEL: &str = "Amazon Elastic Block Store";
const ENV: &str = "/usr/bin/env";
const PLUGIN_MAX_BYTES: u64 = 1 << 30;
const RECORD_MAX_BYTES: u64 = 1 << 20;
const LOG_ROOM_BYTES: u64 = RECORD_MAX_BYTES + 1;
const LINE_MAX_CHARS: usize = 512;
const OUTPUT_MAX_BYTES: u64 = 1 << 26;
const ENGINE: &str = "SPDK v25.05.1 git sha1 44b23be";
const KEPT: &str = "kept: CC.EN or CSTS.RDY reads set";
/// A drive may still be writing when none of the `UNSTOPPED` lines appear.
pub(super) const UNSTOPPED: [&str; 7] = [
    "failed to start",
    "did not shutdown within",
    "Failed to write CC.SHN",
    "Failed to read the CC register",
    "Failed to read the CSTS register",
    "is still attached at shutdown",
    KEPT,
];
pub(super) const NOTICES: [&str; 2] = ["owner lock: ", "identity: asked again "];
pub(super) const IN_USE: [&str; 2] = ["identity: in-use ", "Identity(OpenFile("];
pub(super) const REFUSALS: [&str; 3] = [
    "identity: kind-model ",
    "identity: kind-pci ",
    "identity: namespaces ",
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

type Told = (Answer, String);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stands {
    Kernel,
    Bound,
    Unreleased,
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
    plugin: File,
    plugin_stamp: (i64, i64),
    plugin_sha256: String,
    seats: Vec<Seat>,
    overstayed: Option<u32>,
    killed_by: Option<i32>,
    unstopped: Option<String>,
    boot: String,
    mark_unwritten: Option<String>,
    interrupt: &'c Interrupt,
}

fn stamp(file: &File) -> io::Result<(i64, i64)> {
    let status = file.metadata()?;
    Ok((status.ctime(), status.ctime_nsec()))
}

fn pinned(file: &File) -> String {
    format!("/proc/{}/fd/{}", std::process::id(), file.as_raw_fd())
}

/// `Seats::run` requires `pooled` to succeed before it binds drives when `allow_no_iommu` is set.
fn pooled(host: &Host) -> Result<(), String> {
    let none = |name: &str| match host.line(name)?.as_str() {
        "0" => Ok(()),
        count => Err(format!("--allow-no-iommu: {name} reads {count} and not 0")),
    };
    none("proc/sys/vm/nr_overcommit_hugepages")?;
    none(&format!("{PAGES}/nr_overcommit_hugepages"))?;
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

fn manifest(path: &Path, owner: u32) -> Result<(), String> {
    let unread = |error: io::Error| format!("does not read: {error}");
    let file = state::pinned(path).map_err(unread)?;
    let meta = file.metadata().map_err(unread)?;
    let refused = if !meta.is_file() {
        "is no regular file"
    } else if !local_fs::local(local_fs::type_of(file.as_fd()).map_err(unread)?) {
        "is on a file system of another kind than kestrike-bind reads a manifest from"
    } else if meta.mode() & 0o022 != 0 {
        "can be written by its group or by others"
    } else if meta.uid() != owner {
        "is not root's own"
    } else {
        return Ok(());
    };
    Err(refused.to_owned())
}

fn bounded(line: &str) -> String {
    line.chars().take(LINE_MAX_CHARS).collect()
}

fn opens(line: &str, codes: &[&str]) -> bool {
    let line = line.strip_prefix("kestrike-bind: ").unwrap_or_default();
    codes.iter().any(|code| line.starts_with(code))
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

pub(in crate::tools) fn local_volume(serial: &str) -> String {
    let digest = sha256::hex(serial.as_bytes());
    format!("vol-{}", &digest[..VOLUME_DIGITS])
}

pub(super) struct Started {
    child: Child,
    out: File,
    err: File,
}

impl Started {
    /// Before starting the child, `new` reserves the first `room` bytes of standard error so writes
    /// within that range can use the reserved space even if the file system fills.
    pub(super) fn new(
        mut command: Command,
        directory: &Path,
        name: &str,
        room: u64,
    ) -> Result<Started, String> {
        let failed = |error: io::Error| format!("{name} does not start: {error}");
        let unnamed = || {
            let mut options = OpenOptions::new();
            options.read(true).write(true).mode(0o600);
            options.custom_flags(libc::O_TMPFILE).open(directory)
        };
        let (out, err) = (unnamed().map_err(failed)?, unnamed().map_err(failed)?);
        let reserved = libc::off_t::try_from(room).map_err(io::Error::other);
        let reserved = reserved.and_then(|room| {
            loop {
                // SAFETY: `fallocate` takes the descriptor that `err` holds open and three integers.
                match unsafe {
                    libc::fallocate(err.as_raw_fd(), libc::FALLOC_FL_KEEP_SIZE, 0, room)
                } {
                    0 => return Ok(()),
                    _ => match io::Error::last_os_error() {
                        error if error.kind() == io::ErrorKind::Interrupted => {}
                        error => return Err(error),
                    },
                }
            }
        });
        reserved.map_err(|error| {
            let unreserved = format!("its standard error has no room of {room} bytes: {error}");
            failed(io::Error::other(unreserved))
        })?;
        process::session(&mut command);
        let child = command
            .stdin(Stdio::null())
            .stdout(out.try_clone().map_err(failed)?)
            .stderr(err.try_clone().map_err(failed)?)
            .spawn()
            .map_err(failed)?;
        Ok(Started { child, out, err })
    }

    fn log(&self) -> Result<String, String> {
        let log = input::file(Path::new(&pinned(&self.err)), RECORD_MAX_BYTES)?;
        let log = String::from_utf8_lossy(&log);
        match log.rsplit('\n').next().filter(|cut| !cut.is_empty()) {
            Some(cut) => Err(format!("the last write is cut: {}", bounded(cut))),
            None => Ok(log.trim().to_owned()),
        }
    }
}

fn joined(log: &str) -> String {
    log.replace('\n', "; ")
}

impl Seat {
    fn of(host: &Host, drive: &Drive) -> Result<Seat, String> {
        let controller = drive.controller()?;
        let serial = &drive.facts.serial;
        let entries = drive.facts.queue_entries.min(ENTRIES_MAX);
        let (volume, serial) = match controller.model == EBS_MODEL {
            true => {
                let id = serial.strip_prefix("vol");
                let id = id.ok_or_else(|| format!("the EBS volume {serial:?} states no ID"))?;
                (format!("vol-{}", id.trim_start_matches('-')), None)
            }
            false => {
                if !kind::is_serial(serial) {
                    return Err(format!(
                        "kestrike-bind takes no serial {serial:?}: a serial has 1 to {} characters \
                         from ! to ~ and no =",
                        kind::SERIAL_MAX
                    ));
                }
                (local_volume(serial), Some(serial.clone()))
            }
        };
        let name = format!("{STATES}{}-{volume}", std::process::id());
        let state = host.root.join("run").join(name);
        let made = DirBuilder::new().mode(0o700).create(&state);
        made.map_err(|error| format!("the state directory {state:?} is not made: {error}"))?;
        Ok(Seat {
            controller,
            entries,
            serial,
            state,
            volume,
            stands: Stands::Kernel,
            refused: None,
            asks: 0,
        })
    }

    fn bind(&mut self, asked: &Spdk, allowed: &dyn Fn() -> Result<(), String>) -> Result<(), Told> {
        let cutoff = Instant::now() + asked.settle;
        loop {
            self.asks += 1;
            let bound = self.bind_once(asked);
            let Err((Answer::InUse, said)) = &bound else {
                return bound;
            };
            thread::sleep(ASK_AGAIN);
            allowed().map_err(|cause| (Answer::InUse, format!("{cause} behind {said}")))?;
            if Instant::now() >= cutoff {
                return bound;
            }
        }
    }

    fn bind_once(&self, asked: &Spdk) -> Result<(), Told> {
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

    fn release(&self, asked: &Spdk) -> Result<(), Told> {
        let mut command = Command::new(&asked.bind);
        command.args(["--release", "--volume", &self.volume]);
        self.answered(command, asked.answer)
    }

    fn answered(&self, mut command: Command, within: Duration) -> Result<(), Told> {
        command.arg("--state-dir").arg(&self.state);
        let started = Started::new(command, &self.state, "kestrike-bind", LOG_ROOM_BYTES);
        let mut binder = started.map_err(|reason| (Answer::Silent, reason))?;
        let unseen = match exited_within(&mut binder.child, within, None) {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => {
                let said = binder.log().unwrap_or_else(|unread| unread);
                let own = said.lines().find(|line| !opens(line, &NOTICES));
                let own = own.filter(|line| {
                    !line.ends_with("unreadable") && !line.ends_with("namespaces count=0")
                });
                let own = own.unwrap_or_default();
                let answer = match status.code() {
                    Some(1) if opens(own, &IN_USE) => Answer::InUse,
                    Some(1) if opens(own, &REFUSALS) => Answer::Refused,
                    _ => Answer::Silent,
                };
                return Err((answer, format!("{status}: {}", joined(&said))));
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
        let record = state::file(&self.state.join(MAPPINGS), RECORD_MAX_BYTES);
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
            let held: Vec<&str> = lines.collect();
            if held != [own.as_str()] {
                return Err(format!(
                    "kestrike-bind bound another drive: its record states {key}{held:?} and the \
                     marked drive has {own:?}"
                ));
            }
        }
        Ok(())
    }

    fn text(&self) -> String {
        let (stands, binder) = match self.stands {
            Stands::Kernel => ("kernel", None),
            Stands::Bound | Stands::Unreleased => ("bound", None),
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
            stated(self.refused.as_deref().map(quoted))
        )
    }
}

impl<'c> Seats<'c> {
    pub(super) fn admitted(
        host: &'c Host,
        asked: &'c Spdk,
        drives: &[Drive],
        end: Instant,
        interrupt: &'c Interrupt,
    ) -> Result<Seats<'c>, String> {
        let boot = host.boot()?;
        let limit = (host.file_size)();
        let limit = limit.map_err(|error| format!("the limit on a file's size: {error}"))?;
        if limit < LOG_ROOM_BYTES {
            return Err(format!(
                "the soft limit on a file's size is {limit} bytes, under the {LOG_ROOM_BYTES} that \
                 the standard error of fio or of kestrike-bind may take"
            ));
        }
        let manifest = manifest(&asked.manifest, host.manifest_owner);
        manifest.map_err(|error| format!("--wc-manifest {:?} {error}", asked.manifest))?;
        (host.program)(&asked.bind).map_err(|why| why.replacen("--fio", "--bind", 1))?;
        if asked.allow_no_iommu {
            pooled(host)?;
        }
        let named = |reason: String| format!("--plugin {:?}: {reason}", asked.plugin);
        let unread = |error: io::Error| named(error.to_string());
        let plugin = input::open_regular(Path::new(&asked.plugin)).map_err(unread)?;
        let plugin_stamp = stamp(&plugin).map_err(unread)?;
        let (read, held) = (host.read, plugin.try_clone().map_err(unread)?);
        let read = move |_: &_| read(Path::new(&pinned(&held)), PLUGIN_MAX_BYTES);
        let read = within(end, &|| interrupt.recorded().is_some(), None, read);
        let read = read.unwrap_or_else(|cause| Err(unfinished("its read", cause)));
        let bytes = read.map_err(named)?;
        let text = String::from_utf8_lossy(&bytes);
        if !text.contains(ENGINE) {
            return Err(named(format!("it holds no text {ENGINE:?}")));
        }
        if !text.contains(KEPT) {
            return Err(named(format!(
                "it holds no text {KEPT:?}, so it was built without the repository's patches of SPDK"
            )));
        }
        let seats = drives.iter().map(|drive| Seat::of(host, drive));
        Ok(Seats {
            host,
            asked,
            plugin,
            plugin_stamp,
            plugin_sha256: sha256::hex(&bytes),
            seats: seats.collect::<Result<_, _>>()?,
            overstayed: None,
            killed_by: None,
            unstopped: None,
            boot,
            mark_unwritten: None,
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
        let seats = self.seats.iter().map(|seat| seat.controller.io_queues);
        match seats.min().filter(|least| *least < queues) {
            Some(least) => Err(format!(
                "the point takes {queues} I/O queues of a drive, and one grants {least}"
            )),
            None => Ok(()),
        }
    }

    pub(super) fn climbs(&self, drives: &[Drive]) -> Result<(), String> {
        let mut seats = self.seats.iter().zip(drives);
        match seats.find(|(seat, _)| depth_max(seat.entries) < 2) {
            Some((seat, drive)) => Err(format!(
                "{:?} has queues of {} entries, and a climb through SPDK takes a depth of 2 or \
                 more within three quarters of them",
                drive.path, seat.entries
            )),
            None => Ok(()),
        }
    }

    pub(super) fn limits(&self, processors: u64) -> ClimbLimits {
        let kernel = ClimbLimits::from(processors);
        self.seats.iter().fold(kernel, |limits, seat| {
            let depth = limits.depth.min(depth_max(seat.entries));
            let granted = seat.controller.io_queues;
            match doubled(granted) <= doubled(limits.queues) {
                true => ClimbLimits {
                    depth,
                    queues: limits.queues.min(granted),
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
        boot_mark::unmarked(self.host, &self.boot)?;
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
                seat.holds(drive)?;
                continue;
            }
            allowed()?;
            drive.let_go();
            seat.stands = Stands::Bound;
            let Err((answer, reason)) = seat.bind(self.asked, allowed) else {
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
        let mut stands = self.seats.iter().map(|seat| seat.stands);
        let lost = stands.any(|stands| !matches!(stands, Stands::Kernel | Stands::Bound));
        if lost || self.unproven() {
            let lost = "an earlier act left a drive on which no fio may start";
            return Err(Stop::Failed(lost.to_owned()));
        }
        let ran = self.ran(drives, fio, jobs, buffers, allowed);
        match (ran, self.unproven().then(|| self.mark())) {
            (Err(stop), Some(Err(unwritten))) => {
                let told = format!("{}; {unwritten}", String::from(stop));
                self.mark_unwritten = Some(unwritten);
                Err(Stop::Failed(told))
            }
            (ran, _) => ran,
        }
    }

    fn mark(&self) -> Result<(), String> {
        let laid = self.seats.iter();
        let laid = laid.map(|seat| boot_mark::lay(&seat.state, &self.boot));
        let failed: Vec<String> = laid.filter_map(Result::err).collect();
        match failed.is_empty() {
            true => Ok(()),
            false => Err(failed.join("; ")),
        }
    }

    fn ran(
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
            "--default-signal=INT".to_owned(),
            format!("LD_PRELOAD={}", pinned(&self.plugin)),
            fio.to_owned(),
            "--output-format=json+".to_owned(),
        ];
        arguments.extend(jobs.iter().flat_map(|job| job.arguments_on(engine)));
        let command = measure_judge::launch(ENV, &arguments)?;
        let (limit, reached) = allowed()?;
        let begun = Instant::now();
        let mut run = Started::new(command, &self.seats[0].state, "fio", LOG_ROOM_BYTES)?;
        let ended = self.watched(&mut run.child, begun + limit, reached);
        let elapsed = (self.host.clock)(begun, own_s(jobs).unwrap_or_default());
        let log = run.log();
        let line = match &log {
            Ok(log) => {
                let unproven = |line: &&str| UNSTOPPED.iter().any(|text| line.contains(text));
                log.lines().find(unproven).map(bounded)
            }
            Err(unread) => Some(unread.clone()),
        };
        if let Some(line) = line.filter(|_| !self.unproven()) {
            self.unstopped = Some(line.clone());
            let cause =
                ended.map_or_else(|cause| cause, |status| format!("fio ended with {status}"));
            let bound = format!("so its drives stay bound: {REBOOT}");
            let told = format!("{cause}; its standard error reads {line:?}, {bound}");
            return Err(Stop::Failed(told));
        }
        let status = ended?;
        if !status.success() {
            let log = joined(&log.unwrap_or_default());
            return Err(Stop::Failed(format!("fio ended with {status}: {log}")));
        }
        if stamp(&self.plugin).ok() != Some(self.plugin_stamp) {
            let changed = "--plugin changed behind its digest";
            return Err(Stop::Failed(changed.to_owned()));
        }
        let output = input::file(Path::new(&pinned(&run.out)), OUTPUT_MAX_BYTES);
        let output = output.map_err(|reason| format!("fio's output is not read: {reason}"))?;
        Ok(groups_on(engine, &output, jobs, elapsed)?)
    }

    fn unproven(&self) -> bool {
        self.overstayed.is_some() || self.killed_by.is_some() || self.unstopped.is_some()
    }

    fn killed(&mut self, status: ExitStatus) -> Option<String> {
        self.killed_by = self.killed_by.or(status.signal());
        status
            .signal()
            .map(|_| format!("fio ended with {status}, so its drives stay bound: {REBOOT}"))
    }

    pub(super) fn watched(
        &mut self,
        fio: &mut Child,
        cutoff: Instant,
        reached: String,
    ) -> Result<ExitStatus, String> {
        let grace = self.asked.grace;
        let limit = cutoff.saturating_duration_since(Instant::now());
        let ended = exited_within(fio, limit, Some(self.interrupt));
        let signal = self.interrupt.recorded();
        let cut = signal.is_some() || Instant::now() >= cutoff;
        let cause = signal.map_or(reached, |signal| format!("signal {signal} arrived"));
        let cause = match ended {
            Ok(Some(status)) if cut && status.success() => {
                return Err(format!("{cause} by the time that fio's end was read"));
            }
            Ok(Some(status)) => return self.killed(status).map_or(Ok(status), Err),
            Ok(None) => match interrupted(fio).and_then(|()| exited_within(fio, grace, None)) {
                Ok(Some(status)) => {
                    let killed = self.killed(status);
                    let ended = killed.unwrap_or_else(|| "SIGINT ended fio".to_owned());
                    return Err(format!("{cause}, and {ended}"));
                }
                Ok(None) => format!("{cause}, and SIGINT did not end fio in {grace:?}"),
                Err(error) => format!("{cause}, and fio's end is not known: {error}"),
            },
            Err(error) => format!("fio's exit is not read: {error}"),
        };
        let id = fio.id();
        self.overstayed = Some(id);
        Err(format!(
            "{cause}; fio may run as process {id} on its bound drives: {REBOOT}"
        ))
    }

    pub(super) fn release(&mut self, drives: &mut [Drive]) -> Result<(), String> {
        if self.unproven() {
            return Ok(());
        }
        let mut left = Vec::new();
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
            let cutoff = Instant::now() + self.asked.grace;
            let back = until(cutoff, &|| false, || {
                match drive.retake(self.host, &seat.controller, cutoff) {
                    Ok(()) => Ok(Some(true)),
                    Err(Away::Absent(reason)) => {
                        absent = reason;
                        Ok(None)
                    }
                    Err(Away::Changed(reason)) => {
                        absent = reason;
                        Ok(Some(false))
                    }
                }
            });
            let (serial, state) = (&drive.facts.serial, &seat.state);
            seat.stands = match (back, seat.recorded()) {
                (Ok(Some(true)), _) => Stands::Kernel,
                (_, Ok(false)) => {
                    left.push(format!(
                        "no bind of the drive of serial {serial:?} is on record, and the command \
                         cannot hold it again: {absent}"
                    ));
                    Stands::Unheld
                }
                _ => {
                    left.push(format!(
                        "{state:?} may hold a bind of the drive of serial {serial:?}, and the \
                         command cannot hold it again: {absent}"
                    ));
                    Stands::Unreleased
                }
            };
        }
        match left.is_empty() {
            true => Ok(()),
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
             \"fio_killed_by\": {}, \"fio_unstopped\": {}, \"mark_unwritten\": {}}}",
            quoted(&self.asked.kind),
            quoted(&self.plugin_sha256),
            stated(self.overstayed),
            stated(self.killed_by),
            stated(self.unstopped.as_deref().map(quoted)),
            stated(self.mark_unwritten.as_deref().map(quoted))
        )
    }
}
