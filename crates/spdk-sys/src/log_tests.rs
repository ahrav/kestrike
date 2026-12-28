//! The child exercises the log hold; the parent checks the child's standard error.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::format;
use std::io::Read;
use std::process::{Command, Stdio};
use std::string::String;
use std::sync::Barrier;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use std::vec::Vec;

use crate::{
    rte_eth_dev_get_port_by_name, rte_log_get_stream, rte_openlog_stream, spdk_nvme_transport_id,
    spdk_nvme_transport_id_parse, spdk_sys_log_disable_syslog, spdk_sys_log_hold,
    spdk_sys_log_release, spdk_sys_log_stream, spdk_sys_log_take,
};

type Render = unsafe extern "C" fn(*mut c_void, *const c_void, *const *const c_void) -> c_int;
type Arguments = unsafe extern "C" fn(*const c_void, usize, *mut c_int, *mut c_int) -> c_int;

unsafe extern "C" {
    fn spdk_log(
        level: c_int,
        file: *const c_char,
        line: c_int,
        func: *const c_char,
        format: *const c_char,
        ...
    );
    fn rte_log(level: u32, logtype: u32, format: *const c_char, ...) -> c_int;
    fn register_printf_specifier(spec: c_int, render: Render, arguments: Arguments) -> c_int;
    fn fputs(text: *const c_char, stream: *mut c_void) -> c_int;
    fn open_memstream(text: *mut *mut c_char, len: *mut usize) -> *mut c_void;
    fn fflush(stream: *mut c_void) -> c_int;
    fn dup2(from: c_int, to: c_int) -> c_int;
    fn __errno_location() -> *mut c_int;
    fn setsockopt(fd: c_int, level: c_int, name: c_int, value: *const c_void, len: u32) -> c_int;
    fn getsockopt(fd: c_int, level: c_int, name: c_int, value: *mut c_void, len: *mut u32)
    -> c_int;
    #[link_name = "stderr"]
    static mut C_STDERR: *mut c_void;
    fn flockfile(stream: *mut c_void);
    fn funlockfile(stream: *mut c_void);
    fn atexit(handler: extern "C" fn()) -> c_int;
    fn _exit(status: c_int) -> !;
    fn getrlimit(resource: c_int, limit: *mut [u64; 2]) -> c_int;
    fn setrlimit(resource: c_int, limit: *const [u64; 2]) -> c_int;
    fn ioctl(fd: c_int, request: std::ffi::c_ulong, ...) -> c_int;
}

/// `ERROR`, `NOTICE`, and `DEBUG` correspond to `SPDK_LOG_ERROR`, `SPDK_LOG_NOTICE`, and `SPDK_LOG_DEBUG` in `spdk/log.h`.
const ERROR: c_int = 0;
const NOTICE: c_int = 2;
const DEBUG: c_int = 4;

const HELD: usize = 65536;
const LINE: usize = 1279;

/// The length of `[YYYY-MM-DD HH:MM:SS.UUUUUU] `.
const STAMP: usize = 29;
const SAID: &str = "case.c:   7:said: *ERROR*: ";

const CHILD: &str = "log_tests::a_log_child_holds_takes_and_releases_the_library_s_lines";
const MARKER: &str = "SPDK_SYS_LOG_CHILD";

/// SPDK logs these two lines for a transport ID whose key has no separator.
const REFUSED_PARSE: [&str; 2] = [
    ":parse_next_key: *ERROR*: Key without ':' or '=' separator\n",
    ":spdk_nvme_transport_id_parse: *ERROR*: Failed to parse transport ID\n",
];

fn refused_parse() {
    let mut id = spdk_nvme_transport_id::default();
    // SAFETY: `id` is a writable transport ID, and the text is NUL-terminated and outlives the call.
    let parsed = unsafe { spdk_nvme_transport_id_parse(&raw mut id, c"traddr".as_ptr()) };
    assert_ne!(parsed, 0);
}

fn said(level: c_int, text: &CStr) -> bool {
    let line = [text.to_bytes(), b"\n"].concat();
    said_bare(level, &CString::new(line).unwrap())
}

fn said_bare(level: c_int, text: &CStr) -> bool {
    if !(ERROR..=DEBUG).contains(&level) {
        return false;
    }
    let (file, func, format) = (c"case.c", c"said", c"%s");
    // SAFETY: each string is NUL-terminated and outlives the call, the format's one `%s` reads `text`, and `level` is within `ERROR..=DEBUG`.
    unsafe {
        spdk_log(
            level,
            file.as_ptr(),
            7,
            func.as_ptr(),
            format.as_ptr(),
            text.as_ptr(),
        );
    }
    true
}

fn hold() {
    unsafe { spdk_sys_log_hold() };
}

fn release() {
    unsafe { spdk_sys_log_release() };
}

fn taken(capacity: usize) -> (String, u64) {
    let mut out = std::vec![0u8; capacity];
    let mut refused = u64::MAX;
    // SAFETY: `out` is writable for `capacity` bytes and `refused` for one count.
    let len = unsafe { spdk_sys_log_take(out.as_mut_ptr().cast(), capacity, &raw mut refused) };
    assert!(len <= capacity, "a take of {len} bytes into {capacity}");
    out.truncate(len);
    (String::from_utf8(out).unwrap(), refused)
}

fn is_refused_parse(lines: &[&str]) -> bool {
    let stamped = |line: &&str| line.starts_with('[') && line[..STAMP].ends_with("] ");
    lines.len() == REFUSED_PARSE.len()
        && lines.iter().all(stamped)
        && (lines.iter().zip(REFUSED_PARSE)).all(|(line, told)| line.ends_with(told))
}

#[test]
fn a_log_child_holds_takes_and_releases_the_library_s_lines() {
    if std::env::var_os(MARKER).is_none() {
        return;
    }
    unsafe { spdk_sys_log_disable_syslog() };
    refused_parse();
    hold();
    refused_parse();
    said(NOTICE, c"below the print level");
    let (held, refused) = taken(HELD);
    let lines: Vec<&str> = held.split_inclusive('\n').collect();
    assert!(is_refused_parse(&lines), "{held:?}");
    assert_eq!(refused, 0);
    assert_eq!(taken(HELD), (String::new(), 0));

    let long = CString::new("x".repeat(4000)).unwrap();
    said(ERROR, &long);
    let (held, refused) = taken(HELD);
    let cut = format!("{SAID}{}\n", "x".repeat(LINE - STAMP - SAID.len() - 1));
    assert_eq!((held.len(), &held[STAMP..], refused), (LINE, &*cut, 0));

    for (body, last) in [
        (LINE - STAMP - SAID.len(), 'z'),
        (LINE - STAMP - SAID.len() + 1, '\n'),
    ] {
        said_bare(ERROR, &CString::new("z".repeat(body)).unwrap());
        let (held, refused) = taken(HELD);
        assert_eq!(
            (held.len(), held.chars().last(), refused),
            (LINE, Some(last), 0)
        );
    }

    // Each line is 1000 bytes, so 65 fit and 536 bytes stay free.
    let body = "y".repeat(1000 - STAMP - SAID.len() - 6);
    for line in 0..70 {
        said(ERROR, &CString::new(format!("{line:04} {body}")).unwrap());
    }
    said(ERROR, c"a line that fits the free bytes");
    for line in 0..65 {
        let (part, refused) = taken(1000);
        let counted = if line == 64 { 6 } else { 0 };
        assert_eq!(
            (&part[STAMP..], refused),
            (&*format!("{SAID}{line:04} {body}\n"), counted)
        );
    }
    assert_eq!(taken(1000), (String::new(), 0));

    said(ERROR, c"held behind an emptied buffer");
    let (held, refused) = taken(HELD);
    assert_eq!(
        (&held[STAMP..], refused),
        (&*format!("{SAID}held behind an emptied buffer\n"), 0)
    );

    said(ERROR, c"100%% and %d stay as the text has them");
    let (held, refused) = taken(HELD);
    assert_eq!(
        (&held[STAMP..], refused),
        (
            &*format!("{SAID}100%% and %d stay as the text has them\n"),
            0
        )
    );

    assert!(!said(DEBUG + 1, c"past the last named level"));
    assert!(!said(ERROR - 1, c"below the first level of a line"));
    assert_eq!(taken(HELD), (String::new(), 0));

    release();
    refused_parse();
    said(NOTICE, c"below the print level");
    said(ERROR, &long);
    assert_eq!(taken(HELD), (String::new(), 0));

    hold();
    said(ERROR, c"held by a second hold");
    let (held, refused) = taken(HELD);
    assert_eq!(
        (&held[STAMP..], refused),
        (&*format!("{SAID}held by a second hold\n"), 0)
    );
    release();
}

