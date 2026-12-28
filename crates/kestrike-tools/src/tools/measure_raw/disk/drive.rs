//! `Drive` is a whole block device whose serial the caller named. From `marked` or `retake` to
//! `let_go` the command holds the device open with `O_EXCL` and holds its `flock`.

use std::collections::HashMap;
use std::fs::{self, File, TryLockError};
use std::io::{self, Read};
use std::mem::MaybeUninit;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::super::bounded::until;
use super::asked::processors;
use crate::measure::fio;
use crate::tools::measure_judge::{self, DeviceHold};

const TEXT_MAX_BYTES: u64 = 1 << 16;
const LOCKED_WITHIN: Duration = Duration::from_secs(10);

/// `root` is the parent of `sys` and `proc`. `moved` counts 512-byte sectors read and written by the
/// command's reaped children.
pub(super) struct Host {
    pub(super) root: PathBuf,
    pub(super) number: fn(&Path) -> Result<u64, String>,
    pub(super) hold: fn(&Path) -> Result<(DeviceHold, u64), String>,
    pub(super) moved: fn(&Path) -> io::Result<u64>,
    pub(super) overwrites: (Duration, Duration),
}

impl Host {
    pub(super) fn own() -> Host {
        Host {
            root: PathBuf::from("/"),
            number: block_device,
            hold: measure_judge::admitted,
            moved: |_| reaped_sectors(),
            overwrites: (Duration::from_secs(1_800), Duration::from_secs(5_400)),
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
        stated => Ok(stated.to_owned()),
    }
}

/// udev reads a drive again when a writer closes it, unless another process holds the drive's
/// `flock`. `locked` waits up to `LOCKED_WITHIN` for a lock that udev holds during such a read.
fn locked(path: &str) -> Result<File, String> {
    let named = |error: io::Error| format!("{path:?} takes no lock: {error}");
    let file = File::open(path).map_err(named)?;
    let taken = until(Instant::now() + LOCKED_WITHIN, &|| false, || {
        match file.try_lock() {
            Ok(()) => Ok(Some(())),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error),
        }
    });
    match taken.map_err(named)? {
        Some(()) => Ok(file),
        None => Err(format!("{path:?} stays locked by another program")),
    }
}

