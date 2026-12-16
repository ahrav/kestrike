//! The validator's tool wraps its usage and help for the terminal on standard output where
//! `COLUMNS` names no width, as the frozen script's argument reader does. The help cases start the
//! built binary as `chaos-validate-contract --help` with standard output on a terminal of a set
//! width, or on a pipe, and compare what it wrote there with what the script wrote. The refusal
//! case starts it with no argument and standard output on a terminal, and compares the usage error
//! it wrote on standard error, a pipe, and its exit status 2.
//!
//! The recorded texts come from the blob `d25884c62ff4` of `chaos/tools/validate_contract.py`
//! under Python 3.9.25, started as `python3 -I -B` from a copy named `chaos-validate-contract`, so
//! the argument reader took the tool's name as the program name. `WIDE` holds the help for 100
//! columns in full and `NARROW_ERROR` and `WIDE_ERROR` the two refusals; each other row holds the
//! SHA-256 and the length of its text.

use std::fs::File;
use std::io::Read as _;
use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::python::hexdigest;
use kestrike_tools::tools::chaos_validate_contract::NAME;

use super::support::top;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

/// The variables the recorder started the script with.
const ENVIRONMENT: [(&str, &str); 2] = [("LC_ALL", "C.UTF-8"), ("PATH", "/usr/bin:/bin")];

/// The cases treat a tool that leaves its terminal open after 60 seconds as hung.
const LIMIT: Duration = Duration::from_secs(60);

const WIDE: &str = "\
usage: chaos-validate-contract [-h] [--root ROOT] [--project PROJECT] [--receipts RECEIPTS]
                               [--build BUILD] [--freeze-commit FULL-ID | --frozen FROZEN]
                               [--claim | --check-claim FILE]
                               ledger

Validate a chaos campaign contract and render its readiness claim.

positional arguments:
  ledger

optional arguments:
  -h, --help            show this help message and exit
  --root ROOT           repository root: check judge scripts, receipt digests and frozen paths
                        against the tree
  --project PROJECT     chaos/project.yaml
  --receipts RECEIPTS   directory of judge and probe receipts: check every status against them
  --build BUILD         full digest of the build now on the copy, as the harness records it: a
                        status about another build is a finding

freeze:
  --freeze-commit FULL-ID
                        compare rows and frozen paths with this commit, which the owner names by
                        its full id
  --frozen FROZEN       compare rows with a saved copy of the frozen ledger

claim:
  --claim               print READINESS.md for a valid contract
  --check-claim FILE    report a READINESS.md that differs from what --claim prints
";

/// Each row: the terminal's columns, the value of `COLUMNS` if the row sets one, and the SHA-256
/// and the length of the script's standard output.
const ROWS: [(u16, Option<&str>, &str, usize); 7] = [
    (
        0,
        None,
        "38a0951ed9df80bbd9b0fc98eb0dd4c6b0b5b6b66848fef520e2f62da7cd1bf1",
        1357,
    ),
    (
        40,
        None,
        "8685cc462707dc61e0e4a8519f9d678da17b9c5eb784d701d86868a06dd7003e",
        1618,
    ),
    (
        100,
        None,
        "81fd448d4a997857d315bbf745c0cfec3fb8a6f0ce3a3bb0b7c1461e3061a219",
        1293,
    ),
    (
        200,
        None,
        "f3476502504349aefed8d5814a7b23eda35f8510b523477289d9a6f814e8af24",
        1128,
    ),
    (
        100,
        Some("60"),
        "64dbad1c6f26166f179df0d0baf46b429d0d222054e15094ec3b3c8d2dc8b97b",
        1602,
    ),
    (
        100,
        Some("0"),
        "81fd448d4a997857d315bbf745c0cfec3fb8a6f0ce3a3bb0b7c1461e3061a219",
        1293,
    ),
    (
        100,
        Some("x"),
        "81fd448d4a997857d315bbf745c0cfec3fb8a6f0ce3a3bb0b7c1461e3061a219",
        1293,
    ),
];

/// `PIPED` holds the SHA-256 digest and byte length of the script's standard output when a pipe
/// selects the 80-column wrap width.
const PIPED: (&str, usize) = (
    "df93747f6b7cb3a8b342953df15b8c1ec9ea9d06274b48a9be3f91ff87757044",
    1396,
);

