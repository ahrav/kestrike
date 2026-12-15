//! Each case runs in a child process, because a set latch and an installed callback last for the life of their process.

use std::time::Duration;

use super::HeldLog;
use crate::native::{EnvError, Environment, refused_pre_init};

const CHILD: Duration = Duration::from_secs(120);

const TOLD: &str = "*ERROR*: Failed to parse transport ID\n";

fn refused_parse() -> bool {
    let mut id = spdk_sys::spdk_nvme_transport_id::default();
    // SAFETY: `id` is a writable transport ID, and the text is NUL-terminated and outlives the call.
    unsafe { spdk_sys::spdk_nvme_transport_id_parse(&raw mut id, c"traddr".as_ptr()) != 0 }
}

fn taken() -> (String, u64) {
    let (mut part, mut refused) = (vec![0u8; 65536], 0u64);
    // SAFETY: `part` is writable for its length and `refused` for one count.
    let taken = unsafe {
        spdk_sys::spdk_sys_log_take(part.as_mut_ptr().cast(), part.len(), &raw mut refused)
    };
    (
        String::from_utf8_lossy(&part[..taken]).into_owned(),
        refused,
    )
}

/// `HeldLog::begin_at` returns `None` when the latch becomes set between the caller's clear reading and the first callback installation attempt.
#[test]
fn a_latch_set_between_a_hold_s_read_and_its_install_gives_no_hold() {
    let id = concat!(
        "storage::device::spdk::hardware_tests::cell::binding::held_log::tests::",
        "a_latch_set_between_a_hold_s_read_and_its_install_gives_no_hold",
    );
    crate::exact_child::run(id, CHILD, || {
        let read = Environment::latched();
        assert!(!read, "premise: the child starts with the latch clear");
        let refused = refused_pre_init();
        assert!(
            matches!(refused, Some(EnvError::PreInit(_))),
            "premise: the attempt ends at its pre-init hook: {refused:?}"
        );
        assert!(Environment::latched(), "premise: the attempt set the latch");
        // SAFETY: this thread is the child's one caller of SPDK.
        let late = unsafe { HeldLog::begin_at(read) };
        assert!(late.is_none(), "a hold installed behind the set latch");
        // SAFETY: this thread is the child's one caller of SPDK.
        let later = unsafe { HeldLog::begin() };
        assert!(later.is_none(), "a later hold installed behind the latch");
        assert!(refused_parse(), "premise: the parse logs its refusal");
        assert_eq!(taken(), (String::new(), 0), "a refused hold held a line");
    });
}

/// The first install sets SPDK's log callback and DPDK's log stream. `EXCLUDED` covers logging and calls that access either value, including EAL initialization and cleanup.
const EXCLUDED: [&str; 8] = [
    "SPDK and DPDK logging",
    "`spdk_log_open`",
    "`spdk_log_open_ext`",
    "`spdk_log_close`",
    "`rte_openlog_stream`",
    "`rte_log_get_stream`",
    "`rte_eal_init`",
    "`rte_eal_cleanup`",
];

/// A caller keeps away the calls that the Safety sections name, so each section must name every call that races the first install.
#[test]
fn the_install_s_safety_sections_name_each_call_on_the_two_log_values_it_sets() {
    let source = include_str!("held_log.rs");
    let sections: Vec<&str> = source
        .split("    /// # Safety\n")
        .skip(1)
        .map(|rest| &rest[..rest.find("    pub(crate) unsafe fn ").unwrap()])
        .collect();
    assert_eq!(
        sections.len(),
        2,
        "the Safety sections of `begin` and `begin_at`"
    );
    for section in sections {
        let missing: Vec<&str> = EXCLUDED
            .into_iter()
            .filter(|call| !section.contains(call))
            .collect();
        assert_eq!(missing, Vec::<&str>::new(), "{section}");
    }
}

/// `HeldLog::begin` returns a hold while the latch is set when an earlier hold installed the callback, and that hold keeps SPDK's error lines in the shim's buffer.
#[test]
fn a_hold_begins_under_the_set_latch_once_a_hold_has_installed_the_callback() {
    let id = concat!(
        "storage::device::spdk::hardware_tests::cell::binding::held_log::tests::",
        "a_hold_begins_under_the_set_latch_once_a_hold_has_installed_the_callback",
    );
    crate::exact_child::run(id, CHILD, || {
        // SAFETY: this thread is the child's one caller of SPDK.
        let first = unsafe { HeldLog::begin() };
        assert!(first.is_some(), "premise: the first hold installs");
        drop(first);
        let refused = refused_pre_init();
        assert!(
            matches!(refused, Some(EnvError::PreInit(_))),
            "premise: the attempt ends at its pre-init hook: {refused:?}"
        );
        assert!(Environment::latched(), "premise: the attempt set the latch");
        // SAFETY: this thread is the child's one caller of SPDK.
        let held = unsafe { HeldLog::begin() };
        assert!(held.is_some(), "a hold behind the install was refused");
        assert!(refused_parse(), "premise: the parse logs its refusal");
        let (lines, _) = taken();
        assert!(lines.ends_with(TOLD), "the hold kept {lines:?}");
    });
}

