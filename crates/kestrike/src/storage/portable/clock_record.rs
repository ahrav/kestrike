//! `inspect_writer` produces the [`WriterRecord`] of one running clock daemon for `kestrike-inspect clock-writer`.
//!
//! `inspect_writer` reads `maps`, `stat`, `status` and `exe` through one process directory descriptor, so PID reuse cannot redirect those reads. It requires a shared writable mapping of the segment and rejects the record if the scan finds another writer.
//!
//! `inspect_writer` waits up to [`MAPPING_WAIT`] for a shared writable mapping. After reading the effective user and executable digest, it rejects the record if the start time differs from the initial reading or the mapping is missing.

use std::fs::File;
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

use super::clock_writer::{WriterRecord, living_start};

pub const MAPPING_WAIT: Duration = Duration::from_secs(10);
const PAUSE: Duration = Duration::from_millis(100);

fn fields(line: &[u8]) -> impl Iterator<Item = &[u8]> {
    line.split(u8::is_ascii_whitespace)
        .filter(|field| !field.is_empty())
}

fn number(field: &[u8], radix: u32) -> Option<u64> {
    u64::from_str_radix(std::str::from_utf8(field).ok()?, radix).ok()
}

pub(crate) fn maps_writable(maps: &[u8], dev: u64, ino: u64) -> bool {
    let major = ((dev >> 32) & 0xffff_f000) | ((dev >> 8) & 0xfff);
    let minor = ((dev >> 12) & 0xffff_ff00) | (dev & 0xff);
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

fn stated(fdinfo: &[u8], name: &[u8], radix: u32) -> Option<u64> {
    let mut stated = fdinfo
        .split(|byte| *byte == b'\n')
        .filter_map(|line| line.strip_prefix(name));
    let value = stated.next()?;
    if stated.next().is_some() {
        return None;
    }
    let mut value = fields(value);
    let number = number(value.next()?, radix)?;
    value.next().is_none().then_some(number)
}

pub(crate) fn other_writer(
    proc: &Path,
    pid: u32,
    dev: u64,
    ino: u64,
) -> Result<Option<u32>, String> {
    let unread = |what: &Path, error: io::Error| format!("{} is not read: {error}", what.display());
    let entries = std::fs::read_dir(proc).map_err(|error| unread(proc, error))?;
    for entry in entries {
        let entry = entry.map_err(|error| unread(proc, error))?;
        let name = entry.file_name();
        let Some(other) = name.to_str().and_then(|name| name.parse::<u32>().ok()) else {
            continue;
        };
        if other == pid {
            continue;
        }
        let process = entry.path();
        let maps = process.join("maps");
        match std::fs::read(&maps) {
            Ok(maps) if maps_writable(&maps, dev, ino) => return Ok(Some(other)),
            Ok(_) => {}
            Err(error) if gone(&error) => continue,
            Err(error) => return Err(unread(&maps, error)),
        }
        let descriptors = process.join("fdinfo");
        let listed = match std::fs::read_dir(&descriptors) {
            Ok(listed) => listed,
            Err(error) if gone(&error) => continue,
            Err(error) => return Err(unread(&descriptors, error)),
        };
        for descriptor in listed {
            let descriptor = match descriptor {
                Ok(descriptor) => descriptor,
                Err(error) if gone(&error) => break,
                Err(error) => return Err(unread(&descriptors, error)),
            };
            let fdinfo = descriptor.path();
            let text = match std::fs::read(&fdinfo) {
                Ok(text) => text,
                Err(error) if gone(&error) => continue,
                Err(error) => return Err(unread(&fdinfo, error)),
            };
            let stated_ino = stated(&text, b"ino:", 10)
                .ok_or_else(|| format!("{} states no inode", fdinfo.display()))?;
            if stated_ino != ino {
                continue;
            }
            let open = process.join("fd").join(descriptor.file_name());
            match std::fs::metadata(&open) {
                Ok(meta) if meta.dev() == dev && meta.ino() == ino => {}
                Ok(_) => continue,
                Err(error) if gone(&error) => continue,
                Err(error) => return Err(unread(&open, error)),
            }
            let flags = stated(&text, b"flags:", 8)
                .ok_or_else(|| format!("{} states no flags", fdinfo.display()))?;
            if flags & libc::O_ACCMODE as u64 != libc::O_RDONLY as u64 {
                return Ok(Some(other));
            }
        }
    }
    Ok(None)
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
        match File::open(segment).and_then(|file| file.metadata()) {
            Ok(meta) if maps_writable(&maps, meta.dev(), meta.ino()) => {
                Ok((meta.dev(), meta.ino()))
            }
            Ok(_) => Err(retry(format!(
                "process {pid} maps no shared writable mapping of the segment {segment:?}"
            ))),
            Err(error) => Err(retry(format!(
                "the segment {segment:?} is not read: {error}"
            ))),
        }
    };
    let start = start_of(process)?;
    let (dev, ino) = mapped(process)?;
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
    if let Some(other) = other_writer(proc, pid, dev, ino).map_err(retry)? {
        return Err(retry(format!(
            "process {other} maps the segment writable or holds a writable descriptor of it"
        )));
    }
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
    let line = format!("{record}\n");
    if WriterRecord::parse(line.as_bytes()) != Some(record) {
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
    loop {
        match look(proc, &process, pid, segment) {
            Ok(record) => return Ok(record),
            Err(Unmet::Ended(sentence)) => return Err(sentence),
            Err(Unmet::Retry(sentence)) if elapsed() >= MAPPING_WAIT => return Err(sentence),
            Err(Unmet::Retry(_)) => pause(PAUSE),
        }
    }
}
