//! The cases replay the `ask` rows of `close_recorded.json`, and ask two controllers from two threads
//! at once. Each controller is the test executable under the role of `close_tests.rs`.

use std::thread;
use std::time::Duration;

use super::{Asked, Controller, ask};
use crate::hardware_host::{Clocks, System};
use crate::hardware_run::close::tests::{
    Failing, Gated, Inputs, LIMIT, asking, replay, rows, started, until,
};
use crate::hardware_run::held::{Held, held};
use crate::hardware_run::lane::Error;
use crate::hardware_run::lane::tests::Place;
use crate::host_stop::{Interrupted, Record};
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::text::Text;

fn request(pid: u64) -> Value {
    let mut request = Object::new();
    for (name, value) in [
        ("episode", "e1"),
        ("profile", "host-pair"),
        ("role", "owner"),
    ] {
        request.insert(name, Value::String(Text::from(value)));
    }
    request.insert("case", Value::String(Text::from("the::case")));
    request.insert("pid", Value::Integer(json::Integer::from(pid)));
    let restoration = json::parse(r#"{"by": "operator"}"#).expect("JSON");
    request.insert("restoration", restoration);
    Value::Object(request)
}

fn answer(asked: Asked) -> Value {
    let (code, out) = match asked {
        Asked::Answer { code, output } => {
            let code = json::parse(&code.to_string()).expect("a code");
            (code, output)
        }
        Asked::Unanswered(reason) => (Value::Null, reason),
    };
    let mut answer = Object::new();
    answer.insert("code", code);
    answer.insert("out", Value::String(out));
    Value::Object(answer)
}

#[test]
fn every_recorded_end_of_ask_gives_the_script_s_code_and_output() {
    for row in rows("ask") {
        replay(&row, Gated::new, |lane, inputs: Inputs<'_>| {
            let controller = inputs.closing.controller.as_ref().expect("a controller");
            match ask(controller, "contain", &request(1234), &mut lane.clocks) {
                Ok(asked) => answer(asked),
                Err(error) => panic!("the controller is asked: {error}"),
            }
        });
    }
}

#[test]
fn two_threads_ask_their_own_controllers_at_once() {
    let (first, second) = (Scratch::new("ask-first"), Scratch::new("ask-second"));
    let asked = [(&first, "gated", 1), (&second, "gated-other", 2)].map(|(scratch, mode, pid)| {
        let asking = asking(&scratch.0, mode, 60.0);
        let directory = asking.directory.clone();
        let handle = thread::spawn(move || {
            let asked = ask(&asking.controller, "contain", &request(pid), &mut System);
            (asking, asked)
        });
        (handle, directory, pid)
    });
    for (_, directory, _) in &asked {
        let begun = std::time::Instant::now();
        while !std::fs::metadata(directory.join("pid")).is_ok_and(|file| file.len() > 0)
            && begun.elapsed() < LIMIT
        {
            thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    let together = asked.iter().all(|(_, directory, _)| {
        std::fs::metadata(directory.join("pid")).is_ok_and(|file| file.len() > 0)
    });
    for (_, directory, _) in &asked {
        let _ = std::fs::write(directory.join("release"), "");
    }
    let joined = asked.map(|(handle, _, pid)| (handle.join(), pid));
    assert!(together, "both controllers run at once");
    for (joined, pid) in joined {
        let (asking, asked) = joined.expect("the thread returns");
        let request = std::fs::read_to_string(asking.directory.join("asked")).expect("asked");
        assert!(request.contains(&format!("\"pid\": {pid},")), "{request}");
        let said = if pid == 1 {
            "contained the::case\n"
        } else {
            "nope\n"
        };
        let answer = Asked::Answer {
            code: 0,
            output: Text::from(said),
        };
        assert_eq!(asked.ok(), Some(answer));
    }
}

fn controller_pid(directory: &std::path::Path) -> u32 {
    let pid = std::fs::read_to_string(directory.join("pid")).expect("the controller's pid");
    pid.parse().expect("a pid")
}

#[test]
fn a_clock_that_fails_or_panics_behind_the_start_still_ends_and_reaps_the_controller() {
    let scratch = Scratch::new("ask-clock-fails");
    let asking = asking(&scratch.0, "silent", 60.0);
    let started = asking.directory.join("pid");
    let ready = || std::fs::metadata(&started).is_ok_and(|file| file.len() > 0);
    let mut clocks = Failing(Box::new(ready));
    let failed = ask(&asking.controller, "contain", &request(1), &mut clocks);
    assert!(matches!(&failed, Err(Error::Clock(_))), "{failed:?}");
    let pid = controller_pid(&asking.directory);
    assert_eq!(held(pid).ok(), Some(Held::Gone), "the controller is reaped");

    let scratch = Scratch::new("ask-clock-panics");
    let asking = super::super::close::tests::asking(&scratch.0, "silent", 60.0);
    let started = asking.directory.join("pid");
    let ready = || std::fs::metadata(&started).is_ok_and(|file| file.len() > 0);
    let mut clocks = Failing(Box::new(|| {
        assert!(!ready(), "the clock panics once the controller runs");
        false
    }));
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        ask(&asking.controller, "contain", &request(1), &mut clocks)
    }));
    assert!(unwound.is_err(), "the clock's panic passes through ask");
    let pid = controller_pid(&asking.directory);
    assert_eq!(held(pid).ok(), Some(Held::Gone), "the controller is reaped");
}

