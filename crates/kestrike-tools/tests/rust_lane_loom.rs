//! Each case but the last starts `bash scripts/rust-lane.sh loom <module>` in the checkout under
//! the stand-ins of [`Lane`], and reads the record the stand-in Cargo writes inside the case's
//! scratch directory.

#![cfg(target_os = "linux")]

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::process::Command;

use crate::pre_push_checks::push::top;
use crate::restart::bounded;
use crate::rust_lane::{LIMIT, Lane};

pub(crate) const SCRIPT: &str = "scripts/rust-lane.sh";

/// The breaks at which `str.splitlines` of Python 3 splits a text: `\r\n` as one break, then each of
/// these characters alone.
const BREAKS: [char; 10] = [
    '\n', '\r', '\x0b', '\x0c', '\x1c', '\x1d', '\x1e', '\u{85}', '\u{2028}', '\u{2029}',
];

/// `lines_of` splits `text` at each of [`BREAKS`], counts `\r\n` as one break, and omits the empty
/// line behind a break that ends the text.
pub(crate) fn lines_of(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(BREAKS) {
        lines.push(&rest[..at]);
        let tail = &rest[at..];
        let width = if tail.starts_with("\r\n") {
            2
        } else {
            tail.chars().next().map_or(1, char::len_utf8)
        };
        rest = &tail[width..];
    }
    if !rest.is_empty() {
        lines.push(rest);
    }
    lines
}

pub(crate) fn units() -> Vec<String> {
    let script = fs::read_to_string(top().join(SCRIPT)).expect("the lane script reads");
    let line = regex::Regex::new(r"(?m)^LIBRARY_TEST_UNITS=(\d+)$").expect("the pattern compiles");
    line.captures_iter(&script)
        .map(|found| found[1].to_owned())
        .collect()
}

/// `removed` recursively removes a directory and removes any other entry. It treats `NotFound` as
/// success and panics on other removal errors.
pub(crate) fn removed(path: &Path) {
    let removal = if path.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    };
    match removal {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            panic!("{}: {error}", path.display())
        }
        _ => {}
    }
}

fn loom(lane: &Lane, module: &str, env: &[(&str, &OsStr)]) -> Command {
    let mut command = lane.lane(top(), Path::new(SCRIPT), &["loom", module]);
    command.envs(env.iter().copied());
    command
}

/// For each line containing `=`, `env_dump` maps the name before the first `=` to the value after
/// it; a later line of a name replaces an earlier one.
fn env_dump(text: &str) -> HashMap<&str, &str> {
    lines_of(text)
        .into_iter()
        .filter_map(|line| line.split_once('='))
        .collect()
}

/// The lane starts the `tree` call before it unsets `CARGO_ENCODED_RUSTFLAGS`, so the case removes
/// that variable from the lane's environment, and the `tree` call records `encoded unset`.
#[test]
fn the_loom_lane_builds_the_crate_that_holds_its_module() {
    let lane = Lane::new();
    let calls = lane.path("cargo-calls");
    for (module, krate) in [("credit_model", "kestrike"), ("kept_model", "kept-threads")] {
        removed(&calls);
        removed(&lane.path("evidence"));
        let env = [
            ("STUB_EXIT", OsStr::new("0")),
            ("STUB_ENV", calls.as_os_str()),
        ];
        let mut command = loom(&lane, module, &env);
        command.env_remove("CARGO_ENCODED_RUSTFLAGS");
        lane.run(command);
        let text = lane.read("cargo-calls");
        let lines = lines_of(&text);
        let trees: Vec<&str> = lines
            .iter()
            .copied()
            .filter(|line| line.contains(" tree "))
            .collect();
        let tree = format!(
            "encoded unset +1.99.0 tree --locked -p {krate} -i loom --target all --depth 0 --prefix none"
        );
        assert_eq!(trees, [tree.as_str()], "{module}");
        let listings: Vec<&str> = lines
            .iter()
            .copied()
            .filter(|line| line.contains(" test "))
            .collect();
        let listed = format!(
            "encoded unset +1.99.0 test --locked -p {krate} --lib --release {module} -- --list"
        );
        let ignored = format!("{listed} --ignored");
        assert_eq!(listings, [listed.as_str(), ignored.as_str()], "{module}");
    }
}

#[test]
fn the_loom_lane_refuses_a_module_no_crate_holds() {
    let lane = Lane::new();
    let calls = lane.path("cargo-calls");
    let env = [
        ("STUB_EXIT", OsStr::new("0")),
        ("STUB_ENV", calls.as_os_str()),
    ];
    let step = lane.run(loom(&lane, "absent_model", &env));
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let failure = lane.read("evidence/failure.txt");
    assert!(
        failure.contains("no crate holds Loom module absent_model"),
        "{failure}"
    );
    let text = lane.read("cargo-calls");
    let built: Vec<&str> = lines_of(&text)
        .into_iter()
        .filter(|line| line.contains(" test ") || line.contains(" tree "))
        .collect();
    assert!(built.is_empty(), "{built:?}");
}

/// Under `STUB_EXIT=124` the stand-in Cargo fails the first listing, the lane's first release
/// build, so `cargo-env.txt` holds the environment of that build.
#[test]
fn the_loom_lane_builds_at_its_unit_count_and_names_it_in_its_pins() {
    let lane = Lane::new();
    let dump = lane.path("cargo-env.txt");
    let env = [
        ("STUB_EXIT", OsStr::new("124")),
        ("STUB_ENV_DUMP", dump.as_os_str()),
        ("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", OsStr::new("1")),
    ];
    let step = lane.run(loom(&lane, "credit_model", &env));
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let failure = lane.read("evidence/failure.txt");
    assert!(failure.contains("list failed"), "{failure}");
    let text = lane.read("cargo-env.txt");
    let build = env_dump(&text);
    let pair = (
        build.get("RUSTFLAGS").copied(),
        build.get("CARGO_PROFILE_RELEASE_CODEGEN_UNITS").copied(),
    );
    assert_eq!(pair, (Some("--cfg loom"), Some("16")));
    let pins = lane.read("evidence/pins.txt");
    let named = "- release codegen units 16 (CARGO_PROFILE_RELEASE_CODEGEN_UNITS)\n";
    assert!(pins.contains(named), "{pins}");
}

/// The search reads every tracked file under `crates/`, this one among them, so the pattern and the
/// expected text use escaped quotes to keep this file's lines out of the search's results.
#[test]
fn every_documented_loom_command_names_the_lanes_unit_count() {
    let units = units();
    assert_eq!(units.len(), 1, "{units:?}");
    let mut command = Command::new("git");
    let pattern = "RUSTFLAGS=\"--cfg loom\" .*cargo test .*--release";
    command
        .args(["grep", "-n", "-E", pattern, "--", "crates"])
        .current_dir(top());
    let output = bounded(command, LIMIT);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{}: {stderr}", output.status);
    let stdout = String::from_utf8(output.stdout).expect("the search prints UTF-8");
    let found = lines_of(&stdout);
    assert!(found.len() >= 14, "{found:?}");
    let named = format!(
        "RUSTFLAGS=\"--cfg loom\" CARGO_PROFILE_RELEASE_CODEGEN_UNITS={} cargo test ",
        units[0]
    );
    for line in found {
        assert!(line.contains(&named), "{line}");
    }
}