#[test]
fn held_lines_stay_off_standard_error_and_lines_outside_a_hold_reach_it_whole() {
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", CHILD, "--test-threads=1", "--nocapture"])
        .env(MARKER, "1")
        .output()
        .unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "the child exited {:?}:\n{stdout}\n{stderr}",
        output.status
    );
    assert!(
        stdout.contains("1 passed"),
        "the child ran its case:\n{stdout}"
    );
    let lines: Vec<&str> = stderr.split_inclusive('\n').collect();
    assert_eq!(lines.len(), 5, "{stderr:?}");
    let (native, printed) = (&lines[..2], &lines[2..4]);
    assert!(is_refused_parse(native), "{stderr:?}");
    assert!(is_refused_parse(printed), "{stderr:?}");
    let unstamped = |lines: &[&str]| -> Vec<String> {
        lines
            .iter()
            .map(|line| String::from(&line[STAMP..]))
            .collect()
    };
    assert_eq!(unstamped(native), unstamped(printed));
    assert_eq!(&lines[4][STAMP..], format!("{SAID}{}\n", "x".repeat(4000)));
}

const LIMIT: Duration = Duration::from_secs(60);

/// `child_stderr` returns the child's standard error when `case` passes in isolation and panics when `case` fails.
fn child_stderr(case: &str) -> String {
    spawned_stderr(case, None)
}

/// `check_printf=0` suppresses ASan's printf diagnostics on the stderr these tests inspect.
fn converting_child_stderr(case: &str) -> String {
    let mut options = std::env::var_os("ASAN_OPTIONS").unwrap_or_default();
    if !options.is_empty() {
        options.push(":");
    }
    options.push("check_printf=0");
    spawned_stderr(case, Some(options))
}