#[test]
fn a_hold_the_latch_refuses_leaves_the_live_flag_clear_and_a_live_hold_refuses_a_second() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let flags = (AtomicBool::new(false), AtomicBool::new(false));
    let (live, installed) = (&flags.0, &flags.1);
    let read = || {
        (
            live.load(Ordering::Acquire),
            installed.load(Ordering::Acquire),
        )
    };
    let holds = std::cell::Cell::new(0);
    let hold = || {
        holds.set(holds.get() + 1);
        true
    };
    let unlocked = |_: &mut dyn FnMut()| -> bool { panic!("the hold took the lock") };
    let admitted = |install: &mut dyn FnMut()| {
        install();
        true
    };

    assert!(!super::entered((live, installed), true, unlocked, hold));
    let refused = |_: &mut dyn FnMut()| {
        assert_eq!(read(), (false, false), "the flags at the lock's refusal");
        false
    };
    assert!(!super::entered((live, installed), false, refused, hold));
    assert_eq!((read(), holds.get()), ((false, false), 0));

    assert!(super::entered((live, installed), false, admitted, hold));
    assert_eq!((read(), holds.get()), ((true, true), 1));
    assert!(!super::entered((live, installed), true, unlocked, hold));
    assert!(!super::entered((live, installed), false, unlocked, hold));
    assert_eq!((read(), holds.get()), ((true, true), 1));

    live.store(false, Ordering::Release);
    assert!(super::entered((live, installed), true, unlocked, hold));
    assert_eq!((read(), holds.get()), ((true, true), 2));

    installed.store(false, Ordering::Release);
    assert!(!super::entered((live, installed), false, admitted, hold));
    assert_eq!((read(), holds.get()), ((true, false), 2));

    live.store(false, Ordering::Release);
    let raced = |_: &mut dyn FnMut()| {
        installed.store(true, Ordering::Release);
        false
    };
    assert!(super::entered((live, installed), false, raced, hold));
    assert_eq!((read(), holds.get()), ((true, true), 3));
}

#[test]
fn a_hold_the_shim_refuses_is_a_refused_entry_that_leaves_the_live_flag_clear() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let flags = (AtomicBool::new(false), AtomicBool::new(false));
    let (live, installed) = (&flags.0, &flags.1);
    let read = || {
        (
            live.load(Ordering::Acquire),
            installed.load(Ordering::Acquire),
        )
    };
    let asked = std::cell::Cell::new(0);
    let refused = || {
        asked.set(asked.get() + 1);
        false
    };
    let admitted = |install: &mut dyn FnMut()| {
        install();
        true
    };
    let unlocked = |_: &mut dyn FnMut()| -> bool { panic!("the hold took the lock") };

    assert!(!super::entered((live, installed), false, admitted, refused));
    assert_eq!(
        (read(), asked.get()),
        ((false, false), 1),
        "the install's hold"
    );
    installed.store(true, Ordering::Release);
    assert!(!super::entered((live, installed), false, unlocked, refused));
    assert_eq!((read(), asked.get()), ((false, true), 2), "a later hold");
    assert!(super::entered((live, installed), true, unlocked, || true));
    assert_eq!(read(), (true, true), "a hold behind the refusals");
}

fn dpdk_wrote(text: &str) {
    let text = std::ffi::CString::new(text).unwrap();
    // SAFETY: DPDK's log stream is open, and `text` is NUL-terminated and outlives both calls.
    unsafe {
        let stream = spdk_sys::rte_log_get_stream().cast::<libc::FILE>();
        libc::fputs(text.as_ptr(), stream);
        libc::fflush(stream);
    }
}

struct Rejecting;

impl std::io::Write for Rejecting {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Err(std::io::ErrorKind::BrokenPipe.into())
    }
}

