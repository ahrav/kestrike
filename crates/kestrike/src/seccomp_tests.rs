use std::fs;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::panic;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use crate::bind::STATUS_BYTES;
use crate::exact_child::{self, ExactChild, Outcome};
use crate::seccomp::{added, closed, filter_count, install, link_of, status_bytes};

const CHILD_DEADLINE: Duration = Duration::from_secs(60);
const EXIT_DEADLINE: Duration = Duration::from_secs(15);
const LISTENER: libc::c_ulong = libc::SECCOMP_FILTER_FLAG_NEW_LISTENER;
const PREMISE: &str = "premise: this seccomp call adds one filter and returns its listener";

fn statement(code: u32, jf: u8, k: u32) -> libc::sock_filter {
    libc::sock_filter {
        code: u16::try_from(code).expect("a BPF code fits 16 bits"),
        jt: 0,
        jf,
        k,
    }
}

/// A filter that returns each call's verdict in `answers` and allows every
/// other call.
fn answering(answers: &[(libc::c_long, u32)]) -> Vec<libc::sock_filter> {
    // The system call's number is the first word of `seccomp_data`. A
    // comparison that fails skips the verdict behind it.
    let mut filter = vec![statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0)];
    for &(call, verdict) in answers {
        let number = u32::try_from(call).expect("a system call's number fits 32 bits");
        filter.push(statement(
            libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
            1,
            number,
        ));
        filter.push(statement(libc::BPF_RET, 0, verdict));
    }
    filter.push(statement(libc::BPF_RET, 0, libc::SECCOMP_RET_ALLOW));
    filter
}

/// The filter makes each `openat` return descriptor number 0 whatever its
/// path, and each `open` on x86-64.
fn opens_return_0() -> Vec<libc::sock_filter> {
    answering(&[
        (libc::SYS_openat, libc::SECCOMP_RET_ERRNO),
        #[cfg(target_arch = "x86_64")]
        (libc::SYS_open, libc::SECCOMP_RET_ERRNO),
    ])
}

/// The empty panic hook suppresses backtrace symbolization during
/// `install`. When `RUST_BACKTRACE` enables backtraces, the default hook
/// opens files to name its frames; behind [`opens_return_0`] each such open
/// returns descriptor 0 to the symbolizer, which closes it. While `install`
/// runs, the empty hook suppresses panic output on every thread in the
/// process, so callers must run alone in a child process.
fn refusal() -> String {
    let allow = [statement(libc::BPF_RET, 0, libc::SECCOMP_RET_ALLOW)];
    let hook = panic::take_hook();
    panic::set_hook(Box::new(|_| {}));
    let refused = panic::catch_unwind(|| install(&allow, 0));
    panic::set_hook(hook);
    let refused = refused.expect_err("the install refuses");
    refused
        .downcast_ref::<String>()
        .cloned()
        .unwrap_or_default()
}

/// Returns the calling thread's seccomp filter count. [`closed`] lets
/// `filters` return when the standard library checks the descriptor on drop
/// and the seccomp filter returns `EBADF` for `fcntl(F_GETFD)`.
fn filters() -> u64 {
    let mut status = fs::File::open("/proc/thread-self/status").expect("the status opens");
    let mut bytes = Vec::new();
    let read = io::Read::read_to_end(&mut status, &mut bytes);
    closed(status);
    read.expect("the status reads");
    filter_count(&bytes).expect("the status counts the thread's seccomp filters")
}

/// A listener with no report waiting answers the check of a report's ID
/// with `ENOENT`.
fn listens(listener: &OwnedFd) -> bool {
    listens_at(listener.as_raw_fd())
}

fn listens_at(number: libc::c_int) -> bool {
    let id = 0u64;
    // SAFETY: the kernel reads the one `u64` at `id`, which outlives the
    // call, and takes `number` by value.
    let known = unsafe { libc::ioctl(number, libc::SECCOMP_IOCTL_NOTIF_ID_VALID, &raw const id) };
    known == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ENOENT)
}

