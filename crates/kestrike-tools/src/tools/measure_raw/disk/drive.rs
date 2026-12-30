//! `Drive` is a whole block device whose serial the caller named. From `marked` or `retake` to
//! `let_go` the command holds the device open with `O_EXCL` and holds its `flock`.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::ErrorKind::{NotADirectory, NotFound};
use std::io::{self, Read};
use std::mem::MaybeUninit;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use super::super::bounded::until;
use super::super::state::pinned;
use super::asked::SIZE_LEAST;
use super::settle::{Limits, OVERWRITE_S};
use crate::hardware_host::{self, Clocks, System};
use crate::measure::input;
use crate::process::INTERRUPT;
use crate::tools::measure_judge::{self, DeviceHold};

const TEXT_MAX_BYTES: u64 = 1 << 16;
const LOCKED_WITHIN: Duration = Duration::from_secs(60);

/// `root` is the parent of `sys` and `proc`. `moved` counts 512-byte sectors read and written by the
/// command's reaped children.
/// `file_size` returns the process's soft file-size limit in bytes, or `u64::MAX` for an unlimited
/// limit.
pub(super) struct Host {
    pub(super) root: PathBuf,
    pub(super) number: fn(&Path) -> Result<u64, String>,
    pub(super) hold: fn(&Path) -> Result<(DeviceHold, u64), String>,
    pub(super) moved: fn(&Path) -> io::Result<[u64; 2]>,
    pub(super) files: fn(&Path) -> io::Result<u64>,
    pub(super) program: fn(&Path) -> Result<(), String>,
    pub(super) read: fn(&Path, u64) -> Result<Vec<u8>, String>,
    pub(super) overwrites: Limits,
    pub(super) clock: fn(Instant, Duration) -> Duration,
    pub(super) now_us: fn() -> Result<u64, String>,
    pub(super) pause: fn(Duration),
    pub(super) file_size: fn() -> io::Result<u64>,
    pub(super) manifest_owner: u32,
}

pub(super) fn now_us() -> Result<u64, String> {
    let now = System.monotonic_ns();
    let now = now.map_err(|error| format!("the monotonic clock is not read: {error}"))?;
    Ok(now / 1_000)
}

impl Host {
    pub(super) fn own() -> Host {
        Host {
            root: PathBuf::from("/"),
            number: block_device,
            hold: measure_judge::admitted,
            moved: |_| reaped_sectors(),
            files: |_| soft_limit(libc::RLIMIT_NOFILE),
            program: elf,
            read: input::file,
            overwrites: Limits {
                runs_least: (1_800 / OVERWRITE_S) as usize,
                most: Duration::from_secs(5_400),
            },
            clock: |begun, _| begun.elapsed(),
            now_us,
            pause: std::thread::sleep,
            file_size: || soft_limit(libc::RLIMIT_FSIZE),
            manifest_owner: 0,
        }
    }

    pub(super) fn line(&self, name: &str) -> Result<String, String> {
        line(&self.root.join(name))
    }

    pub(super) fn boot(&self) -> Result<String, String> {
        let boot = hardware_host::boot_id(&self.root.join("proc/sys/kernel/random/boot_id"));
        let boot = boot.as_ref().and_then(|boot| boot.to_str());
        boot.map(str::to_owned)
            .ok_or_else(|| "the kernel's boot_id does not read".to_owned())
    }
}

/// The C libraries give a resource's number unlike types.
#[cfg(target_env = "gnu")]
type Resource = libc::__rlimit_resource_t;
#[cfg(not(target_env = "gnu"))]
type Resource = libc::c_int;

fn soft_limit(resource: Resource) -> io::Result<u64> {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes one `rlimit` through the pointer, which refers to a live local.
    match unsafe { libc::getrlimit(resource, &mut limit) } {
        0 => Ok(limit.rlim_cur),
        _ => Err(io::Error::last_os_error()),
    }
}

fn line(path: &Path) -> Result<String, String> {
    attribute(path, str::trim_end)
}

fn field(path: &Path) -> Result<String, String> {
    attribute(path, unpadded)
}

fn unpadded(text: &str) -> &str {
    text.strip_suffix('\n')
        .unwrap_or(text)
        .trim_end_matches(' ')
}

fn attribute(path: &Path, shown: fn(&str) -> &str) -> Result<String, String> {
    let mut text = String::new();
    File::open(path)
        .and_then(|file| file.take(TEXT_MAX_BYTES).read_to_string(&mut text))
        .map_err(|error| format!("{path:?} does not read: {error}"))?;
    match shown(&text) {
        "" => Err(format!("{path:?} states nothing")),
        _ if text.len() as u64 == TEXT_MAX_BYTES => Err(format!("{path:?} states too much")),
        stated => Ok(stated.to_owned()),
    }
}

