//! The cases replay the `ask` rows of `close_recorded.json`, and ask two controllers from two threads
//! at once. Each controller is the test executable under the role of `close_tests.rs`.

use std::thread;

use super::{Asked, Controller, ask};
use crate::hardware_host::System;
use crate::hardware_run::close::tests::{Failing, Gated, Inputs, asking, replay, rows, until};
use crate::hardware_run::held::{Held, held};
use crate::hardware_run::lane::Error;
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
        until("both controllers run at once", || {
            std::fs::metadata(directory.join("pid")).is_ok_and(|file| file.len() > 0)
        });
    }
    for (_, directory, _) in &asked {
        std::fs::write(directory.join("release"), "").expect("released");
    }
    let joined = asked.map(|(handle, _, pid)| (handle.join().expect("the thread returns"), pid));
    for ((asking, asked), pid) in joined {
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
