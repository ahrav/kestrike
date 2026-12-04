use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::os::fd::{AsRawFd as _, OwnedFd};
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;
use std::time::Duration;

pub const FILE: &str = "SIM_HOST_RESTART_LOCK_TRACE";

const WATCH: Duration = Duration::from_secs(30);

pub fn now_ns() -> u64 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `time` is valid for writes.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) };
    u64::try_from(time.tv_sec).unwrap_or(0) * 1_000_000_000
        + u64::try_from(time.tv_nsec).unwrap_or(0)
}

fn open() -> Option<fs::File> {
    let path = std::env::var_os(FILE)?;
    OpenOptions::new().append(true).create(true).open(path).ok()
}

pub fn line(text: &str) {
    if let Some(mut file) = open() {
        let line = format!("{} pid={} {text}\n", now_ns(), std::process::id());
        let _ = file.write_all(line.as_bytes());
    }
}

pub fn hook_file() -> Option<OwnedFd> {
    open().map(OwnedFd::from)
}

fn push(buffer: &mut [u8], used: &mut usize, bytes: &[u8]) {
    for byte in bytes {
        if *used < buffer.len() {
            buffer[*used] = *byte;
            *used += 1;
        }
    }
}

fn push_number(buffer: &mut [u8], used: &mut usize, mut value: u64) {
    let mut digits = [0u8; 20];
    let mut count = 0;
    loop {
        digits[count] = b'0' + u8::try_from(value % 10).unwrap_or(0);
        count += 1;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    while count > 0 {
        count -= 1;
        push(buffer, used, &digits[count..=count]);
    }
}

/// [`hook_line`] runs in the child between fork and exec, where library
/// calls must be async-signal-safe.
pub fn hook_line(file: Option<&OwnedFd>, step: &[u8]) {
    let Some(file) = file else { return };
    let mut buffer = [0u8; 160];
    let mut used = 0;
    push_number(&mut buffer, &mut used, now_ns());
    push(&mut buffer, &mut used, b" pid=");
    // SAFETY: `getpid` and `getppid` take no arguments and always succeed.
    let (pid, parent) = unsafe { (libc::getpid(), libc::getppid()) };
    push_number(&mut buffer, &mut used, u64::from(pid.cast_unsigned()));
    push(&mut buffer, &mut used, b" ");
    push(&mut buffer, &mut used, step);
    push(&mut buffer, &mut used, b" ppid=");
    push_number(&mut buffer, &mut used, u64::from(parent.cast_unsigned()));
    push(&mut buffer, &mut used, b"\n");
    // SAFETY: `buffer` holds `used` initialized bytes and `file` is open.
    unsafe { libc::write(file.as_raw_fd(), buffer.as_ptr().cast(), used) };
}

fn read(path: &str) -> String {
    match fs::read(path) {
        Ok(bytes) => String::from_utf8_lossy(&bytes)
            .replace('\0', " ")
            .trim_end()
            .to_owned(),
        Err(error) => format!("<{error}>"),
    }
}

fn descriptors(pid: u32, lock: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(format!("/proc/{pid}/fd")) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter(|entry| fs::read_link(entry.path()).is_ok_and(|link| link == lock))
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect()
}

fn describe(pid: u32, lock: &Path) -> Option<String> {
    let fds = descriptors(pid, lock);
    if fds.is_empty() {
        return None;
    }
    let seen = now_ns();
    let status = read(&format!("/proc/{pid}/status"));
    let field = |name: &str| {
        status
            .lines()
            .find(|line| line.starts_with(name))
            .unwrap_or("")
            .replace('\t', " ")
    };
    let exe = fs::read_link(format!("/proc/{pid}/exe")).map_or_else(
        |error| format!("<{error}>"),
        |exe| exe.display().to_string(),
    );
    Some(format!(
        "holder pid={pid} seen_ns={seen} fds={fds:?} {} {} {} {} exe={exe} cmdline=[{}] stat=[{}]",
        field("Name:"),
        field("State:"),
        field("Tgid:"),
        field("PPid:"),
        read(&format!("/proc/{pid}/cmdline")),
        read(&format!("/proc/{pid}/stat")),
    ))
}

fn traced_pids() -> Vec<u32> {
    let Some(path) = std::env::var_os(FILE) else {
        return Vec::new();
    };
    let text = fs::read_to_string(path).unwrap_or_default();
    text.lines()
        .rev()
        .filter(|line| line.contains(" hook-"))
        .filter_map(|line| line.split(" pid=").nth(1)?.split(' ').next()?.parse().ok())
        .take(8)
        .collect()
}

fn scan(lock: &Path, first: &[u32]) -> Vec<String> {
    let mut pids = first.to_vec();
    if let Ok(entries) = fs::read_dir("/proc") {
        for entry in entries.flatten() {
            if let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse().ok())
                && !pids.contains(&pid)
            {
                pids.push(pid);
            }
        }
    }
    let own = std::process::id();
    pids.into_iter()
        .filter(|pid| *pid != own)
        .filter_map(|pid| describe(pid, lock))
        .collect()
}

fn lock_lines(lock: &Path) -> Vec<String> {
    let Ok(meta) = fs::metadata(lock) else {
        return Vec::new();
    };
    let suffix = format!(":{}", meta.ino());
    read("/proc/locks")
        .lines()
        .filter(|line| {
            line.split_whitespace()
                .any(|field| field.ends_with(&suffix))
        })
        .map(|line| {
            format!(
                "{line} (lock file dev={:#x} ino={})",
                meta.dev(),
                meta.ino()
            )
        })
        .collect()
}

fn watch(lock: &Path, refused: u64) -> String {
    let until = refused.saturating_add(u64::try_from(WATCH.as_nanos()).unwrap_or(u64::MAX));
    let mut held = refused;
    loop {
        match crate::file::lock(lock) {
            Ok(file) => {
                let free = now_ns();
                drop(file);
                return format!("free last_refusal_ns={held} first_grant_ns={free}");
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                held = now_ns();
                if held >= until {
                    return format!(
                        "still held at {held}, {} s after the refusal",
                        WATCH.as_secs()
                    );
                }
                std::thread::sleep(Duration::from_micros(50));
            }
            Err(error) => return format!("the watch failed: {error}"),
        }
    }
}

pub fn refused(lock: &Path) {
    if std::env::var_os(FILE).is_none() {
        return;
    }
    let refused = now_ns();
    line(&format!("refused lock={}", lock.display()));
    let watched = lock.to_owned();
    let watching = std::thread::spawn(move || watch(&watched, refused));
    let quick = scan_only(lock, &traced_pids());
    let locks = lock_lines(lock);
    let all = scan(lock, &[]);
    for text in &quick {
        line(&format!("traced {text}"));
    }
    for text in &locks {
        line(&format!("locks {text}"));
    }
    for text in &all {
        line(&format!("scanned {text}"));
    }
    if quick.is_empty() && all.is_empty() {
        line("no process with the lock file open was found");
    }
    match watching.join() {
        Ok(text) => line(&text),
        Err(_) => line("the watch panicked"),
    }
    for text in lock_lines(lock) {
        line(&format!("locks-after {text}"));
    }
    for text in scan(lock, &[]) {
        line(&format!("scanned-after {text}"));
    }
}

fn scan_only(lock: &Path, pids: &[u32]) -> Vec<String> {
    pids.iter().filter_map(|pid| describe(*pid, lock)).collect()
}
