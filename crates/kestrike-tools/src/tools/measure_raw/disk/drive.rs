//! `Drive` is a whole block device whose serial the caller named. While a `Drive` lives, the command
//! holds the device open with `O_EXCL` and holds its `flock`.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::ErrorKind::{NotADirectory, NotFound};
use std::io::{self, Read};
use std::mem::MaybeUninit;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::super::bounded::until;
use super::super::state::pinned;
use super::asked::SIZE_LEAST;
use super::settle::{Limits, OVERWRITE_S};
use crate::measure::input;
use crate::process::INTERRUPT;
use crate::tools::measure_judge::{self, DeviceHold};

const TEXT_MAX_BYTES: u64 = 1 << 16;
const LOCKED_WITHIN: Duration = Duration::from_secs(60);

/// `root` is the parent of `sys` and `proc`. `moved` counts 512-byte sectors read and written by the
/// command's reaped children.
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
}

impl Host {
    pub(super) fn own() -> Host {
        Host {
            root: PathBuf::from("/"),
            number: block_device,
            hold: measure_judge::admitted,
            moved: |_| reaped_sectors(),
            files: |_| open_files(),
            program: elf,
            read: input::file,
            overwrites: Limits {
                runs_least: (1_800 / OVERWRITE_S) as usize,
                most: Duration::from_secs(5_400),
            },
            clock: |begun, _| begun.elapsed(),
        }
    }

    pub(super) fn line(&self, name: &str) -> Result<String, String> {
        line(&self.root.join(name))
    }
}

fn line(path: &Path) -> Result<String, String> {
    let mut text = String::new();
    File::open(path)
        .and_then(|file| file.take(TEXT_MAX_BYTES).read_to_string(&mut text))
        .map_err(|error| format!("{path:?} does not read: {error}"))?;
    match text.trim() {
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
fn locked(path: &str, file: &File, end: Instant) -> Result<(), String> {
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
        None if cutoff == end => "the command's limit".to_owned(),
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

fn kept(number: RawFd) -> io::Result<()> {
    // SAFETY: `fcntl` with `F_SETFD` takes a descriptor and a word of flags and reads no memory of
    // the caller.
    match unsafe { libc::fcntl(number, libc::F_SETFD, 0) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// `handed_on` clears close-on-exec on each descriptor of the process that names the file of
/// `pin`: the pin, the `O_EXCL` claim and the `flock`. A child inherits the claim and the `flock`
/// across `exec`.
fn handed_on(pin: &File) -> io::Result<()> {
    let own = pin.metadata()?;
    for entry in fs::read_dir("/proc/self/fd")? {
        let entry = entry?;
        let number = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse().ok());
        let held = fs::metadata(entry.path()).ok();
        let held = held.filter(|held| (held.dev(), held.ino()) == (own.dev(), own.ino()));
        if let (Some(number), Some(_)) = (number, held) {
            kept(number)?;
        }
    }
    Ok(())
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
        let serial = stated("device/serial")?;
        let (all, own) = (host.root.join("sys/class/nvme"), node.join("device"));
        let controllers = entries(&all, &|entry| {
            let stated = entry.join("serial");
            let read = fs::read_to_string(&stated);
            let read = read.map_err(|error| format!("{stated:?} does not read: {error}"))?;
            Ok(read.trim() == serial)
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
    pinned: String,
    hold: DeviceHold,
    _locked: File,
    _pin: File,
}

impl Drive {
    /// A child of the command inherits `HELD` descriptors of each drive: the pin, the `O_EXCL`
    /// claim and the `flock`.
    pub(super) const HELD: u64 = 3;

    pub(super) fn marked(
        host: &Host,
        path: &str,
        serial: &str,
        end: Instant,
    ) -> Result<Drive, String> {
        let unopened = |error: io::Error| format!("{path:?} does not open: {error}");
        let pin = fs::canonicalize(path).and_then(|place| pinned(&place));
        let pin = pin.map_err(unopened)?;
        let name = inherited(&pin).map_err(unopened)?;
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
        handed_on(&pin).map_err(unopened)?;
        let drive = Drive {
            path: path.to_owned(),
            facts,
            bytes,
            pinned: name.display().to_string(),
            hold,
            _locked: file,
            _pin: pin,
        };
        drive.unchanged(host).map(|()| drive)
    }

    pub(super) fn word(&self) -> &str {
        &self.pinned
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
        let bytes = self.hold.read_again("behind the command's hold", texts)?;
        for name in [&self.path, &self.pinned] {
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

fn open_files() -> io::Result<u64> {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes one `rlimit` through the pointer, which names `limit`.
    match unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut limit) } {
        0 => Ok(limit.rlim_cur),
        _ => Err(io::Error::last_os_error()),
    }
}
