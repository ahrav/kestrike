//! Each run uses the recorded drive arguments. A descendant's decimal PID varies between runs;
//! its live parent and group identify it while the leader is held.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use kestrike_tools::guest_binder::TEST;
use kestrike_tools::json::{self, Value};

use crate::genmc_declaration::{Scratch, array, member, object, string};
use crate::restart::bounded;

fn unpack(value: &Value) -> String {
    if let Value::String(s) = value {
        return s.to_str().unwrap().to_string();
    }
    array(member(value, "packed"))
        .iter()
        .map(|v| match v {
            Value::String(s) => s.to_str().unwrap().to_owned(),
            _ => {
                let [s, n] = array(v) else {
                    panic!("expected run")
                };
                string(s).repeat(json::text(n).parse().unwrap())
            }
        })
        .collect()
}

fn run(row: &Value, args: &[Value], console: &str) {
    let name = string(member(row, "name"));
    let scratch = Scratch::new("guest-binder");
    let state = scratch.path().join("state");
    fs::DirBuilder::new().mode(0o700).create(&state).unwrap();
    scratch.write("test volume", b"volume data");
    let mut command =
        Command::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/guest_binder/qemu"));
    command
        .current_dir(scratch.path())
        .env_clear()
        .env("FAKE_STATE", &state)
        .env("PATH", "/usr/bin:/bin")
        .env("FAKE_FLOOD", "200000");
    if name != "unset" {
        command.env("FAKE_TEST", TEST);
    }
    let mode = name.strip_prefix("fake ").unwrap_or("pass");
    let mode = if let Some(code) = mode.strip_prefix("malformed-exit ") {
        let code = match code {
            "''" => "".into(),
            "'--1'" => "--1".into(),
            "'99999999'" => "9".repeat(5000),
            _ => panic!("{code}"),
        };
        command.env("FAKE_EXIT", code);
        "malformed-exit"
    } else {
        mode
    };
    command.env("FAKE_GUEST", mode);
    if name == "version" {
        command.arg("--version");
    } else {
        command.args(args.iter().map(string));
    }
    let output = match object(row).get("sleep") {
        Some(expected) => super::sleeping::capture(command, &state, expected),
        None => bounded(command, Duration::from_secs(10)),
    };
    let status = output
        .status
        .code()
        .unwrap_or_else(|| -output.status.signal().unwrap());
    assert_eq!(
        status.to_string(),
        json::text(member(row, "exit")),
        "{name}"
    );
    assert!(
        output.stderr.is_empty(),
        "{name}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(str::from_utf8(&output.stdout).unwrap(), console, "{name}");
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(&state).unwrap() {
        let entry = entry.unwrap();
        let key = entry.file_name().into_string().unwrap();
        assert!(
            object(member(row, "state")).get(&key).is_some(),
            "{name}: {key}"
        );
        let bytes = crate::process_support::marker(&entry.path()).unwrap();
        let contents = if key == "grandchild.pid" {
            assert!(object(row).get("sleep").is_some());
            "<child>".to_string()
        } else {
            String::from_utf8(bytes).unwrap()
        };
        files.insert(key, contents);
    }
    let expected = object(member(row, "state"))
        .iter()
        .map(|(k, v)| (k.to_str().unwrap().to_owned(), string(v).to_owned()))
        .collect();
    assert_eq!(files, expected, "{name}");
}

#[test]
fn every_guest_plays_its_recorded_console_state_children_and_exit() {
    let document = json::parse_unique(include_str!("qemu_recorded.json")).unwrap();
    for (k, v) in [
        ("blob", "d738098e56523d418f859a0a8818fc7f48e0908e"),
        ("inventory_blob", "1f2cbda455125d9f6ae4ee1ec1dea054e6effdb6"),
        ("python", "3.9.25"),
    ] {
        assert_eq!(string(member(&document, k)), v);
    }
    let consoles =
        json::parse_unique(include_str!("../../src/guest_binder/console_recorded.json")).unwrap();
    let mut named: BTreeMap<_, _> = array(member(&consoles, "consoles"))
        .iter()
        .map(|r| (string(member(r, "name")), r))
        .filter(|(name, _)| name.starts_with("fake "))
        .collect();
    assert_eq!(named.len(), 28);
    let mut extra = BTreeSet::from(["version", "unset"]);
    for row in array(member(&document, "rows")) {
        let name = string(member(row, "name"));
        let console = if let Some(source) = named.remove(name) {
            unpack(member(source, "text"))
        } else {
            assert!(extra.remove(name), "{name}");
            string(member(row, "console")).to_owned()
        };
        run(row, array(member(&document, "args")), &console);
    }
    assert!(named.is_empty() && extra.is_empty());
}
