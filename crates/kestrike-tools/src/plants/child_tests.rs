use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::{Halt, Logged, Stopped, logged};
use crate::paths::tests::Scratch;
use crate::plants::tests::Opens;
use crate::process::Interrupt;

fn sh(script: &str) -> Vec<OsString> {
    ["sh", "-c", script].map(OsString::from).to_vec()
}

fn started<'a>(
    log: &'a Path,
    argv: &'a [OsString],
    env: &'a crate::environ::Environ,
    work: &'a Path,
) -> Logged<'a> {
    Logged {
        log,
        argv,
        what: "campaign sweep",
        cwd: None,
        env,
        session: false,
        work,
    }
}

fn host_env() -> crate::environ::Environ {
    std::env::vars_os().collect()
}

/// The output comes back as text with `\r\n` and `\r` read as `\n`, beside the exit, and the error
/// output stands in its own log.
#[test]
fn a_logged_child_returns_its_exit_and_its_output_as_text() {
    let scratch = Scratch::new("logged");
    let (log, env) = (scratch.0.join("sweep"), host_env());
    let argv = sh("printf 'a\\r\\nb\\rc\\n'; printf 'warned' >&2; exit 3");
    let (code, out) =
        logged(&started(&log, &argv, &env, &scratch.0), &Interrupt::new()).expect("the child runs");
    assert_eq!((code, out.as_str()), (3, "a\nb\nc\n"));
    assert_eq!(
        std::fs::read_to_string(scratch.0.join("sweep.err")).expect("reads"),
        "warned"
    );
}

/// Output that is no UTF-8 names the log from the work directory; a log that exists starts no child.
#[test]
fn a_child_without_text_or_without_a_new_log_leaves_no_verdict() {
    let scratch = Scratch::new("logged-ends");
    let (log, env) = (scratch.0.join("sweep"), host_env());
    let argv = sh("printf '\\377'");
    let Err(Stopped::NoVerdict(ending)) =
        logged(&started(&log, &argv, &env, &scratch.0), &Interrupt::new())
    else {
        panic!("output that is no UTF-8 leaves no verdict");
    };
    let reason = ending.reason().to_string();
    assert!(
        reason.starts_with("`campaign sweep` exited 0 and printed no UTF-8 text ("),
        "{reason}"
    );
    assert!(
        reason.ends_with("); its output is in sweep.out"),
        "{reason}"
    );
    let marker = scratch.0.join("ran");
    let argv = sh(&format!("touch '{}'", marker.display()));
    let Err(Stopped::NoVerdict(ending)) =
        logged(&started(&log, &argv, &env, &scratch.0), &Interrupt::new())
    else {
        panic!("a log that exists leaves no verdict");
    };
    assert_eq!(
        ending.reason().to_string(),
        "`campaign sweep` did not run: File exists"
    );
    assert!(!marker.exists(), "no child started");
}

/// A signal recorded before the start ends the run with no child started: the watch holds no open of
/// the program. The same command with no signal recorded starts the program, which the watch shows
/// first.
#[test]
fn a_recorded_signal_starts_no_child() {
    let scratch = Scratch::new("logged-signal");
    let (first, log, env) = (scratch.0.join("first"), scratch.0.join("sweep"), host_env());
    let program = scratch.0.join("program");
    let opens = Opens::inert(&program);
    let argv = [program.clone().into_os_string()];
    let interrupt = Interrupt::new();
    let ran = logged(&started(&first, &argv, &env, &scratch.0), &interrupt);
    assert_eq!(ran.expect("the child runs"), (0, String::new()));
    assert!(opens.any(), "a child that starts opens its program");
    let read = crate::plants::tests::read_elsewhere(&program);
    assert_eq!(read, b"#!/bin/true\n", "another process reads the program");
    interrupt.record(libc::SIGHUP);
    let Err(Stopped::Halt(halt)) = logged(&started(&log, &argv, &env, &scratch.0), &interrupt)
    else {
        panic!("a recorded signal ends the run");
    };
    assert_eq!(
        (halt.clone(), halt.code()),
        (Halt::Interrupted(libc::SIGHUP), 129)
    );
    assert_eq!(Halt::Failed(crate::text::Text::from("x")).code(), 4);
    assert!(!opens.any(), "no child started");
}

/// The longest a test of the descendant waits for a step that a library holding the property takes at
/// once.
const BOUND: Duration = Duration::from_secs(20);