fn block_device(path: &Path) -> Result<u64, String> {
    let status = fs::metadata(path).map_err(|error| format!("{path:?}: {error}"))?;
    match status.file_type().is_block_device() {
        true => Ok(status.rdev()),
        false => Err(format!("{path:?} is no block device")),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Facts {
    node: PathBuf,
    pub(super) serial: String,
    pub(super) nsid: u64,
    pub(super) write_cache: String,
    pub(super) queue_entries: u64,
    discard_max_bytes: u64,
}

impl Facts {
    fn of(host: &Host, path: &Path) -> Result<Facts, String> {
        let number = (host.number)(path)?;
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
        match counted("queue/iostats")? {
            1 => {}
            other => {
                return Err(format!(
                    "{path:?}: its queue/iostats reads {other} and not 1"
                ));
            }
        }
        Ok(Facts {
            serial: stated("device/serial")?,
            nsid: counted("nsid")?,
            write_cache: stated("queue/write_cache")?,
            queue_entries: counted("device/sqsize")?.saturating_add(1),
            discard_max_bytes: counted("queue/discard_max_bytes")?,
            node,
        })
    }
}

pub(super) struct Drive {
    pub(super) path: String,
    pub(super) word: String,
    pub(super) facts: Facts,
    pub(super) bytes: u64,
    hold: Option<(DeviceHold, File)>,
}

/// The kernel's `queue_count` counts one admin queue plus `io_queues` I/O queues.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Controller {
    pub(super) model: String,
    pub(super) address: String,
    pub(super) io_queues: u64,
}

impl Drive {
    pub(super) fn marked(host: &Host, path: &str, serial: &str) -> Result<Drive, String> {
        let word = fio::device_word(path)
            .ok_or_else(|| format!("{path:?} gives fio no word that names one device"))?;
        let facts = Facts::of(host, Path::new(path))?;
        if facts.serial != serial {
            return Err(format!(
                "{path:?} is the drive of serial {:?}, and --drive names {serial:?}",
                facts.serial
            ));
        }
        let (hold, bytes) = (host.hold)(Path::new(path))?;
        let drive = Drive {
            path: path.to_owned(),
            word,
            facts,
            bytes,
            hold: Some((hold, locked(path)?)),
        };
        drive.unchanged(host).map(|()| drive)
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
            model: stated("model")?,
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
    pub(super) fn retake(&mut self, host: &Host, address: &str) -> Result<(), String> {
        let blocks = host.root.join("sys/block");
        let unread = |error: io::Error| format!("{blocks:?} does not read: {error}");
        for entry in fs::read_dir(&blocks).map_err(unread)? {
            let entry = entry.map_err(unread)?;
            let states = |name: &str, own: &str| {
                line(&entry.path().join(name)).is_ok_and(|stated| stated == own)
            };
            let own = states("device/serial", &self.facts.serial)
                && states("device/address", address)
                && states("nsid", &self.facts.nsid.to_string());
            if !own {
                continue;
            }
            let path = host.root.join("dev").join(entry.file_name());
            let path = path.to_str().ok_or(format!("{path:?} is not UTF-8"))?;
            let now = Drive::marked(host, path, &self.facts.serial)?;
            let then = Facts {
                node: now.facts.node.clone(),
                ..self.facts.clone()
            };
            if now.facts != then || now.bytes != self.bytes {
                return Err(format!(
                    "{path:?} came back changed: {then:?} of {} bytes then, {:?} of {} now",
                    self.bytes, now.facts, now.bytes
                ));
            }
            *self = now;
            return Ok(());
        }
        Err(format!(
            "no block device of serial {:?} stands at {address}",
            self.facts.serial
        ))
    }

    pub(super) fn queues(&self, cpus: &[u32]) -> Result<Vec<u64>, String> {
        let unread = |error: io::Error| format!("{:?}: its queues do not read: {error}", self.path);
        let mut serves = HashMap::new();
        for entry in fs::read_dir(self.facts.node.join("mq")).map_err(unread)? {
            let entry = entry.map_err(unread)?;
            let queue = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse().ok());
            let served = processors(&line(&entry.path().join("cpu_list"))?.replace(' ', ""));
            let (Some(queue), Some(served)) = (queue, served) else {
                return Err(format!("{:?} is no queue with processors", entry.path()));
            };
            serves.extend(served.into_iter().map(|cpu| (cpu, queue)));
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
        let let_go = || format!("the command let go of {:?}", self.path);
        let (hold, _) = self.hold.as_ref().ok_or_else(let_go)?;
        hold.read_again("behind the command's hold", texts)?;
        let now = Facts::of(host, Path::new(&self.path))?;
        match now == self.facts {
            true => Ok(()),
            false => Err(format!(
                "{:?} is another drive than the one held: {:?} then, {now:?} now",
                self.path, self.facts
            )),
        }
    }

    pub(super) fn sectors(&self) -> Result<[u64; 2], String> {
        let text = line(&self.facts.node.join("stat"))?;
        let fields = text.split_ascii_whitespace().map(str::parse::<u64>);
        let fields: Vec<u64> = fields.collect::<Result<_, _>>().unwrap_or_default();
        match [2, 6, 13].map(|at: usize| fields.get(at)) {
            [Some(read), Some(written), Some(trimmed)] => {
                Ok([read.wrapping_add(*written), *trimmed])
            }
            _ => Err(format!("{:?}: its I/O counters read {text:?}", self.path)),
        }
    }
}

/// `reaped_sectors` returns the 512-byte sectors that the process's reaped children read from and
/// wrote to block devices, summed over all devices.
fn reaped_sectors() -> io::Result<u64> {
    let mut usage = MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: `usage` is writable storage for one `rusage` that outlives the call.
    if unsafe { libc::getrusage(libc::RUSAGE_CHILDREN, usage.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `getrusage` returned 0, so it filled `usage`.
    let usage = unsafe { usage.assume_init() };
    let moved = usage.ru_inblock.checked_add(usage.ru_oublock);
    let moved = moved.and_then(|sectors| u64::try_from(sectors).ok());
    moved.ok_or_else(|| io::Error::other("the children's count of blocks is no count"))
}