pub(super) fn elf(program: &Path) -> Result<(), String> {
    measure_judge::kernel_form(program)?;
    let mut magic = [0; 4];
    let read = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(program)
        .and_then(|mut file| match file.metadata()?.is_file() {
            true => file.read_exact(&mut magic),
            false => Err(io::Error::other("is no regular file")),
        });
    match read {
        Ok(()) if magic == *b"\x7fELF" => Ok(()),
        Ok(()) => Err(format!(
            "--fio {program:?} is no program of its own but a script"
        )),
        Err(error) => Err(format!("--fio {program:?}: {error}")),
    }
}

/// udev reads a drive again when a writer closes it, unless another process holds the drive's
/// `flock`. `locked` waits up to `LOCKED_WITHIN` for a lock that udev holds during such a read.
fn locked(path: &str, file: &File, (end, bound): (Instant, &str)) -> Result<(), String> {
    let cutoff = end.min(Instant::now() + LOCKED_WITHIN);
    let taken = until(cutoff, &|| INTERRUPT.recorded().is_some(), || {
        match file.try_lock() {
            Ok(()) => Ok(Some(())),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error),
        }
    });
    let ended = || match INTERRUPT.recorded() {
        Some(signal) => format!("signal {signal} arrived"),
        None if cutoff == end => bound.to_owned(),
        None => format!("{} s passed", LOCKED_WITHIN.as_secs()),
    };
    match taken.map_err(|error| format!("{path:?} takes no lock: {error}"))? {
        Some(()) => Ok(()),
        None => Err(format!(
            "{path:?} stays locked by another program: {}",
            ended()
        )),
    }
}

/// `inherited` clears close-on-exec on `pin` and returns the name of `pin` under `/proc/self/fd`.
/// A child that inherits `pin` at the same descriptor number reaches the file of `pin` by that name
/// across `exec` while that descriptor stays open in the process that resolves the name.
pub(super) fn inherited(pin: &File) -> io::Result<PathBuf> {
    let number = pin.as_raw_fd();
    kept(number).map(|()| Path::new("/proc/self/fd").join(number.to_string()))
}

