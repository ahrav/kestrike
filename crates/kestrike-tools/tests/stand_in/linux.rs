//! A process descriptor wakes the writer wait when the child exits.

use std::io;
use std::process::{Child, ExitStatus};
use std::time::Instant;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::process::{Pid, PidfdFlags, pidfd_open};

pub(super) fn wait_until(child: &mut Child, cutoff: Instant) -> io::Result<Option<ExitStatus>> {
    let pid = Pid::from_child(child);
    use rustix::io::Errno;
    let descriptor = match pidfd_open(pid, PidfdFlags::empty()) {
        Ok(descriptor) => descriptor,
        Err(
            Errno::NOSYS | Errno::PERM | Errno::ACCESS | Errno::MFILE | Errno::NFILE | Errno::NOMEM,
        ) => {
            return super::polled(child, cutoff);
        }
        Err(error) => return Err(error.into()),
    };
    let mut fds = [PollFd::new(&descriptor, PollFlags::IN)];
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        let remaining = cutoff.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(None);
        }
        let timeout = Timespec::try_from(remaining).map_err(io::Error::other)?;
        match poll(&mut fds, Some(&timeout)) {
            Ok(0) => return child.try_wait(),
            Ok(_) if fds[0].revents().intersects(PollFlags::IN | PollFlags::HUP) => {}
            Ok(_) => return Err(io::Error::other("writer process descriptor failed to poll")),
            Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
    }
}
