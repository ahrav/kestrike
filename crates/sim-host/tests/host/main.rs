//! The `host` test target. Invoked under a fake's name inside a case it
//! runs that fake; otherwise it runs the host cases.
//!
//! The target gives SIGCHLD its default disposition with no flags before
//! it starts a fake or a case, whatever its parent left: the kernel keeps
//! each exited child of this process until a wait reaps it, so a child's
//! process ID names that child until then and a wait for it returns its
//! status.

mod cases;
mod fake;
mod runner;

/// Restores SIGCHLD's default disposition with no flags. An ignored
/// SIGCHLD or `SA_NOCLDWAIT` inherited across `exec` makes the kernel
/// release each exited child at once, so a wait for it fails with `ECHILD`
/// and its process ID can name another process.
fn keep_children_waitable() -> std::io::Result<()> {
    // SAFETY: an all-zero `sigaction` is a valid value with an empty mask
    // and no flags.
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    action.sa_sigaction = libc::SIG_DFL;
    // SAFETY: `action` is a valid `sigaction` that outlives the call, and a
    // null old action is read as absent.
    if unsafe { libc::sigaction(libc::SIGCHLD, &action, std::ptr::null_mut()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

fn main() -> std::process::ExitCode {
    if let Err(error) = keep_children_waitable() {
        eprintln!("the default SIGCHLD disposition could not be restored: {error}");
        return std::process::ExitCode::FAILURE;
    }
    let invoked = std::env::args_os().next().unwrap_or_default();
    let name = std::path::Path::new(&invoked)
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or("");
    if fake::NAMES.contains(&name) && std::env::var_os(fake::CASE).is_some() {
        fake::fake(name)
    } else {
        runner::runner()
    }
}
