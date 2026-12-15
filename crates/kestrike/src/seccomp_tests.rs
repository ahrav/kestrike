use std::fs;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::panic;
use std::time::{Duration, Instant};

use crate::exact_child::{self, ExactChild, Outcome};
use crate::seccomp::{filter_count, install};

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

fn filters() -> u64 {
    let status = fs::read("/proc/thread-self/status").expect("the status reads");
    filter_count(&status).expect("the status counts the thread's seccomp filters")
}

/// A listener with no report waiting answers the check of a report's ID
/// with `ENOENT`.
fn listens(listener: &OwnedFd) -> bool {
    let id = 0u64;
    // SAFETY: the kernel reads the one `u64` at `id`, which outlives the call.
    let known = unsafe {
        libc::ioctl(
            listener.as_raw_fd(),
            libc::SECCOMP_IOCTL_NOTIF_ID_VALID,
            &raw const id,
        )
    };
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
            let returns_0 = answering(&[(libc::SYS_openat, libc::SECCOMP_RET_ERRNO)]);
            install(&returns_0, 0);
            let before = counted();
            let allow = [statement(libc::BPF_RET, 0, libc::SECCOMP_RET_ALLOW)];
            let refused = panic::catch_unwind(|| install(&allow, 0))
                .expect_err("the install refuses a status that names no procfs file");
            let text = refused
                .downcast_ref::<String>()
                .cloned()
                .unwrap_or_default();
            let premise = "premise: this thread reads its filter count ahead of the install";
            assert!(text.starts_with(premise), "{text}");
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
            // SAFETY: `dup2` takes descriptor numbers by value.
            let placed = unsafe { libc::dup2(status.as_raw_fd(), 0) };
            assert_eq!(placed, 0, "descriptor 0 names the thread's status");
            let counted = || {
                let mut bytes = Vec::new();
                io::Seek::rewind(&mut &status).expect("the status rewinds");
                io::Read::read_to_end(&mut &status, &mut bytes).expect("the status reads");
                filter_count(&bytes).expect("the status counts the thread's seccomp filters")
            };
            let returns_0 = answering(&[(libc::SYS_openat, libc::SECCOMP_RET_ERRNO)]);
            install(&returns_0, 0);
            let before = counted();
            let allow = [statement(libc::BPF_RET, 0, libc::SECCOMP_RET_ALLOW)];
            let refused = panic::catch_unwind(|| install(&allow, 0))
                .expect_err("the install refuses two opens that return one number");
            let text = refused
                .downcast_ref::<String>()
                .cloned()
                .unwrap_or_default();
            let premise = "premise: this thread reads its filter count ahead of the install: both status opens returned 0";
            assert_eq!(text, premise);
            // SAFETY: `F_GETFD` requires only the descriptor and command
            // arguments to `fcntl`.
            let open = unsafe { libc::fcntl(0, libc::F_GETFD) };
            assert!(open >= 0, "descriptor 0 stays open");
            assert_eq!(counted(), before, "the refused install adds no filter");
        },
    );
}
