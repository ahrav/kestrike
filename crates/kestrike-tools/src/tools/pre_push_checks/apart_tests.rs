use std::ffi::CString;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::time::{Duration, Instant};

use super::{OPENER, finish, opened};

fn named(path: &std::path::Path) -> CString {
    CString::new(path.as_os_str().as_bytes()).expect("the path holds no NUL")
}

/// The open of a FIFO for reading waits in the kernel until a writer opens it, and the case opens
/// none, so the child's open does not return: the wait ends at its bound with an error that names
/// it. The child is killed by then: while it waits in its open the FIFO has a reader, and a writer's
/// open that does not block succeeds, and once it is gone that open fails with `ENXIO`. The controls
/// differ in the entry alone: a directory's open returns its descriptor, and a missing name's open
/// returns the kernel's error.
#[test]
fn an_open_that_does_not_return_ends_the_wait_at_its_bound_and_its_child_is_reaped() {
    let scratch = crate::paths::tests::Scratch::new("open-apart");
    let top = std::fs::File::open(&scratch.0).expect("the directory opens");
    let fifo = scratch.0.join("fifo");
    // SAFETY: the path is a NUL-terminated string that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(named(&fifo).as_ptr(), 0o600) }, 0);
    let flags = libc::O_RDONLY | libc::O_CLOEXEC;
    let bound = Duration::from_millis(300);
    let start = Instant::now();
    let waited = opened(bound, top.as_raw_fd(), c"fifo", flags);
    let took = start.elapsed();
    let error = waited.expect_err("the wait ends with no descriptor");
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
    assert!(
        error
            .to_string()
            .starts_with("the open has not returned within 0 seconds, as at an automount point"),
        "{error}"
    );
    assert!(took >= bound, "{took:?}");
    let writer = std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&fifo);
    assert_eq!(
        writer.err().and_then(|error| error.raw_os_error()),
        Some(libc::ENXIO),
        "the child of the open has ended, so the FIFO has no reader"
    );
    let long = Duration::from_secs(600);
    let entry = opened(
        long,
        libc::AT_FDCWD,
        &named(&scratch.0),
        libc::O_PATH | libc::O_CLOEXEC,
    )
    .expect("the directory opens in the child");
    let found = std::fs::File::from(entry)
        .metadata()
        .expect("the descriptor's status reads");
    let expected = std::fs::metadata(&scratch.0).expect("the directory's status reads");
    assert_eq!((found.dev(), found.ino()), (expected.dev(), expected.ino()));
    let below = opened(
        long,
        top.as_raw_fd(),
        c"fifo",
        libc::O_PATH | libc::O_CLOEXEC,
    )
    .expect("the open by the directory's descriptor returns");
    let flags = {
        // SAFETY: `F_GETFD` reads the flags of a descriptor that is open for the call.
        unsafe { libc::fcntl(below.as_raw_fd(), libc::F_GETFD) }
    };
    assert!(flags >= 0 && flags & libc::FD_CLOEXEC != 0, "{flags}");
    let missing = opened(
        long,
        top.as_raw_fd(),
        c"absent",
        libc::O_PATH | libc::O_CLOEXEC,
    );
    assert_eq!(
        missing.err().and_then(|error| error.raw_os_error()),
        Some(libc::ENOENT)
    );
}

/// The opener holds one descriptor, its end of the socket, whatever this process held open at the
/// opener's fork and whatever directories its requests carried. It closes a request's two descriptors
/// behind its answer, so the case reads its descriptors until one is left, for ten seconds at most.
/// The control is this process, which holds the directory the case opened.
#[test]
fn the_opener_holds_its_socket_alone() {
    let scratch = crate::paths::tests::Scratch::new("opener-descriptors");
    let top = std::fs::File::open(&scratch.0).expect("the directory opens");
    std::fs::create_dir(scratch.0.join("below")).expect("the directory is made");
    let long = Duration::from_secs(600);
    let held = |pid: &str| -> Vec<std::path::PathBuf> {
        std::fs::read_dir(format!("/proc/{pid}/fd"))
            .expect("the descriptors list")
            .filter_map(|entry| std::fs::read_link(entry.ok()?.path()).ok())
            .collect()
    };
    let flags = libc::O_PATH | libc::O_CLOEXEC;
    let below = opened(long, top.as_raw_fd(), c"below", flags);
    below.expect("the directory opens in the opener");
    let theirs = {
        let running = OPENER
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        running.as_ref().map(|opener| {
            let start = Instant::now();
            loop {
                let theirs = held(&opener.child.to_string());
                if theirs.len() == 1 || start.elapsed() >= Duration::from_secs(10) {
                    break theirs;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        })
    };
    match theirs {
        Some(theirs) => {
            assert_eq!(theirs.len(), 1, "{theirs:?}");
            assert!(
                theirs[0].to_string_lossy().starts_with("socket:"),
                "{theirs:?}"
            );
        }
        None => eprintln!(
            "skipped: another case of this process stopped the opener behind this case's open"
        ),
    }
    assert!(
        held("self").contains(&scratch.0),
        "this process holds the directory"
    );
}

/// `finish` stops the opener that runs, and the open behind it starts another and returns its
/// descriptor.
#[test]
fn an_open_behind_the_opener_s_stop_starts_another_opener() {
    let scratch = crate::paths::tests::Scratch::new("opener-finish");
    let name = named(&scratch.0);
    let long = Duration::from_secs(600);
    let flags = libc::O_PATH | libc::O_CLOEXEC;
    opened(long, libc::AT_FDCWD, &name, flags).expect("the directory opens in the opener");
    finish().expect("the opener is stopped");
    let again = opened(long, libc::AT_FDCWD, &name, flags).expect("a new opener opens it");
    let found = std::fs::File::from(again)
        .metadata()
        .expect("the descriptor's status reads");
    let expected = std::fs::metadata(&scratch.0).expect("the directory's status reads");
    assert_eq!((found.dev(), found.ino()), (expected.dev(), expected.ino()));
}
