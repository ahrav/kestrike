//! The kernel reaps a child itself where `SIGCHLD` is ignored or carries `SA_NOCLDWAIT`. A caller
//! that needs the child's exit status should call [`waitable`] before spawning it.

/// `waitable` rejects a `SIGCHLD` action with handler `SIG_IGN` or flag `SA_NOCLDWAIT` because the
/// kernel reaps children on exit in either case.
pub(crate) fn waitable() -> Result<(), String> {
    // SAFETY: all-zero bytes are a valid `sigaction`. With a null new action, `sigaction` preserves
    // the installed action and copies it into `current`, a local owned by the block.
    let current = unsafe {
        let mut current: libc::sigaction = std::mem::zeroed();
        if libc::sigaction(libc::SIGCHLD, std::ptr::null(), &mut current) != 0 {
            let error = std::io::Error::last_os_error();
            return Err(format!("the action of SIGCHLD cannot be read: {error}"));
        }
        current
    };
    if current.sa_sigaction == libc::SIG_IGN {
        Err("SIGCHLD is ignored, so the kernel reaps the child".to_owned())
    } else if current.sa_flags & libc::SA_NOCLDWAIT != 0 {
        Err("SIGCHLD carries SA_NOCLDWAIT, so the kernel reaps the child".to_owned())
    } else {
        Ok(())
    }
}
