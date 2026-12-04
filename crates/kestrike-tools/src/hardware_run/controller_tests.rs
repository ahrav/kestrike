//! The cases replay the `ask` rows of `close_recorded.json`, and ask two controllers from two threads
//! at once. Each controller is the test executable under the role of `close_tests.rs`.

use std::thread;

use super::{Asked, Controller, ask};
use crate::hardware_host::System;
use crate::hardware_run::close::tests::{Inputs, asking, replay, rows};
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
        replay(&row, System, |lane, inputs: Inputs<'_>| {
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
    let asked = [(&first, "ack", 1), (&second, "other", 2)].map(|(scratch, mode, pid)| {
        let asking = asking(&scratch.0, mode, 30.0);
        let handle = thread::spawn(move || {
            let asked = ask(&asking.controller, "contain", &request(pid), &mut System);
            (asking, asked)
        });
        (handle, pid)
    });
    let mut answers = Vec::new();
    for (handle, pid) in asked {
        let (asking, asked) = handle.join().expect("the thread returns");
        let request = std::fs::read_to_string(asking.directory.join("asked")).expect("asked");
        assert!(request.contains(&format!("\"pid\": {pid},")), "{request}");
        answers.push(asked.expect("answered"));
    }
    assert_eq!(
        answers,
        [
            Asked::Answer {
                code: 0,
                output: Text::from("contained the::case\n")
            },
            Asked::Answer {
                code: 0,
                output: Text::from("nope\n")
            },
        ]
    );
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