fn exited(id: &str, deadline: Duration) -> (Vec<String>, Vec<String>) {
    let child = ExactChild::spawn(id, &[]).expect("the case's child spawns");
    match child.finish(Instant::now() + deadline) {
        Outcome::Failed {
            status,
            stdout,
            stderr,
        } if status.code() == Some(libc::EXIT_FAILURE) => (stdout, stderr),
        other => panic!("{id} ends by the install's exit: {other:?}"),
    }
}

/// The kernel gives a new descriptor the lowest free number, so the listener
/// takes 0 after the child closes descriptor 0.
#[test]
fn a_plain_install_adds_a_filter_and_a_listener_install_returns_its_listener() {
    exact_child::run(
        "seccomp_tests::a_plain_install_adds_a_filter_and_a_listener_install_returns_its_listener",
        CHILD_DEADLINE,
        || {
            let allow = [statement(libc::BPF_RET, 0, libc::SECCOMP_RET_ALLOW)];
            fs::write("/proc/thread-self/comm", b"case\xff").expect("the thread takes a name");
            let before = filters();
            assert!(
                install(&allow, 0).is_none(),
                "a plain install returns no listener"
            );
            assert_eq!(filters(), before + 1, "a plain install adds one filter");
            let listener = install(&allow, LISTENER).expect("a listener install returns one");
            assert!(listens(&listener), "the install returns a listener");
            // The kernel allows one open listener among a thread's filters.
            drop(listener);
            // SAFETY: `close` reads no memory, and the child reads nothing from descriptor 0.
            assert_eq!(
                unsafe { libc::close(0) },
                0,
                "the child closes descriptor 0"
            );
            let lowest = install(&allow, LISTENER).expect("a listener install returns one");
            assert_eq!(lowest.as_raw_fd(), 0, "the listener takes descriptor 0");
            assert!(listens(&lowest), "descriptor 0 is a seccomp listener");
        },
    );
}

/// Descriptor 0 is a listener the child already holds, and the child's last
/// filter returns 0 for each `seccomp` call. The link check passes for that
/// descriptor, so the exit reports the unchanged filter count.
#[test]
fn a_listener_install_exits_where_seccomp_returns_a_listener_the_thread_holds() {
    const ID: &str =
        "seccomp_tests::a_listener_install_exits_where_seccomp_returns_a_listener_the_thread_holds";
    if exact_child::is_child(ID) {
        let allow = answering(&[]);
        // SAFETY: `close` reads no memory, and the child reads nothing from descriptor 0.
        assert_eq!(
            unsafe { libc::close(0) },
            0,
            "the child closes descriptor 0"
        );
        let held = install(&allow, LISTENER).expect("a listener install returns one");
        assert!(
            held.as_raw_fd() == 0 && listens(&held),
            "a listener is descriptor 0"
        );
        let returns_0 = answering(&[(libc::SYS_seccomp, libc::SECCOMP_RET_ERRNO)]);
        install(&returns_0, 0);
        let (op, zero): (libc::c_long, libc::c_long) = (-1, 0);
        // SAFETY: the call passes no address.
        let probed = unsafe { libc::syscall(libc::SYS_seccomp, op, zero, zero, zero, zero, zero) };
        assert_eq!(probed, 0, "the filter answers a refused operation");
        let (count, link) = (filters(), fs::read_link("/proc/thread-self/fd/0"));
        let link = link.expect("descriptor 0 has a link");
        exact_child::report(&format!(
            "reads filters Ok({count}) then Ok({count}), descriptor 0 names Ok({link:?})"
        ));
        install(&allow, LISTENER);
        panic!("the listener install returned");
    }
    let (stdout, stderr) = exited(ID, CHILD_DEADLINE);
    let read = stdout.iter().find_map(|line| line.split_once("reads "));
    let read = read.expect("the child reports the reads it expects").1;
    assert!(stderr.contains(&format!("{PREMISE}: {read}")), "{stderr:?}");
}

