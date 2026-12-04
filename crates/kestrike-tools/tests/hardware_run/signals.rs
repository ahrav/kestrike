//! A signal during a probe or the build ends the role with exit 5 and stops the child's group; a
//! signal recorded while no child runs refuses the next child; the role keeps the first of two
//! signals. If the role starts with SIGCHLD ignored, it refuses to start its first child. Each child
//! of the role starts with the descriptors above 2 that the role inherited closed.

use std::fs;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Object, Value};

use super::fixture::{
    DOCUMENT, Ended, RAISE, ROLE_LIMIT, STANDIN_STARTS, STATE, State, array, object, published,
    string, waited,
};
use crate::process_support::Pinned;
use crate::restart::bounded;

fn clean() -> &'static Object {
    array(DOCUMENT.get("process_rows"))
        .iter()
        .map(|row| object(Some(row)))
        .find(|row| string(row.get("name")) == "a failed build")
        .expect("the document holds the failed build's row")
}

fn arguments() -> Vec<String> {
    array(clean().get("args"))
        .iter()
        .map(|argument| string(Some(argument)))
        .filter(|argument| argument != "--environment" && argument != "<state>/owner.env")
        .collect()
}

/// `section` is the `hardware` section of the one receipt under the state's artifacts.
fn section(state: &State) -> Object {
    let runs: Vec<_> = fs::read_dir(state.path.join("artifacts"))
        .expect("the artifacts list")
        .map(|entry| entry.expect("the artifacts list").path())
        .collect();
    let [run] = runs.as_slice() else {
        panic!("one run directory, not {runs:?}");
    };
    let receipt = fs::read_to_string(run.join("receipt.json")).expect("the receipt reads");
    let receipt = json::parse(&receipt).expect("the receipt is JSON");
    object(object(Some(&receipt)).get("hardware")).clone()
}

fn statuses(state: &State) -> Vec<(String, String)> {
    state
        .events("ep-1")
        .iter()
        .map(|event| {
            let status = event.get("status").expect("an end holds its status");
            (string(event.get("kind")), json::text(status))
        })
        .collect()
}