/// `Turns` holds the three FIFOs through which the descendant of [`SHARED`] and its test take turns: the
/// descendant writes a line to `ready`, waits for a line of `release`, and writes a line to `done` as
/// its last act. The test holds both ends of `ready` and `release`, so no open and no write of either
/// side waits for the other. Dropping the value stops both waits and removes the three names before it
/// closes them, so a stand-in at any step ends: a wait that holds its FIFO reads a line, and an open
/// that comes later finds no FIFO to wait on.
struct Turns {
    dir: PathBuf,
    ready: File,
    release: File,
    done: File,
}

impl Turns {
    const NAMES: [&str; 3] = ["ready", "release", "done"];

    fn at(dir: &Path) -> Self {
        for name in Self::NAMES {
            let path = dir.join(name);
            let name = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).expect("a name");
            // SAFETY: `name` is a NUL-terminated path that outlives the call.
            let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
            assert_eq!(made, 0, "{name:?}: {}", std::io::Error::last_os_error());
        }
        let both = |name| {
            OpenOptions::new()
                .read(true)
                .write(true)
                .open(dir.join(name))
                .expect("a FIFO opens for both ends at once")
        };
        let done = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(dir.join("done"))
            .expect("a FIFO opens for reading without a writer");
        Self {
            dir: dir.to_path_buf(),
            ready: both("ready"),
            release: both("release"),
            done,
        }
    }

    /// `release` lets the descendant go on from its wait.
    fn release(&self) {
        (&self.release)
            .write_all(b"go\n")
            .expect("the release is written");
    }

    /// `stop` ends both waits: the stand-in's for the descendant, without an answer, and the
    /// descendant's for its release.
    fn stop(&self) {
        let _ = (&self.ready).write_all(b"stop\n");
        let _ = (&self.release).write_all(b"go\n");
    }

    /// `ended` returns what the descendant wrote to `done` once its last writer has closed it, which the
    /// descendant does when it exits.
    fn ended(&self) -> Vec<u8> {
        let (mut said, mut part) = (Vec::new(), [0_u8; 64]);
        let end = Instant::now() + BOUND;
        loop {
            match (&self.done).read(&mut part) {
                Ok(0) => return said,
                Ok(count) => said.extend_from_slice(&part[..count]),
                Err(error)
                    if error.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < end =>
                {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(error) => panic!("`done` is read to its end: {error}"),
            }
        }
    }
}

impl Drop for Turns {
    fn drop(&mut self) {
        self.stop();
        for name in Self::NAMES {
            let _ = std::fs::remove_file(self.dir.join(name));
        }
    }
}

/// The command writes a line to its standard output, appends a second line to the log by its name,
/// and leaves a descendant that holds the standard output it was given. The run rewinds that open
/// file description and reads the log through it, so it returns both lines and leaves the
/// description's offset at the end of what it read: the descendant's later write lands after the
/// second line.
const SHARED: &str = r#"at=$1
echo first
echo more >> "$2.out"
(
    exec 4< "$at/release" 3> "$at/done" || exit 1
    echo ready > "$at/ready" || exit 1
    read -r go <&4 || exit 1
    echo late
    echo done >&3
) &
read -r ready < "$at/ready" && [ "$ready" = ready ] || exit 1
"#;

#[test]
fn a_logged_command_s_output_is_read_through_the_description_its_descendant_holds() {
    let scratch = Scratch::new("logged-shared");
    let turns = Turns::at(&scratch.0);
    let log = scratch.0.join("command");
    let argv: Vec<OsString> = [
        OsString::from("sh"),
        OsString::from("-c"),
        OsString::from(SHARED),
        OsString::from("sh"),
        scratch.0.clone().into_os_string(),
        log.clone().into_os_string(),
    ]
    .to_vec();
    let env = host_env();
    let (sent, answered) = std::sync::mpsc::channel();
    let answer = std::thread::scope(|scope| {
        scope.spawn(|| {
            let started = started(&log, &argv, &env, &scratch.0);
            let _ = sent.send(logged(&started, &Interrupt::new()));
        });
        let answer = answered.recv_timeout(BOUND);
        if answer.is_err() {
            turns.stop();
        }
        answer
    });
    let read = match answer {
        Ok(Ok(read)) => read,
        other => panic!("the command's output is returned at its exit: {other:?}"),
    };
    assert_eq!(read, (0, String::from("first\nmore\n")));
    turns.release();
    assert_eq!(turns.ended(), b"done\n", "the descendant wrote and ended");
    assert_eq!(
        std::fs::read_to_string(super::suffixed(&log, ".out")).expect("the log reads"),
        "first\nmore\nlate\n",
        "the descendant's write lands at the offset the run's read left"
    );
}