#[test]
fn a_listener_install_exits_ahead_of_a_reported_call_where_its_link_read_fails() {
    const ID: &str = "seccomp_tests::a_listener_install_exits_ahead_of_a_reported_call_where_its_link_read_fails";
    if exact_child::is_child(ID) {
        let refused = libc::SECCOMP_RET_ERRNO | libc::EACCES.unsigned_abs();
        let stranding = answering(&[
            (libc::SYS_exit, libc::SECCOMP_RET_USER_NOTIF),
            (libc::SYS_readlinkat, refused),
            #[cfg(target_arch = "x86_64")]
            (libc::SYS_readlink, refused),
        ]);
        install(&stranding, LISTENER);
        panic!("the listener install returned");
    }
    let (_, stderr) = exited(ID, EXIT_DEADLINE);
    let failed = format!("names Err(Os {{ code: {}", libc::EACCES);
    let refusal = stderr.iter().find(|line| line.starts_with(PREMISE));
    assert!(
        refusal.is_some_and(|line| line.contains(&failed)),
        "{stderr:?}"
    );
}

/// The installed filter returns `EIO` for each `read`. The count read
/// after the `seccomp` call fails, and the link read names the new
/// listener.
#[test]
fn a_listener_install_exits_where_its_count_read_behind_the_call_fails() {
    const ID: &str =
        "seccomp_tests::a_listener_install_exits_where_its_count_read_behind_the_call_fails";
    if exact_child::is_child(ID) {
        let refused = libc::SECCOMP_RET_ERRNO | libc::EIO.unsigned_abs();
        install(&answering(&[(libc::SYS_read, refused)]), LISTENER);
        panic!("the listener install returned");
    }
    let (_, stderr) = exited(ID, EXIT_DEADLINE);
    let failed = format!("then Err(Os {{ code: {}", libc::EIO);
    let named = "names Ok(\"anon_inode:seccomp notify\")";
    let refusal = stderr.iter().find(|line| line.starts_with(PREMISE));
    assert!(
        refusal.is_some_and(|line| line.contains(&failed) && line.contains(named)),
        "{stderr:?}"
    );
}

/// The installed filter returns `EIO` for each `read`. The count read
/// after the `seccomp` call fails, and the filter remains active after
/// `install` panics.
#[test]
fn a_plain_install_whose_count_read_behind_the_call_fails_panics_with_both_reads() {
    let (before, refusal, probed) = std::thread::spawn(|| {
        let before = filters();
        let refused = libc::SECCOMP_RET_ERRNO | libc::EIO.unsigned_abs();
        let reads_fail = answering(&[(libc::SYS_read, refused)]);
        let refused = panic::catch_unwind(|| install(&reads_fail, 0))
            .expect_err("the install refuses a count it cannot read");
        let text = refused.downcast_ref::<String>().cloned();
        let probed = fs::read("/proc/thread-self/status").map_err(|error| error.raw_os_error());
        (before, text, probed)
    })
    .join()
    .expect("the case's thread");
    let read = format!("filters Ok({before}) then Err(Os {{ code: {}", libc::EIO);
    let premise = format!("premise: this seccomp call adds one filter: {read}");
    assert!(
        refusal
            .as_deref()
            .is_some_and(|text| text.starts_with(&premise)),
        "{refusal:?}"
    );
    assert_eq!(probed, Err(Some(libc::EIO)), "the filter is in force");
}

#[test]
fn a_count_passes_only_where_it_is_the_earlier_count_plus_one() {
    assert!(added(7, &Ok(8)));
    for after in [0, 6, 7, 9, u64::MAX] {
        assert!(!added(7, &Ok(after)), "7 then {after}");
    }
    assert!(!added(u64::MAX, &Ok(0)), "a count past u64::MAX");
    assert!(
        !added(7, &Err(io::ErrorKind::Other.into())),
        "an unread count"
    );
}

