//! The child's terminal wait supplies its exit status and peak resident memory together.

use std::ffi::{OsStr, OsString};
use std::mem::MaybeUninit;
use std::os::unix::{
    ffi::OsStrExt,
    process::{CommandExt, ExitStatusExt},
};
use std::{
    env,
    fs::OpenOptions,
    io::{self, Write},
    process::{Child, Command, ExitStatus},
};

use crate::{paths, plants::files::strerror, process, text::Text};

fn start(binary: &OsStr, args: &[OsString]) -> io::Result<Child> {
    let mut command = Command::new(binary);
    command
        .args(args)
        .env_remove("PEAK_RSS_RECORD")
        .env_remove("PEAK_RSS_HOLD");
    // SAFETY: the post-fork hook takes no lock and allocates nothing. Marking the exec-error pipe
    // close-on-exec leaves it available to report a failed exec.
    unsafe {
        command.pre_exec(|| {
            if libc::syscall(
                libc::SYS_close_range,
                3_u32,
                u32::MAX,
                libc::CLOSE_RANGE_CLOEXEC,
            ) != 0
            {
                return Err(io::Error::last_os_error());
            }
            process::file_size_signal_default()
        });
    }
    process::exec_last(&mut command, process::Environment::Inherited)?;
    command.spawn()
}

fn leave_group() -> io::Result<()> {
    // SAFETY: `getsid(0)` queries the caller's session. `setpgid(0, 0)` sets the caller's group ID to its PID.
    unsafe {
        let session = libc::getsid(0);
        if session < 0 || (session != libc::getpid() && libc::setpgid(0, 0) < 0) {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

fn waited(child: Child) -> io::Result<(ExitStatus, libc::c_long)> {
    let pid = libc::pid_t::try_from(child.id()).expect("a child PID fits pid_t");
    let mut usage = MaybeUninit::<libc::rusage>::uninit();
    let mut status = 0;
    loop {
        // SAFETY: the status and usage buffers remain writable throughout wait4.
        let result = unsafe { libc::wait4(pid, &raw mut status, 0, usage.as_mut_ptr()) };
        if result == pid {
            if libc::WIFEXITED(status) || libc::WIFSIGNALED(status) {
                // SAFETY: the successful wait initialized `usage` for this child's exit.
                return Ok((
                    ExitStatus::from_raw(status),
                    unsafe { usage.assume_init() }.ru_maxrss,
                ));
            }
        } else {
            let e = io::Error::last_os_error();
            if e.kind() != io::ErrorKind::Interrupted {
                return Err(e);
            }
        }
    }
}

fn append(path: &OsStr, name: &[u8], end: ExitStatus, peak: libc::c_long) -> io::Result<()> {
    let mut row = name.to_vec();
    let label = end.code().map_or_else(
        || format!("signal {}", end.signal().expect("terminal status")),
        |n| format!("exit {n}"),
    );
    writeln!(&mut row, "\t{label}\t{peak}")?;
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    if file.write(&row)? != row.len() {
        return Err(io::Error::new(
            io::ErrorKind::WriteZero,
            "short record write",
        ));
    }
    Ok(())
}

fn finish(status: ExitStatus) -> io::Result<u8> {
    if let Some(n) = status.code() {
        return Ok(n as u8);
    }
    let sig = status.signal().expect("terminal status");
    // SAFETY: `sig` comes from the child's wait status. The target of the signal is this process.
    unsafe {
        if !matches!(sig, libc::SIGKILL | libc::SIGSTOP)
            && libc::signal(sig, libc::SIG_DFL) == libc::SIG_ERR
        {
            return Err(io::Error::last_os_error());
        }
        if libc::kill(libc::getpid(), sig) != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok((128 + sig) as u8)
}

pub(super) fn run(binary: &OsStr, args: &[OsString]) -> Result<u8, String> {
    let record = env::var_os("PEAK_RSS_RECORD");
    if env::var_os("PEAK_RSS_HOLD").is_some_and(|v| !v.is_empty()) {
        return Err("PEAK_RSS_HOLD is not supported".into());
    }
    let name = paths::parts_os(binary.as_bytes())
        .1
        .last()
        .copied()
        .unwrap_or_default();
    if name.iter().any(|b| matches!(b, b'\t' | b'\n')) {
        return Err(format!(
            "{}: binary name contains a record separator",
            Text::from_os(binary).repr()
        ));
    }
    let child = start(binary, args)
        .map_err(|e| format!("{}: {}", Text::from_os(binary).repr(), strerror(&e)))?;
    let moved = leave_group();
    let ended = waited(child).map_err(|e| format!("wait4: {}", strerror(&e)))?;
    moved.map_err(|e| format!("process group: {}", strerror(&e)))?;
    if let Err(e) = append(
        record.as_deref().unwrap_or_default(),
        name,
        ended.0,
        ended.1,
    ) {
        let label = record
            .as_deref()
            .map_or_else(|| "None".into(), |s| Text::from_os(s).repr());
        let _ = writeln!(
            io::stderr().lock(),
            "peak-rss: recording to PEAK_RSS_RECORD={label} failed: {}",
            strerror(&e)
        );
    }
    finish(ended.0).map_err(|e| format!("child signal: {}", strerror(&e)))
}
