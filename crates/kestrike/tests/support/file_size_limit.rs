//! The child applies its file size limit between fork and exec.

use std::io;
use std::os::unix::process::CommandExt;
use std::process::Command;

pub fn capped(command: &mut Command, limit: u64) -> &mut Command {
    let cap = move || {
        let done = |done: bool| match done {
            true => Ok(()),
            false => Err(io::Error::last_os_error()),
        };
        // SAFETY: `SIG_DFL` selects the default signal action. `signal` is a zeroed set that `sigemptyset` and
        // `sigaddset` fill before `sigprocmask` reads it, and a null old mask is valid. `held` is writable storage
        // for one `rlimit`, which each `getrlimit` fills before `setrlimit` reads the changed copy.
        unsafe {
            let mut signal: libc::sigset_t = std::mem::zeroed();
            done(libc::sigemptyset(&mut signal) == 0)?;
            done(libc::sigaddset(&mut signal, libc::SIGXFSZ) == 0)?;
            done(libc::signal(libc::SIGXFSZ, libc::SIG_DFL) != libc::SIG_ERR)?;
            done(libc::sigprocmask(libc::SIG_UNBLOCK, &signal, std::ptr::null_mut()) == 0)?;
            let mut held: libc::rlimit = std::mem::zeroed();
            done(libc::getrlimit(libc::RLIMIT_FSIZE, &mut held) == 0)?;
            held.rlim_cur = limit;
            done(libc::setrlimit(libc::RLIMIT_FSIZE, &held) == 0)?;
            done(libc::getrlimit(libc::RLIMIT_CORE, &mut held) == 0)?;
            held.rlim_cur = 0;
            done(libc::setrlimit(libc::RLIMIT_CORE, &held) == 0)
        }
    };
    // SAFETY: Between fork and exec, `cap` makes system calls on its own stack, takes no lock and allocates
    // nothing: glibc documents `getrlimit` and `setrlimit` as AS-Safe, the signal calls are async-signal-safe, and
    // `last_os_error` reads `errno` alone.
    unsafe { command.pre_exec(cap) }
}
