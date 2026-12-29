//! `bash scripts/tool.sh judge-quint` against a direct start of the binary.

use std::fs;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use super::evidence::GITHUB;
use super::observed::{BINARY, made};
use crate::judge_verus_command::launcher;
use crate::restart::bounded;

/// Each row's arguments with the exit status of its start.
const ROWS: [(&[&str], i32); 4] = [
    (&["artifact", "--shard", "1"], 0),
    (&["shard"], 2),
    (&["pins", "--evidence", "evidence", "--revision", "made"], 2),
    (
        &["judge", "--evidence", "evidence", "--revision", "made"],
        2,
    ),
];

/// The checkout's `scripts/tool.sh` stands in a tree of its own beside stand-ins of rustup, rustc
/// and a Cargo that links this build's binary. Each row starts the launcher in that tree, and the
/// binary with the tree's top, under one environment and directory. Both starts give the row's
/// exit status and the same bytes on each stream, and `judge` writes the same report and the same
/// receipt under each.
#[test]
fn the_launcher_starts_judge_quint_with_its_arguments_and_ends_as_the_tool_does() {
    let scratch = made();
    launcher(&scratch.0);
    let root = scratch
        .0
        .canonicalize()
        .expect("the scratch directory resolves");
    let (top, evidence) = (root.join("top"), root.join("top/evidence"));
    let path = format!("{}/standin:/usr/bin:/bin", root.display());
    let read = |name: &str| match fs::read(evidence.join(name)) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => panic!("{name}: {error}"),
    };
    let run = |mut command: Command, args: &[&str]| -> (Output, [Option<Vec<u8>>; 2]) {
        command
            .args(args)
            .current_dir(&top)
            .env_clear()
            .env("PATH", &path)
            .envs(GITHUB)
            .stdin(Stdio::null());
        fs::create_dir(&evidence).expect("the evidence directory is made");
        let output = bounded(command, Duration::from_secs(120));
        let written = [read("report.json"), read("receipt.json")];
        fs::remove_dir_all(&evidence).expect("the evidence directory is removed");
        (output, written)
    };
    for (args, status) in ROWS {
        let mut direct = Command::new(BINARY);
        direct.arg(&top).arg("judge-quint");
        let (direct, written) = run(direct, args);
        let mut launched = Command::new("/bin/bash");
        launched.args(["scripts/tool.sh", "judge-quint"]);
        let (launched, files) = run(launched, args);
        assert_eq!(launched.status.code(), Some(status), "{args:?}");
        assert_eq!(direct.status.code(), Some(status), "{args:?}");
        assert_eq!(launched.stdout, direct.stdout, "{args:?}");
        assert_eq!(launched.stderr, direct.stderr, "{args:?}");
        assert_eq!(files, written, "{args:?}");
        for file in &files {
            assert_eq!(file.is_some(), args[0] == "judge", "{args:?}");
        }
        if args[0] == "artifact" {
            assert_eq!(launched.stdout, b"quint-shard-1-42-3\n");
            assert_eq!(launched.stderr, b"");
        }
    }
}