fn spawned_stderr(case: &str, sanitizer: Option<std::ffi::OsString>) -> String {
    fn drained<R: Read + Send + 'static>(mut stream: R) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut text = Vec::new();
            let _ = stream.read_to_end(&mut text);
            text
        })
    }
    let mut child = Command::new(std::env::current_exe().unwrap());
    child
        .args(["--exact", case, "--test-threads=1", "--nocapture"])
        .env(MARKER, "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(options) = sanitizer {
        child.env("ASAN_OPTIONS", options);
    }
    let mut child = child.spawn().unwrap();
    let out = drained(child.stdout.take().unwrap());
    let err = drained(child.stderr.take().unwrap());
    let began = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if began.elapsed() >= LIMIT {
            let _ = child.kill();
            let _ = child.wait();
            panic!("{case}: the child ran past {LIMIT:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let stdout = String::from_utf8_lossy(&out.join().unwrap()).into_owned();
    let stderr = String::from_utf8(err.join().unwrap()).unwrap();
    assert!(
        status.success(),
        "{case}: the child exited {status:?}:\n{stdout}\n{stderr}"
    );
    assert!(
        stdout.contains("1 passed"),
        "{case}: the child ran its case:\n{stdout}"
    );
    stderr
}

const DPDK_ERROR: u32 = 4;
const DPDK_EAL: u32 = 0;

const REFUSED_PORT: &str = "ETHDEV: Cannot get port ID to NULL for none\n";

fn refused_port() {
    // SAFETY: the name is NUL-terminated, and the lookup returns at its check of the null port pointer.
    let found = unsafe { rte_eth_dev_get_port_by_name(c"none".as_ptr(), std::ptr::null_mut()) };
    assert!(found < 0);
}

fn dpdk_said(text: &str) {
    let text = CString::new(text).unwrap();
    // SAFETY: both strings are NUL-terminated and outlive the call, and the format's one `%s` reads `text`.
    unsafe { rte_log(DPDK_ERROR, DPDK_EAL, c"%s".as_ptr(), text.as_ptr()) };
}

const DPDK_CHILD: &str = "log_tests::a_dpdk_child_writes_under_a_hold_and_behind_it";

#[test]
fn a_dpdk_child_writes_under_a_hold_and_behind_it() {
    if std::env::var_os(MARKER).is_none() {
        return;
    }
    unsafe { spdk_sys_log_disable_syslog() };
    refused_port();
    hold();
    refused_port();
    assert_eq!(taken(HELD), (String::from(REFUSED_PORT), 0));

    dpdk_said("one\ntwo\n");
    said(ERROR, c"between");
    dpdk_said("three\n");
    let (held, refused) = taken(HELD);
    let lines: Vec<&str> = held.split_inclusive('\n').collect();
    assert_eq!((lines.len(), refused), (4, 0), "{held:?}");
    assert_eq!(
        (lines[0], lines[1], lines[3]),
        ("one\n", "two\n", "three\n")
    );
    assert_eq!(&lines[2][STAMP..], format!("{SAID}between\n"));

    dpdk_said(&format!("{}\n", "x".repeat(4000)));
    let (held, refused) = taken(HELD);
    assert_eq!(
        (held.len(), held.ends_with("x\n"), refused),
        (LINE, true, 0)
    );

    let body = "y".repeat(999);
    for _ in 0..65 {
        dpdk_said(&format!("{body}\n"));
    }
    let last = format!("{}\n", "z".repeat(535));
    dpdk_said(&last);
    dpdk_said("refused one\nrefused two\n");
    said(ERROR, c"refused three");
    let (held, refused) = taken(HELD);
    assert_eq!((held.len(), refused), (HELD, 3));
    assert!(held.ends_with(&format!("y\n{last}")), "the last held line");

    release();
    refused_port();
    dpdk_said(&format!("{}\n", "w".repeat(4000)));
    assert_eq!(taken(HELD), (String::new(), 0));

    hold();
    refused_port();
    assert_eq!(taken(HELD), (String::from(REFUSED_PORT), 0));
    release();
}

#[test]
fn dpdk_s_lines_wait_in_the_hold_and_reach_standard_error_whole_outside_it() {
    let stderr = child_stderr(DPDK_CHILD);
    let printed = format!("{REFUSED_PORT}{REFUSED_PORT}{}\n", "w".repeat(4000));
    assert_eq!(stderr, printed);
}

const GIVEN_CHILD: &str =
    "log_tests::a_given_child_logs_outside_a_hold_with_a_stream_of_its_own_as_dpdk_s";

#[test]
fn a_given_child_logs_outside_a_hold_with_a_stream_of_its_own_as_dpdk_s() {
    if std::env::var_os(MARKER).is_none() {
        return;
    }
    unsafe { spdk_sys_log_disable_syslog() };
    hold();
    release();
    // SAFETY: both calls read a stream pointer, and the child has one thread.
    let (shim, dpdk) = unsafe { (spdk_sys_log_stream(), rte_log_get_stream()) };
    assert!(
        !shim.is_null() && dpdk == shim,
        "premise: the hold made the shim's stream DPDK's"
    );
    let (mut text, mut len) = (std::ptr::null_mut::<c_char>(), 0usize);
    // SAFETY: `text` and `len` outlive the stream, which the child leaves open.
    let given = unsafe { open_memstream(&raw mut text, &raw mut len) };
    assert!(!given.is_null(), "premise: the child's stream opened");
    // SAFETY: `given` is open, and the child has one thread.
    unsafe { rte_openlog_stream(given.cast()) };
    said(ERROR, c"to the stream dpdk was given");
    dpdk_said("a dpdk line behind it\n");
    // SAFETY: the flush stores the stream's bytes and their length in `text` and `len`.
    let held = unsafe {
        fflush(given);
        std::slice::from_raw_parts(text.cast::<u8>(), len)
    };
    let held = std::str::from_utf8(held).unwrap();
    let both = format!("{SAID}to the stream dpdk was given\na dpdk line behind it\n");
    assert_eq!(held.get(STAMP..), Some(&*both), "{held:?}");
    // SAFETY: the shim's stream stays open, and the child has one thread.
    unsafe { rte_openlog_stream(shim) };
    said(ERROR, c"to standard error under the shim's stream");
}

/// A line outside a hold goes to the stream a caller gave DPDK's log, beside DPDK's own lines and in their order, and not to standard error. Where DPDK logs to the shim's own stream, the line reaches standard error as it does with no stream given.
#[test]
fn a_line_outside_a_hold_goes_to_the_stream_dpdk_was_given_or_else_to_standard_error() {
    let stderr = child_stderr(GIVEN_CHILD);
    let last = format!("{SAID}to standard error under the shim's stream\n");
    assert_eq!(stderr.get(STAMP..), Some(&*last), "{stderr:?}");
}

static NESTS: AtomicBool = AtomicBool::new(false);
static RENDERS: AtomicUsize = AtomicUsize::new(0);
static FAILS: AtomicBool = AtomicBool::new(false);
static HOLDS: AtomicBool = AtomicBool::new(false);

static CROSSES: AtomicBool = AtomicBool::new(false);
static ASKED: AtomicUsize = AtomicUsize::new(0);
static ANSWERED: AtomicUsize = AtomicUsize::new(0);

/// `CROSS_WAIT` limits how long `rendered` polls for the DPDK writer's acknowledgment before logging its own line.
const CROSS_WAIT: Duration = Duration::from_secs(2);

unsafe extern "C" fn rendered(
    stream: *mut c_void,
    _: *const c_void,
    _: *const *const c_void,
) -> c_int {
    RENDERS.fetch_add(1, Ordering::Relaxed);
    if FAILS.load(Ordering::Relaxed) {
        // SAFETY: `__errno_location` returns a valid, writable pointer to the calling thread's `errno`.
        unsafe { *__errno_location() = EINVAL };
        return -1;
    }
    if HOLDS.load(Ordering::Relaxed) {
        hold();
    }
    if NESTS.load(Ordering::Relaxed) {
        said(ERROR, c"nested");
    }
    if CROSSES.load(Ordering::Relaxed) {
        let turn = ASKED.fetch_add(1, Ordering::SeqCst) + 1;
        let began = Instant::now();
        while ANSWERED.load(Ordering::SeqCst) < turn && began.elapsed() < CROSS_WAIT {
            std::thread::sleep(Duration::from_millis(1));
        }
        dpdk_said(FROM_FORMAT);
    }
    let text = c"rendered";
    unsafe { fputs(text.as_ptr(), stream) };
    c_int::try_from(text.count_bytes()).unwrap()
}

unsafe extern "C" fn no_arguments(
    _: *const c_void,
    _: usize,
    _: *mut c_int,
    _: *mut c_int,
) -> c_int {
    0
}

fn said_rendered() {
    let (file, func, format) = (c"case.c", c"said", c"%K\n");
    unsafe { spdk_log(ERROR, file.as_ptr(), 7, func.as_ptr(), format.as_ptr()) };
}

const FORMATTER_CHILD: &str = "log_tests::a_formatter_child_logs_from_inside_a_held_line_s_format";

#[test]
fn a_formatter_child_logs_from_inside_a_held_line_s_format() {
    if std::env::var_os(MARKER).is_none() {
        return;
    }
    unsafe { spdk_sys_log_disable_syslog() };
    let registered =
        unsafe { register_printf_specifier(c_int::from(b'K'), rendered, no_arguments) };
    assert_eq!(registered, 0);
    hold();
    NESTS.store(true, Ordering::Relaxed);
    said_rendered();
    NESTS.store(false, Ordering::Relaxed);
    let (held, refused) = taken(HELD);
    let lines: Vec<&str> = held.split_inclusive('\n').collect();
    assert_eq!((lines.len(), refused), (2, 0), "{held:?}");
    assert_eq!(&lines[0][STAMP..], format!("{SAID}nested\n"));
    assert_eq!(&lines[1][STAMP..], format!("{SAID}rendered\n"));
    assert_eq!(RENDERS.swap(0, Ordering::Relaxed), 1);

    let body = "y".repeat(1000 - STAMP - SAID.len() - 1);
    for _ in 0..66 {
        said(ERROR, &CString::new(&*body).unwrap());
    }
    said_rendered();
    assert_eq!(
        RENDERS.load(Ordering::Relaxed),
        0,
        "a refused line's format ran"
    );
    let (held, refused) = taken(HELD);
    assert_eq!((held.len(), refused), (65_000, 2));
    release();
}

#[test]
fn a_format_that_logs_is_held_with_its_line_and_a_refused_line_is_not_formatted() {
    assert_eq!(converting_child_stderr(FORMATTER_CHILD), "");
}

/// `LONG` is a body length whose line exceeds `LINE` bytes.
const LONG: usize = 2000;
const FROM_FORMAT: &str = "from the format\n";
const FROM_WRITER: &str = "from the writer\n";

fn said_long_rendered() {
    let (file, func, format) = (c"case.c", c"said", c"%s%K\n");
    let text = CString::new("x".repeat(LONG)).unwrap();
    // SAFETY: each string is NUL-terminated and outlives the call, the format's `%s` reads `text`, and `%K` reads no argument.
    unsafe {
        spdk_log(
            ERROR,
            file.as_ptr(),
            7,
            func.as_ptr(),
            format.as_ptr(),
            text.as_ptr(),
        );
    }
}

/// Releasing the hold leaves the shim's callback installed for subsequent lines on standard error.
fn printing_with_the_conversion() {
    unsafe { spdk_sys_log_disable_syslog() };
    let registered =
        unsafe { register_printf_specifier(c_int::from(b'K'), rendered, no_arguments) };
    assert_eq!(registered, 0);
    hold();
    release();
}

const WRITE_CHILD: &str = "log_tests::a_write_child_prints_a_line_within_the_limit_outside_a_hold";

#[test]
fn a_write_child_prints_a_line_within_the_limit_outside_a_hold() {
    use std::os::fd::{AsFd, AsRawFd};
    if std::env::var_os(MARKER).is_none() {
        return;
    }
    installed();
    let (read, write) = std::os::unix::net::UnixDatagram::pair().unwrap();
    read.set_nonblocking(true).unwrap();
    let saved = std::io::stderr().as_fd().try_clone_to_owned().unwrap();
    // SAFETY: both descriptors are open, and `dup2` repoints descriptor 2, which no `OwnedFd` owns.
    assert_eq!(unsafe { dup2(write.as_raw_fd(), 2) }, 2);
    said(ERROR, c"one line");
    // SAFETY: `saved` is open, and `dup2` repoints descriptor 2 at it.
    assert_eq!(unsafe { dup2(saved.as_raw_fd(), 2) }, 2);
    let mut part = [0u8; 2048];
    let first = read.recv(&mut part).unwrap();
    let text = std::str::from_utf8(&part[..first]).unwrap();
    assert_eq!(
        text.get(STAMP..),
        Some(&*format!("{SAID}one line\n")),
        "the first write to standard error"
    );
    let second = read.recv(&mut part).map_err(|error| error.kind());
    assert_eq!(
        second,
        Err(std::io::ErrorKind::WouldBlock),
        "a second write"
    );
}

/// The child's datagram socket preserves write boundaries, so a single datagram containing both the prefix and text identifies a single write to descriptor 2.
#[test]
fn a_line_within_the_limit_outside_a_hold_reaches_standard_error_in_one_write() {
    assert_eq!(child_stderr(WRITE_CHILD), "");
}

const ONCE_CHILD: &str = "log_tests::a_long_child_prints_a_line_above_the_limit_outside_a_hold";

#[test]
fn a_long_child_prints_a_line_above_the_limit_outside_a_hold() {
    if std::env::var_os(MARKER).is_none() {
        return;
    }
    printing_with_the_conversion();
    said_long_rendered();
    assert_eq!(
        RENDERS.load(Ordering::Relaxed),
        1,
        "the runs of a printed line's conversion"
    );
}

#[test]
fn a_line_above_the_limit_outside_a_hold_is_formatted_once_and_printed_whole() {
    let stderr = converting_child_stderr(ONCE_CHILD);
    let whole = format!("{SAID}{}rendered\n", "x".repeat(LONG));
    assert_eq!(stderr.get(STAMP..), Some(&*whole), "{stderr:?}");
}

/// `EINVAL`, `EIO`, `EACCES`, `SOL_SOCKET` and `SO_SNDBUF` hold the values of Linux's headers on aarch64 and x86-64.
const EINVAL: c_int = 22;
const EIO: c_int = 5;
const EACCES: c_int = 13;
const SOL_SOCKET: c_int = 1;
const SO_SNDBUF: c_int = 7;

const FAILED_CHILD: &str = "log_tests::a_failed_child_prints_a_line_whose_conversion_fails";

#[test]
fn a_failed_child_prints_a_line_whose_conversion_fails() {
    if std::env::var_os(MARKER).is_none() {
        return;
    }
    printing_with_the_conversion();
    FAILS.store(true, Ordering::Relaxed);
    said_long_rendered();
    FAILS.store(false, Ordering::Relaxed);
    assert_eq!(
        RENDERS.load(Ordering::Relaxed),
        1,
        "the runs of a failed conversion"
    );
}

/// When a conversion makes `vasprintf` fail with `EINVAL`, the line's conversions run once and standard error receives the line's prefix alone.
#[test]
fn a_line_whose_conversion_fails_outside_a_hold_runs_its_conversions_once() {
    let stderr = converting_child_stderr(FAILED_CHILD);
    assert_eq!(stderr.get(STAMP..), Some(SAID), "{stderr:?}");
}

const ERRNO_CHILD: &str = "log_tests::an_errno_child_reads_errno_behind_an_unheld_line";

fn errno_behind(ahead: c_int, log: impl FnOnce()) -> c_int {
    // SAFETY: `__errno_location` returns a valid, writable pointer to the calling thread's `errno`.
    unsafe { *__errno_location() = ahead };
    log();
    // SAFETY: `__errno_location` returns a valid, readable pointer to the calling thread's `errno`.
    unsafe { *__errno_location() }
}

#[test]
fn an_errno_child_reads_errno_behind_an_unheld_line() {
    use std::os::fd::AsRawFd;
    if std::env::var_os(MARKER).is_none() {
        return;
    }
    installed();
    said(ERROR, c"first");
    let read = errno_behind(EIO, || {
        said_bare(ERROR, c"unheld\n");
    });
    assert_eq!(read, EIO, "errno behind the unheld line");
    let mut stalled = Stalled::begin();
    // SAFETY: both descriptors are open, and `dup2` repoints descriptor 2, which no `OwnedFd` owns.
    assert_eq!(unsafe { dup2(stalled.filling.as_raw_fd(), 2) }, 2);
    let read = errno_behind(EACCES, || {
        said_bare(ERROR, c"refused\n");
    });
    stalled.free(stalled.filled);
    stalled.end();
    assert_eq!(
        read, EACCES,
        "errno behind a line that the full pipe refused"
    );
}

/// The `refused` case checks that the caller retains `EACCES` when the pipe is full.
#[test]
fn an_unheld_line_leaves_the_caller_s_errno() {
    let stderr = child_stderr(ERRNO_CHILD);
    let lines: Vec<&str> = stderr.split_inclusive('\n').collect();
    let bodies: Vec<Option<&str>> = lines.iter().map(|line| line.get(STAMP..)).collect();
    let first = format!("{SAID}first\n");
    let unheld = format!("{SAID}unheld\n");
    assert_eq!(bodies, [Some(&*first), Some(&*unheld)], "{stderr:?}");
}

const LATE_CHILD: &str = "log_tests::a_late_child_starts_a_hold_inside_an_unheld_line_s_format";

#[test]
fn a_late_child_starts_a_hold_inside_an_unheld_line_s_format() {
    if std::env::var_os(MARKER).is_none() {
        return;
    }
    printing_with_the_conversion();
    HOLDS.store(true, Ordering::Relaxed);
    said_long_rendered();
    HOLDS.store(false, Ordering::Relaxed);
    let (held, refused) = taken(HELD);
    let cut = format!("{SAID}{}\n", "x".repeat(LINE - STAMP - SAID.len() - 1));
    assert_eq!(
        (held.len(), held.get(STAMP..), refused),
        (LINE, Some(&*cut), 0)
    );
    assert_eq!(
        RENDERS.load(Ordering::Relaxed),
        1,
        "the runs of the conversion"
    );
    release();
}

/// A conversion that starts a hold during an unheld line's format leaves the line held, cut to `LINE` bytes, and standard error empty.
#[test]
fn a_hold_that_starts_during_an_unheld_line_s_format_holds_the_line_cut() {
    assert_eq!(converting_child_stderr(LATE_CHILD), "");
}

const PARTS_CHILD: &str =
    "log_tests::a_parts_child_prints_lines_above_a_datagram_s_limit_outside_a_hold";

/// `PARTED` is a body length above the largest datagram the child's socket takes.
const PARTED: usize = 20_000;
/// `PART` matches Linux's `PIPE_BUF`, the largest pipe write the kernel guarantees is atomic.
const PART: usize = 4096;

#[test]
fn a_parts_child_prints_lines_above_a_datagram_s_limit_outside_a_hold() {
    use std::os::fd::{AsFd, AsRawFd};
    if std::env::var_os(MARKER).is_none() {
        return;
    }
    installed();
    let (read, write) = std::os::unix::net::UnixDatagram::pair().unwrap();
    let asked: c_int = 1;
    let mut buffer: c_int = 0;
    let mut len: u32 = 4;
    // SAFETY: `asked` and `buffer` are live four-byte `c_int` values, and `buffer` and `len` are writable.
    let sized = unsafe {
        let set = (&raw const asked).cast::<c_void>();
        let rc = setsockopt(write.as_raw_fd(), SOL_SOCKET, SO_SNDBUF, set, 4);
        let got = (&raw mut buffer).cast::<c_void>();
        (
            rc,
            getsockopt(write.as_raw_fd(), SOL_SOCKET, SO_SNDBUF, got, &raw mut len),
        )
    };
    assert_eq!(sized, (0, 0));
    let buffer = usize::try_from(buffer).unwrap();
    assert!(
        PART < buffer && buffer < PARTED,
        "premise: a send buffer of {buffer} bytes takes a part and refuses the line's text"
    );
    let dpdk = format!("{}\n", "d".repeat(6000));
    let whole = format!("{SAID}{}\n{dpdk}one\ntwo\n", "s".repeat(PARTED));
    let sent = STAMP + whole.len();
    read.set_read_timeout(Some(LIMIT)).unwrap();
    let reader = std::thread::spawn(move || {
        let (mut parts, mut part) = (Vec::new(), std::vec![0u8; 2 * PARTED]);
        let mut received = 0;
        while received < sent {
            let len = read.recv(&mut part).unwrap();
            parts.push(part[..len].to_vec());
            received += len;
        }
        parts
    });
    let saved = std::io::stderr().as_fd().try_clone_to_owned().unwrap();
    // SAFETY: Both descriptors are open. Descriptor 2 is managed outside `OwnedFd`, so `dup2` can replace it.
    assert_eq!(unsafe { dup2(write.as_raw_fd(), 2) }, 2);
    said(ERROR, &CString::new("s".repeat(PARTED)).unwrap());
    dpdk_said(&dpdk);
    dpdk_said("one\ntwo\n");
    let parts = reader.join().unwrap();
    // SAFETY: `saved` is open, and `dup2` repoints descriptor 2 at it.
    assert_eq!(unsafe { dup2(saved.as_raw_fd(), 2) }, 2);
    let joined = String::from_utf8(parts.concat()).unwrap();
    assert_eq!(joined.get(STAMP..), Some(&*whole), "the parts joined");
    let sizes: Vec<usize> = parts.iter().map(Vec::len).collect();
    assert!(sizes.iter().all(|&size| size <= PART), "{sizes:?}");
    assert!(parts.ends_with(&[b"one\n".to_vec(), b"two\n".to_vec()]));
}

/// The child sets its datagram socket's send buffer to Linux's minimum, where one write of a line's text fails whole. Each line reaches standard error in parts of at most `PIPE_BUF` bytes that join to the line.
#[test]
fn a_line_above_a_datagram_s_limit_outside_a_hold_reaches_standard_error_in_parts() {
    assert_eq!(child_stderr(PARTS_CHILD), "");
}

const CROSS_CHILD: &str =
    "log_tests::a_cross_child_logs_through_dpdk_from_a_format_beside_a_dpdk_writer";

#[test]
fn a_cross_child_logs_through_dpdk_from_a_format_beside_a_dpdk_writer() {
    if std::env::var_os(MARKER).is_none() {
        return;
    }
    printing_with_the_conversion();
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut answered = 0;
            while !stop.load(Ordering::SeqCst) {
                if ASKED.load(Ordering::SeqCst) > answered {
                    dpdk_said(FROM_WRITER);
                    answered += 1;
                    ANSWERED.store(answered, Ordering::SeqCst);
                } else {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        });
        CROSSES.store(true, Ordering::Relaxed);
        said_long_rendered();
        CROSSES.store(false, Ordering::Relaxed);
        stop.store(true, Ordering::SeqCst);
    });
    assert_eq!(
        (
            ASKED.load(Ordering::SeqCst),
            ANSWERED.load(Ordering::SeqCst)
        ),
        (1, 1),
        "the writer's lines beside the format's one run"
    );
}