/// `interrupted_during` hangs the stand-in's `call`, sends SIGTERM to the role it holds unreaped
/// once the stand-in publishes its id, and verifies exit code 5, `first_failure` equal to
/// `interrupted by signal 15`, one `end` event with status 5, and the stand-in's end.
fn interrupted_during(call: &str) {
    let state = State::new(clean());
    fs::write(state.path.join("hang"), call).expect("the hang is written");
    let mut command = state.command(&arguments(), &[], "", "");
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let role = command.spawn().expect("the role starts");
    let pid = published(&state.path.join(format!("{call}.pid")));
    let pid: libc::pid_t = pid.trim().parse().expect("an id is a number");
    let standin =
        Pinned::carrying(pid, STATE, state.path.as_os_str()).expect("the stand-in is pinned");
    let role_pid = libc::pid_t::try_from(role.id()).expect("a process id fits");
    // SAFETY: `kill` sends SIGTERM to the role, which this thread holds unreaped, and reads no memory.
    assert_eq!(
        unsafe { libc::kill(role_pid, libc::SIGTERM) },
        0,
        "the role takes SIGTERM"
    );
    let output = waited(role);
    assert_eq!(output.status.code(), Some(5), "{output:?}");
    let section = section(&state);
    assert_eq!(
        string(section.get("first_failure")),
        "interrupted by signal 15"
    );
    assert_eq!(section.get("credited"), Some(&Value::Bool(false)));
    assert_eq!(statuses(&state), [("end".to_owned(), "5".to_owned())]);
    let begun = Instant::now();
    while !standin.ended() {
        assert!(
            begun.elapsed() < ROLE_LIMIT,
            "the stand-in's group is stopped"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_signal_during_a_toolchain_probe_ends_the_role_with_exit_5_and_stops_the_probe() {
    interrupted_during("rustc");
}

#[test]
fn a_signal_during_the_build_ends_the_role_with_exit_5_and_stops_the_build() {
    interrupted_during("build");
}

fn raised(signals: &str) -> (State, Ended) {
    let state = State::new(clean());
    let ended = state.role(&arguments(), &[(RAISE.to_owned(), signals.to_owned())]);
    (state, ended)
}

#[test]
fn a_signal_recorded_while_no_child_runs_refuses_the_next_child() {
    let (state, ended) = raised("15");
    assert_eq!(ended.code, Some(5), "{}{}", ended.out, ended.err);
    assert_eq!(
        string(section(&state).get("first_failure")),
        "interrupted by signal 15"
    );
    assert_eq!(statuses(&state), [("end".to_owned(), "5".to_owned())]);
    assert_eq!(
        state.calls(),
        Vec::<String>::new(),
        "no stand-in runs behind the refused probe"
    );
    let (control, ended) = raised("");
    assert_eq!(ended.code, Some(2), "{}{}", ended.out, ended.err);
    assert!(
        !control.calls().is_empty(),
        "with no signal the stand-ins run"
    );
}

#[test]
fn the_role_keeps_the_first_of_two_signals() {
    for (signals, first) in [("15,2", "15"), ("2,15", "2")] {
        let (state, ended) = raised(signals);
        assert_eq!(ended.code, Some(5), "{}{}", ended.out, ended.err);
        assert_eq!(
            string(section(&state).get("first_failure")),
            format!("interrupted by signal {first}")
        );
    }
}

#[test]
fn a_start_with_sigchld_ignored_is_refused_ahead_of_the_first_child() {
    let state = State::new(clean());
    let output = bounded(
        state.command(&arguments(), &[], "trap '' CHLD; ", ""),
        ROLE_LIMIT,
    );
    let out = String::from_utf8(output.stdout).expect("the role writes UTF-8");
    assert_eq!(output.status.code(), Some(2), "{out}");
    assert_eq!(
        out,
        "rejected input: SIGCHLD is ignored, so the child's exit cannot be read\n"
    );
    assert_eq!(statuses(&state), [("end".to_owned(), "2".to_owned())]);
    assert_eq!(state.calls(), Vec::<String>::new(), "no stand-in runs");
    assert!(
        !state.path.join("artifacts").exists(),
        "no run directory is made"
    );
    let control = State::new(clean());
    let output = bounded(control.command(&arguments(), &[], "", ""), ROLE_LIMIT);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(
        !control.calls().is_empty(),
        "with SIGCHLD at its default the stand-ins run"
    );
}

/// `holders` lists the calls whose `fds.<call>` names the state's file `held`.
fn holders(state: &State) -> Vec<String> {
    let held = state.path.join("held");
    let held = held.to_str().expect("the state is UTF-8");
    ["version", "metadata", "rustc", "build"]
        .into_iter()
        .filter(|call| {
            fs::read_to_string(state.path.join(format!("fds.{call}")))
                .unwrap_or_default()
                .lines()
                .any(|line| line.ends_with(held))
        })
        .map(str::to_owned)
        .collect()
}

#[test]
fn no_child_of_the_role_holds_a_descriptor_the_role_inherited() {
    let state = State::new(clean());
    fs::write(state.path.join("held"), "").expect("the held file is written");
    let held = [(super::fixture::HELD.to_owned(), "5".to_owned())];
    let output = bounded(
        state.command(&arguments(), &held, "", " 5<\"$HARDWARE_RUN_STATE/held\""),
        ROLE_LIMIT,
    );
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    for call in ["version", "metadata", "rustc", "build"] {
        assert!(
            state.path.join(format!("fds.{call}")).exists(),
            "the stand-in ran for {call}"
        );
    }
    assert_eq!(
        holders(&state),
        Vec::<String>::new(),
        "no stand-in holds the role's descriptor 5"
    );
    assert_eq!(
        fs::read_to_string(state.path.join("held.report"))
            .expect("the role reports its descriptor"),
        "open close-on-exec\n"
    );
    let mut control = Command::new("/bin/sh");
    control
        .arg("-c")
        .arg("exec \"$0\" -V 5<\"$HARDWARE_RUN_STATE/held\"")
        .arg(state.path.join("cargo"))
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env(STATE, &state.path)
        .env(STANDIN_STARTS, state.path.join("standin-starts"))
        .stdin(Stdio::null());
    let output = bounded(control, ROLE_LIMIT);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        holders(&state),
        ["version"],
        "a stand-in started with descriptor 5 lists it"
    );
}

#[test]
fn under_one_pipe_the_receipt_line_stands_ahead_of_the_verdict() {
    let state = State::new(clean());
    let output = bounded(state.command(&arguments(), &[], "", " 4>&3"), ROLE_LIMIT);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let out = String::from_utf8(output.stdout).expect("the role writes UTF-8");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 2, "{out}");
    assert!(lines[0].starts_with("receipt: "), "{out}");
    assert_eq!(
        lines[1],
        "spdk-volume/owner: not credited: the build exited 101"
    );
}
