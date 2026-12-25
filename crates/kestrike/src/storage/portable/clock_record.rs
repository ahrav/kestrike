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

pub(crate) fn maps_writable(maps: &str, dev: u64, ino: u64) -> bool {
    let major = ((dev >> 32) & 0xffff_f000) | ((dev >> 8) & 0xfff);
    let minor = ((dev >> 12) & 0xffff_ff00) | (dev & 0xff);
    maps.lines().any(|line| {
        let mut fields = line.split_ascii_whitespace();
        let (Some(perms), Some(device), Some(inode)) =
            (fields.nth(1), fields.nth(1), fields.next())
        else {
            return false;
        };
        let numbers = device.split_once(':').and_then(|(major, minor)| {
            let major = u64::from_str_radix(major, 16).ok()?;
            Some((major, u64::from_str_radix(minor, 16).ok()?))
        });
        let perms = perms.as_bytes();
        perms.get(1) == Some(&b'w')
            && perms.get(3) == Some(&b's')
            && numbers == Some((major, minor))
            && inode.parse() == Ok(ino)
    })
}

fn gone(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::NotFound || error.raw_os_error() == Some(libc::ESRCH)
}

fn writable_descriptor(fdinfo: &str) -> Option<bool> {
    let flags = fdinfo
        .lines()
        .find_map(|line| line.strip_prefix("flags:"))?;
    let flags = u32::from_str_radix(flags.trim(), 8).ok()?;
    Some(flags & libc::O_ACCMODE as u32 != libc::O_RDONLY as u32)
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
        match std::fs::read_to_string(&maps) {
            Ok(maps) if maps_writable(&maps, dev, ino) => return Ok(Some(other)),
            Ok(_) => {}
            Err(error) if gone(&error) => continue,
            Err(error) => return Err(unread(&maps, error)),
        }
        let descriptors = process.join("fd");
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
            let same = match std::fs::metadata(descriptor.path()) {
                Ok(meta) => meta.dev() == dev && meta.ino() == ino,
                Err(error) if gone(&error) => false,
                Err(error) => return Err(unread(&descriptor.path(), error)),
            };
            if !same {
                continue;
            }
            let fdinfo = process.join("fdinfo").join(descriptor.file_name());
            match std::fs::read_to_string(&fdinfo) {
                Ok(text) => match writable_descriptor(&text) {
                    Some(true) => return Ok(Some(other)),
                    Some(false) => {}
                    None => return Err(format!("{} states no flags", fdinfo.display())),
                },
                Err(error) if gone(&error) => {}
                Err(error) => return Err(unread(&fdinfo, error)),
            }
        }
    }
    Ok(None)
}

fn within(process: &File, name: &str) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}/{name}", process.as_raw_fd()))
}

fn start_of(process: &File) -> Result<u64, String> {
    let line = std::fs::read(within(process, "stat"))
        .map_err(|error| format!("the process's stat is not read: {error}"))?;
    living_start(&line).ok_or_else(|| "the process has ended".to_owned())
}

fn effective_user(status: &str) -> Option<u32> {
    let ids = status.lines().find_map(|line| line.strip_prefix("Uid:"))?;
    let mut ids = ids.split_ascii_whitespace();
    let effective = ids.nth(1)?;
    (ids.count() == 2).then(|| effective.parse().ok()).flatten()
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

pub fn inspect_writer(
    proc: &Path,
    pid: u32,
    segment: &Path,
    mut elapsed: impl FnMut() -> Duration,
    mut pause: impl FnMut(Duration),
) -> Result<WriterRecord, String> {
    let process = File::open(proc.join(pid.to_string()))
        .map_err(|error| format!("process {pid} is not opened: {error}"))?;
    let look = |process: &File| -> Result<Result<(u64, u64), String>, String> {
        let maps = std::fs::read_to_string(within(process, "maps"))
            .map_err(|error| format!("the process's mappings are not read: {error}"))?;
        Ok(match File::open(segment).and_then(|file| file.metadata()) {
            Ok(meta) if maps_writable(&maps, meta.dev(), meta.ino()) => {
                Ok((meta.dev(), meta.ino()))
            }
            Ok(_) => Err(format!(
                "process {pid} maps no shared writable mapping of the segment {segment:?}"
            )),
            Err(error) => Err(format!("the segment {segment:?} is not read: {error}")),
        })
    };
    let (dev, ino) = loop {
        match look(&process)? {
            Ok(mapped) => break mapped,
            Err(missing) if elapsed() >= MAPPING_WAIT => return Err(missing),
            Err(_) => pause(PAUSE),
        }
    };
    let start = start_of(&process)?;
    let status = std::fs::read_to_string(within(&process, "status"))
        .map_err(|error| format!("the process's status is not read: {error}"))?;
    let euid = effective_user(&status).ok_or("the process's status states no effective user")?;
    let sha256 = digest_of(&within(&process, "exe"))
        .map_err(|error| format!("the process's executable is not read: {error}"))?;
    if start_of(&process)? != start || look(&process)? != Ok((dev, ino)) {
        return Err("the process or the segment changed while the executable was read".to_owned());
    }
    if let Some(other) = other_writer(proc, pid, dev, ino)? {
        return Err(format!(
            "process {other} maps the segment writable or holds a writable descriptor of it"
        ));
    }
    let boot = std::fs::read(proc.join("sys/kernel/random/boot_id"))
        .map_err(|error| format!("the boot id is not read: {error}"))?;
    let boot = boot
        .strip_suffix(b"\n")
        .and_then(|boot| boot.try_into().ok())
        .ok_or("the boot id has another form than 36 bytes and a line feed")?;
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
        return Err("the record does not read back as written".to_owned());
    }
    Ok(record)
}