#[test]
fn the_drain_ends_an_unterminated_last_line_ahead_of_its_count_and_empties_the_buffer_on_a_refused_write()
 {
    let id = concat!(
        "storage::device::spdk::hardware_tests::cell::binding::held_log::tests::",
        "the_drain_ends_an_unterminated_last_line_ahead_of_its_count_and_empties_the_buffer_on_a_refused_write",
    );
    crate::exact_child::run(id, CHILD, || {
        // SAFETY: this thread is the child's one caller of SPDK.
        let held = unsafe { HeldLog::begin() };
        assert!(held.is_some(), "premise: the hold begins");
        let mut out = Vec::new();
        dpdk_wrote("whole\npartial");
        super::drained(&mut out);
        assert_eq!(out, b"whole\npartial", "a drain with no refused line");

        let line = format!("{}\n", "y".repeat(999));
        (0..65).for_each(|_| dpdk_wrote(&line));
        dpdk_wrote("partial");
        dpdk_wrote(&format!("{}\n", "z".repeat(599)));
        out.clear();
        super::drained(&mut out);
        let counted = "y\npartial\ncell: the held log's buffer refused 1 lines\n";
        assert_eq!(out.len(), 65_000 + counted.len() - 2);
        assert!(out.ends_with(counted.as_bytes()), "the drain's end");

        assert!(refused_parse(), "premise: the parse logs its refusal");
        super::drained(&mut Rejecting);
        assert_eq!(taken(), (String::new(), 0), "a refused write's drain");
    });
}

