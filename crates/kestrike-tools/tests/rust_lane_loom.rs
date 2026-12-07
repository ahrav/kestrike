//! Each case but the last starts `bash scripts/rust-lane.sh loom <module>` in the checkout under
//! the stand-ins of [`Lane`], and reads the record the stand-in Cargo writes inside the case's
//! scratch directory. [`SCRIPT`], [`lines_of`], [`git_lines`], [`units`] and [`cleared`] also
//! serve the fuzz lane's cases.

#![cfg(target_os = "linux")]

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use crate::pre_push_checks::push::top;
use crate::restart::bounded;
use crate::rust_lane::{LIMIT, Lane};
use kestrike_tools::git::REPOSITORY_VARIABLES;
use kestrike_tools::text::Text;

/// The lane script, relative to the checkout.
pub(crate) const SCRIPT: &str = "scripts/rust-lane.sh";

/// `lines_of` splits `text` at every line boundary of [`Text::splitlines`], a `\r\n` pair as one
/// boundary, and returns no empty line behind a final boundary.
pub(crate) fn lines_of(text: &str) -> Vec<String> {
    Text::from(text)
        .splitlines()
        .iter()
        .map(|line| line.to_str().expect("a line of a str is a str").to_owned())
        .collect()
}

fn calls_of(text: &str, needles: &[&str]) -> Vec<String> {
    lines_of(text)
        .into_iter()
        .filter(|line| needles.iter().any(|needle| line.contains(needle)))
        .collect()
}

/// `git_lines` runs Git with `args` in the checkout under `limit`, with each variable of
/// [`REPOSITORY_VARIABLES`] removed, and returns the lines of its standard output. A failed run
/// panics with Git's standard error.
pub(crate) fn git_lines(args: &[&str], limit: Duration) -> Vec<String> {
    let mut command = Command::new("git");
    command.args(args).current_dir(top());
    for name in REPOSITORY_VARIABLES {
        command.env_remove(name);
    }
    let output = bounded(command, limit);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{}: {stderr}", output.status);
    let stdout = String::from_utf8(output.stdout).expect("Git prints UTF-8");
    lines_of(&stdout)
}

/// `units` returns the value of every `LIBRARY_TEST_UNITS=<digits>` line of the lane script; each
/// caller requires exactly one.
pub(crate) fn units() -> Vec<String> {
    let script = fs::read_to_string(top().join(SCRIPT)).expect("the lane script reads");
    let line = regex::Regex::new(r"(?m)^LIBRARY_TEST_UNITS=(\d+)$").expect("the pattern compiles");
    line.captures_iter(&script)
        .map(|found| found[1].to_owned())
        .collect()
}

/// `cleared` recursively removes a directory and removes any other entry. It treats `NotFound` as
/// success and panics on other removal errors.
pub(crate) fn cleared(path: &Path) {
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
fn env_dump(text: &str) -> HashMap<String, String> {
    lines_of(text)
        .into_iter()
        .filter_map(|line| {
            let (name, value) = line.split_once('=')?;
            Some((name.to_owned(), value.to_owned()))
        })
        .collect()
}

/// The lane starts the `tree` call before it unsets `CARGO_ENCODED_RUSTFLAGS`, so the case removes
/// that variable from the lane's environment, and the `tree` call records `encoded unset`.
#[test]
fn the_loom_lane_builds_the_crate_that_holds_its_module() {
    let lane = Lane::new();
    let calls = lane.path("cargo-calls");
    for (module, krate) in [("credit_model", "kestrike"), ("kept_model", "kept-threads")] {
        cleared(&calls);
        cleared(&lane.path("evidence"));
        let env = [
            ("STUB_EXIT", OsStr::new("0")),
            ("STUB_ENV", calls.as_os_str()),
        ];
        let mut command = loom(&lane, module, &env);
        command.env_remove("CARGO_ENCODED_RUSTFLAGS");
        let step = lane.run(command);
        let text = fs::read_to_string(&calls)
            .unwrap_or_else(|error| panic!("{module}: {error}: {}{}", step.stdout, step.stderr));
        let tree = format!(
            "encoded unset +1.99.0 tree --locked -p {krate} -i loom --target all --depth 0 --prefix none"
        );
        let streams = format!("{module}: {}{}", step.stdout, step.stderr);
        assert_eq!(calls_of(&text, &[" tree "]), [tree], "{streams}");
        let listed = format!(
            "encoded unset +1.99.0 test --locked -p {krate} --lib --release {module} -- --list"
        );
        let ignored = format!("{listed} --ignored");
        assert_eq!(calls_of(&text, &[" test "]), [listed, ignored], "{streams}");
    }
}

/// The two arms differ in the module alone: `absent_model` fails ahead of every `tree` and `test`
/// call, and `credit_model` reaches them.
#[test]
fn the_loom_lane_refuses_a_module_no_crate_holds() {
    let lane = Lane::new();
    let calls = lane.path("cargo-calls");
    let env = [
        ("STUB_EXIT", OsStr::new("0")),
        ("STUB_ENV", calls.as_os_str()),
    ];
    let started = |module| {
        let mut command = loom(&lane, module, &env);
        command.env_remove("CARGO_ENCODED_RUSTFLAGS");
        lane.run(command)
    };
    let step = started("absent_model");
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let failure = lane.read("evidence/failure.txt");
    assert!(
        failure.contains("no crate holds Loom module absent_model"),
        "{failure}"
    );
    let text = lane.read("cargo-calls");
    let built = calls_of(&text, &[" test ", " tree "]);
    assert!(built.is_empty(), "{built:?}");
    let control = started("credit_model");
    let text = lane.read("cargo-calls");
    let built = calls_of(&text, &[" test ", " tree "]);
    assert!(!built.is_empty(), "{}", control.stderr);
}

/// The lane's release build of the library test target runs at `LIBRARY_TEST_UNITS` codegen units
/// whatever count the environment names, and `pins.txt`, which the lane's receipt binds, names the
/// count. Under `STUB_EXIT=124` the stand-in Cargo fails the first listing, the lane's first release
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
        build.get("RUSTFLAGS").map(String::as_str),
        build
            .get("CARGO_PROFILE_RELEASE_CODEGEN_UNITS")
            .map(String::as_str),
    );
    assert_eq!(pair, (Some("--cfg loom"), Some("16")));
    let pins = lane.read("evidence/pins.txt");
    let named = "- release codegen units 16 (CARGO_PROFILE_RELEASE_CODEGEN_UNITS)\n";
    assert!(pins.contains(named), "{pins}");
}

/// A documented Loom command builds what the Loom lane builds, so it sets the lane's codegen-unit
/// count beside `--cfg loom`: `--release` alone builds one unit.
///
/// The search reads every tracked file under `crates/`, this one among them, so the pattern and the
/// expected text use escaped quotes to keep this file's lines out of the search's results.
#[test]
fn every_documented_loom_command_names_the_lanes_unit_count() {
    let units = units();
    assert_eq!(units.len(), 1, "{units:?}");
    let pattern = "RUSTFLAGS=\"--cfg loom\" .*cargo test .*--release";
    let found = git_lines(&["grep", "-n", "-E", pattern, "--", "crates"], LIMIT);
    assert!(found.len() >= 14, "{found:?}");
    let named = format!(
        "RUSTFLAGS=\"--cfg loom\" CARGO_PROFILE_RELEASE_CODEGEN_UNITS={} cargo test ",
        units[0]
    );
    for line in found {
        assert!(line.contains(&named), "{line}");
    }
}