#[test]
fn a_read_of_an_empty_pipe_with_a_writer_keeps_the_stream_for_the_next_turn() {
    use std::io::Write;
    use std::os::fd::AsRawFd;
    let (reader, mut writer) = std::io::pipe().expect("a pipe");
    super::nonblocking(reader.as_raw_fd()).expect("nonblocking");
    assert!(flagged(reader.as_raw_fd()), "the read end is nonblocking");
    assert!(!flagged(writer.as_raw_fd()), "the write end stays blocking");
    let mut stream = Some(reader);
    let mut read = Vec::new();
    super::pull(&mut stream, Some(&mut read)).expect("no byte yet");
    assert!(stream.is_some() && read.is_empty());
    writer.write_all(b"x").expect("written");
    super::pull(&mut stream, Some(&mut read)).expect("a byte");
    assert_eq!(read, b"x");
    drop(writer);
    let begun = std::time::Instant::now();
    while stream.is_some() {
        assert!(
            begun.elapsed().as_secs() < 60,
            "the end of the pipe drops the stream"
        );
        super::pull(&mut stream, Some(&mut read)).expect("the end");
    }
    assert_eq!(read, b"x");
}

fn flagged(fd: i32) -> bool {
    let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{fd}")).expect("fdinfo reads");
    let flags = info.lines().find_map(|line| line.strip_prefix("flags:"));
    let flags = i64::from_str_radix(flags.expect("a flags line").trim(), 8).expect("octal flags");
    flags & i64::from(libc::O_NONBLOCK) != 0
}

/// `Jumped` waits, at its first reading, up to [`LIMIT`] for the controller whose PID the file `pid`
/// holds to exit unreaped, and gives `base`; its second reading gives `base` and each later one
/// `base + jump`.
struct Jumped {
    pid: std::path::PathBuf,
    reads: std::cell::Cell<u32>,
    base: u64,
    jump: u64,
}

impl Clocks for Jumped {
    fn monotonic_ns(&self) -> std::io::Result<u64> {
        let reads = self.reads.get();
        self.reads.set(reads + 1);
        if reads == 0 {
            until("the controller exits", || {
                let pid = std::fs::read_to_string(&self.pid).ok();
                let pid = pid.and_then(|pid| pid.parse().ok());
                pid.is_some_and(|pid| matches!(held(pid), Ok(Held::Ended(_))))
            });
        }
        Ok(if reads >= 2 {
            self.base + self.jump
        } else {
            self.base
        })
    }

    fn wall(&self) -> f64 {
        System.wall()
    }

    fn sleep(&mut self, record: &mut Record<'_>, length: Duration) -> Result<(), Interrupted> {
        System.sleep(record, length)
    }
}

/// The controller `signal` writes nothing and ends by SIGTERM, so both pipes reach their end with no
/// byte left. Where the reading behind the first `poll` passes the window, `ask` gives the timeout;
/// the control arm, whose readings stay at the start, gives the controller's exit.
#[test]
fn a_reading_behind_the_poll_past_the_window_gives_the_timeout_ahead_of_the_reads() {
    for (jump, expected) in [
        (
            31_000_000_000,
            Asked::Unanswered(Text::from("no answer within 30.0 s")),
        ),
        (
            0,
            Asked::Answer {
                code: -libc::SIGTERM,
                output: Text::new(),
            },
        ),
    ] {
        let scratch = Scratch::new("ask-post-poll");
        let asking = asking(&scratch.0, "signal", 30.0);
        let mut clocks = Jumped {
            pid: asking.directory.join("pid"),
            reads: std::cell::Cell::new(0),
            base: 1_000_000_000,
            jump,
        };
        let asked = ask(&asking.controller, "contain", &request(1), &mut clocks);
        assert_eq!(asked.ok(), Some(expected), "jump {jump}");
        let pid = controller_pid(&asking.directory);
        assert_eq!(held(pid).ok(), Some(Held::Gone), "the controller is reaped");
    }
}

