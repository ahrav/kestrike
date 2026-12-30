//! Every case under `tests/` is a module of this one test executable: a file `<case>.rs`, or a directory
//! `<case>/` with a `mod.rs`. The generated `cases.rs` declares each case module and the constant `CASES`,
//! the entry names listed when the package was built.

include!(concat!(env!("OUT_DIR"), "/cases.rs"));

// The tools' entries reach `process::spawned`, which reads the library's `crt-static` flag, so the
// Linux test executable must match that flag.
#[cfg(target_os = "linux")]
const _: () = assert!(kestrike_tools::process::CRT_STATIC == cfg!(target_feature = "crt-static"));

#[cfg(all(target_os = "linux", target_env = "gnu"))]
static FORKS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[cfg(all(target_os = "linux", target_env = "gnu"))]
const FORKS_A_TRIM: usize = 64;

#[cfg(all(target_os = "linux", target_env = "gnu"))]
const TRIM_THRESHOLD: libc::c_int = 128 << 10;

#[cfg(all(target_os = "linux", target_env = "gnu"))]
static THRESHOLD_SET: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(all(target_os = "linux", target_env = "gnu"))]
static HANDLER_SET: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(all(target_os = "linux", target_env = "gnu"))]
extern "C" fn trimmed_ahead_of_a_fork() {
    if FORKS
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        .is_multiple_of(FORKS_A_TRIM)
    {
        // SAFETY: the prepare handler calls `malloc_trim` on the forking thread before the C
        // library takes the allocator's locks for the fork.
        unsafe { libc::malloc_trim(0) };
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
extern "C" fn lean() {
    // SAFETY: `lean` runs on the main thread before `main`. The handler that `pthread_atfork`
    // keeps is a function of this executable, which lives as long as the process.
    let (set, registered) = unsafe {
        (
            libc::mallopt(libc::M_TRIM_THRESHOLD, TRIM_THRESHOLD),
            libc::pthread_atfork(Some(trimmed_ahead_of_a_fork), None, None),
        )
    };
    THRESHOLD_SET.store(set == 1, std::sync::atomic::Ordering::Relaxed);
    HANDLER_SET.store(registered == 0, std::sync::atomic::Ordering::Relaxed);
}

// SAFETY: the C library calls each function of `.init_array` once, on the main thread, ahead of
// `main`. `lean` ignores the arguments the C library passes.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[used]
#[unsafe(link_section = ".init_array")]
static LEAN: extern "C" fn() = lean;

/// The guard of this process's bounded children: a process outside this one's session and
/// group that holds a pidfd of each child a start hands it, drops the pidfd of a child that
/// ended, and sends each child it still holds `SIGKILL` once this process's end of their
/// socket closes, which the kernel does where this process ends in any way.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod guard {
    use std::os::raw::{c_char, c_int, c_uint, c_ulong};

    /// The event of the socket among the pidfds' events.
    const SOCKET: u64 = u64::MAX;

    #[repr(C, align(8))]
    struct Control([u8; 64]);

    /// The words and the environment the C library handed the executable's start.
    #[derive(Clone, Copy)]
    pub(super) struct Words {
        pub(super) arguments: *const *const c_char,
        pub(super) environment: *const *const c_char,
    }

    /// `forked` is `fork` by the kernel's call alone, so that no handler of `pthread_atfork`
    /// runs and the count of the allocator's handler stays at the forks of the cases.
    unsafe fn forked() -> libc::c_long {
        let (signal, none): (c_ulong, c_ulong) = (libc::SIGCHLD as c_ulong, 0);
        // SAFETY: with no flag beside the exit signal and no stack, `clone` is `fork`.
        unsafe { libc::syscall(libc::SYS_clone, signal, none, none, none, none) }
    }

    /// `started` starts the guard as a grandchild, so that it is no child of this process, and
    /// returns this process's end of the socket.
    pub(super) fn started(words: Words) -> Option<c_int> {
        let mut pair: [c_int; 2] = [-1; 2];
        let kind = libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC;
        // SAFETY: `pair` holds the two descriptors the call writes. The process has one thread,
        // since `.init_array` runs ahead of `main`, so each fork leaves a whole process.
        unsafe {
            if libc::socketpair(libc::AF_UNIX, kind, 0, pair.as_mut_ptr()) != 0 {
                return None;
            }
            // A process started with a standard stream closed gets that stream's number for a
            // new descriptor, and the runtime opens the null device at each standard stream it
            // finds closed once this function has returned. Each end moves above them.
            for end in &mut pair {
                if *end < 3 {
                    let moved = libc::fcntl(*end, libc::F_DUPFD_CLOEXEC, 3);
                    libc::close(*end);
                    *end = moved;
                }
            }
            let [own, far] = pair;
            if own < 0 || far < 0 {
                libc::close(own);
                libc::close(far);
                return None;
            }
            match forked() {
                -1 => {
                    libc::close(own);
                    libc::close(far);
                    None
                }
                0 => match forked() {
                    0 => kept(far, own, words),
                    -1 => libc::_exit(1),
                    _ => libc::_exit(0),
                },
                between => {
                    let between = between as libc::pid_t;
                    libc::close(far);
                    let mut status = 0;
                    while libc::waitpid(between, &raw mut status, 0) != between {
                        if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted
                        {
                            libc::close(own);
                            return None;
                        }
                    }
                    if libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0 {
                        Some(own)
                    } else {
                        libc::close(own);
                        None
                    }
                }
            }
        }
    }

    /// The guard's own run: it keeps `socket` alone of the descriptors it inherited, and it
    /// clears the bytes of its words and of its environment, so that a scan of the process
    /// table by a case's marker finds no copy of the marker in the guard.
    unsafe fn kept(socket: c_int, other: c_int, words: Words) -> ! {
        // SAFETY: each call takes descriptors and locals of this single-threaded process. The
        // words and the environment are this process's own copies of the null-terminated
        // strings the kernel laid out at the executable's start.
        unsafe {
            for list in [words.arguments, words.environment] {
                let mut at = list;
                while !at.is_null() && !(*at).is_null() {
                    let text = (*at).cast_mut();
                    std::ptr::write_bytes(text, 0, libc::strlen(text));
                    at = at.add(1);
                }
            }
            libc::prctl(libc::PR_SET_NAME, c"kept-guard".as_ptr());
            libc::close(other);
            libc::setsid();
            for signal in [
                libc::SIGINT,
                libc::SIGTERM,
                libc::SIGHUP,
                libc::SIGQUIT,
                libc::SIGPIPE,
            ] {
                libc::signal(signal, libc::SIG_IGN);
            }
            let socket = if socket < 3 {
                libc::fcntl(socket, libc::F_DUPFD_CLOEXEC, 3)
            } else {
                socket
            };
            let null = libc::open(c"/dev/null".as_ptr(), libc::O_RDWR);
            if socket < 0 || null < 0 {
                libc::_exit(1);
            }
            for stream in 0..3 {
                libc::dup2(null, stream);
            }
            let kept = c_uint::try_from(socket).unwrap_or(3);
            if kept > 3 {
                let (first, last): (c_uint, c_uint) = (3, kept - 1);
                libc::syscall(libc::SYS_close_range, first, last, 0 as c_uint);
            }
            let (first, last): (c_uint, c_uint) = (kept + 1, c_uint::MAX);
            libc::syscall(libc::SYS_close_range, first, last, 0 as c_uint);
            let poll = libc::epoll_create1(libc::EPOLL_CLOEXEC);
            let mut event = libc::epoll_event {
                events: libc::EPOLLIN as u32,
                u64: SOCKET,
            };
            if poll < 0 || libc::epoll_ctl(poll, libc::EPOLL_CTL_ADD, socket, &raw mut event) != 0 {
                libc::_exit(1);
            }
            let mut held: Vec<c_int> = Vec::new();
            let mut events = [libc::epoll_event { events: 0, u64: 0 }; 64];
            'served: loop {
                let ready = libc::epoll_wait(poll, events.as_mut_ptr(), 64, -1);
                if ready < 0 {
                    if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                        continue;
                    }
                    break 'served;
                }
                for event in &events[..usize::try_from(ready).unwrap_or(0)] {
                    let named = event.u64;
                    if named != SOCKET {
                        let ended = c_int::try_from(named).unwrap_or(-1);
                        libc::epoll_ctl(poll, libc::EPOLL_CTL_DEL, ended, std::ptr::null_mut());
                        libc::close(ended);
                        held.retain(|pidfd| *pidfd != ended);
                        continue;
                    }
                    let mut byte = [0u8; 1];
                    let mut part = libc::iovec {
                        iov_base: byte.as_mut_ptr().cast(),
                        iov_len: 1,
                    };
                    let mut control = Control([0; 64]);
                    let mut message: libc::msghdr = std::mem::zeroed();
                    message.msg_iov = &raw mut part;
                    message.msg_iovlen = 1;
                    message.msg_control = control.0.as_mut_ptr().cast();
                    message.msg_controllen = 64;
                    let got = libc::recvmsg(socket, &raw mut message, libc::MSG_CMSG_CLOEXEC);
                    if got < 0
                        && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
                    {
                        continue;
                    }
                    if got <= 0 {
                        break 'served;
                    }
                    let mut header = libc::CMSG_FIRSTHDR(&raw const message);
                    while !header.is_null() {
                        if (*header).cmsg_level == libc::SOL_SOCKET
                            && (*header).cmsg_type == libc::SCM_RIGHTS
                        {
                            let pidfd =
                                std::ptr::read_unaligned(libc::CMSG_DATA(header).cast::<c_int>());
                            let mut event = libc::epoll_event {
                                events: libc::EPOLLIN as u32,
                                u64: u64::try_from(pidfd).unwrap_or(SOCKET),
                            };
                            libc::epoll_ctl(poll, libc::EPOLL_CTL_ADD, pidfd, &raw mut event);
                            held.push(pidfd);
                        }
                        header = libc::CMSG_NXTHDR(&raw const message, header);
                    }
                }
            }
            let none: *const libc::siginfo_t = std::ptr::null();
            for pidfd in held {
                libc::syscall(
                    libc::SYS_pidfd_send_signal,
                    pidfd,
                    libc::SIGKILL,
                    none,
                    0 as c_uint,
                );
            }
            libc::_exit(0)
        }
    }
}

