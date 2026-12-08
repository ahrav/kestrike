use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::process::Stdio;

use super::{Tool, Tree, after_signal_defaults, finished, waited};
use crate::model_links::PASS;

#[test]
fn a_signal_ends_a_rust_anchor_check_before_its_lease_is_released() {
    for signal in [
        None,
        Some(libc::SIGINT),
        Some(libc::SIGTERM),
        Some(libc::SIGHUP),
    ] {
        let tree = Tree::declared("tool-anchor-lease");
        let path = tree.path("crates/planted/item.rs");
        let file = File::options()
            .read(true)
            .write(true)
            .open(&path)
            .expect("the citation opens");
        const SET_SIGNAL: libc::c_int = 10;
        // SAFETY: file owns the descriptor, and F_SETSIG takes an integer argument.
        let configured = unsafe { libc::fcntl(file.as_raw_fd(), SET_SIGNAL, libc::SIGURG) };
        assert_eq!(configured, 0, "F_SETSIG: {}", io::Error::last_os_error());
        // SAFETY: file owns the descriptor, and F_SETLEASE takes an integer argument.
        let leased = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLEASE, libc::F_WRLCK) };
        let error = io::Error::last_os_error();
        if leased != 0
            && matches!(
                error.raw_os_error(),
                Some(libc::EINVAL | libc::EOPNOTSUPP | libc::EAGAIN)
            )
        {
            eprintln!("the write-lease arm is unexercised: {error}");
            return;
        }
        assert_eq!(leased, 0, "F_SETLEASE: {error}");
        let child = after_signal_defaults(&tree)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the tool starts");
        let handle = Tool::from(child);
        let pin = handle.pinned();
        let state = || {
            // SAFETY: file keeps the descriptor open, and F_GETLEASE takes the descriptor alone.
            let value = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETLEASE) };
            assert!(value >= 0, "F_GETLEASE: {}", io::Error::last_os_error());
            value
        };
        assert!(waited(|| state() == libc::F_RDLCK || pin.ended()));
        assert_eq!(
            state(),
            libc::F_RDLCK,
            "the tool starts breaking the write lease"
        );
        assert!(!pin.ended());
        if let Some(signal) = signal {
            assert_eq!(pin.signal(signal).ok(), Some(true));
            assert!(
                waited(|| pin.ended()),
                "the tool must exit while the lease blocks opens"
            );
            let attempted = File::options()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&path);
            assert_eq!(
                attempted.map(drop).map_err(|error| error.raw_os_error()),
                Err(Some(libc::EWOULDBLOCK))
            );
        }
        drop(file);
        let run = finished(handle);
        assert_eq!(run.stderr, "");
        if let Some(signal) = signal {
            assert_eq!((run.code, run.stdout.as_str()), (Some(128 + signal), ""));
        } else {
            assert_eq!((run.code, run.stdout.as_str()), (Some(0), PASS));
        }
    }
}
