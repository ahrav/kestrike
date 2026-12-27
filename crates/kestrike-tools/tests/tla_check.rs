#![cfg(target_os = "linux")]

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::judge_tlc::fixture::top;
use crate::verify_tlc::capture;

const HELP: &str = "usage: tla-check [-h] [--jar JAR] [--workers WORKERS] [--case SELECTED]\n                 [--tier {pr,scheduled}] [--output OUTPUT]\n\nCheck finite models, reachable scenarios, and named fault-injection outcomes.\n\noptional arguments:\n  -h, --help            show this help message and exit\n  --jar JAR\n  --workers WORKERS\n  --case SELECTED\n  --tier {pr,scheduled}\n                        Run only the cases of one profile; scheduled includes\n                        every pr case\n  --output OUTPUT       A new directory for inputs, logs, and results\n";

fn packet_stream(stdout: bool) {
    use std::fs::File;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    use crate::process_support::Pinned;
    use crate::restart::{nonblocking, read_once, waitable};

    let mut fds = [-1; 2];
    // SAFETY: pipe2 writes the two descriptors into fds.
    let made = unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_DIRECT | libc::O_CLOEXEC) };
    assert_eq!(made, 0, "{}", std::io::Error::last_os_error());
    // SAFETY: A successful pipe2 returns two descriptors owned by this test.
    let (read, write) = unsafe { (File::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    nonblocking(&read).unwrap();
    let mut read = Some(read);
    let mut binary = Command::new(env!("CARGO_BIN_EXE_kestrike-tools"));
    binary.arg(top()).arg("tla-check").stdin(Stdio::null());
    let writer = Stdio::from(write.try_clone().unwrap());
    let (code, prefix) = if stdout {
        binary.arg("--help").stdout(writer).stderr(Stdio::null());
        (0, "usage: tla-check ")
    } else {
        binary.arg("--unknown").stdout(Stdio::null()).stderr(writer);
        (2, "usage: tla-check ")
    };
    waitable().unwrap();
    let mut child = binary.spawn().unwrap();
    let pin = Pinned::child(&child);
    drop(binary);
    let end = Instant::now() + Duration::from_secs(10);
    const USAGE: usize = 1 << 20;
    let mut bytes = Vec::new();
    let status = loop {
        let fits = read_once(&mut read, &mut bytes, USAGE);
        if !matches!(fits, Ok(true)) {
            pin.signal(libc::SIGKILL).unwrap();
            child.wait().unwrap();
            panic!("the packet pipe reads within {USAGE} bytes: {fits:?}");
        }
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= end {
            pin.signal(libc::SIGKILL).unwrap();
            child.wait().unwrap();
            panic!("tla-check did not finish writing to the packet pipe");
        }
        std::thread::sleep(Duration::from_millis(1));
    };
    pin.released();
    // SAFETY: write owns the open descriptor; F_GETFL takes the descriptor alone.
    let flags = unsafe { libc::fcntl(write.as_raw_fd(), libc::F_GETFL) };
    assert_ne!(flags, -1);
    assert_eq!(flags & (libc::O_DIRECT | libc::O_NONBLOCK), libc::O_DIRECT);
    drop(write);
    while read.is_some() {
        assert!(read_once(&mut read, &mut bytes, USAGE).unwrap());
        assert!(Instant::now() < end, "the packet pipe did not reach EOF");
    }
    assert_eq!(
        status.code(),
        Some(code),
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    assert!(bytes.starts_with(prefix.as_bytes()), "{bytes:?}");
    if !stdout {
        assert!(String::from_utf8_lossy(&bytes).contains("unrecognized arguments: --unknown"));
    }
}

#[test]
fn help_writes_to_packet_mode_stdout() {
    packet_stream(true);
}

#[test]
fn a_refusal_writes_to_packet_mode_stderr() {
    packet_stream(false);
}

#[test]
fn the_runner_root_dispatches_the_help_and_document_words() {
    use kestrike_tools::json::{self, Object, Value};
    let mut outcomes = Object::new();
    for case in kestrike_tools::tla_check::cases() {
        outcomes.insert(case.name, Value::String(case.expected.into()));
    }
    let document = format!("{}\n", json::line(&Value::Object(outcomes)));
    for (args, code, output) in [
        (&["--help"][..], 0, HELP),
        (&["profiles"], 0, "[\"pr\", \"scheduled\"]\n"),
        (&["cases"], 0, document.as_str()),
        (
            &["profiles", "pr"],
            2,
            "tla-check: profiles takes no arguments\n",
        ),
        (&["cases", "pr"], 2, "tla-check: cases takes no arguments\n"),
        (
            &["properties"],
            2,
            "tla-check: properties needs one .tla file name\n",
        ),
        (
            &["properties", "../Lifecycle.tla"],
            2,
            "tla-check: properties needs one .tla file name\n",
        ),
    ] {
        let mut binary = Command::new(env!("CARGO_BIN_EXE_kestrike-tools"));
        binary
            .arg(top())
            .arg("tla-check")
            .args(args)
            .env_remove("TLA_TOOLS_JAR");
        let status = capture(binary, Duration::from_secs(10));
        assert_eq!(status.code, Some(code), "{args:?}");
        let (read, empty) = if code == 0 {
            (&status.stdout, &status.stderr)
        } else {
            (&status.stderr, &status.stdout)
        };
        assert!(empty.is_empty(), "{args:?}: {empty:?}");
        assert_eq!(read, output.as_bytes(), "{args:?}");
    }
}