#[test]
fn a_status_read_retries_interrupts_in_a_row_and_takes_at_most_its_bound() {
    let mut calls = 0;
    let apart = status_bytes(|block| {
        calls += 1;
        match calls {
            11 | 22 => {
                block[0] = b'E';
                Ok(1)
            }
            1..=21 => Err(io::ErrorKind::Interrupted.into()),
            _ => Ok(0),
        }
    });
    assert_eq!(apart.ok().as_deref(), Some(&b"EE"[..]));
    let bound = usize::try_from(STATUS_BYTES).expect("the bound fits a usize");
    let mut left = bound;
    let whole = status_bytes(|block| {
        let taken = left.min(block.len());
        left -= taken;
        Ok(taken)
    });
    assert_eq!(whole.map(|bytes| bytes.len()).ok(), Some(bound));
    let mut offered = 0;
    let past = status_bytes(|block| {
        offered += block.len();
        Ok(block.len())
    });
    let past = past
        .map(|bytes| bytes.len())
        .map_err(|error| error.to_string());
    let refusal = format!("the status holds more than {STATUS_BYTES} bytes");
    assert_eq!((past, offered), (Err(refusal), bound + 1));
}

#[test]
fn a_status_read_takes_only_bytes_its_read_wrote_and_refuses_a_count_past_its_slice() {
    let mut calls = 0;
    let stale = status_bytes(|block| {
        calls += 1;
        match calls {
            1 => {
                block[..2].copy_from_slice(b"AB");
                Ok(2)
            }
            2 => Ok(3),
            _ => Ok(0),
        }
    });
    assert_eq!(stale.ok().as_deref(), Some(&b"AB\0\0\0"[..]));
    let past = status_bytes(|block| Ok(block.len() + 1)).map_err(|error| error.to_string());
    assert_eq!(
        past,
        Err("a status read of 4096 bytes returned 4097".to_owned())
    );
    let mut calls = 0;
    let interrupted = status_bytes(|block| {
        calls += 1;
        match calls {
            1..=3 => Err(io::ErrorKind::Interrupted.into()),
            4 => {
                block[..2].copy_from_slice(b"CD");
                Ok(2)
            }
            _ => Ok(0),
        }
    });
    assert_eq!(interrupted.ok().as_deref(), Some(&b"CD"[..]));
    let mut calls = 0;
    let endless = status_bytes(|_| {
        calls += 1;
        Err(io::ErrorKind::Interrupted.into())
    });
    let endless = endless.map_err(|error| error.kind());
    assert_eq!((endless, calls), (Err(io::ErrorKind::Interrupted), 17));
}

#[test]
fn a_flag_word_that_holds_the_listeners_bit_beside_another_is_refused() {
    let flags = LISTENER | libc::SECCOMP_FILTER_FLAG_TSYNC;
    let refused = panic::catch_unwind(|| install(&[], flags)).expect_err("install refuses");
    let text = refused.downcast_ref::<String>().map(String::as_str);
    let refusal = "install takes flags 0 or SECCOMP_FILTER_FLAG_NEW_LISTENER, not 0x9";
    assert_eq!(text, Some(refusal));
}

#[test]
fn a_plain_install_behind_a_filter_that_answers_seccomp_with_0_panics_and_adds_no_filter() {
    let (before, refusal, after) = std::thread::spawn(|| {
        let returns_0 = answering(&[(libc::SYS_seccomp, libc::SECCOMP_RET_ERRNO)]);
        install(&returns_0, 0);
        let before = filters();
        let allow = [statement(libc::BPF_RET, 0, libc::SECCOMP_RET_ALLOW)];
        let refused = panic::catch_unwind(|| install(&allow, 0))
            .expect_err("the install refuses a 0 that adds no filter");
        let text = refused.downcast_ref::<String>().cloned();
        (before, text, filters())
    })
    .join()
    .expect("the case's thread");
    assert_eq!(after, before, "the refused install adds no filter");
    let read = format!("filters Ok({before}) then Ok({before})");
    let premise = format!("premise: this seccomp call adds one filter: {read}");
    assert_eq!(refusal.as_deref(), Some(premise.as_str()));
}

#[test]
fn a_count_is_read_beside_a_name_that_is_no_utf8_and_a_missing_or_malformed_count_is_an_error() {
    let count = |status: &[u8]| filter_count(status).map_err(|error| error.to_string());
    let status = b"Name:\tcase\xff\xfe\nSeccomp:\t2\nSeccomp_filters:\t3\nCpus_allowed:\tff\n";
    assert_eq!(count(status), Ok(3));
    let missing = "the status has no Seccomp_filters field".to_owned();
    assert_eq!(count(b"Name:\tcase\nSeccomp:\t2\n"), Err(missing));
    let malformed = "invalid digit found in string".to_owned();
    assert_eq!(count(b"Seccomp_filters:\tmany\n"), Err(malformed));
}