#[test]
fn a_format_that_logs_through_dpdk_outside_a_hold_returns_beside_a_dpdk_writer() {
    let stderr = converting_child_stderr(CROSS_CHILD);
    let whole = format!("{SAID}{}rendered\n", "x".repeat(LONG));
    let (said, native): (Vec<&str>, Vec<&str>) = stderr
        .split_inclusive('\n')
        .partition(|line| line.starts_with('['));
    assert_eq!(native, [FROM_WRITER, FROM_FORMAT], "{stderr:?}");
    assert_eq!(said.len(), 1, "{stderr:?}");
    assert_eq!(said[0].get(STAMP..), Some(&*whole), "{stderr:?}");
}

const LIMIT_CHILD: &str = "log_tests::a_limit_child_offers_a_line_at_the_buffer_s_last_byte";

#[test]
fn a_limit_child_offers_a_line_at_the_buffer_s_last_byte() {
    if std::env::var_os(MARKER).is_none() {
        return;
    }
    unsafe { spdk_sys_log_disable_syslog() };
    hold();
    let line = |len: usize| CString::new("y".repeat(len - STAMP - SAID.len() - 1)).unwrap();
    for (last, kept, counted) in [(536, HELD, 1), (537, 65_000, 2)] {
        for _ in 0..65 {
            said(ERROR, &line(1000));
        }
        said(ERROR, &line(last));
        said(ERROR, &line(536));
        let (held, refused) = taken(HELD);
        assert_eq!(
            (held.len(), refused),
            (kept, counted),
            "a last line of {last} bytes"
        );
    }
    release();
}

