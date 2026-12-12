//! The child exercises the log hold; the parent checks the child's standard error.

use std::ffi::{CStr, CString, c_char, c_int};
use std::format;
use std::process::Command;
use std::string::String;
use std::vec::Vec;

use crate::{
    spdk_nvme_transport_id, spdk_nvme_transport_id_parse, spdk_sys_log_disable_syslog,
    spdk_sys_log_hold, spdk_sys_log_release, spdk_sys_log_take,
};

unsafe extern "C" {
    fn spdk_log(
        level: c_int,
        file: *const c_char,
        line: c_int,
        func: *const c_char,
        format: *const c_char,
        ...
    );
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