#[test]
fn a_plain_install_returns_behind_its_own_filter_that_answers_fcntl_with_ebadf() {
    exact_child::run(
        "seccomp_tests::a_plain_install_returns_behind_its_own_filter_that_answers_fcntl_with_ebadf",
        CHILD_DEADLINE,
        || {
            let get_fd_fails = get_fd_fails();
            let before = filters();
            assert!(
                install(&get_fd_fails, 0).is_none(),
                "a plain install returns no listener"
            );
            assert_eq!(filters(), before + 1, "a plain install adds one filter");
            // SAFETY: `F_GETFD` requires only the descriptor and command
            // arguments to `fcntl`.
            let probed = unsafe { libc::fcntl(2, libc::F_GETFD) };
            let error = io::Error::last_os_error().raw_os_error();
            assert_eq!(
                (probed, error),
                (-1, Some(libc::EBADF)),
                "the filter answers F_GETFD"
            );
            // SAFETY: `F_GETFL` requires only the descriptor and command
            // arguments to `fcntl`.
            let flags = unsafe { libc::fcntl(2, libc::F_GETFL) };
            assert!(flags >= 0, "the filter lets F_GETFL through");
        },
    );
}

#[test]
fn a_plain_install_behind_a_filter_that_answers_openat_with_0_refuses_and_leaves_descriptor_0() {
    exact_child::run(
        "seccomp_tests::a_plain_install_behind_a_filter_that_answers_openat_with_0_refuses_and_leaves_descriptor_0",
        CHILD_DEADLINE,
        || {
            let status = fs::File::open("/proc/thread-self/status").expect("the status opens");
            let counted = || {
                let mut bytes = Vec::new();
                io::Seek::rewind(&mut &status).expect("the status rewinds");
                io::Read::read_to_end(&mut &status, &mut bytes).expect("the status reads");
                filter_count(&bytes).expect("the status counts the thread's seccomp filters")
            };
            let mut ends = [0; 2];
            // SAFETY: `pipe2` writes two descriptor numbers into `ends`.
            let made = unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) };
            assert_eq!(made, 0, "the child makes a pipe");
            assert!(
                ends.iter().all(|&end| end > 0),
                "the pipe's ends stand above descriptor 0: {ends:?}"
            );
            let held = b"held";
            // SAFETY: `write` reads `held.len()` bytes of `held`; `dup2` and
            // `close` take descriptor numbers by value.
            let placed = unsafe {
                (
                    libc::write(ends[1], held.as_ptr().cast(), held.len()),
                    libc::dup2(ends[0], 0),
                    libc::close(ends[0]),
                    libc::close(ends[1]),
                )
            };
            assert_eq!(placed, (4, 0, 0, 0), "descriptor 0 holds the pipe");
            let returns_0 = opens_return_0();
            install(&returns_0, 0);
            let before = counted();
            let text = refusal();
            let premise = "premise: this thread reads its filter count ahead of the install";
            let unowned = "the status open returned 0, which names no regular file of procfs";
            assert!(
                text.starts_with(premise) && text.contains(unowned),
                "{text}"
            );
            let mut read = [0u8; 8];
            // SAFETY: `read` writes at most `read.len()` bytes into `read`.
            let got = unsafe { libc::read(0, read.as_mut_ptr().cast(), read.len()) };
            assert_eq!(got, 4, "descriptor 0 still reads the pipe");
            assert_eq!(&read[..4], held, "descriptor 0 still reads the pipe");
            assert_eq!(counted(), before, "the refused install adds no filter");
        },
    );
}

