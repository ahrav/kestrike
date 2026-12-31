//! `inspect_writer` produces the [`WriterRecord`] of one running clock daemon for `kestrike-inspect clock-writer`.
//!
//! `inspect_writer` reads `maps`, `fdinfo`, `fd`, `stat`, `status` and `exe` through one process directory descriptor, binding those reads to the original process across PID reuse. A record requires a shared writable mapping of the segment and an exclusive `flock` on a process descriptor whose device and inode match the mapping.
//!
//! The kernel lists an open file's locks in its descriptor's `fdinfo`, ahead of the text its file type adds. `inspect_writer` accepts a lock line from a descriptor whose `fd` entry names the mapped segment's device and inode.
//!
//! `inspect_writer` opens the segment's path with `O_NOFOLLOW`, so the open fails on a symbolic link there. It waits up to [`MAPPING_WAIT`] for the mapping and the lock, which a daemon that has just started takes behind its start. A segment path that does not open at the first look ends the call at once with its sentence: no mapping and no lock can stand on a file that the path does not name, and the caller that asks again finds the file once the daemon has made it. After reading the effective user and executable digest, it rereads the start time, the mapping and the lock, and returns the record only if the start time is unchanged and the mapping and the lock still stand.

use std::fmt::Write;
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

use super::clock_writer::{WriterRecord, living_start, open_input};

pub const MAPPING_WAIT: Duration = Duration::from_secs(10);
const PAUSE: Duration = Duration::from_millis(100);

fn fields(line: &[u8]) -> impl Iterator<Item = &[u8]> {
    line.split(u8::is_ascii_whitespace)
        .filter(|field| !field.is_empty())
}

fn number(field: &[u8], radix: u32) -> Option<u64> {
    u64::from_str_radix(std::str::from_utf8(field).ok()?, radix).ok()
}

/// `maps` and a lock line print a device as its major and minor numbers in hexadecimal.
fn device(dev: u64) -> (u64, u64) {
    let major = ((dev >> 32) & 0xffff_f000) | ((dev >> 8) & 0xfff);
    let minor = ((dev >> 12) & 0xffff_ff00) | (dev & 0xff);
    (major, minor)
}

pub(crate) fn maps_writable(maps: &[u8], dev: u64, ino: u64) -> bool {
    let (major, minor) = device(dev);
    maps.split(|byte| *byte == b'\n').any(|line| {
        let mut fields = fields(line);
        let (Some(perms), Some(device), Some(inode)) =
            (fields.nth(1), fields.nth(1), fields.next())
        else {
            return false;
        };
        let mut numbers = device.split(|byte| *byte == b':');
        let device = (
            numbers.next().and_then(|major| number(major, 16)),
            numbers.next().and_then(|minor| number(minor, 16)),
            numbers.next(),
        );
        perms.get(1) == Some(&b'w')
            && perms.get(3) == Some(&b's')
            && device == (Some(major), Some(minor), None)
            && number(inode, 10) == Some(ino)
    })
}

fn gone(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::NotFound || error.raw_os_error() == Some(libc::ESRCH)
}

/// `holds_lock` matches a line-feed-terminated, whole-file exclusive `flock` line by device and inode. It treats the lock id and the process id fields as opaque.
pub(crate) fn holds_lock(fdinfo: &[u8], dev: u64, ino: u64) -> bool {
    let (major, minor) = device(dev);
    fdinfo
        .split_inclusive(|byte| *byte == b'\n')
        .filter_map(|line| line.strip_suffix(b"\n")?.strip_prefix(b"lock:\t"))
        .any(|lock| {
            let stated: Vec<&[u8]> = fields(lock).collect();
            let [_, b"FLOCK", b"ADVISORY", b"WRITE", _, file, b"0", b"EOF"] = stated[..] else {
                return false;
            };
            let mut numbers = file.split(|byte| *byte == b':');
            let file = (
                numbers.next().and_then(|major| number(major, 16)),
                numbers.next().and_then(|minor| number(minor, 16)),
                numbers.next().and_then(|inode| number(inode, 10)),
                numbers.next(),
            );
            file == (Some(major), Some(minor), Some(ino), None)
        })
}

/// `locked` skips `fdinfo` entries that disappear between listing and reading. It accepts a lock line from a descriptor whose `fd` entry names device `dev` and inode `ino`. A matching lock yields `Ok(true)` even after an earlier entry read fails. If the scan finishes without a match, `locked` reports the path and I/O error from the first read failure other than disappearance, or returns `Ok(false)` if none occurred.
fn locked(process: &File, dev: u64, ino: u64) -> Result<bool, String> {
    let unread = |what: &Path, error: io::Error| format!("{} is not read: {error}", what.display());
    let descriptors = within(process, "fdinfo");
    let listed = std::fs::read_dir(&descriptors).map_err(|error| unread(&descriptors, error))?;
    let mut failed = None;
    for descriptor in listed {
        let descriptor = descriptor.map_err(|error| unread(&descriptors, error))?;
        let fdinfo = descriptor.path();
        let own = within(process, "fd").join(descriptor.file_name());
        let held = match std::fs::read(&fdinfo) {
            Ok(text) if holds_lock(&text, dev, ino) => std::fs::metadata(&own)
                .map(|file| (file.dev(), file.ino()) == (dev, ino))
                .map_err(|error| (own, error)),
            Ok(_) => Ok(false),
            Err(error) => Err((fdinfo, error)),
        };
        match held {
            Ok(true) => return Ok(true),
            Ok(false) => {}
            Err((_, error)) if gone(&error) => {}
            Err((what, error)) => failed = failed.or(Some(unread(&what, error))),
        }
    }
    failed.map_or(Ok(false), Err)
}