/// Under an ignored `SIGCHLD` or one with `SA_NOCLDWAIT`, `ask` reports `unavailable: ` followed by
/// the disposition's reason, and the controller writes no request; in the control arms the
/// controller runs, leads its own session, and starts with `SIGXFSZ` at its default where the asking
/// process ignores it.
#[test]
fn ask_starts_no_controller_under_a_sigchld_that_reaps_each_child() {
    let ran = "0: contained the::case\n";
    let ignored = format!("unavailable: {}", crate::process::SIGCHLD_IGNORED);
    let nocldwait = format!("unavailable: {}", crate::process::SIGCHLD_NOCLDWAIT);
    for (mode, expected) in [
        ("ignored", ignored.as_str()),
        ("nocldwait", nocldwait.as_str()),
        ("default", ran),
        ("xfsz", ran),
    ] {
        let place = Place::new("ask-dispositions");
        let kept = started(&place, &format!("ask-{mode}"));
        let result = std::fs::read_to_string(kept.directory.join("result")).expect("the result");
        assert_eq!(result, expected, "{mode}");
        let controller = kept.directory.join("controller");
        let asked = controller.join("asked").exists();
        assert_eq!(asked, expected == ran, "{mode}: the controller ran");
        if asked {
            let pid = std::fs::read_to_string(controller.join("pid")).expect("the pid");
            let session = std::fs::read_to_string(controller.join("session")).expect("session");
            assert_eq!(session, pid, "{mode}: the controller leads its own session");
            let line = std::fs::read_to_string(controller.join("ignored")).expect("SigIgn");
            let mask = line.trim_start_matches("SigIgn:").trim();
            let mask = u64::from_str_radix(mask, 16).expect("a hexadecimal mask");
            let bit = 1_u64 << (libc::SIGXFSZ - 1);
            assert_eq!(mask & bit, 0, "{mode}: SIGXFSZ starts at its default");
        }
    }
}

#[test]
fn words_that_no_shell_splits_and_a_window_that_is_no_duration_are_refused() {
    let refused = |command: &str, seconds: f64| match Controller::new(&Text::from(command), seconds)
    {
        Err(Error::Refused { reason, .. }) => reason.to_string(),
        other => panic!("{command}: {other:?}"),
    };
    let quoted = "--controller is not a shell command: No closing quotation";
    assert_eq!(refused("/bin/true 'open", 1.0), quoted);
    let escaped = "--controller is not a shell command: No escaped character";
    assert_eq!(refused("/bin/true \\", 1.0), escaped);
    assert_eq!(refused("  ", 1.0), "--controller names no command");
    for seconds in [-1.0, f64::NAN, f64::INFINITY] {
        let reason = refused("/bin/true", seconds);
        assert!(
            reason.ends_with(" is not a finite duration of zero or more seconds"),
            "{reason}"
        );
    }
}

struct Reaping {
    pid: std::path::PathBuf,
    reaped: std::cell::Cell<bool>,
}

impl Clocks for Reaping {
    fn monotonic_ns(&self) -> std::io::Result<u64> {
        if !self.reaped.replace(true) {
            let pid = || {
                let pid = std::fs::read_to_string(&self.pid).ok()?;
                pid.parse::<u32>().ok()
            };
            until("the controller exits", || {
                pid().is_some_and(|pid| matches!(held(pid), Ok(Held::Ended(_))))
            });
            let pid = libc::pid_t::try_from(pid().expect("a pid")).expect("a pid_t");
            let mut status = 0;
            // SAFETY: `waitpid` writes the exit status through `status`, a local that outlives the
            // call; `pid` is an exited child of this process, so the call returns at once.
            let reaped = unsafe { libc::waitpid(pid, &mut status, 0) };
            assert_eq!(reaped, pid, "the case reaps the controller");
        }
        System.monotonic_ns()
    }

    fn wall(&self) -> f64 {
        System.wall()
    }

    fn sleep(&mut self, record: &mut Record<'_>, length: Duration) -> Result<(), Interrupted> {
        System.sleep(record, length)
    }
}

#[test]
fn a_controller_another_waiter_reaped_gives_echild() {
    let scratch = Scratch::new("ask-reaped");
    let reaped = asking(&scratch.0, "ack", 30.0);
    let mut clocks = Reaping {
        pid: reaped.directory.join("pid"),
        reaped: std::cell::Cell::new(false),
    };
    let asked = ask(&reaped.controller, "contain", &request(1), &mut clocks);
    assert!(
        matches!(&asked, Err(Error::Process(error)) if error.raw_os_error() == Some(libc::ECHILD)),
        "{asked:?}"
    );
    let scratch = Scratch::new("ask-not-reaped");
    let control = asking(&scratch.0, "ack", 30.0);
    let mut clocks = Reaping {
        pid: control.directory.join("pid"),
        reaped: std::cell::Cell::new(true),
    };
    let asked = ask(&control.controller, "contain", &request(1), &mut clocks);
    let answer = Asked::Answer {
        code: 0,
        output: Text::from("contained the::case\n"),
    };
    assert_eq!(asked.ok(), Some(answer));
}