fn help(columns: Option<&str>) -> Command {
    let mut command = Command::new(BINARY);
    command
        .arg(top())
        .args([NAME, "--help"])
        .env_clear()
        .envs(ENVIRONMENT)
        .stdin(Stdio::null())
        .stderr(Stdio::piped());
    if let Some(columns) = columns {
        command.env("COLUMNS", columns);
    }
    command
}

/// `terminal` opens a pseudoterminal of `columns` columns in raw mode, so the bytes read from the
/// first descriptor are the bytes written to the second, and gives both ends. Both descriptors are
/// created with `O_CLOEXEC`, so a program another case starts meanwhile holds neither after its
/// `exec`.
pub(super) fn terminal(columns: u16) -> (File, OwnedFd) {
    let size = libc::winsize {
        ws_row: 24,
        ws_col: columns,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
    let failed = |what: &str| -> ! { panic!("{what}: {}", std::io::Error::last_os_error()) };
    // SAFETY: `posix_openpt` takes its flags by value and returns a new descriptor or -1.
    let master = unsafe { libc::posix_openpt(flags) };
    if master < 0 {
        failed("a terminal opens");
    }
    // SAFETY: `posix_openpt` returned a new open descriptor that this call alone owns.
    let master = unsafe { File::from_raw_fd(master) };
    // SAFETY: `grantpt` and `unlockpt` take the open descriptor by value.
    let unlocked = unsafe {
        libc::grantpt(master.as_raw_fd()) == 0 && libc::unlockpt(master.as_raw_fd()) == 0
    };
    if !unlocked {
        failed("the terminal is unlocked");
    }
    // SAFETY: `TIOCGPTPEER` takes the open descriptor and open flags by value and returns a new
    // descriptor of the terminal's other end or -1.
    let slave = unsafe { libc::ioctl(master.as_raw_fd(), libc::TIOCGPTPEER, flags) };
    if slave < 0 {
        failed("the terminal's other end opens");
    }
    // SAFETY: the ioctl returned a new open descriptor that this call alone owns.
    let slave = unsafe { OwnedFd::from_raw_fd(slave) };
    // SAFETY: `libc::termios` on Linux holds integers and integer arrays alone, so the all-zero
    // value is a valid one.
    let mut modes: libc::termios = unsafe { std::mem::zeroed() };
    // SAFETY: `TIOCSWINSZ` reads one `winsize` through the pointer. `tcgetattr` and `tcsetattr`
    // use the open `slave` descriptor, and all three calls on `modes` receive a valid pointer.
    let set = unsafe {
        libc::ioctl(slave.as_raw_fd(), libc::TIOCSWINSZ, &raw const size) == 0
            && libc::tcgetattr(slave.as_raw_fd(), &raw mut modes) == 0
            && {
                libc::cfmakeraw(&raw mut modes);
                libc::tcsetattr(slave.as_raw_fd(), libc::TCSANOW, &raw const modes) == 0
            }
    };
    if !set {
        failed("the terminal takes its size and raw mode");
    }
    (master, slave)
}

/// `shown` starts the tool with standard output on a terminal of `width` columns and gives what
/// [`drained`] read from the terminal's other end, with the tool's standard error and exit status.
fn shown(width: u16, columns: Option<&str>) -> (Vec<u8>, String, Option<i32>) {
    let (mut master, slave) = terminal(width);
    let mut child = {
        let mut command = help(columns);
        command.stdout(slave);
        command.spawn().expect("the tool starts")
    };
    let given = drained(&mut master, &mut child);
    let output = child.wait_with_output().expect("the tool is reaped");
    let said = String::from_utf8(output.stderr).expect("standard error is UTF-8");
    (given, said, output.status.code())
}

/// `drained` gives what the terminal's end `master` read. The read ends at the first zero-byte
/// read or `EIO`. `drained` retries interrupted polls and reads. It attempts to kill `child` and
/// panics if the poll times out, the `LIMIT` budget expires, or the poll or the read fails after
/// retries for `Interrupted`. A poll returning `EIO` takes the failure path.
pub(super) fn drained(master: &mut File, child: &mut std::process::Child) -> Vec<u8> {
    let begun = Instant::now();
    let mut given = Vec::new();
    let mut buffer = [0; 4096];
    let stopped = |child: &mut std::process::Child, why: String| -> ! {
        let killed = child.kill();
        let ended = child.wait();
        panic!("{why}: {killed:?}, {ended:?}");
    };
    loop {
        let left = LIMIT.saturating_sub(begun.elapsed());
        let mut ready = libc::pollfd {
            fd: master.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let wait = i32::try_from(left.as_millis()).expect("the limit fits a poll");
        // SAFETY: `poll` reads and writes the one `pollfd` the pointer names for the call.
        let polled = unsafe { libc::poll(&raw mut ready, 1, wait) };
        if polled < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            stopped(child, format!("the terminal is polled: {error}"));
        }
        if polled == 0 || left.is_zero() {
            stopped(child, format!("the tool held its terminal past {LIMIT:?}"));
        }
        match master.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => given.extend_from_slice(&buffer[..count]),
            Err(error) if error.raw_os_error() == Some(libc::EIO) => break,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => stopped(child, format!("the terminal reads: {error}")),
        }
    }
    given
}

