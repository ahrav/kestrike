use std::ffi::OsString;
use std::io::{self, Write};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus};
use std::thread;
use std::time::{Duration, Instant};

use super::limit::limit;
use super::members::live;
use crate::process::{self, Environment, Held, INTERRUPT, POLL};

pub const USAGE: &str = "usage: lane-supervise [--drain] LIMIT COMMAND [ARGUMENT ...]";

pub const TIMED_OUT: u8 = 124;

pub const UNREAD: u8 = 125;

pub const GRACE: Duration = Duration::from_secs(30);

pub const REAP: Duration = Duration::from_secs(10);

const PAUSE: Duration = Duration::from_millis(100);

const SLACK: Duration = Duration::from_secs(86_400);

const SAID: Duration = Duration::from_secs(1);

/// `say` waits up to [`SAID`] for a worker thread to write `line` to standard error.
fn say(line: String) {
    let written = thread::Builder::new().spawn(move || {
        let _ = io::stderr().write_all(format!("{line}\n").as_bytes());
    });
    if let Ok(writer) = written {
        let _ = process::polled(SAID, POLL, &|| false, || {
            Ok(writer.is_finished().then_some(()))
        });
    }
}

fn admitted(limit: Duration) -> bool {
    limit
        .checked_add(SLACK)
        .and_then(|padded| Instant::now().checked_add(padded))
        .is_some()
}

fn by_signal(signal: i32) -> u8 {
    u8::try_from(128 + signal).unwrap_or(UNREAD)
}

fn code(status: ExitStatus) -> u8 {
    match (status.code(), status.signal()) {
        (Some(code), _) => u8::try_from(code).unwrap_or(UNREAD),
        (None, Some(signal)) => by_signal(signal),
        (None, None) => UNREAD,
    }
}

fn sent(pid: u32, signal: libc::c_int) -> io::Result<bool> {
    let group = libc::pid_t::try_from(pid)
        .ok()
        .filter(|group| *group > 1)
        .ok_or_else(|| io::Error::from_raw_os_error(libc::EINVAL))?;
    if process::held(pid)? == Held::Gone {
        return Err(io::Error::from_raw_os_error(libc::ECHILD));
    }
    // SAFETY: `killpg` takes two integers and touches no memory of the caller.
    if unsafe { libc::killpg(group, signal) } == 0 {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ESRCH) {
        Ok(false)
    } else {
        Err(error)
    }
}

fn cleared(pid: u32, early: &dyn Fn() -> bool) -> io::Result<Option<io::Error>> {
    if !sent(pid, libc::SIGTERM)? {
        return Ok(None);
    }
    let (root, own) = (Path::new("/proc"), std::process::id());
    let mut unread = None;
    let waited = process::polled(GRACE, PAUSE, early, || {
        if process::held(pid)? == Held::Running {
            unread = None;
            return Ok(None);
        }
        let pass = live(root, own, pid);
        unread = pass.as_ref().err().map(ToString::to_string);
        Ok(matches!(pass, Ok(false)).then_some(()))
    });
    sent(pid, libc::SIGKILL)?;
    let bound = waited?.is_none() && !early();
    Ok(unread.filter(|_| bound).map(io::Error::other))
}

fn reaped(child: &mut Child, name: &str) -> u8 {
    let pid = child.id();
    match child.try_wait() {
        Ok(Some(status)) => code(status),
        Ok(None) => {
            say(format!(
                "deadline: the wait for {name} ({pid}) found it running behind its end; its exit is unknown"
            ));
            UNREAD
        }
        Err(error) => {
            say(format!(
                "deadline: the wait for {name} ({pid}) failed: {error}; its exit is unknown"
            ));
            UNREAD
        }
    }
}

fn clear(child: &Child, name: &str, early: &dyn Fn() -> bool) {
    let pid = child.id();
    match cleared(pid, early) {
        Ok(None) => {}
        Ok(Some(error)) => say(format!(
            "deadline: the group of {name} ({pid}) got its KILL {} seconds behind its TERM with its members unread: {error}",
            GRACE.as_secs()
        )),
        Err(error) => say(format!(
            "deadline: the group of {name} ({pid}) was not cleared: {error}"
        )),
    }
}

fn stopped(child: &mut Child, name: &str) {
    clear(child, name, &|| false);
    let pid = child.id();
    let ended = process::polled(REAP, POLL, &|| false, || {
        Ok(Some(process::held(pid)?).filter(|held| *held != Held::Running))
    });
    match ended {
        Ok(Some(Held::Ended(_))) => {
            let _ = reaped(child, name);
        }
        Ok(Some(_)) => say(format!("deadline: another waiter reaped {name} ({pid})")),
        Ok(None) => say(format!(
            "deadline: {name} ({pid}) stays unreaped {} seconds behind its KILL",
            REAP.as_secs()
        )),
        Err(error) => say(format!(
            "deadline: the state of {name} ({pid}) cannot be read: {error}"
        )),
    }
}

fn refused(reason: &str, name: &str) -> u8 {
    say(format!("deadline: {reason}; {name} is not started"));
    UNREAD
}

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let (drain, rest) = match args.split_first() {
        Some((first, rest)) if first == "--drain" => (true, rest),
        _ => (false, args),
    };
    let [text, program, arguments @ ..] = rest else {
        say(format!("deadline: {USAGE}"));
        return UNREAD;
    };
    let (name, shown) = (program.to_string_lossy(), text.to_string_lossy());
    let Some(limit) = text
        .to_str()
        .and_then(limit)
        .filter(|limit| admitted(*limit))
    else {
        let reason =
            format!("the limit {shown} of {name} is no count of seconds, minutes, hours or days");
        return refused(&reason, &name);
    };
    if let Err(error) = process::install_handlers() {
        return refused(
            &format!("the signal handlers were not installed: {error}"),
            &name,
        );
    }
    if let Err(sentence) = process::refuse_ignored_sigchld() {
        return refused(&sentence, &name);
    }
    if let Some(signal) = INTERRUPT.recorded() {
        return by_signal(signal);
    }
    let mut command = Command::new(program);
    command.args(arguments);
    process::session(&mut command);
    let started =
        process::exec_last(&mut command, Environment::Inherited).and_then(|()| command.spawn());
    let mut child = match started {
        Ok(child) => child,
        Err(error) => {
            say(format!("deadline: {name} is not started: {error}"));
            return if error.kind() == io::ErrorKind::NotFound {
                127
            } else {
                126
            };
        }
    };
    let pid = child.id();
    let interrupted = || INTERRUPT.recorded().is_some();
    let waited = process::polled(limit, POLL, &interrupted, || {
        Ok(match process::held(pid)? {
            Held::Running => None,
            Held::Ended(_) => Some(true),
            Held::Gone => Some(false),
        })
    });
    match waited {
        Ok(Some(true)) => {
            if drain {
                clear(&child, &name, &interrupted);
            }
            reaped(&mut child, &name)
        }
        Ok(Some(false)) => {
            say(format!(
                "deadline: another waiter reaped {name} ({pid}); its exit is unknown"
            ));
            UNREAD
        }
        Ok(None) => {
            let signal = INTERRUPT.recorded();
            if signal.is_none() {
                say(format!("deadline: {name} passed {shown}; stopping it"));
            }
            stopped(&mut child, &name);
            signal.map_or(TIMED_OUT, by_signal)
        }
        Err(error) => {
            say(format!(
                "deadline: the state of {name} ({pid}) cannot be read: {error}; stopping it"
            ));
            stopped(&mut child, &name);
            UNREAD
        }
    }
}