/// The returned filter answers `fcntl` with `EBADF` when its command is
/// `F_GETFD` and allows every other call.
fn get_fd_fails() -> [libc::sock_filter; 6] {
    let refused = libc::SECCOMP_RET_ERRNO | libc::EBADF.unsigned_abs();
    let fcntl = u32::try_from(libc::SYS_fcntl).expect("a system call's number fits 32 bits");
    let low = if cfg!(target_endian = "big") { 4 } else { 0 };
    let command = std::mem::offset_of!(libc::seccomp_data, args) + 8 + low;
    let command = u32::try_from(command).expect("an offset in seccomp_data fits 32 bits");
    let get_fd = u32::try_from(libc::F_GETFD).expect("F_GETFD fits 32 bits");
    [
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0),
        statement(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, 3, fcntl),
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, command),
        statement(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, 1, get_fd),
        statement(libc::BPF_RET, 0, refused),
        statement(libc::BPF_RET, 0, libc::SECCOMP_RET_ALLOW),
    ]
}

#[test]
fn a_plain_install_behind_a_filter_that_answers_f_getfd_with_ebadf_adds_its_filter() {
    exact_child::run(
        "seccomp_tests::a_plain_install_behind_a_filter_that_answers_f_getfd_with_ebadf_adds_its_filter",
        CHILD_DEADLINE,
        || {
            install(&get_fd_fails(), 0);
            let before = filters();
            let allow = [statement(libc::BPF_RET, 0, libc::SECCOMP_RET_ALLOW)];
            assert!(
                install(&allow, 0).is_none(),
                "a plain install returns no listener"
            );
            assert_eq!(filters(), before + 1, "a plain install adds one filter");
        },
    );
}

#[test]
fn a_plain_install_whose_two_status_opens_return_one_number_refuses_and_leaves_it_open() {
    exact_child::run(
        "seccomp_tests::a_plain_install_whose_two_status_opens_return_one_number_refuses_and_leaves_it_open",
        CHILD_DEADLINE,
        || {
            let status = fs::File::open("/proc/thread-self/status").expect("the status opens");
            placed_at_0(&status);
            let counted = || {
                let mut bytes = Vec::new();
                io::Seek::rewind(&mut &status).expect("the status rewinds");
                io::Read::read_to_end(&mut &status, &mut bytes).expect("the status reads");
                filter_count(&bytes).expect("the status counts the thread's seccomp filters")
            };
            let returns_0 = opens_return_0();
            install(&returns_0, 0);
            let before = counted();
            let text = refusal();
            let premise = "premise: this thread reads its filter count ahead of the install: both status opens returned 0";
            assert_eq!(text, premise);
            let identity = |number: libc::c_int| {
                // SAFETY: `stat` holds integers alone, so all-zero bytes are
                // a value of it.
                let mut read: libc::stat = unsafe { std::mem::zeroed() };
                // SAFETY: `fstat` takes `number` by value, and on success it
                // writes one `stat` into `read`, storage sized for it.
                let done = unsafe { libc::fstat(number, &raw mut read) };
                (done == 0).then_some((read.st_dev, read.st_ino))
            };
            let (zero, held) = (identity(0), identity(status.as_raw_fd()));
            assert!(
                held.is_some() && zero == held,
                "descriptor 0 still names the held status file: {zero:?} and {held:?}"
            );
            assert_eq!(counted(), before, "the refused install adds no filter");
        },
    );
}

fn placed_at_0(held: &fs::File) {
    // SAFETY: `held` keeps the source descriptor open throughout the `dup2`
    // call.
    let placed = unsafe { libc::dup2(held.as_raw_fd(), 0) };
    assert_eq!(placed, 0, "descriptor 0 names the held file");
}

