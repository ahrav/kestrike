#![cfg(unix)]

use std::fs::File;
use std::io::Write;
use std::os::fd::OwnedFd;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const FUNCTION: &str = "fn listed() {}\n";
const UNPARSED: &str = "fn (\n";

fn listed(source: &str, stdout: Stdio, stderr: Stdio) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_source-anchors"));
    fed(&mut command, source, stdout, stderr)
}

fn fed(command: &mut Command, source: &str, stdout: Stdio, stderr: Stdio) -> Output {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(stdout)
        .stderr(stderr)
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    input.write_all(source.as_bytes()).unwrap();
    drop(input);
    child.wait_with_output().unwrap()
}

/// The child starts with `SIGXFSZ` unblocked at its default action, a soft file size limit of zero and a soft
/// core limit of zero.
fn at_the_file_size_limit(source: &str, stdout: Stdio, stderr: Stdio) -> Output {
    use std::os::unix::process::CommandExt;
    let limited = || {
        let done = |done: bool| match done {
            true => Ok(()),
            false => Err(std::io::Error::last_os_error()),
        };
        // SAFETY: `signal` is a zeroed set that `sigemptyset` and `sigaddset` fill before `sigprocmask` reads
        // it, and a null old mask is valid. `held` is writable storage for one `rlimit`, which each
        // `getrlimit` fills before `setrlimit` reads the changed copy.
        unsafe {
            let mut signal: libc::sigset_t = std::mem::zeroed();
            done(libc::sigemptyset(&mut signal) == 0)?;
            done(libc::sigaddset(&mut signal, libc::SIGXFSZ) == 0)?;
            done(libc::signal(libc::SIGXFSZ, libc::SIG_DFL) != libc::SIG_ERR)?;
            done(libc::sigprocmask(libc::SIG_UNBLOCK, &signal, std::ptr::null_mut()) == 0)?;
            let mut held: libc::rlimit = std::mem::zeroed();
            for limit in [libc::RLIMIT_FSIZE, libc::RLIMIT_CORE] {
                done(libc::getrlimit(limit, &mut held) == 0)?;
                held.rlim_cur = 0;
                done(libc::setrlimit(limit, &held) == 0)?;
            }
        }
        Ok(())
    };
    let mut command = Command::new(env!("CARGO_BIN_EXE_source-anchors"));
    // SAFETY: between `fork` and `exec` the closure makes system calls on its own stack, which change the
    // child's signal mask, its disposition of `SIGXFSZ` and its soft limits.
    unsafe { command.pre_exec(limited) };
    fed(&mut command, source, stdout, stderr)
}

fn unnamed_file(name: &str) -> (File, File) {
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("listing-{}-{name}", std::process::id()));
    let file = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    (file.try_clone().unwrap(), file)
}

/// `closed_pipe` returns the write end only after a probe write fails with a broken pipe. A child that another
/// case forks while both ends are open holds a copy of the read end until its `execve`, so the probe repeats for
/// up to ten seconds.
fn closed_pipe() -> File {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let mut writer = File::from(OwnedFd::from(writer));
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        match writer.write(b"x") {
            Err(refusal) => {
                assert_eq!(refusal.kind(), std::io::ErrorKind::BrokenPipe);
                return writer;
            }
            Ok(_) => assert!(Instant::now() < until, "the pipe's read end stayed open"),
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn refused_listing(stdout: File) -> (Option<i32>, bool) {
    let output = listed(FUNCTION, Stdio::from(stdout), Stdio::piped());
    let said = String::from_utf8_lossy(&output.stderr);
    let named = said.starts_with("source-anchors: standard output: ") && said.lines().count() == 1;
    (output.status.code(), named)
}

/// A descriptor opened for reading answers a write with `EBADF`, which the standard library's `Stdout` reports
/// as a write that succeeded.
#[test]
fn a_listing_that_a_read_only_standard_output_refuses_exits_2_and_names_the_stream() {
    let reader = File::open("/dev/null").unwrap();
    assert_eq!(refused_listing(reader), (Some(2), true));
}

#[test]
fn a_listing_whose_reader_has_gone_exits_2_and_names_the_stream() {
    assert_eq!(refused_listing(closed_pipe()), (Some(2), true));
}

#[test]
fn a_listing_into_a_full_device_exits_2_and_names_the_stream() {
    let full = File::options().write(true).open("/dev/full").unwrap();
    assert_eq!(refused_listing(full), (Some(2), true));
}

#[test]
fn a_refusal_whose_line_standard_error_refuses_exits_2_and_lists_nothing() {
    let output = listed(UNPARSED, Stdio::piped(), Stdio::from(closed_pipe()));
    let listing = String::from_utf8_lossy(&output.stdout).into_owned();
    assert_eq!((output.status.code(), listing.as_str()), (Some(2), ""));
}

#[test]
fn a_listing_into_a_file_at_the_file_size_limit_exits_2_and_names_the_stream() {
    let (taken, kept) = unnamed_file("out");
    let output = at_the_file_size_limit(FUNCTION, Stdio::from(taken), Stdio::piped());
    let said = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        (output.status.code(), said.as_ref()),
        (
            Some(2),
            "source-anchors: standard output: File too large (os error 27)\n"
        )
    );
    assert_eq!(kept.metadata().unwrap().len(), 0);
}

#[test]
fn a_refusal_whose_line_meets_the_file_size_limit_exits_2_and_lists_nothing() {
    let (taken, kept) = unnamed_file("err");
    let output = at_the_file_size_limit(UNPARSED, Stdio::piped(), Stdio::from(taken));
    let listing = String::from_utf8_lossy(&output.stdout).into_owned();
    assert_eq!((output.status.code(), listing.as_str()), (Some(2), ""));
    assert_eq!(kept.metadata().unwrap().len(), 0);
}

#[test]
fn open_streams_take_the_listing_at_0_and_the_refusal_at_2() {
    let output = listed(FUNCTION, Stdio::piped(), Stdio::piped());
    let listing = String::from_utf8_lossy(&output.stdout).into_owned();
    assert_eq!(
        (output.status.code(), listing.as_str(), &output.stderr[..]),
        (Some(0), "production\titem\tfn listed\n", &b""[..])
    );
    let refused = listed(UNPARSED, Stdio::piped(), Stdio::piped());
    let said = String::from_utf8_lossy(&refused.stderr);
    assert_eq!(
        (refused.status.code(), &refused.stdout[..]),
        (Some(2), &b""[..])
    );
    assert!(
        said.starts_with("source-anchors: the source does not parse as Rust: "),
        "{said}"
    );
}
