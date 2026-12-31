//! A shell forks the writing child, so the child's `ru_maxrss` starts from the shell's image.
//! The handler reports a peak at least as high as the child's pre-exit `ru_maxrss` sample, and
//! the child's `VmHWM` sample shows the 64 MiB it held.

use std::ffi::{CString, OsStr};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::unix::{ffi::OsStrExt, fs::OpenOptionsExt};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use crate::bind::tool_tests::refuse;
use crate::bind::{Word, raw};
use crate::exact_child::{self, ExactChild, Outcome, credited, entered};
use crate::own_peak::{LINE_MAX, line, process_id, sent, shielded};
use crate::scratch::own_dir;

const CHILD: &str = "own_peak_tests::only_a_child_of_the_named_runner_writes_its_peak_and_the_kernel_s_mark_bounds_it";
const DEADLINE: Duration = Duration::from_secs(60);
const HELD: usize = 64 << 20;
const REPORT: &str = "high water ";
const EARLIER: &str = "earlier peak ";
const OWN: &str = "own peak ";
const LIMITED: &str = "KESTRIKE_OWN_PEAK_FILE_SIZE_LIMIT";
const LARGER: &str = "KESTRIKE_OWN_PEAK_LARGER_CHILD";
const WAITED: &str = "waited peak ";
const WINDOW: u64 = 32 << 10;

fn peak_kib(who: libc::c_int) -> u64 {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: `getrusage` writes one `rusage` through a pointer to `usage`.
    assert_eq!(unsafe { libc::getrusage(who, usage.as_mut_ptr()) }, 0);
    // SAFETY: `getrusage` returned 0, so it filled `usage`.
    u64::try_from(unsafe { usage.assume_init() }.ru_maxrss).expect("a count of KiB")
}

fn own_kib() -> u64 {
    peak_kib(libc::RUSAGE_SELF)
}

fn file_size_limit(soft: libc::rlim_t) {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is a valid `rlimit`, which `getrlimit` fills before `setrlimit` reads it.
    unsafe {
        assert_eq!(libc::getrlimit(libc::RLIMIT_FSIZE, &raw mut limit), 0);
        limit.rlim_cur = soft;
        assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &raw const limit), 0);
    }
}

/// `masked` calls `rt_sigprocmask` directly, because glibc's wrappers remove signals 32 and 33
/// from a set the caller gives. It returns the calling thread's previous mask.
fn masked(how: libc::c_int, set: Option<u64>) -> u64 {
    let mut had = 0u64;
    let set = set
        .as_ref()
        .map_or(0, |set| std::ptr::from_ref(set).expose_provenance());
    let words = [
        Word::from(how),
        set as Word,
        (&raw mut had).expose_provenance() as Word,
        size_of::<u64>() as Word,
        0,
        0,
    ];
    // SAFETY: `rt_sigprocmask` reads one 8-byte set through a nonzero `set` and writes one
    // through `had`, and both live through the call.
    let changed = unsafe { raw(libc::SYS_rt_sigprocmask, words) };
    assert_eq!(changed, 0, "{}", std::io::Error::last_os_error());
    had
}

const LIMIT: u64 = 1 << (libc::SIGXFSZ - 1);

/// A child that `start` launches takes the calling thread's signal mask, so `unblocked` runs
/// `start` with `SIGXFSZ` unblocked. After `start` returns, `unblocked` reblocks `SIGXFSZ` only
/// if the caller originally blocked it.
fn unblocked<R>(start: impl FnOnce() -> R) -> R {
    let had = masked(libc::SIG_UNBLOCK, Some(LIMIT));
    let started = start();
    masked(libc::SIG_BLOCK, Some(had & LIMIT));
    started
}

fn hold_in_a_child(kib: u64) {
    crate::exact_child::child_only();
    let bytes = (kib << 10).to_string();
    let held = std::process::Command::new("/bin/sh")
        .args([
            "-c",
            "head -c \"$1\" /dev/zero | tail -c \"$1\" > /dev/null",
        ])
        .args(["sh", &bytes])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .status()
        .expect("the shell starts");
    assert!(held.success(), "{held}");
}

