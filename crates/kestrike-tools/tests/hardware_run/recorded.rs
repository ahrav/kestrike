//! Each row of `process_rows` in `run_recorded.json` holds one run of the lane's command `run` in a
//! scratch state: its arguments and environment, the manifest's edits, the tree and the stand-ins'
//! answers, and the run's exit, its two streams, the events of its observer log and, when present,
//! its receipt. The case runs the role over the same state and holds it to every member of the
//! row's result.

use std::fs;
use std::path::PathBuf;

use kestrike_tools::json::{self, Value};

use super::fixture::{DOCUMENT, State, array, committed, edited, object, string};

const PREFIX: &str = "spdk-volume/owner: not credited: ";

/// The test compares recorded and observed events on these six keys.
const EVENT_KEYS: [&str; 6] = ["episode", "ordinal", "profile", "role", "kind", "status"];

#[test]
fn every_recorded_row_of_run_gives_the_lane_s_exit_lines_events_and_receipt() {
    let mut differing = Vec::new();
    for row in array(DOCUMENT.get("process_rows")) {
        let row = object(Some(row));
        let name = string(row.get("name"));
        let result = object(row.get("result"));
        let state = State::new(row);
        if matches!(row.get("registry"), Some(Value::String(kind)) if *kind == "refused") {
            let out = string(result.get("out"));
            let sentence = out
                .strip_prefix(PREFIX)
                .and_then(|rest| rest.strip_suffix('\n'))
                .expect("the refused registry's line names its sentence");
            fs::write(state.path.join("registry.refused"), sentence)
                .expect("the answer is written");
        }
        let arguments: Vec<String> = array(row.get("args"))
            .iter()
            .map(|arg| string(Some(arg)))
            .collect();
        if let Some(Value::Object(env)) = row.get("env") {
            for (name, _) in env.iter() {
                assert_eq!(
                    name.to_string(),
                    "KESTRIKE_HARDWARE_PLATFORM",
                    "{name}: a row sets the platform's variable alone"
                );
            }
        }
        let environment: Vec<(String, String)> = match row.get("env") {
            Some(Value::Object(env)) => env
                .iter()
                .map(|(name, value)| (name.to_string(), string(Some(value))))
                .collect(),
            _ => Vec::new(),
        };
        let ended = state.role(&arguments, &environment);
        let mut found = Vec::new();
        let code = result.get("exit").map(json::text);
        if ended.code.map(|code| code.to_string()) != code {
            found.push(format!("exit {:?}, not {code:?}", ended.code));
        }
        for (stream, got) in [("out", &ended.out), ("err", &ended.err)] {
            let wanted = state.marked(&string(result.get(stream)));
            if *got != wanted {
                found.push(format!("{stream} {got:?}, not {wanted:?}"));
            }
        }
        let observed = state.events("ep-1");
        if !observed
            .iter()
            .all(|event| matches!(event.get("host"), Some(Value::String(host)) if !host.is_empty()))
        {
            found.push("an event's host is no text that is not empty".to_owned());
        }
        let events: Vec<Value> = observed
            .into_iter()
            .map(|event| {
                let mut kept = json::Object::new();
                for key in EVENT_KEYS {
                    kept.insert(key, event.get(key).cloned().unwrap_or(Value::Null));
                }
                Value::Object(kept)
            })
            .collect();
        let wanted_events = array(result.get("events")).to_vec();
        if events != wanted_events {
            found.push(format!("events {events:?}, not {wanted_events:?}"));
        }
        let receipts = receipts(&state);
        match result.get("receipt") {
            Some(receipt) => {
                let wanted = json::parse(&state.marked(&json::text(receipt)))
                    .expect("a marked receipt is JSON");
                let run_dir = string(result.get("run_dir"));
                match receipts.as_slice() {
                    [path]
                        if path
                            .parent()
                            .and_then(|dir| dir.file_name())
                            .is_some_and(|dir| *dir == *run_dir) =>
                    {
                        let text = fs::read_to_string(path).expect("the receipt reads");
                        let got = json::parse(&text).expect("the receipt is JSON");
                        if text != format!("{}\n", json::indented_by_nonfinite(&got, 2)) {
                            found.push(
                                "the receipt's bytes are not its indented form and a line feed"
                                    .to_owned(),
                            );
                        }
                        if got != wanted {
                            found.push(format!(
                                "receipt {}, not {}",
                                json::text(&got),
                                json::text(&wanted)
                            ));
                        }
                    }
                    other => found.push(format!("receipts {other:?}, not one in {run_dir}")),
                }
            }
            None if !receipts.is_empty() => found.push(format!("receipts {receipts:?}, not none")),
            None => {}
        }
        let failure = result.get("receipt").map(|receipt| {
            string(object(object(Some(receipt)).get("hardware")).get("first_failure"))
        });
        let calls: Vec<String> = state
            .calls()
            .iter()
            .map(|call| call.split(' ').next().unwrap_or_default().to_owned())
            .collect();
        let made = state.run_directories();
        let taken: Vec<PathBuf> = match row.get("dirs") {
            Some(Value::Array(dirs)) => dirs
                .iter()
                .map(|dir| state.path.join(string(Some(dir))))
                .collect(),
            _ => Vec::new(),
        };
        let new: Vec<&PathBuf> = made.iter().filter(|path| !taken.contains(path)).collect();
        let unwritten = name == "a receipt that cannot be written";
        let refused =
            matches!(row.get("registry"), Some(Value::String(kind)) if *kind == "refused");
        let reached = result.get("receipt").is_some() || unwritten || refused;
        match fs::read_to_string(state.path.join("registry.seen")) {
            Ok(seen) if reached => {
                let wanted = if arguments
                    .iter()
                    .any(|argument| argument == "<state>/manifest.json")
                {
                    edited(array(row.get("manifest")))
                } else {
                    committed()
                };
                let seen = json::parse(&seen).expect("the seen profiles are JSON");
                if Some(&seen) != object(Some(&wanted)).get("profiles") {
                    found.push(
                        "the registry check took other profiles than the manifest's".to_owned(),
                    );
                }
            }
            Ok(_) => {
                found.push("the registry check ran ahead of a refusal of the making".to_owned())
            }
            Err(_) if reached => found.push("the registry check did not run".to_owned()),
            Err(_) => {}
        }
        let expected_calls: Option<&[&str]> = match failure.as_deref() {
            None if unwritten => Some(&["metadata", "rustc", "version", "build"]),
            None => Some(&[]),
            Some(failure) if failure.starts_with("Inconclusive: ") => Some(&[]),
            Some(failure) if failure.starts_with("cargo metadata ") => Some(&["metadata"]),
            Some("the role ran from a modified tree") => Some(&["metadata", "rustc", "version"]),
            Some(failure) if failure.starts_with("the tree holds untracked files") => {
                Some(&["metadata", "rustc", "version"])
            }
            Some(failure) if failure.starts_with("the build ") => {
                Some(&["metadata", "rustc", "version", "build"])
            }
            Some(_) => None,
        };
        match expected_calls {
            Some(expected) if calls != expected => {
                found.push(format!("stand-in calls {calls:?}, not {expected:?}"));
            }
            None if !calls.is_empty() => found.push(format!("stand-in calls {calls:?}, not none")),
            _ => {}
        }
        let runs = usize::from(failure.is_some() || unwritten);
        if new.len() != runs {
            found.push(format!("new run directories {new:?}, not {runs}"));
        }
        let left = state.left();
        if !left.is_empty() {
            found.push(format!("processes {left:?} of the role are left"));
        }
        if !found.is_empty() {
            differing.push(format!("{name}: {}", found.join("; ")));
        }
    }
    assert!(
        differing.is_empty(),
        "rows differ:\n{}",
        differing.join("\n")
    );
}

/// `receipts` lists each `receipt.json` one level under the state's two artifacts directories.
fn receipts(state: &State) -> Vec<PathBuf> {
    state
        .run_directories()
        .into_iter()
        .map(|run| run.join("receipt.json"))
        .filter(|receipt| receipt.is_file())
        .collect()
}