#[test]
fn the_help_wraps_for_the_terminal_on_standard_output_where_columns_names_no_width() {
    for (width, columns, digest, length) in ROWS {
        let (given, said, code) = shown(width, columns);
        let text = String::from_utf8_lossy(&given);
        assert_eq!((said.as_str(), code), ("", Some(0)));
        assert!(
            super::freeze_help::matches_digest(digest, length, &given),
            "{width} columns, COLUMNS {columns:?}:\n{text}"
        );
        if (width, columns) == (100, None) {
            assert_eq!(given, super::freeze_help::current(WIDE.as_bytes()).as_ref());
        }
    }
    assert_eq!(
        (hexdigest(WIDE.as_bytes()).as_str(), WIDE.len()),
        (ROWS[2].2, ROWS[2].3)
    );
}

#[test]
fn the_help_wraps_for_eighty_columns_on_a_pipe() {
    let output = help(None).output().expect("the tool runs");
    let text = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        (output.stderr.as_slice(), output.status.code()),
        (b"".as_slice(), Some(0))
    );
    assert!(
        super::freeze_help::matches_digest(PIPED.0, PIPED.1, &output.stdout),
        "{text}"
    );
}

/// With no arguments and standard output on a 40-column terminal, the script writes this message
/// to standard error and exits with status 2.
const NARROW_ERROR: &str = "\
usage: chaos-validate-contract
       [-h] [--root ROOT]
       [--project PROJECT]
       [--receipts RECEIPTS]
       [--build BUILD]
       [--freeze-commit FULL-ID | --frozen FROZEN]
       [--claim | --check-claim FILE]
       ledger
chaos-validate-contract: error: the following arguments are required: ledger
";

/// With no arguments and standard output on a 200-column terminal, the script writes this message
/// to standard error and exits with status 2.
const WIDE_ERROR: &str = "\
usage: chaos-validate-contract [-h] [--root ROOT] [--project PROJECT] [--receipts RECEIPTS] \
[--build BUILD] [--freeze-commit FULL-ID | --frozen FROZEN] [--claim | --check-claim FILE] ledger
chaos-validate-contract: error: the following arguments are required: ledger
";

#[test]
fn a_usage_error_on_standard_error_wraps_for_the_terminal_on_standard_output() {
    for (width, owed) in [(40, NARROW_ERROR), (200, WIDE_ERROR)] {
        let (_master, slave) = terminal(width);
        let mut command = Command::new(BINARY);
        command
            .arg(top())
            .arg(NAME)
            .env_clear()
            .envs(ENVIRONMENT)
            .stdin(Stdio::null())
            .stdout(slave);
        let output = command.output().expect("the tool runs");
        let said = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            (said.as_ref(), output.status.code()),
            (owed, Some(2)),
            "{width}"
        );
    }
    assert_eq!((NARROW_ERROR.len(), WIDE_ERROR.len()), (316, 267));
}