fn high_water_kib() -> u64 {
    let status = fs::read_to_string("/proc/self/status").expect("the status reads");
    let row = status
        .lines()
        .find_map(|row| row.strip_prefix("VmHWM:"))
        .expect("a VmHWM row");
    let kib = row.trim().strip_suffix(" kB").expect("a figure in kB");
    kib.parse().expect("a count of KiB")
}

#[test]
fn a_peak_s_line_is_its_decimal_digits_and_a_line_feed() {
    for (peak, text) in [
        (0, "0\n"),
        (7, "7\n"),
        (4_537_888, "4537888\n"),
        (u64::MAX, "18446744073709551615\n"),
    ] {
        let (bytes, first) = line(peak);
        assert_eq!(&bytes[first..], text.as_bytes(), "{peak}");
    }
    assert_eq!(LINE_MAX, "18446744073709551615\n".len());
}

#[test]
fn a_runner_s_id_is_one_to_ten_digits_of_a_positive_process_id() {
    for (text, id) in [
        ("1", Some(1)),
        ("4194304", Some(4_194_304)),
        ("2147483647", Some(i32::MAX)),
        ("0", None),
        ("", None),
        ("2147483648", None),
        ("12345678901", None),
        ("+5", None),
        ("-5", None),
        (" 5", None),
        ("5\n", None),
        ("0x10", None),
    ] {
        assert_eq!(process_id(text.as_bytes()), id, "{text:?}");
    }
}