/// A logged command with no program creates neither log, so its names stay free for the next.
#[test]
fn an_empty_command_creates_no_log() {
    let scratch = Scratch::new("logged-empty");
    let (log, env) = (scratch.0.join("sweep"), host_env());
    let Err(Stopped::NoVerdict(ending)) =
        logged(&started(&log, &[], &env, &scratch.0), &Interrupt::new())
    else {
        panic!("an empty command leaves no verdict");
    };
    assert_eq!(
        ending.reason().to_string(),
        "`campaign sweep` did not run: the command names no program"
    );
    assert!(!scratch.0.join("sweep.out").exists());
    assert!(!scratch.0.join("sweep.err").exists());
    let argv = sh("exit 0");
    assert!(logged(&started(&log, &argv, &env, &scratch.0), &Interrupt::new()).is_ok());
}

/// The three signals a run handles, as the case of the child's mask names them itself.
const HANDLED: [i32; 3] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP];

/// A logged child starts with SIGINT, SIGTERM and SIGHUP unblocked even when the thread that starts it
/// holds them blocked; the thread blocks the three by their numbers.
#[test]
fn a_logged_child_starts_with_the_handled_signals_unblocked() {
    let scratch = Scratch::new("logged-mask");
    let (log, env) = (scratch.0.join("sweep"), host_env());
    let work = scratch.0.clone();
    let blocked = std::thread::spawn(move || {
        // SAFETY: `sigemptyset` initializes the zeroed set and `sigaddset` adds valid signal numbers.
        let handled = unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            for signal in HANDLED {
                libc::sigaddset(&mut set, signal);
            }
            set
        };
        // SAFETY: `handled` is an initialized set and a null old set makes the call write nothing back.
        let status =
            unsafe { libc::pthread_sigmask(libc::SIG_BLOCK, &handled, std::ptr::null_mut()) };
        assert_eq!(status, 0, "the thread blocks the three signals");
        let argv = sh("grep '^SigBlk:' /proc/self/status");
        logged(&started(&log, &argv, &env, &work), &Interrupt::new()).expect("the child runs")
    })
    .join()
    .expect("the thread ends");
    let (code, out) = blocked;
    assert_eq!(code, 0);
    let mask = u64::from_str_radix(out.trim().trim_start_matches("SigBlk:").trim(), 16)
        .expect("a hexadecimal mask");
    for signal in HANDLED {
        assert_eq!(
            mask & (1 << (signal - 1)),
            0,
            "signal {signal} is unblocked"
        );
    }
}

/// The text of a stand-in that writes `ran` beside itself and prints the name of the first variable
/// of this test process's environment, or `absent` where its own environment lacks that name.
fn marking(interpreter: bool) -> String {
    let probe = crate::process::tests::probe(crate::process::tests::ambient());
    let line = if interpreter { "#!/bin/sh\n" } else { "" };
    format!("{line}echo ran > \"${{0%/*}}/ran\"\n{probe}\n")
}

#[test]
fn a_logged_program_without_an_interpreter_line_does_not_run_and_no_shell_runs_it() {
    for interpreter in [false, true] {
        let scratch = Scratch::new("logged-refused");
        let bin = scratch.0.join("bin");
        std::fs::create_dir(&bin).expect("the directory is made");
        crate::fixtures::tests::script(&bin.join("sweep"), &marking(interpreter));
        let env = vec![(
            OsString::from("PATH"),
            std::env::join_paths([bin.as_path(), Path::new("/usr/bin"), Path::new("/bin")])
                .expect("the entries hold no colon"),
        )];
        let argv = [OsString::from("sweep")];
        let log = scratch.0.join("sweep");
        let done = logged(&started(&log, &argv, &env, &scratch.0), &Interrupt::new());
        let ran = bin
            .join("ran")
            .try_exists()
            .expect("the marker's entry reads");
        assert_eq!(ran, interpreter);
        if interpreter {
            assert_eq!(done.expect("the program runs"), (0, "absent\n".to_owned()));
        } else {
            let Err(Stopped::NoVerdict(reason)) = done else {
                panic!("the start fails: {done:?}");
            };
            assert_eq!(
                reason.reason().to_string(),
                "`campaign sweep` did not run: Exec format error"
            );
        }
    }
}