fn within(process: &File, name: &str) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}/{name}", process.as_raw_fd()))
}

fn effective_user(status: &[u8]) -> Option<u32> {
    let mut stated = status
        .split(|byte| *byte == b'\n')
        .filter_map(|line| line.strip_prefix(b"Uid:"));
    let ids: Vec<&[u8]> = fields(stated.next()?).collect();
    if stated.next().is_some() || ids.len() != 4 {
        return None;
    }
    u32::try_from(number(ids[1], 10)?).ok()
}

fn digest_of(executable: &Path) -> io::Result<[u8; 64]> {
    let mut file = File::open(executable)?;
    let mut digest = Sha256::new();
    let mut block = [0; 1 << 16];
    loop {
        match file.read(&mut block) {
            Ok(0) => break,
            Ok(read) => digest.update(&block[..read]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    let mut text = [0; 64];
    for (pair, byte) in text
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(digest.finalize())
    {
        pair[0] = b"0123456789abcdef"[usize::from(byte >> 4)];
        pair[1] = b"0123456789abcdef"[usize::from(byte & 0xf)];
    }
    Ok(text)
}

enum Unmet {
    Ended(String),
    Retry(String),
    /// The segment's path did not open: a file that is absent, that the caller may not read or that is of
    /// another kind than a segment.
    Unopened(String),
}

fn look(proc: &Path, process: &File, pid: u32, segment: &Path) -> Result<WriterRecord, Unmet> {
    let retry = |sentence: String| Unmet::Retry(sentence);
    let start_of = |process: &File| {
        let line = std::fs::read(within(process, "stat"))
            .map_err(|error| Unmet::Ended(format!("the process's stat is not read: {error}")))?;
        living_start(&line).ok_or_else(|| Unmet::Ended("the process has ended".to_owned()))
    };
    let mapped = |process: &File| -> Result<(u64, u64), Unmet> {
        let maps = std::fs::read(within(process, "maps"))
            .map_err(|error| retry(format!("the process's mappings are not read: {error}")))?;
        match open_input(segment, libc::O_NOFOLLOW, false).and_then(|file| file.metadata()) {
            Ok(meta) if maps_writable(&maps, meta.dev(), meta.ino()) => {
                Ok((meta.dev(), meta.ino()))
            }
            Ok(_) => Err(retry(format!(
                "process {pid} maps no shared writable mapping of the segment {segment:?}"
            ))),
            Err(error) => Err(Unmet::Unopened(format!(
                "the segment {segment:?} is not read: {error}"
            ))),
        }
    };
    let held = |process: &File, dev: u64, ino: u64| -> Result<(), Unmet> {
        if locked(process, dev, ino).map_err(retry)? {
            return Ok(());
        }
        Err(retry(format!(
            "process {pid} holds no exclusive lock on the segment file it maps"
        )))
    };
    let start = start_of(process)?;
    let (dev, ino) = mapped(process)?;
    held(process, dev, ino)?;
    let status = std::fs::read(within(process, "status"))
        .map_err(|error| retry(format!("the process's status is not read: {error}")))?;
    let euid = effective_user(&status)
        .ok_or_else(|| retry("the process's status states no effective user".to_owned()))?;
    let sha256 = digest_of(&within(process, "exe"))
        .map_err(|error| retry(format!("the process's executable is not read: {error}")))?;
    if start_of(process)? != start || mapped(process)? != (dev, ino) {
        return Err(retry(
            "the process or the segment changed while the executable was read".to_owned(),
        ));
    }
    held(process, dev, ino)?;
    let boot = std::fs::read(proc.join("sys/kernel/random/boot_id"))
        .map_err(|error| retry(format!("the boot id is not read: {error}")))?;
    let boot = boot
        .strip_suffix(b"\n")
        .and_then(|boot| boot.try_into().ok())
        .ok_or_else(|| {
            retry("the boot id has another form than 36 bytes and a line feed".to_owned())
        })?;
    let record = WriterRecord {
        boot,
        pid,
        euid,
        start,
        dev,
        ino,
        sha256,
    };
    let mut line = String::new();
    if writeln!(line, "{record}").is_err() || WriterRecord::parse(line.as_bytes()) != Some(record) {
        return Err(retry("the record does not read back as written".to_owned()));
    }
    Ok(record)
}

pub fn inspect_writer(
    proc: &Path,
    pid: u32,
    segment: &Path,
    mut elapsed: impl FnMut() -> Duration,
    mut pause: impl FnMut(Duration),
) -> Result<WriterRecord, String> {
    let process = File::open(proc.join(pid.to_string()))
        .map_err(|error| format!("process {pid} is not opened: {error}"))?;
    let mut first = true;
    loop {
        match look(proc, &process, pid, segment) {
            Ok(record) => return Ok(record),
            Err(Unmet::Ended(sentence)) => return Err(sentence),
            // No wait makes a mapping or a lock on a file that the path did not name when the call began.
            Err(Unmet::Unopened(sentence)) if first => return Err(sentence),
            Err(Unmet::Retry(sentence) | Unmet::Unopened(sentence))
                if elapsed() >= MAPPING_WAIT =>
            {
                return Err(sentence);
            }
            Err(Unmet::Retry(_) | Unmet::Unopened(_)) => pause(PAUSE),
        }
        first = false;
    }
}