/// With 536 bytes free, the buffer holds a 536-byte line and refuses the next line; it refuses a 537-byte line and every line behind it.
#[test]
fn a_line_that_ends_at_the_buffer_s_last_byte_is_held_and_one_a_byte_longer_is_refused() {
    assert_eq!(child_stderr(LIMIT_CHILD), "");
}

const THREADS_CHILD: &str = "log_tests::a_threads_child_holds_from_two_threads_and_logs_from_five";

#[test]
fn a_threads_child_holds_from_two_threads_and_logs_from_five() {
    const WRITERS: usize = 4;
    const LINES: usize = 100;
    if std::env::var_os(MARKER).is_none() {
        return;
    }
    unsafe { spdk_sys_log_disable_syslog() };
    let gate = Barrier::new(2);
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                gate.wait();
                hold();
            });
        }
    });
    let gate = Barrier::new(WRITERS + 1);
    std::thread::scope(|scope| {
        for writer in 0..WRITERS {
            let gate = &gate;
            scope.spawn(move || {
                gate.wait();
                for line in 0..LINES {
                    said(
                        ERROR,
                        &CString::new(format!("s{writer} {line:03}")).unwrap(),
                    );
                }
            });
        }
        scope.spawn(|| {
            gate.wait();
            for line in 0..LINES {
                dpdk_said(&format!("d {line:03}\n"));
            }
        });
    });
    let (held, refused) = taken(HELD);
    assert_eq!(refused, 0);
    let mut next = [0usize; WRITERS + 1];
    for line in held.split_inclusive('\n') {
        let (writer, text) = match line.strip_prefix("d ") {
            Some(text) => (WRITERS, text),
            None => {
                let said = line[STAMP..]
                    .strip_prefix(SAID)
                    .and_then(|said| said.strip_prefix('s'));
                let (writer, text) = said.and_then(|said| said.split_once(' ')).expect(line);
                (writer.parse::<usize>().expect(line), text)
            }
        };
        assert_eq!(text, format!("{:03}\n", next[writer]), "{line:?}");
        next[writer] += 1;
    }
    assert_eq!(next, [LINES; WRITERS + 1]);

    std::thread::scope(|scope| {
        let second = scope.spawn(|| {
            hold();
            refused_port();
            said(ERROR, c"from the second thread")
        });
        assert!(second.join().unwrap());
    });
    said(ERROR, c"from the first thread");
    let (held, refused) = taken(HELD);
    let lines: Vec<&str> = held.split_inclusive('\n').collect();
    assert_eq!((lines.len(), refused), (3, 0), "{held:?}");
    assert_eq!(lines[0], REFUSED_PORT);
    assert_eq!(
        &lines[1][STAMP..],
        format!("{SAID}from the second thread\n")
    );
    assert_eq!(&lines[2][STAMP..], format!("{SAID}from the first thread\n"));
    release();
}