pub(super) fn kept(number: RawFd) -> io::Result<()> {
    // SAFETY: `fcntl` with `F_SETFD` takes a descriptor and a word of flags and reads no memory of
    // the caller.
    match unsafe { libc::fcntl(number, libc::F_SETFD, 0) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

pub(super) fn descriptors(
    path: &str,
    (pin, lock): (&File, &File),
    named: fn(&Path) -> io::Result<fs::Metadata>,
) -> Result<Vec<RawFd>, String> {
    let unread = |error: io::Error| format!("{path:?}: its descriptors do not read: {error}");
    let own = pin.metadata().map_err(unread)?;
    let known = [pin.as_raw_fd(), lock.as_raw_fd()];
    let (mut claim, mut count) = (None, known.len() as u64);
    for entry in fs::read_dir("/proc/self/fd").map_err(unread)? {
        let entry = entry.map_err(unread)?;
        let name = entry.file_name();
        let number = name.to_str().and_then(|name| name.parse::<RawFd>().ok());
        let Some(number) = number.filter(|number| !known.contains(number)) else {
            continue;
        };
        match named(&entry.path()) {
            Ok(named) if (named.dev(), named.ino()) == (own.dev(), own.ino()) => {
                (claim, count) = (Some(number), count + 1);
            }
            Ok(_) => {}
            Err(error) if error.kind() == NotFound => {}
            Err(error) => return Err(unread(error)),
        }
    }
    match claim.filter(|_| count == Drive::HELD) {
        Some(claim) => Ok(vec![known[0], known[1], claim]),
        None => Err(format!(
            "{path:?}: {count} descriptors of the command name the drive, and it holds {}",
            Drive::HELD
        )),
    }
}

fn numbered(name: &OsStr, ahead: &str) -> Option<u32> {
    let text = name.to_str()?.strip_prefix(ahead)?;
    let number: u32 = text.parse().ok()?;
    (number.to_string() == text).then_some(number)
}

fn block_device(place: &Path) -> Result<u64, String> {
    let status = fs::metadata(place).map_err(|error| format!("does not read: {error}"))?;
    match status.file_type().is_block_device() {
        true => Ok(status.rdev()),
        false => Err("is no block device".to_owned()),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Facts {
    node: PathBuf,
    pub(super) serial: String,
    pub(super) nsid: u64,
    pub(super) write_cache: String,
    pub(super) queue_entries: u64,
    pub(super) command_bytes: u64,
    discard_max_bytes: u64,
}

fn entries(
    directory: &Path,
    counts: &dyn Fn(&Path) -> Result<bool, String>,
) -> Result<usize, String> {
    let unread = |error: io::Error| format!("{directory:?} does not read: {error}");
    let mut count = 0;
    for entry in fs::read_dir(directory).map_err(unread)? {
        count += usize::from(counts(&entry.map_err(unread)?.path())?);
    }
    Ok(count)
}

impl Facts {
    fn of(host: &Host, path: &str, place: &Path) -> Result<Facts, String> {
        let number = (host.number)(place).map_err(|why| format!("{path:?} {why}"))?;
        let (major, minor) = (libc::major(number), libc::minor(number));
        let node = host.root.join(format!("sys/dev/block/{major}:{minor}"));
        match node.join("partition").try_exists() {
            Ok(false) => {}
            Ok(true) => return Err(format!("{path:?} is a partition, and a drive is whole")),
            Err(error) => return Err(format!("{node:?} does not read: {error}")),
        }
        let stated = |name: &str| line(&node.join(name)).map_err(|why| format!("{path:?}: {why}"));
        let counted = |name: &str| {
            let text = stated(name)?;
            let read = text.parse::<u64>();
            read.map_err(|_| format!("{path:?}: its {name} reads {text:?}, which is no count"))
        };
        let serial =
            field(&node.join("device/serial")).map_err(|why| format!("{path:?}: {why}"))?;
        let (all, own) = (host.root.join("sys/class/nvme"), node.join("device"));
        let controllers = entries(&all, &|entry| {
            let stated = entry.join("serial");
            let read = fs::read_to_string(&stated);
            let read = read.map_err(|error| format!("{stated:?} does not read: {error}"))?;
            Ok(unpadded(&read) == serial)
        })?;
        let namespaces = entries(&own, &|entry| {
            let nsid = entry.join("nsid");
            match nsid.metadata() {
                Ok(_) => Ok(true),
                Err(error) if matches!(error.kind(), NotFound | NotADirectory) => Ok(false),
                Err(error) => Err(format!("{nsid:?} does not read: {error}")),
            }
        })?;
        if (controllers, namespaces) != (1, 1) {
            return Err(format!(
                "{path:?}: {controllers} NVMe controllers report the serial {serial:?} and this one \
                 holds {namespaces} namespaces, so the serial names no one drive"
            ));
        }
        for (name, held) in [("queue/iostats", 1), ("ro", 0)] {
            let stated = counted(name)?;
            if stated != held {
                return Err(format!(
                    "{path:?}: its {name} reads {stated} and not {held}"
                ));
            }
        }
        let block = counted("queue/logical_block_size")?;
        if block > SIZE_LEAST {
            return Err(format!(
                "{path:?} takes blocks of {block} bytes, above the least request of {SIZE_LEAST}"
            ));
        }
        let zoned = stated("queue/zoned")?;
        if zoned != "none" {
            return Err(format!(
                "{path:?}: its queue/zoned reads {zoned:?} and not \"none\""
            ));
        }
        Ok(Facts {
            serial,
            nsid: counted("nsid")?,
            write_cache: stated("queue/write_cache")?,
            queue_entries: counted("device/sqsize")?.saturating_add(1),
            command_bytes: counted("queue/max_sectors_kb")?.saturating_mul(1_024),
            discard_max_bytes: counted("queue/discard_max_bytes")?,
            node,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Counts {
    pub(super) read: u64,
    pub(super) written: u64,
    pub(super) trimmed: u64,
    pub(super) flushes: u64,
}

pub(super) struct Drive {
    pub(super) path: String,
    pub(super) facts: Facts,
    pub(super) bytes: u64,
    hold: Option<Hold>,
}

struct Hold {
    device: DeviceHold,
    _lock: File,
    _pin: File,
    name: String,
    numbers: Vec<RawFd>,
}

/// The kernel's `queue_count` counts one admin queue plus `io_queues` I/O queues.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Controller {
    pub(super) model: String,
    pub(super) address: String,
    pub(super) io_queues: u64,
}

/// Why `retake` holds no drive: a later look can find one that is `Absent`, and none that is `Changed`.
#[derive(Debug)]
pub(super) enum Away {
    Absent(String),
    Changed(String),
}

impl From<String> for Away {
    fn from(reason: String) -> Away {
        Away::Absent(reason)
    }
}

impl Drive {
    /// `HELD` counts the descriptors of one drive that a child prepared by `handed` inherits: the
    /// pin, the `O_EXCL` claim and the `flock`.
    pub(super) const HELD: u64 = 3;

    /// The child that `command` starts clears close-on-exec on the descriptors of `drives` between
    /// `fork` and `exec` and inherits their `O_EXCL` claims and `flock`s.
    pub(super) fn handed(drives: &[Drive], command: &mut Command) {
        let holds = drives.iter().filter_map(|drive| drive.hold.as_ref());
        let held: Vec<RawFd> = holds.flat_map(|hold| hold.numbers.clone()).collect();
        // SAFETY: the closure calls `fcntl`, which is async-signal-safe, and allocates no memory.
        unsafe { command.pre_exec(move || held.iter().try_for_each(|number| kept(*number))) };
    }

    pub(super) fn marked(
        host: &Host,
        path: &str,
        serial: &str,
        end: (Instant, &str),
    ) -> Result<Drive, String> {
        let unopened = |error: io::Error| format!("{path:?} does not open: {error}");
        let pin = fs::canonicalize(path).and_then(|place| pinned(&place));
        let pin = pin.map_err(unopened)?;
        let name = Path::new("/proc/self/fd").join(pin.as_raw_fd().to_string());
        let facts = Facts::of(host, path, &name)?;
        if facts.serial != serial {
            return Err(format!(
                "{path:?} is the drive of serial {:?}, and --drive names {serial:?}",
                facts.serial
            ));
        }
        let held = (host.hold)(&name);
        let (hold, bytes) = held.map_err(|why| format!("{path:?}: {why}"))?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(&name)
            .map_err(unopened)?;
        locked(path, &file, end)?;
        let numbers = descriptors(path, (&pin, &file), |name| fs::metadata(name))?;
        let drive = Drive {
            path: path.to_owned(),
            facts,
            bytes,
            hold: Some(Hold {
                device: hold,
                _lock: file,
                _pin: pin,
                name: name.display().to_string(),
                numbers,
            }),
        };
        drive.unchanged(host).map(|()| drive)
    }

    fn hold(&self) -> Result<&Hold, String> {
        let let_go = || format!("the command let go of {:?}", self.path);
        self.hold.as_ref().ok_or_else(let_go)
    }

    pub(super) fn held(&self) -> bool {
        self.hold.is_some()
    }

    pub(super) fn word(&self) -> Result<&str, String> {
        Ok(&self.hold()?.name)
    }

    pub(super) fn controller(&self) -> Result<Controller, String> {
        let stated = |name: &str| line(&self.facts.node.join("device").join(name));
        let (address, count) = (stated("address")?, stated("queue_count")?);
        let digits = |c: char| c.is_ascii_hexdigit() || matches!(c, ':' | '.');
        if !address.chars().all(digits) {
            return Err(format!("{:?} is at {address:?}, no PCI address", self.path));
        }
        let io_queues = count.parse::<u64>().ok().and_then(|all| all.checked_sub(1));
        Ok(Controller {
            model: field(&self.facts.node.join("device/model"))?,
            address,
            io_queues: io_queues
                .filter(|count| *count > 0)
                .ok_or_else(|| format!("{:?}: its queue_count reads {count:?}", self.path))?,
        })
    }

    pub(super) fn let_go(&mut self) {
        self.hold = None;
    }

    /// `retake` can reacquire the same drive after its block-device name changes by matching its
    /// serial, namespace ID, and PCI address.
    pub(super) fn retake(
        &mut self,
        host: &Host,
        first: &Controller,
        cutoff: Instant,
    ) -> Result<(), Away> {
        let address = &first.address;
        let blocks = host.root.join("sys/block");
        let unread = |error: io::Error| format!("{blocks:?} does not read: {error}");
        for entry in fs::read_dir(&blocks).map_err(unread)? {
            let entry = entry.map_err(unread)?;
            let states =
                |name: &str, own: &str| line(&entry.path().join(name)).map(|stated| stated == own);
            if !states("device/address", address).unwrap_or(false)
                || field(&entry.path().join("device/serial"))? != self.facts.serial
                || !states("nsid", &self.facts.nsid.to_string())?
            {
                continue;
            }
            let path = host.root.join("dev").join(entry.file_name());
            let path = path.to_str().ok_or(format!("{path:?} is not UTF-8"))?;
            let end = (cutoff, "the wait for its return is over");
            let now = Drive::marked(host, path, &self.facts.serial, end)?;
            let then = Facts {
                node: now.facts.node.clone(),
                ..self.facts.clone()
            };
            if now.facts != then || now.bytes != self.bytes {
                return Err(Away::Changed(format!(
                    "{path:?} came back changed: {then:?} of {} bytes then, {:?} of {} now",
                    self.bytes, now.facts, now.bytes
                )));
            }
            let controller = now.controller()?;
            let at = &controller.address;
            if at != address {
                return Err(format!("{path:?} came back at {at} and not at {address}").into());
            }
            if controller.io_queues != first.io_queues {
                return Err(Away::Changed(format!(
                    "{path:?} came back changed: {} I/O queues then, {} now",
                    first.io_queues, controller.io_queues
                )));
            }
            *self = now;
            return Ok(());
        }
        Err(Away::Absent(format!(
            "no block device of serial {:?} stands at {address}",
            self.facts.serial
        )))
    }

    pub(super) fn queues(&self, cpus: &[u32]) -> Result<Vec<u64>, String> {
        let unread = |error: io::Error| format!("{:?}: its queues do not read: {error}", self.path);
        let mut serves = HashMap::new();
        for entry in fs::read_dir(self.facts.node.join("mq")).map_err(unread)? {
            let entry = entry.map_err(unread)?;
            let Some(queue) = numbered(&entry.file_name(), "").map(u64::from) else {
                return Err(format!("{:?} is no queue", entry.path()));
            };
            for served in fs::read_dir(entry.path()).map_err(unread)? {
                let served = numbered(&served.map_err(unread)?.file_name(), "cpu");
                let Some(cpu) = served.filter(|cpu| cpus.contains(cpu)) else {
                    continue;
                };
                if let Some(other) = serves.insert(cpu, queue) {
                    return Err(format!(
                        "{:?} gives processor {cpu} its queues {} and {}, and the record names one",
                        self.path,
                        queue.min(other),
                        queue.max(other)
                    ));
                }
            }
        }
        let queue = |cpu: &u32| serves.get(cpu).copied();
        let queues = cpus.iter().map(queue).collect::<Option<_>>();
        queues.ok_or_else(|| format!("{:?} has no queue for one of {cpus:?}", self.path))
    }

    pub(super) fn discards(&self) -> bool {
        self.facts.discard_max_bytes > 0
    }

    pub(super) fn unchanged(&self, host: &Host) -> Result<(), String> {
        let texts = ["at the hold", "at this read"];
        let hold = self.hold()?;
        let bytes = hold.device.read_again("behind the command's hold", texts)?;
        for name in [&self.path, &hold.name] {
            let now = Facts::of(host, &self.path, Path::new(name))?;
            if (&now, bytes) != (&self.facts, self.bytes) {
                return Err(format!(
                    "{:?} is not as it was at the hold: {:?} of {} bytes then, {now:?} of {bytes} now",
                    self.path, self.facts, self.bytes
                ));
            }
        }
        Ok(())
    }

    pub(super) fn counts(&self) -> Result<Counts, String> {
        let read = |name: &str, places: &[usize]| {
            let text = line(&self.facts.node.join(name))?;
            let fields = text.split_ascii_whitespace().map(str::parse::<u64>);
            let fields = fields.collect::<Result<Vec<_>, _>>().unwrap_or_default();
            let read = places.iter().map(|at| fields.get(*at).copied());
            let read = read.collect::<Option<Vec<u64>>>();
            read.ok_or_else(|| format!("{:?}: its {name} reads {text:?}", self.path))
        };
        let flying = read("inflight", &[0, 1])?;
        let stat = read("stat", &[8, 2, 6, 13, 15])?;
        match flying[0].saturating_add(flying[1]).max(stat[0]) {
            0 => Ok(Counts {
                read: stat[1],
                written: stat[2],
                trimmed: stat[3],
                flushes: stat[4],
            }),
            flight => Err(format!(
                "another program has {flight} requests in flight on {:?}",
                self.path
            )),
        }
    }
}

/// `reaped_sectors` returns the 512-byte sectors that the process's reaped children read from and
/// wrote to block devices, summed over all devices.
fn reaped_sectors() -> io::Result<[u64; 2]> {
    let mut usage = MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: `usage` is writable storage for one `rusage` that outlives the call.
    if unsafe { libc::getrusage(libc::RUSAGE_CHILDREN, usage.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `getrusage` returned 0, so it filled `usage`.
    let usage = unsafe { usage.assume_init() };
    let sectors = |count: libc::c_long| {
        u64::try_from(count).map_err(|_| io::Error::other("the children's count of blocks is none"))
    };
    Ok([sectors(usage.ru_inblock)?, sectors(usage.ru_oublock)?])
}