/// `guarded` starts the process's guard and publishes this process's end of their socket to
/// [`restart::GUARD`]. Where the guard does not start, the value stays as it was and each
/// bounded start registers its hook.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
extern "C" fn guarded(
    _count: std::os::raw::c_int,
    arguments: *const *const std::os::raw::c_char,
    environment: *const *const std::os::raw::c_char,
) {
    let words = guard::Words {
        arguments,
        environment,
    };
    if let Some(socket) = guard::started(words) {
        restart::GUARD.store(socket, std::sync::atomic::Ordering::Relaxed);
    }
}

// SAFETY: as `LEAN` above; the C library passes `guarded` the count of the words, the words and
// the environment of the executable's start.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[used]
#[unsafe(link_section = ".init_array")]
static GUARDED: extern "C" fn(
    std::os::raw::c_int,
    *const *const std::os::raw::c_char,
    *const *const std::os::raw::c_char,
) = guarded;

/// `case_id` is the test id of the fn `name` of the module `module`, as `module_path!` writes it: the
/// path without the test executable's own name.
pub fn case_id(module: &str, name: &str) -> String {
    let (_, path) = module
        .split_once("::")
        .expect("a case module lies under the test executable");
    format!("{path}::{name}")
}

const fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut at = 0;
    while at < a.len() {
        if a[at] != b[at] {
            return false;
        }
        at += 1;
    }
    true
}