#[test]
fn only_a_child_of_the_named_runner_writes_its_peak_and_the_kernel_s_mark_bounds_it() {
    if exact_child::is_child(CHILD) {
        exact_child::report(&entered(CHILD));
        let held = vec![1u8; HELD];
        exact_child::report(&format!("{REPORT}{}", high_water_kib()));
        exact_child::report(&format!("{EARLIER}{}", own_kib()));
        drop(std::hint::black_box(held));
        let later = vec![1u8; HELD + (WINDOW << 11) as usize];
        let own = own_kib();
        exact_child::report(&format!("{OWN}{own}"));
        drop(std::hint::black_box(later));
        let on = |mode: &str| std::env::var_os(mode).is_some_and(|value| value == "1");
        if on(LARGER) {
            hold_in_a_child(own + 2 * WINDOW);
            let waited = peak_kib(libc::RUSAGE_CHILDREN);
            exact_child::report(&format!("{WAITED}{waited}"));
        }
        if on(LIMITED) {
            // SAFETY: `signal` takes a signal number and the default action.
            assert_ne!(
                unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_DFL) },
                libc::SIG_ERR
            );
            file_size_limit(0);
        }
        return;
    }
    let scratch = own_dir(&std::env::temp_dir(), "own-peak", 0o700);
    let parent = std::process::id().to_string();
    // `$$` names the shell, which is the child's parent, and `$PPID` names this process.
    for (runner, writes) in [("$$", true), ("$PPID", false)] {
        let place = scratch.join(format!("own-{writes}"));
        File::create_new(&place).expect("the file is made");
        let variables = [
            ("PEAK_RSS_OWN", place.as_os_str()),
            (LARGER, OsStr::new("1")),
            (LIMITED, OsStr::new("0")),
        ];
        let forked = format!("PEAK_RSS_RUNNER={runner} \"$@\"; exit $?");
        let child = ExactChild::spawn_under("/bin/sh", &["-c", &forked, "sh"], CHILD, &variables)
            .expect("the child starts");
        let outcome = child.finish(Instant::now() + DEADLINE);
        assert!(credited(CHILD, &outcome), "{outcome:?}");
        let Outcome::Completed { reports } = outcome else {
            panic!("a credited child completed");
        };
        let stated = |prefix: &str| -> u64 {
            reports
                .iter()
                .find_map(|report| report.strip_prefix(prefix))
                .expect("the child's sample")
                .parse()
                .expect("a count of KiB")
        };
        let (sampled, earlier, own) = (stated(REPORT), stated(EARLIER), stated(OWN));
        let text = fs::read_to_string(&place).expect("the file reads");
        if writes {
            let peak: u64 = text
                .strip_suffix('\n')
                .expect("a whole line")
                .parse()
                .expect("a count of KiB");
            assert!(sampled >= (HELD >> 10) as u64, "{sampled}");
            assert!(earlier < sampled + WINDOW, "{earlier} against {sampled}");
            assert!(own >= earlier + WINDOW, "{own} against {earlier}");
            assert!(peak >= own && peak - own < WINDOW, "{peak} against {own}");
            let waited = stated(WAITED);
            assert!(waited >= own + WINDOW, "{waited} against {own}");
        } else {
            assert_eq!(text, "", "runner {runner}");
        }
    }
    let pipe = scratch.join("own-pipe");
    let named = std::ffi::CString::new(pipe.to_str().expect("a UTF-8 path")).expect("no NUL");
    // SAFETY: `named` is a NUL-terminated path.
    assert_eq!(unsafe { libc::mkfifo(named.as_ptr(), 0o600) }, 0);
    let variables = [
        ("PEAK_RSS_OWN", pipe.as_os_str()),
        ("PEAK_RSS_RUNNER", OsStr::new(&parent)),
        (LARGER, OsStr::new("0")),
        (LIMITED, OsStr::new("0")),
    ];
    let child = ExactChild::spawn(CHILD, &variables).expect("the child starts");
    let outcome = child.finish(Instant::now() + DEADLINE);
    assert!(credited(CHILD, &outcome), "{outcome:?}");
    // A pipe with a reader opens for the handler, whose check for a regular file stops the write.
    let mut reader = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&pipe)
        .expect("the pipe opens for reading");
    let child = ExactChild::spawn(CHILD, &variables).expect("the child starts");
    let outcome = child.finish(Instant::now() + DEADLINE);
    assert!(credited(CHILD, &outcome), "{outcome:?}");
    let mut written = Vec::new();
    reader.read_to_end(&mut written).expect("the pipe reads");
    assert_eq!(written, b"");
    let limited = scratch.join("own-limited");
    File::create_new(&limited).expect("the file is made");
    let variables = [
        ("PEAK_RSS_OWN", limited.as_os_str()),
        ("PEAK_RSS_RUNNER", OsStr::new(&parent)),
        (LARGER, OsStr::new("0")),
        (LIMITED, OsStr::new("1")),
    ];
    let child = unblocked(|| ExactChild::spawn(CHILD, &variables)).expect("the child starts");
    let outcome = child.finish(Instant::now() + DEADLINE);
    assert!(credited(CHILD, &outcome), "{outcome:?}");
    assert_eq!(fs::read(&limited).expect("the file reads"), b"");
    for name in ["own-true", "own-false", "own-pipe", "own-limited"] {
        fs::remove_file(scratch.join(name)).expect("the file is removed");
    }
    fs::remove_dir(&scratch).expect("the scratch is removed");
}

const SHIELD: &str =
    "own_peak_tests::the_shield_takes_the_signal_its_write_raised_and_unblocks_that_signal_alone";
const PLACES: &str = "KESTRIKE_OWN_PEAK_SHIELD_FILES";
static DELIVERED: AtomicU32 = AtomicU32::new(0);

extern "C" fn delivered(_: libc::c_int) {
    DELIVERED.fetch_add(1, Ordering::Relaxed);
}