#[test]
fn a_plain_install_refuses_a_status_number_that_names_a_file_outside_procfs_or_a_procfs_directory()
{
    exact_child::run(
        "seccomp_tests::a_plain_install_refuses_a_status_number_that_names_a_file_outside_procfs_or_a_procfs_directory",
        CHILD_DEADLINE,
        || {
            let status = fs::File::open("/proc/thread-self/status").expect("the status opens");
            let counted = || {
                let mut bytes = Vec::new();
                io::Seek::rewind(&mut &status).expect("the status rewinds");
                io::Read::read_to_end(&mut &status, &mut bytes).expect("the status reads");
                filter_count(&bytes).expect("the status counts the thread's seccomp filters")
            };
            let executable = std::env::current_exe().expect("the test executable has a path");
            let outside = fs::File::open(executable).expect("the test executable opens");
            let directory = fs::File::open("/proc/thread-self").expect("the directory opens");
            let identity = |status: fs::Metadata| (status.dev(), status.ino());
            let returns_0 = opens_return_0();
            install(&returns_0, 0);
            let before = counted();
            let kinds = [
                (&outside, "a regular file outside procfs"),
                (&directory, "a procfs directory"),
            ];
            for (held, kind) in kinds {
                placed_at_0(held);
                let text = refusal();
                let premise = "premise: this thread reads its filter count ahead of the install";
                let unowned = "the status open returned 0, which names no regular file of procfs";
                assert!(
                    text.starts_with(premise) && text.contains(unowned),
                    "{kind}: {text}"
                );
                let zero = fs::metadata("/proc/thread-self/fd/0").map(identity).ok();
                let kept = held.metadata().map(identity).ok();
                assert!(
                    kept.is_some() && zero == kept,
                    "descriptor 0 still names {kind}: {zero:?} and {kept:?}"
                );
            }
            assert_eq!(counted(), before, "the refused installs add no filter");
        },
    );
}

/// The listener answers the install's first count `read` with a status
/// line and a byte count one greater than the length the `read` offered.
#[test]
fn a_plain_install_whose_count_read_answers_past_its_buffer_refuses_and_adds_no_filter() {
    exact_child::run(
        "seccomp_tests::a_plain_install_whose_count_read_answers_past_its_buffer_refuses_and_adds_no_filter",
        CHILD_DEADLINE,
        || {
            let (text, filtered, offered) = std::thread::scope(|scope| {
                let (give, take) = mpsc::channel();
                let answers = scope.spawn(move || answer_reads(&take));
                let case = scope.spawn(move || {
                    let before = filters();
                    let listener = listening(&answering_reads());
                    give.send(listener)
                        .expect("the answering thread takes the listener");
                    let allow = [statement(libc::BPF_RET, 0, libc::SECCOMP_RET_ALLOW)];
                    let refused = panic::catch_unwind(|| install(&allow, 0))
                        .expect_err("the install refuses a count past its buffer");
                    let text = refused
                        .downcast_ref::<String>()
                        .cloned()
                        .unwrap_or_default();
                    (text, (before, filters()))
                });
                let (text, filtered) = case.join().expect("the case's thread");
                (
                    text,
                    filtered,
                    answers.join().expect("the answering thread"),
                )
            });
            let Ok(Some(offered)) = offered else {
                panic!("the listener answers the install's read: {offered:?}");
            };
            let premise = "premise: this thread reads its filter count ahead of the install";
            let refusal = format!("a status read of {offered} bytes returned {}", offered + 1);
            assert!(
                text.starts_with(premise) && text.contains(&refusal),
                "{text}"
            );
            let (before, after) = filtered;
            assert_eq!(after, before + 1, "the listener's filter alone is added");
        },
    );
}

/// A filter that reports each `read` to its listener and allows every
/// other call.
fn answering_reads() -> Vec<libc::sock_filter> {
    answering(&[(libc::SYS_read, libc::SECCOMP_RET_USER_NOTIF)])
}