#[test]
fn two_threads_start_one_hold_and_the_lines_of_five_threads_are_each_held_whole_in_their_order() {
    assert_eq!(child_stderr(THREADS_CHILD), "");
}

#[cfg(target_arch = "aarch64")]
const WRITES: &str = "64 0x2 ";
#[cfg(target_arch = "x86_64")]
const WRITES: &str = "1 0x2 ";
const O_NONBLOCK: c_int = 0o4000;
const FIONREAD: std::ffi::c_ulong = 0x541B;
const SIGTERM: u32 = 15;
const RLIMIT_NOFILE: c_int = 7;
#[cfg(not(spdk_sys_asan))]
const RLIMIT_AS: c_int = 9;
const RETURNS: Duration = Duration::from_secs(10);
const QUEUE_BYTES: usize = 262_144;
const QUEUE_LINES: usize = 4096;

fn writing_task() -> std::path::PathBuf {
    let began = Instant::now();
    loop {
        for task in std::fs::read_dir("/proc/self/task").unwrap().flatten() {
            let call = std::fs::read_to_string(task.path().join("syscall")).unwrap_or_default();
            if call.starts_with(WRITES) {
                return task.path();
            }
        }
        if began.elapsed() >= RETURNS {
            std::process::exit(3);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn returns(log: impl FnOnce() + Send + 'static) -> bool {
    let (sent, done) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        log();
        let _ = sent.send(());
    });
    done.recv_timeout(RETURNS).is_ok()
}

fn limited<T>(resource: c_int, soft: u64, body: impl FnOnce() -> T) -> T {
    let mut entered = [0u64; 2];
    // SAFETY: `getrlimit` writes `entered`, and both `setrlimit` calls read a live limit.
    assert_eq!(unsafe { getrlimit(resource, &raw mut entered) }, 0);
    let [_, hard] = entered;
    assert_eq!(unsafe { setrlimit(resource, &[soft, hard]) }, 0);
    let value = body();
    assert_eq!(unsafe { setrlimit(resource, &raw const entered) }, 0);
    value
}

struct Stalled {
    reader: std::io::PipeReader,
    filling: std::fs::File,
    filled: usize,
    saved: std::os::fd::OwnedFd,
}

impl Stalled {
    fn begin() -> Self {
        use std::io::Write;
        use std::os::fd::{AsFd, AsRawFd};
        use std::os::unix::fs::OpenOptionsExt;
        let (reader, writer) = std::io::pipe().unwrap();
        let again = format!("/proc/self/fd/{}", writer.as_raw_fd());
        let mut filling = std::fs::OpenOptions::new();
        filling.write(true).custom_flags(O_NONBLOCK);
        let mut filling = filling.open(again).unwrap();
        let mut filled = 0;
        while let Ok(more) = filling.write(&[0u8; 4096]) {
            filled += more;
        }
        let saved = std::io::stderr().as_fd().try_clone_to_owned().unwrap();
        // SAFETY: both descriptors are open, and `dup2` repoints descriptor 2, which no `OwnedFd` owns.
        assert_eq!(unsafe { dup2(writer.as_raw_fd(), 2) }, 2);
        Self {
            reader,
            filling,
            filled,
            saved,
        }
    }

    fn free(&mut self, len: usize) {
        let mut filler = std::vec![1u8; len];
        self.reader.read_exact(&mut filler).unwrap();
        assert!(filler.iter().all(|byte| *byte == 0), "the filler");
        self.filled -= len;
    }

    /// `leave` refills the emptied pipe except for `room` bytes at the end of its last page. A write of at most `room` bytes then succeeds, and a longer write of at most `PIPE_BUF` bytes fails whole.
    fn leave(&mut self, room: usize) {
        use std::io::Write;
        let whole = self.filled;
        self.free(whole);
        for _ in 1..whole / PART {
            self.filling.write_all(&[0u8; PART]).unwrap();
        }
        self.filling
            .write_all(&std::vec![0u8; PART - room])
            .unwrap();
        self.filled = whole - room;
        let longer = self.filling.write(&std::vec![0u8; room + 1]);
        assert!(longer.is_err(), "premise: {room} bytes of room");
    }

    fn held(&self) -> usize {
        use std::os::fd::AsRawFd;
        let mut bytes: c_int = 0;
        // SAFETY: the reader is open, and `bytes` is writable for the one count that `FIONREAD` stores.
        let read = unsafe { ioctl(self.reader.as_raw_fd(), FIONREAD, &raw mut bytes) };
        assert_eq!(read, 0, "the pipe's count");
        usize::try_from(bytes).unwrap()
    }

    fn read(&mut self, len: usize) -> String {
        self.free(self.filled);
        let mut text = Vec::new();
        while text.len() < len {
            let mut part = std::vec![0u8; 4096];
            let read = self.reader.read(&mut part).unwrap();
            text.extend_from_slice(&part[..read]);
        }
        String::from_utf8(text).unwrap()
    }

    fn end(mut self) {
        use std::os::fd::AsRawFd;
        // SAFETY: `saved` is open, and `dup2` repoints descriptor 2 at it.
        assert_eq!(unsafe { dup2(self.saved.as_raw_fd(), 2) }, 2);
        drop(self.filling);
        let mut rest = Vec::new();
        self.reader.read_to_end(&mut rest).unwrap();
        assert_eq!(rest, b"", "the text behind the expected one");
    }
}

fn installed() {
    unsafe { spdk_sys_log_disable_syslog() };
    hold();
    release();
}

const BEHIND_CHILD: &str = "log_tests::a_behind_child_holds_twice_behind_a_stalled_dpdk_line";

#[test]
fn a_behind_child_holds_twice_behind_a_stalled_dpdk_line() {
    if std::env::var_os(MARKER).is_none() {
        return;
    }
    installed();
    let mut stalled = Stalled::begin();
    let forward = std::thread::spawn(|| dpdk_said("stalled\n"));
    writing_task();
    let kept = ["first\n", "second\n"].map(|line| {
        hold();
        let returned = returns(move || dpdk_said(line));
        release();
        (returned, taken(HELD))
    });
    let text = stalled.read("stalled\n".len());
    stalled.end();
    forward.join().unwrap();
    assert_eq!(text, "stalled\n");
    let expected = ["first\n", "second\n"].map(|line| (true, (String::from(line), 0)));
    assert_eq!(kept, expected);
}

#[test]
fn a_hold_behind_a_dpdk_line_stalled_outside_it_keeps_dpdk_s_lines() {
    assert_eq!(child_stderr(BEHIND_CHILD), "");
}

const SPDK_BEHIND_CHILD: &str =
    "log_tests::an_spdk_child_logs_in_a_hold_behind_a_stalled_dpdk_line";

#[test]
fn an_spdk_child_logs_in_a_hold_behind_a_stalled_dpdk_line() {
    if std::env::var_os(MARKER).is_none() {
        return;
    }
    installed();
    let mut stalled = Stalled::begin();
    dpdk_said("stalled\n");
    writing_task();
    hold();
    let returned = returns(|| {
        said(ERROR, c"held");
    });
    release();
    let (held, refused) = taken(HELD);
    let text = stalled.read("stalled\n".len());
    stalled.end();
    assert_eq!(text, "stalled\n");
    let expected = format!("{SAID}held\n");
    assert_eq!(
        (returned, held.get(STAMP..), refused),
        (true, Some(&*expected), 0)
    );
}

#[test]
fn a_hold_behind_a_dpdk_line_stalled_outside_it_keeps_an_spdk_line() {
    assert_eq!(child_stderr(SPDK_BEHIND_CHILD), "");
}

const OVERFLOW_CHILD: &str = "log_tests::an_overflow_child_fills_the_queue_behind_a_stalled_line";

#[test]
fn an_overflow_child_fills_the_queue_behind_a_stalled_line() {
    if std::env::var_os(MARKER).is_none() {
        return;
    }
    installed();
    let numbered = |from: usize, to: usize| (from..to).map(|line| format!("{line:05}\n"));
    let sized = |lens: &[usize]| -> Vec<String> {
        let line = |len: &usize| format!("{}\n", "b".repeat(len - 1));
        lens.iter().map(line).collect()
    };
    let block = [1024; QUEUE_BYTES / 1024 - 1];
    let last = QUEUE_LINES - 1;
    let together: String = numbered(last, last + 4).collect();
    let rows: [(Vec<String>, usize, &str); 4] = [
        (numbered(0, last).chain([together]).collect(), 3, ""),
        (sized(&[&block[..], &[1023, 1, 1]].concat()), 1, ""),
        (sized(&[&block[..], &[1025, 1]].concat()), 2, ""),
        (
            numbered(0, last)
                .chain(["part".into(), "\n".into()])
                .collect(),
            1,
            "\n",
        ),
    ];
    for (texts, dropped, ended) in rows {
        let mut stalled = Stalled::begin();
        dpdk_said("taken\n");
        let writer = writing_task();
        let status = std::fs::read_to_string(writer.join("status")).unwrap();
        let lines = texts.iter().flat_map(|text| text.split_inclusive('\n'));
        let lines: Vec<&str> = lines.collect();
        let kept = lines[..lines.len() - dropped].concat();
        let count = format!("spdk-sys: the queue of DPDK's log lines dropped {dropped} lines\n");
        let whole = format!("taken\n{kept}{ended}{count}behind\n");
        let returned = returns(move || texts.iter().for_each(|text| dpdk_said(text)));
        if !returned {
            unsafe { _exit(4) };
        }
        // The extra byte confirms that output has advanced past `taken\n` before the test submits `behind\n`.
        let mut text = stalled.read("taken\n".len() + 1);
        dpdk_said("behind\n");
        text += &stalled.read(whole.len().saturating_sub(text.len()));
        stalled.end();
        assert!(text == whole, "{dropped} dropped: {:?}", text.get(..200));
        let blocked = status
            .lines()
            .find_map(|line| line.strip_prefix("SigBlk:\t"));
        let blocked = u64::from_str_radix(blocked.unwrap(), 16).unwrap();
        assert_ne!(blocked & (1 << (SIGTERM - 1)), 0, "the writer's signals");
    }
}

#[test]
fn a_full_queue_drops_and_counts_each_line_until_the_writer_takes_its_batch() {
    assert_eq!(child_stderr(OVERFLOW_CHILD), "");
}

const EXIT_CHILD: &str = "log_tests::an_exit_child_ends_behind_queued_lines_and_an_unflushed_text";

fn queued_lines() -> String {
    let line = |line| format!("{line:05} {}\n", "q".repeat(32));
    (1..QUEUE_LINES).map(line).collect()
}

/// The text without a newline stays in the stream's buffer until a flush.
fn queues_lines_and_leaves_a_text_unflushed() {
    queued_lines().split_inclusive('\n').for_each(dpdk_said);
    // SAFETY: the shim's stream is open, and the text is NUL-terminated.
    unsafe { fputs(c"unflushed".as_ptr(), spdk_sys_log_stream().cast()) };
}

#[test]
fn an_exit_child_ends_behind_queued_lines_and_an_unflushed_text() {
    if std::env::var_os(MARKER).is_none() {
        return;
    }
    installed();
    queues_lines_and_leaves_a_text_unflushed();
}

#[test]
fn an_exit_writes_the_queue_and_the_stream_s_unflushed_text() {
    let whole = format!("{}unflushed", queued_lines());
    let text = child_stderr(EXIT_CHILD);
    assert!(text == whole, "{} of {}", text.len(), whole.len());
}

const HANDLER_CHILD: &str = "log_tests::a_handler_child_logs_from_an_exit_handler_ahead_of_a_hold";

extern "C" fn logs_at_exit() {
    queues_lines_and_leaves_a_text_unflushed();
}

#[test]
fn a_handler_child_logs_from_an_exit_handler_ahead_of_a_hold() {
    if std::env::var_os(MARKER).is_none() {
        return;
    }
    assert_eq!(unsafe { atexit(logs_at_exit) }, 0);
    installed();
}

/// After the handler returns, a stream flush makes `unflushed` available to the writer thread.
#[test]
fn an_exit_writes_the_lines_of_an_exit_handler_registered_ahead_of_the_first_hold() {
    let whole = format!("{}unflushed", queued_lines());
    let text = child_stderr(HANDLER_CHILD);
    assert!(text == whole, "{} of {}", text.len(), whole.len());
}

const STUCK_CHILD: &str = "log_tests::a_stuck_child_ends_behind_a_stalled_dpdk_line";
const DRAINED: Duration = Duration::from_secs(4);

#[test]
fn a_stuck_child_ends_behind_a_stalled_dpdk_line() {
    if std::env::var_os(MARKER).is_none() {
        return;
    }
    installed();
    std::mem::forget(Stalled::begin());
    dpdk_said("stalled\n");
    writing_task();
    std::thread::spawn(|| {
        std::thread::sleep(DRAINED);
        unsafe { _exit(5) }
    });
}

#[test]
fn an_exit_behind_a_stalled_standard_error_waits_one_second_for_the_queue() {
    let began = Instant::now();
    assert_eq!(child_stderr(STUCK_CHILD), "");
    let ran = began.elapsed();
    assert!(ran >= Duration::from_secs(1), "{ran:?}");
}

const UNHELD_CHILD: &str = "log_tests::an_unheld_child_ends_behind_a_stalled_spdk_line";

#[test]
fn an_unheld_child_ends_behind_a_stalled_spdk_line() {
    if std::env::var_os(MARKER).is_none() {
        return;
    }
    installed();
    std::mem::forget(Stalled::begin());
    std::thread::spawn(|| said(ERROR, c"stalled"));
    writing_task();
    std::thread::spawn(|| {
        std::thread::sleep(DRAINED);
        unsafe { _exit(5) }
    });
}

#[test]
fn an_exit_behind_a_stalled_spdk_line_ends() {
    assert_eq!(child_stderr(UNHELD_CHILD), "");
}

const BESIDE_CHILD: &str = "log_tests::a_beside_child_logs_through_dpdk_beside_a_line_in_parts";

#[test]
fn a_beside_child_logs_through_dpdk_beside_a_line_in_parts() {
    if std::env::var_os(MARKER).is_none() {
        return;
    }
    installed();
    let mut stalled = Stalled::begin();
    let whole = format!("{SAID}{}\nbeside\n", "s".repeat(PARTED));
    let line = CString::new("s".repeat(PARTED)).unwrap();
    let long = std::thread::spawn(move || said(ERROR, &line));
    writing_task();
    dpdk_said("beside\n");
    std::thread::sleep(Duration::from_millis(20));
    let text = stalled.read(STAMP + whole.len());
    stalled.end();
    assert!(long.join().unwrap());
    assert!(text.get(STAMP..) == Some(&*whole), "the line's parts");
}

#[test]
fn a_dpdk_line_stands_behind_the_last_part_of_an_spdk_line_in_progress() {
    assert_eq!(child_stderr(BESIDE_CHILD), "");
}

const LOCKED_CHILD: &str =
    "log_tests::a_locked_child_logs_under_the_c_stream_s_lock_beside_a_logger";

#[test]
fn a_locked_child_logs_under_the_c_stream_s_lock_beside_a_logger() {
    if std::env::var_os(MARKER).is_none() {
        return;
    }
    installed();
    let returned = returns(|| {
        // SAFETY: `C_STDERR` points to the C library's open `stderr` stream.
        unsafe { flockfile(C_STDERR) };
        let beside = std::thread::spawn(|| said(ERROR, c"beside"));
        // The second logger returns while this thread owns the C stream's lock.
        beside.join().unwrap();
        said(ERROR, c"under the lock");
        unsafe { funlockfile(C_STDERR) };
    });
    if !returned {
        unsafe { _exit(4) };
    }
}

#[test]
fn an_owner_of_the_c_stream_s_lock_logs_beside_another_logger() {
    let text = child_stderr(LOCKED_CHILD);
    let mut said: Vec<&str> = text
        .lines()
        .map(|line| &line[STAMP + SAID.len()..])
        .collect();
    said.sort_unstable();
    assert_eq!(said, ["beside", "under the lock"]);
}

const FULL_CHILD: &str = "log_tests::a_full_child_logs_to_a_full_nonblocking_pipe";

/// The pipe reserves `2 * MARK.len()` bytes so both marks fit while each round's longer log lines exceed the available space.
const MARK: &str = "mark\n";

#[test]
fn a_full_child_logs_to_a_full_nonblocking_pipe() {
    use std::os::fd::AsRawFd;
    if std::env::var_os(MARKER).is_none() {
        return;
    }
    installed();
    let mut stalled = Stalled::begin();
    // SAFETY: both descriptors are open, and `dup2` repoints descriptor 2, which no `OwnedFd` owns.
    assert_eq!(unsafe { dup2(stalled.filling.as_raw_fd(), 2) }, 2);
    stalled.leave(2 * MARK.len());
    // Observing a round's `MARK` confirms the writer has attempted that round's preceding line.
    let logged = |round: usize| {
        dpdk_said("refused by the full pipe\n");
        dpdk_said(MARK);
        let began = Instant::now();
        while stalled.held() < stalled.filled + round * MARK.len() {
            if began.elapsed() >= RETURNS {
                return false;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        returns(|| {
            said(ERROR, c"refused");
        })
    };
    let returned = [logged(1), limited(RLIMIT_NOFILE, 0, || logged(2))];
    if returned != [true; 2] {
        unsafe { _exit(if returned[0] { 5 } else { 4 }) };
    }
    let whole = format!("{MARK}{MARK}behind\n");
    stalled.free(stalled.filled);
    dpdk_said("behind\n");
    let text = stalled.read(whole.len());
    stalled.end();
    assert_eq!(text, whole, "the text behind four refused lines");
}

/// After the filler drains, the pipe yields exactly two `MARK` lines followed by `behind\n`.
#[test]
fn a_line_on_a_full_nonblocking_standard_error_blocks_no_later_line() {
    assert_eq!(child_stderr(FULL_CHILD), "");
}

const TORN_CHILD: &str =
    "log_tests::a_torn_child_logs_a_long_line_where_its_second_part_alone_fits";
const ROOM: usize = 1024;

#[test]
fn a_torn_child_logs_a_long_line_where_its_second_part_alone_fits() {
    use std::io::Write;
    use std::os::fd::AsRawFd;
    if std::env::var_os(MARKER).is_none() {
        return;
    }
    installed();
    let second = STAMP + SAID.len() + LONG + 1 - LINE;
    assert!(second <= ROOM && ROOM < LINE, "premise: {second} bytes");
    let mut stalled = Stalled::begin();
    // SAFETY: both descriptors are open, and `dup2` repoints descriptor 2, which no `OwnedFd` owns.
    assert_eq!(unsafe { dup2(stalled.filling.as_raw_fd(), 2) }, 2);
    stalled.leave(ROOM);
    said(ERROR, &CString::new("x".repeat(LONG)).unwrap());
    let fits = stalled.filling.write(&std::vec![0u8; second]).ok();
    stalled.filled += fits.unwrap_or(0);
    stalled.free(stalled.filled);
    stalled.end();
    assert_eq!(fits, Some(second), "premise: the room takes a second part");
}

#[test]
fn a_long_line_whose_first_part_is_refused_writes_no_second_part() {
    assert_eq!(child_stderr(TORN_CHILD), "");
}

#[cfg(not(spdk_sys_asan))]
fn queued_where_no_thread_starts() {
    unsafe { spdk_sys_log_disable_syslog() };
    limited(RLIMIT_AS, 1, || {
        assert!(std::thread::Builder::new().spawn(|| ()).is_err());
        hold();
    });
    dpdk_said("held\n");
    assert_eq!(taken(HELD), (String::from("held\n"), 0));
    release();
    let queued = c"queued\n";
    let behind = limited(RLIMIT_AS, 1, || {
        errno_behind(EACCES, || {
            // SAFETY: both strings are NUL-terminated and outlive the call, and the format's one `%s` reads `queued`.
            unsafe { rte_log(DPDK_ERROR, DPDK_EAL, c"%s".as_ptr(), queued.as_ptr()) };
        })
    });
    assert_eq!(
        behind, EACCES,
        "errno behind a DPDK line whose thread start failed"
    );
}

#[cfg(not(spdk_sys_asan))]
const UNSTARTED_CHILD: &str = "log_tests::an_unstarted_child_logs_again_once_a_thread_can_start";

#[cfg(not(spdk_sys_asan))]
#[test]
fn an_unstarted_child_logs_again_once_a_thread_can_start() {
    if std::env::var_os(MARKER).is_none() {
        return;
    }
    queued_where_no_thread_starts();
    let mut stalled = Stalled::begin();
    dpdk_said("behind\n");
    writing_task();
    let text = stalled.read("queued\nbehind\n".len());
    stalled.end();
    assert_eq!(text, "queued\nbehind\n");
}

#[cfg(not(spdk_sys_asan))]
#[test]
fn a_hold_whose_writer_thread_does_not_start_keeps_dpdk_s_lines_and_a_later_line_starts_it() {
    assert_eq!(child_stderr(UNSTARTED_CHILD), "");
}

#[cfg(not(spdk_sys_asan))]
const LAST_CHILD: &str = "log_tests::a_last_child_ends_behind_a_line_queued_where_no_thread_starts";

#[cfg(not(spdk_sys_asan))]
#[test]
fn a_last_child_ends_behind_a_line_queued_where_no_thread_starts() {
    if std::env::var_os(MARKER).is_none() {
        return;
    }
    queued_where_no_thread_starts();
}

#[cfg(not(spdk_sys_asan))]
#[test]
fn an_exit_starts_the_writer_thread_for_lines_that_no_thread_took() {
    assert_eq!(child_stderr(LAST_CHILD), "queued\n");
}