/// The child raises `SIGXFSZ` before a successful write, and its handler runs once when the
/// shield unblocks `SIGXFSZ`. The shield takes the signal of a write at a zero file size limit,
/// and signals 32 and 33 stay blocked.
#[test]
fn the_shield_takes_the_signal_its_write_raised_and_unblocks_that_signal_alone() {
    if !exact_child::is_child(SHIELD) {
        let scratch = own_dir(&std::env::temp_dir(), "own-peak-shield", 0o700);
        for name in ["other", "raised", "short", "exact"] {
            File::create_new(scratch.join(name)).expect("the file is made");
        }
        let child = ExactChild::spawn(SHIELD, &[(PLACES, scratch.as_os_str())]);
        let outcome = child
            .expect("the child starts")
            .finish(Instant::now() + DEADLINE);
        assert!(credited(SHIELD, &outcome), "{outcome:?}");
        let written = |name: &str| fs::read(scratch.join(name)).expect("the file reads");
        assert_eq!(
            (written("other"), written("raised")),
            (b"7\n".to_vec(), vec![])
        );
        assert_eq!(
            (written("short"), written("exact")),
            (vec![], b"7\n".to_vec()),
            "at a limit one byte below the line and at its length"
        );
        for name in ["other", "raised", "short", "exact"] {
            fs::remove_file(scratch.join(name)).expect("the file is removed");
        }
        fs::remove_dir(&scratch).expect("the scratch is removed");
        return;
    }
    exact_child::report(&entered(SHIELD));
    let scratch = std::path::PathBuf::from(std::env::var_os(PLACES).expect("the files' directory"));
    let place = |name: &str| {
        CString::new(scratch.join(name).as_os_str().as_bytes()).expect("a path with no NUL")
    };
    let (other, raised) = (place("other"), place("raised"));
    let reserved = (1u64 << 31) | (1u64 << 32);
    let counter = delivered as extern "C" fn(libc::c_int) as libc::sighandler_t;
    // SAFETY: `delivered` is an `extern "C"` function of one signal number that adds to an atomic.
    assert_ne!(
        unsafe { libc::signal(libc::SIGXFSZ, counter) },
        libc::SIG_ERR
    );
    masked(libc::SIG_BLOCK, Some(reserved));
    masked(libc::SIG_UNBLOCK, Some(LIMIT));
    shielded(|| {
        // SAFETY: `raise` takes a signal number, and `other` is a NUL-terminated path.
        unsafe {
            assert_eq!(libc::raise(libc::SIGXFSZ), 0);
            sent(other.as_ptr(), b"7\n")
        }
    });
    assert_eq!(DELIVERED.load(Ordering::Relaxed), 1, "another sender's");
    for (soft, name) in [(1, "short"), (2, "exact")] {
        file_size_limit(soft);
        let edge = place(name);
        // SAFETY: `edge` is a NUL-terminated path.
        shielded(|| unsafe { sent(edge.as_ptr(), b"7\n") });
    }
    for (soft, runs) in [(1 << 63, 2), (0, 3)] {
        file_size_limit(soft);
        shielded(|| {
            // SAFETY: `SIGXFSZ` is a valid signal number, and `raised.as_ptr()` points to a
            // NUL-terminated path.
            unsafe {
                assert_eq!(libc::raise(libc::SIGXFSZ), 0);
                sent(raised.as_ptr(), b"7\n")
            }
        });
        assert_eq!(
            DELIVERED.load(Ordering::Relaxed),
            runs,
            "beside a refused line at a limit of {soft}"
        );
    }
    shielded(|| {
        let file = fs::OpenOptions::new()
            .write(true)
            .open(scratch.join("raised"));
        let error = file
            .expect("the file opens")
            .write(b"7\n")
            .expect_err("a write at a zero file size limit");
        assert_eq!(error.raw_os_error(), Some(libc::EFBIG), "{error}");
        true
    });
    assert_eq!(DELIVERED.load(Ordering::Relaxed), 3, "the write's own");
    shielded(|| true);
    let mask = masked(libc::SIG_BLOCK, None);
    assert_eq!(mask & (reserved | LIMIT), reserved, "{mask:#x}");
    refuse(libc::SYS_rt_sigtimedwait, libc::EPERM);
    shielded(|| {
        // SAFETY: `SIGXFSZ` is a valid signal number.
        assert_eq!(unsafe { libc::raise(libc::SIGXFSZ) }, 0);
        true
    });
    let mask = masked(libc::SIG_BLOCK, None);
    assert_eq!(mask & (reserved | LIMIT), reserved | LIMIT, "{mask:#x}");
    assert_eq!(DELIVERED.load(Ordering::Relaxed), 3, "behind a failed poll");
}