fn listening(filter: &[libc::sock_filter]) -> OwnedFd {
    let program = libc::sock_fprog {
        len: u16::try_from(filter.len()).expect("a filter's statements fit a u16 count"),
        filter: filter.as_ptr().cast_mut(),
    };
    let (set, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
    // SAFETY: `PR_SET_NO_NEW_PRIVS` reads no memory and takes its operands
    // by value.
    let unprivileged =
        unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, set, unused, unused, unused) };
    assert_eq!(unprivileged, 0, "premise: this thread sets no_new_privs");
    let mode: libc::c_long = libc::SECCOMP_SET_MODE_FILTER.into();
    let flags = libc::c_long::try_from(LISTENER).expect("the listener flag fits a long");
    let address = (&raw const program) as usize as libc::c_long;
    // SAFETY: `program` and the statements it points at live through the
    // call, during which the kernel reads and copies both.
    let installed = unsafe { libc::syscall(libc::SYS_seccomp, mode, flags, address, 0, 0, 0) };
    let number = libc::c_int::try_from(installed).expect("a listener number fits an int");
    let link = link_of(number);
    let notifies = link
        .as_ref()
        .is_ok_and(|link| link.as_os_str() == "anon_inode:seccomp notify");
    assert!(
        number >= 0 && notifies && listens_at(number),
        "premise: the filter installs with a listener: {number} names {link:?}"
    );
    // SAFETY: `seccomp` returned `number` as a newly owned listener
    // descriptor.
    unsafe { OwnedFd::from_raw_fd(number) }
}

/// Answers reports from the listener received through `take` until no
/// filtered thread is left, and returns the byte count the first `read`
/// offered. `answer_reads` writes a status line into that buffer and
/// reports one more byte than requested; each later `read` runs as made.
/// `answer_reads` returns an error if the listener reports a syscall other
/// than `read`, or if neither a report nor the hang-up arrives within
/// [`EXIT_DEADLINE`].
fn answer_reads(take: &Receiver<OwnedFd>) -> Result<Option<u64>, String> {
    let listener = take
        .recv_timeout(CHILD_DEADLINE)
        .map_err(|error| format!("no listener reaches the answers: {error}"))?;
    let memory = fs::OpenOptions::new()
        .write(true)
        .open("/proc/self/mem")
        .map_err(|error| format!("the process memory opens: {error}"))?;
    let wait = libc::c_int::try_from(EXIT_DEADLINE.as_millis()).expect("the bound fits an int");
    let mut offered = None;
    loop {
        let mut ready = libc::pollfd {
            fd: listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `ready` provides storage for one `pollfd` through the call.
        match unsafe { libc::poll(&raw mut ready, 1, wait) } {
            1 => {}
            0 => return Err("the listener reports nothing inside its bound".to_owned()),
            _ => return Err(format!("the poll fails: {}", io::Error::last_os_error())),
        }
        if ready.revents & libc::POLLIN == 0 {
            return Ok(offered);
        }
        // SAFETY: all-zero bytes form a valid report, which the kernel fills.
        let mut report: libc::seccomp_notif = unsafe { std::mem::zeroed() };
        // SAFETY: `report` is writable storage for one report.
        let received = unsafe {
            libc::ioctl(
                listener.as_raw_fd(),
                libc::SECCOMP_IOCTL_NOTIF_RECV,
                &raw mut report,
            )
        };
        if received != 0 {
            return Err(format!("no report arrives: {}", io::Error::last_os_error()));
        }
        if libc::c_long::from(report.data.nr) != libc::SYS_read {
            return Err(format!("the listener reports call {}", report.data.nr));
        }
        let mut reply = libc::seccomp_notif_resp {
            id: report.id,
            val: 0,
            error: 0,
            flags: u32::from(u8::try_from(libc::SECCOMP_USER_NOTIF_FLAG_CONTINUE).unwrap()),
        };
        if offered.is_none() {
            let room = report.data.args[2];
            let line = b"Seccomp_filters:\t0\n";
            let written = usize::try_from(room).map_or(line.len(), |room| room.min(line.len()));
            memory
                .write_at(&line[..written], report.data.args[1])
                .map_err(|error| format!("the reported buffer takes no line: {error}"))?;
            reply.flags = 0;
            reply.val = i64::try_from(room + 1).map_err(|error| error.to_string())?;
            offered = Some(room);
        }
        // SAFETY: `reply` is one valid reply that lives through the call.
        let sent = unsafe {
            libc::ioctl(
                listener.as_raw_fd(),
                libc::SECCOMP_IOCTL_NOTIF_SEND,
                &raw const reply,
            )
        };
        if sent != 0 {
            return Err(format!(
                "the reply is refused: {}",
                io::Error::last_os_error()
            ));
        }
    }
}