fn read_until(reader: &std::io::PipeReader, end: &str, limit: Duration) -> String {
    use std::io::Read;
    use std::os::fd::AsRawFd;
    let (began, mut seen) = (std::time::Instant::now(), Vec::new());
    while !seen.ends_with(end.as_bytes()) {
        let left = limit.saturating_sub(began.elapsed());
        let mut ready = libc::pollfd {
            fd: reader.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let wait = i32::try_from(left.as_millis()).unwrap_or(i32::MAX);
        // SAFETY: `ready` is one writable `pollfd` of an open descriptor.
        if left.is_zero() || unsafe { libc::poll(&raw mut ready, 1, wait) } < 1 {
            break;
        }
        let mut part = [0u8; 4096];
        match (&*reader).read(&mut part) {
            Ok(read) if read > 0 => seen.extend_from_slice(&part[..read]),
            _ => break,
        }
    }
    String::from_utf8_lossy(&seen).into_owned()
}

#[test]
fn the_stop_mark_s_hold_writes_the_held_lines_aside_while_it_writes_the_mark_again() {
    use std::os::fd::AsRawFd;
    let id = concat!(
        "storage::device::spdk::hardware_tests::cell::binding::held_log::tests::",
        "the_stop_mark_s_hold_writes_the_held_lines_aside_while_it_writes_the_mark_again",
    );
    crate::exact_child::run(id, CHILD, || {
        let scratch = super::super::super::owner_tests::Scratch::new();
        let state = scratch.path().join("state");
        super::super::super::owner_tests::private(&state);
        let marker = state.join("cell-unstopped");
        std::fs::create_dir(&marker).unwrap();
        let (reader, writer) = std::io::pipe().unwrap();
        // SAFETY: both descriptors are open.
        let kept = unsafe {
            let kept = libc::dup(2);
            assert!(kept > 2 && libc::dup2(writer.as_raw_fd(), 2) == 2);
            kept
        };
        drop(writer);
        // SAFETY: this thread is the child's one caller of SPDK.
        let held = unsafe { HeldLog::begin() };
        let logged = held.is_some() && refused_parse();
        let mut seen = None;
        let pause = || {
            seen = Some(read_until(&reader, TOLD, Duration::from_secs(10)));
            std::fs::remove_dir(&marker).unwrap();
        };
        let boot = || Some(super::super::BOOT.to_owned());
        super::super::super::measure::mark_written(&state, boot, pause);
        let later = refused_parse();
        drop(held);
        let rest = read_until(&reader, TOLD, Duration::from_secs(10));
        // SAFETY: `kept` is the open copy of the child's standard error.
        unsafe {
            assert!(libc::dup2(kept, 2) == 2 && libc::close(kept) == 0);
        }
        assert!(logged && later, "premise: a hold and two refused parses");
        let seen = seen.expect("the mark's first write fails");
        assert!(
            seen.ends_with(TOLD),
            "the lines at the first pause: {seen:?}"
        );
        assert_eq!(seen.lines().count(), 2, "{seen:?}");
        assert!(rest.ends_with(TOLD), "the lines behind the hold: {rest:?}");
        assert_eq!(rest.lines().count(), 3, "{rest:?}");
        assert!(rest.starts_with("cell-unstopped: "), "{rest:?}");
        let mark = std::fs::read(&marker).unwrap();
        assert_eq!(mark, super::super::BOOT.as_bytes());
    });
}

#[test]
fn a_second_thread_s_hold_is_refused_under_a_live_hold_that_keeps_the_lines_of_both_threads() {
    let id = concat!(
        "storage::device::spdk::hardware_tests::cell::binding::held_log::tests::",
        "a_second_thread_s_hold_is_refused_under_a_live_hold_that_keeps_the_lines_of_both_threads",
    );
    crate::exact_child::run(id, CHILD, || {
        // SAFETY: this thread is the child's one caller of SPDK.
        let first = unsafe { HeldLog::begin() };
        assert!(first.is_some(), "premise: the first hold installs");
        let second = std::thread::spawn(|| {
            // SAFETY: The first hold installed the log callback before this thread started.
            let second = unsafe { HeldLog::begin() };
            (second.is_none(), refused_parse())
        });
        assert_eq!(second.join().unwrap(), (true, true), "the second thread");
        assert!(refused_parse(), "premise: the parse logs its refusal");
        let (lines, refused) = taken();
        assert_eq!((lines.lines().count(), refused), (4, 0), "{lines:?}");
        assert_eq!(lines.matches(TOLD).count(), 2, "{lines:?}");
        drop(first);
        let later = std::thread::spawn(|| {
            // SAFETY: The first hold installed the log callback before this thread started.
            let later = unsafe { HeldLog::begin() };
            let logged = refused_parse();
            (later.is_some(), logged, taken())
        });
        let (given, logged, (lines, refused)) = later.join().unwrap();
        assert!(given && logged, "a hold behind the first hold's drop");
        assert_eq!((lines.lines().count(), refused), (2, 0), "{lines:?}");
        assert!(lines.ends_with(TOLD), "{lines:?}");
    });
}

const STALLED_FORWARD: &str = "KESTRIKE_CELL_CASE_STALLED_FORWARD";

const FORWARDED: &str = "a DPDK line outside a hold\n";

const AFTER: &str = "a DPDK line behind a refused hold\n";

/// A `SYS_write` sample with fd 2 identifies the forwarding thread's stderr write.
fn waits_in_write(tid: libc::pid_t, limit: Duration) -> bool {
    let (began, path) = (
        std::time::Instant::now(),
        format!("/proc/self/task/{tid}/syscall"),
    );
    let write = format!("{} 0x2 ", libc::SYS_write);
    while began.elapsed() < limit {
        if std::fs::read_to_string(&path).is_ok_and(|call| call.starts_with(&write)) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

fn stalled_forward_child(root: &std::path::Path) {
    let put = |name: &str, text: &str| {
        super::super::super::owner_tests::put(&root.join(name), text.as_bytes()).unwrap();
    };
    put("held", "");
    // SAFETY: this thread is the child's one caller of SPDK.
    let first = unsafe { HeldLog::begin() };
    if first.is_none() {
        return put("answer", "uninstalled");
    }
    drop(first);
    let (sent, tid) = std::sync::mpsc::channel();
    let forward = std::thread::spawn(move || {
        // SAFETY: `gettid` reads the calling thread's identity.
        let _ = sent.send(unsafe { libc::gettid() });
        dpdk_wrote(FORWARDED);
    });
    let tid = tid.recv_timeout(Duration::from_secs(10));
    let waits = tid.is_ok_and(|tid| waits_in_write(tid, Duration::from_secs(10)));
    // SAFETY: This `HeldLog::begin` call uses the callback and stream that the first hold installed before `forward` started.
    let asked = unsafe { HeldLog::begin() };
    let answer = match (waits, asked.is_some()) {
        (false, _) => "unstalled",
        (true, true) => "given",
        (true, false) => "refused",
    };
    put("answer", answer);
    drop(asked);
    let joined = forward.join().is_ok();
    dpdk_wrote(AFTER);
    let unheld = taken() == (String::new(), 0);
    // SAFETY: `forward` has ended, and this thread is the child's one caller of SPDK.
    let later = unsafe { HeldLog::begin() }.is_some();
    put("ended", &format!("{joined} {unheld} {later}"));
}

/// The parent waits for `refused` before draining stderr, so the child must answer while the forwarding write is still blocked.
#[test]
fn a_hold_asked_while_a_dpdk_line_outside_a_hold_waits_on_a_full_error_stream_is_refused() {
    use super::super::super::commands_tests::{stalled, stalled_child_root};
    if let Some(root) = stalled_child_root(STALLED_FORWARD) {
        return stalled_forward_child(&root);
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::binding::held_log::tests::",
        "a_hold_asked_while_a_dpdk_line_outside_a_hold_waits_on_a_full_error_stream_is_refused",
    );
    let scratch = super::super::super::owner_tests::Scratch::new();
    let root = scratch.path();
    let read = |name: &str| super::super::super::state::read(root, name);
    let take = || match read("answer")?.as_deref() {
        Some("refused") => Ok(()),
        answer => Err(std::io::Error::other(format!(
            "the hold's answer: {answer:?}"
        ))),
    };
    let env = (STALLED_FORWARD, root);
    let (text, ended) = stalled(case, env, take);
    assert!(ended.success(), "{ended}");
    assert_eq!(
        text,
        format!("{FORWARDED}{AFTER}"),
        "the child's error stream behind the filler"
    );
    let behind = read("ended").unwrap();
    let behind = behind.as_deref();
    assert_eq!(
        behind,
        Some("true true true"),
        "the forward's end, the unheld line behind the refusal and a later hold"
    );
}