/// The test applies the build script's case filters to `tests/` at run time and compares the names with
/// `CASES`, so the test fails if the build script missed a case.
#[test]
fn every_entry_of_tests_is_a_case() {
    let tests = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut entries: Vec<String> = std::fs::read_dir(&tests)
        .expect("tests/ lists")
        .filter_map(|entry| {
            let entry = entry.expect("tests/ lists");
            let name = entry.file_name();
            let bytes = name.as_encoded_bytes();
            let checked = !bytes.starts_with(b".")
                && bytes != b"tools.rs"
                && (bytes.ends_with(b".rs")
                    || match std::fs::metadata(entry.path()) {
                        Ok(to) => to.is_dir(),
                        Err(error) => {
                            assert!(
                                matches!(
                                    error.kind(),
                                    std::io::ErrorKind::NotFound
                                        | std::io::ErrorKind::NotADirectory
                                ),
                                "{}: {error}",
                                entry.path().display()
                            );
                            false
                        }
                    });
            checked.then(|| {
                name.into_string()
                    .expect("each case of tests/ is named in UTF-8")
            })
        })
        .collect();
    entries.sort_unstable();
    assert_eq!(
        entries,
        CASES,
        "the build listed {CASES:?} in {}",
        tests.display()
    );
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
fn a_freed_block_leaves_the_mmap_threshold_and_a_fork_returns_freed_chunks() {
    use std::os::unix::process::CommandExt as _;
    use std::process::Command;
    use std::sync::atomic::Ordering;

    const OWN: &str = "KESTRIKE_TOOLS_LEAN_PROCESS";
    const CASE: &str = "a_freed_block_leaves_the_mmap_threshold_and_a_fork_returns_freed_chunks";
    assert!(
        THRESHOLD_SET.load(Ordering::Relaxed) && HANDLER_SET.load(Ordering::Relaxed),
        "`mallopt` took the trim threshold and `pthread_atfork` took the handler"
    );
    if restart::started_again(OWN).is_none() {
        let mut own = Command::new(std::env::current_exe().expect("the test executable"));
        own.args(["--exact", CASE, "--nocapture", "--test-threads", "1"]);
        for (name, _) in std::env::vars_os() {
            let bytes = name.as_encoded_bytes();
            if bytes == b"GLIBC_TUNABLES" || bytes.starts_with(b"MALLOC_") {
                own.env_remove(&name);
            }
        }
        let start = restart::Start::of(&mut own, OWN);
        let run = restart::bounded(own, std::time::Duration::from_secs(60));
        let shown = format!(
            "{}{}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
        assert!(
            start.taken(),
            "the restarted process left its token: {shown}"
        );
        assert_eq!(run.status.code(), Some(0), "{shown}");
        assert!(shown.contains("test result: ok. 1 passed;"), "{shown}");
        return;
    }
    // SAFETY: `mallinfo` reads the allocator's counters and returns them by value.
    let mapped = || unsafe { libc::mallinfo() }.hblks;
    let before = mapped();
    drop(std::hint::black_box(vec![1u8; 8 << 20]));
    let block = std::hint::black_box(vec![1u8; 1 << 20]);
    assert_eq!(
        mapped(),
        before + 1,
        "behind the free of a block of 8 MiB, a block of 1 MiB is mapped by itself"
    );
    drop(block);

    let resident = || {
        use std::io::Read as _;
        let mut bytes = [0u8; 4096];
        let mut maps = std::fs::File::open("/proc/self/smaps_rollup").expect("the rollup opens");
        let mut held = 0;
        loop {
            let read = maps.read(&mut bytes[held..]).expect("the rollup reads");
            if read == 0 {
                break;
            }
            held += read;
        }
        assert!(
            held < bytes.len(),
            "the rollup fills the case's {} bytes, so its end is unread",
            bytes.len()
        );
        let text = std::str::from_utf8(&bytes[..held]).expect("the rollup is UTF-8");
        let line = text.lines().find_map(|line| line.strip_prefix("Rss:"));
        let kilobytes = line.and_then(|line| line.trim().strip_suffix(" kB"));
        kilobytes
            .and_then(|kilobytes| kilobytes.parse::<usize>().ok())
            .expect("the rollup holds the resident memory in kB")
    };
    let base = resident();
    let run = std::hint::black_box((0..128).map(|_| vec![1u8; 64 << 10]).collect::<Vec<_>>());
    let grown = resident();
    drop(run);
    let freed = resident();
    assert!(
        grown.saturating_sub(base) >= 6 << 10 && freed.saturating_sub(base) < 2 << 10,
        "8 MiB of chunks at the top of the heap: {base} kB resident before them, {grown} kB \
         with them and {freed} kB behind their free, with no start between"
    );

    let start = || {
        let mut start = Command::new("/bin/sh");
        start.args(["-c", ":"]);
        // SAFETY: the `pre_exec` hook only returns `Ok(())`.
        unsafe { start.pre_exec(|| Ok(())) };
        let ended = start.status().expect("the shell starts");
        assert!(ended.success(), "{ended}");
    };
    start();
    let mut chunks: Vec<Vec<u8>> =
        std::hint::black_box((0..1024).map(|_| vec![1u8; 64 << 10]).collect());
    let kept = chunks.pop();
    drop(chunks);
    let held = resident();
    for _ in 0..63 {
        start();
    }
    let still = resident();
    assert!(
        held.saturating_sub(still) < 32 << 10,
        "64 MiB of chunks freed below a kept one: {held} kB resident behind the process's \
         first start behind a hook and {still} kB behind 63 more"
    );
    start();
    let left = resident();
    assert!(
        still.saturating_sub(left) >= 32 << 10,
        "64 MiB of chunks freed below a kept one: {still} kB resident before the process's \
         65th start behind a hook and {left} kB behind it"
    );
    drop(kept);
}

/// In a process of its own, since the count of the fork handler's runs is the whole process's:
/// the process holds a guard, and three bounded starts of a command with no hook of its own run
/// the fork handler at no fork, which a start that registered a `pre_exec` hook would.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
fn a_bounded_start_under_the_guard_goes_through_no_fork_of_this_process() {
    use std::process::Command;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    const OWN: &str = "KESTRIKE_TOOLS_GUARDED_PROCESS";
    const CASE: &str = "a_bounded_start_under_the_guard_goes_through_no_fork_of_this_process";
    if restart::started_again(OWN).is_none() {
        let mut own = Command::new(std::env::current_exe().expect("the test executable"));
        own.args(["--exact", CASE, "--nocapture", "--test-threads", "1"]);
        let start = restart::Start::of(&mut own, OWN);
        let run = restart::bounded(own, Duration::from_secs(60));
        let shown = format!(
            "{}{}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
        assert!(
            start.taken(),
            "the restarted process left its token: {shown}"
        );
        assert_eq!(run.status.code(), Some(0), "{shown}");
        assert!(shown.contains("test result: ok. 1 passed;"), "{shown}");
        return;
    }
    assert!(
        restart::GUARD.load(Ordering::Relaxed) >= 0,
        "the process holds its end of the socket to a guard"
    );
    let before = FORKS.load(Ordering::Relaxed);
    for _ in 0..3 {
        let run = restart::bounded(Command::new("/usr/bin/true"), Duration::from_secs(60));
        assert!(run.status.success(), "{run:?}");
    }
    assert_eq!(
        FORKS.load(Ordering::Relaxed),
        before,
        "the fork handler ran at a bounded start"
    );
}
