//! The command-level replay starts each recorded case of the source `launcher` as
//! `bash <top>/scripts/tool.sh scan-barriers <words>`, the call the lane `barriers` makes. Each case's
//! top holds a copy of the launcher, the checkout's workflow file, whose `STABLE` pin the launcher
//! reads, and the recorded declaration; the first directory on `PATH` holds a stand-in `rustup` that
//! names a stand-in toolchain, whose `cargo` copies the tools binary this test executable was built
//! with to the path the launcher execs, as the stand-ins of `tests/launcher.rs` do. The launcher
//! hands the binary that top, and the case compares standard output, standard error, the exit code
//! and the working directory's files with the script's recorded run.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use kestrike_tools::json::{Integer, Object, Value};

use super::replay::{
    WITHIN, array, changed, compared, document, environment, laid, object, shared, snapshot,
    string, words,
};
use super::tree;
use crate::restart::{bounded, executable};

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const HOST: &str = "stand-in-host";

fn stand_ins(case: &Path, top: &Path) {
    for directory in ["bin", "toolchain/bin"] {
        super::replay::directory(&case.join(directory));
    }
    for directory in ["scripts", ".github/workflows"] {
        super::replay::directory(&top.join(directory));
    }
    fs::copy(tree().join("scripts/tool.sh"), top.join("scripts/tool.sh"))
        .expect("the launcher is copied");
    fs::copy(
        tree().join(".github/workflows/agent-checks.yml"),
        top.join(".github/workflows/agent-checks.yml"),
    )
    .expect("the workflow is copied");
    executable(
        &case.join("bin/rustup"),
        &format!(
            "#!/bin/sh\ncase \"$1 $2\" in\n'show ') printf 'Default host: {HOST}\\nrustup home:  %s\\n' \"$REPLAY_CASE\" ;;\n\
             'toolchain list') printf '%s-{HOST} (default)\\n' \"$REPLAY_PIN\" ;;\n\
             'which --toolchain') printf '%s/toolchain/bin/cargo\\n' \"$REPLAY_CASE\" ;;\n*) exit 3 ;;\nesac\n"
        ),
    );
    executable(
        &case.join("toolchain/bin/rustc"),
        "#!/bin/sh\necho 'rustc stand-in'\n",
    );
    assert!(
        !BINARY.contains('\''),
        "the binary's path stands in single quotes"
    );
    executable(
        &case.join("toolchain/bin/cargo"),
        &format!(
            "#!/bin/sh\nfor arg; do target=$arg; done\nmkdir -p \"$target/{HOST}/debug\" && cp '{BINARY}' \"$target/{HOST}/debug/kestrike-tools\"\n"
        ),
    );
}

fn pin() -> String {
    fs::read_to_string(tree().join(".github/workflows/agent-checks.yml"))
        .expect("the workflow reads")
        .lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix("STABLE: ")
                .map(|pin| pin.trim_matches('"').to_owned())
        })
        .expect("the workflow pins a toolchain")
}

fn launched(row: &Object, top_files: &Object) -> (std::process::Output, Object) {
    let laid = laid(row, top_files);
    stand_ins(&laid.case, &laid.top);
    let path = format!("{}:/usr/bin:/bin", laid.case.join("bin").display());
    let mut command = Command::new("/bin/bash");
    command
        .arg(laid.top.join("scripts/tool.sh"))
        .arg("scan-barriers")
        .args(words(row))
        .env_clear()
        .envs(shared(&laid.case))
        .env("PATH", path)
        .env("REPLAY_CASE", &laid.case)
        .env("REPLAY_PIN", pin())
        .envs(environment(row))
        .current_dir(&laid.work)
        .stdin(Stdio::null());
    let output = bounded(command, WITHIN);
    let after = changed(snapshot(&laid.work), object(row.get("files")));
    let _ = fs::remove_dir_all(&laid.case);
    (output, after)
}

#[test]
fn each_launcher_case_gives_the_script_s_streams_exit_code_and_files_through_tool_sh() {
    let top_files = object(document().get("top"));
    let rows: Vec<&Object> = array(document().get("cases"))
        .iter()
        .map(|row| object(Some(row)))
        .filter(|row| string(row.get("source")) == "launcher")
        .collect();
    assert_eq!(
        rows.len(),
        8,
        "a passing and a refusing case for each of the four commands"
    );
    let exits: Vec<bool> = rows
        .iter()
        .map(|row| row.get("exit") == Some(&Value::Integer(Integer::from(0u64))))
        .collect();
    assert_eq!(exits.iter().filter(|passing| **passing).count(), 4);
    let mut failed = Vec::new();
    for row in rows {
        let (output, after) = launched(row, top_files);
        failed.extend(compared(row, &output, &after));
    }
    assert!(
        failed.is_empty(),
        "{} outputs differ:\n{}",
        failed.len(),
        failed.join("\n")
    );
}
