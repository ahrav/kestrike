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
    run(&mut command, source, stdout, stderr)
}

fn run(command: &mut Command, source: &str, stdout: Stdio, stderr: Stdio) -> Output {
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
    refusal(&listed(FUNCTION, Stdio::from(stdout), Stdio::piped()))
}

fn refusal(output: &Output) -> (Option<i32>, bool) {
    let said = String::from_utf8_lossy(&output.stderr);
    let named = said.starts_with("source-anchors: standard output: ") && said.lines().count() == 1;
    (output.status.code(), named)
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod limited {
    use std::ffi::c_int;
    use std::fs::File;
    use std::os::unix::process::CommandExt;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};

    use super::{FUNCTION, refusal, run};

    const LIMIT_BYTES: u64 = 1 << 20;
    const RLIMIT_FSIZE: c_int = 1;
    const RLIMIT_CORE: c_int = 4;
    const SIGXFSZ: c_int = 25;
    const SIG_DFL: usize = 0;
    const SIG_ERR: usize = usize::MAX;

    #[repr(C)]
    struct Limit {
        soft: u64,
        hard: u64,
    }

    unsafe extern "C" {
        fn getrlimit(resource: c_int, limit: *mut Limit) -> c_int;
        fn setrlimit(resource: c_int, limit: *const Limit) -> c_int;
        fn signal(signal: c_int, action: usize) -> usize;
    }

    fn below_limit(room: u64) -> File {
        let name = format!("source-anchors-streams-limit-{}-{room}", std::process::id());
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
        let file = File::options()
            .append(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        file.set_len(LIMIT_BYTES - room).unwrap();
        std::fs::remove_file(&path).unwrap();
        file
    }

    fn cap(command: &mut Command) {
        let cap = || {
            let done = |done: bool| match done {
                true => Ok(()),
                false => Err(std::io::Error::last_os_error()),
            };
            let mut held = Limit { soft: 0, hard: 0 };
            // SAFETY: `SIG_DFL` selects the default signal action. `held` is writable storage for one `rlimit`
            // of two 64-bit words, which each `getrlimit` fills before `setrlimit` reads the changed copy.
            unsafe {
                done(signal(SIGXFSZ, SIG_DFL) != SIG_ERR)?;
                done(getrlimit(RLIMIT_FSIZE, &mut held) == 0)?;
                held.soft = LIMIT_BYTES;
                done(setrlimit(RLIMIT_FSIZE, &held) == 0)?;
                done(getrlimit(RLIMIT_CORE, &mut held) == 0)?;
                held.soft = 0;
                done(setrlimit(RLIMIT_CORE, &held) == 0)
            }
        };
        // SAFETY: Between fork and exec, `cap` uses stack storage, the async-signal-safe `signal`, and
        // `getrlimit` and `setrlimit`, which glibc documents as AS-Safe.
        unsafe {
            command.pre_exec(cap);
        }
    }

    fn limited_listing(room: u64) -> (Option<i32>, bool) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_source-anchors"));
        cap(&mut command);
        let stdout = Stdio::from(below_limit(room));
        refusal(&run(&mut command, FUNCTION, stdout, Stdio::piped()))
    }

    #[test]
    fn a_listing_past_the_file_size_limit_exits_2_and_names_the_stream() {
        assert_eq!(limited_listing(0), (Some(2), true));
    }

    #[test]
    fn a_listing_that_the_file_size_limit_cuts_short_exits_2_and_names_the_stream() {
        assert_eq!(limited_listing(1), (Some(2), true));
    }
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
