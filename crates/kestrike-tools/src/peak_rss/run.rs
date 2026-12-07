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
    crate::environ::give(command.env_clear(), &env::vars_os().collect::<Vec<_>>());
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
    process::exec_last(&mut command, process::Environment::Cleared)?;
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

pub(super) fn terminal(status: i32) -> io::Result<i32> {
    if libc::WIFEXITED(status) || libc::WIFSIGNALED(status) {
        Ok(process::exit_code(ExitStatus::from_raw(status)))
    } else {
        Err(io::Error::other(format!("nonterminal status {status}")))
    }
}

fn waited(pid: libc::pid_t) -> io::Result<(i32, libc::c_long)> {
    let mut usage = MaybeUninit::<libc::rusage>::uninit();
    let mut status = 0;
    // SAFETY: the status and usage buffers remain writable throughout wait4.
    if unsafe { libc::wait4(pid, &raw mut status, 0, usage.as_mut_ptr()) } != pid {
        return Err(io::Error::last_os_error());
    }
    let end = terminal(status)?;
    // SAFETY: a terminal wait initializes ru_maxrss; the other rusage fields stay unread.
    Ok((end, unsafe {
        (&raw const (*usage.as_ptr()).ru_maxrss).read()
    }))
}

pub(super) fn collected<T>(
    moved: io::Result<()>,
    mut wait: impl FnMut() -> io::Result<T>,
) -> Result<T, String> {
    let result = loop {
        match wait() {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            result => break result,
        }
    };
    moved.map_err(|e| format!("process group: {}", strerror(&e)))?;
    result.map_err(|e| format!("wait4: {}", strerror(&e)))
}

pub(super) fn append(
    file: &mut impl Write,
    name: &[u8],
    (end, peak): (i32, libc::c_long),
) -> io::Result<()> {
    let label = if end < 0 { "signal" } else { "exit" };
    let suffix = format!("\t{label} {}\t{peak}\n", end.abs());
    let row = [name, suffix.as_bytes()].concat();
    // Retrying a short write could put another process's row between the prefix and its suffix.
    if file.write(&row)? != row.len() {
        return Err(io::Error::new(
            io::ErrorKind::WriteZero,
            "short record write",
        ));
    }
    Ok(())
}

fn finish(end: i32) -> io::Result<u8> {
    if end >= 0 {
        return Ok(end as u8);
    }
    let sig = -end;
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
    process::refuse_ignored_sigchld()?;
    let child = start(binary, args)
        .map_err(|e| format!("{}: {}", Text::from_os(binary).repr(), strerror(&e)))?;
    // The binary inherits the original group. The runner owns its wait even if the move fails.
    let pid = libc::pid_t::try_from(child.id()).expect("a child PID fits pid_t");
    let ended = collected(leave_group(), || waited(pid))?;
    if let Err(e) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(record.as_deref().unwrap_or_default())
        .and_then(|mut file| append(&mut file, name, ended))
    {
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
