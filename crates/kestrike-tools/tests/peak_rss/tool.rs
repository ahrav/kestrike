//! The tests invoke `peak-rss` by the built binary's path, as the workspace runner does. They read
//! `rust-lane.sh` and `tool.sh` as text to check the lane's patterns and the launcher's binary path.

use super::{LIMIT, bounded, scratch};
use crate::weaken_orderings::{BINARY, top};
use std::{
    fs::{self, File},
    io::Write,
    os::unix::process::ExitStatusExt,
    path::Path,
    process::{Command, Output},
};

const USAGE: &[u8] =
    b"usage: peak-rss run BINARY [ARGS...] | check RECORD NAME BOUND_MIB [WHAT] | \
                       own RECORD NAME BOUND_MIB TREE_BOUND_MIB | holds DIRECTORY\n";

fn script(name: &str) -> String {
    fs::read_to_string(top().join("scripts").join(name)).expect("the script reads")
}

fn after<'a>(text: &'a str, head: &str) -> &'a str {
    let found: Vec<&str> = text
        .lines()
        .filter_map(|line| line.strip_prefix(head))
        .collect();
    assert_eq!(found.len(), 1, "{head}");
    found[0]
}

fn started(top: &Path, words: &[&str]) -> Command {
    let mut command = Command::new(BINARY);
    command.arg(top).arg("peak-rss").args(words).env_clear();
    command
}

fn ended(output: &Output) -> (Option<i32>, &[u8], &[u8]) {
    (output.status.code(), &output.stdout, &output.stderr)
}

#[test]
fn the_lane_s_runner_value_names_the_binary_the_launcher_builds() {
    let lane = script("rust-lane.sh");
    let built = after(&lane, "  BUILT=");
    let launcher = script("tool.sh");
    let launched = after(&launcher, "  printf '%s' \"$top/");
    assert_eq!(launched, format!("{built}\""));
    assert!(built.starts_with("target/tools/$host/debug/"), "{built}");
    let run = after(&lane, "  RUN=(env \"$RUNNER=");
    let tool = kestrike_tools::tools::peak_rss::NAME;
    assert!(run.starts_with(&format!("$BUILT . {tool} run\" ")), "{run}");
}

#[test]
fn each_pattern_the_lane_passes_is_one_the_check_compiles() {
    let lane = script("rust-lane.sh");
    let listed = after(&lane, "UNIT_TEST_PROCESSES=(");
    let mut patterns: Vec<&str> = listed
        .trim_end_matches(')')
        .split(' ')
        .map(|quoted| quoted.trim_matches('\''))
        .collect();
    assert_eq!(patterns.len(), 5, "{listed}");
    let compiler = "peak-rss check \"$EVIDENCE/$name-peak.txt\" cargo \"$COMPILER_PEAK_MIB\"";
    assert!(lane.contains(compiler), "{compiler}");
    patterns.push("cargo");
    let scratch = scratch("peak-tool");
    let record = scratch.0.join("peak-rss.txt");
    let names = [
        "kestrike-0a1b",
        "net_unit-6a7b",
        "failover_unit-8c9d",
        "storage_unit-0e1f",
        "cell_unit-2a3b",
        "cargo",
    ];
    let own = "peak-rss own \"$EVIDENCE/peak-rss.txt\" \"$process\" \"$LIBRARY_PEAK_MIB\" \\";
    assert!(lane.contains(own), "{own}");
    for (pattern, name) in patterns.iter().zip(names) {
        let path = record.to_str().unwrap();
        let (row, words, tree) = if *pattern == "cargo" {
            ("\n", vec!["check", path, pattern, "1"], "")
        } else {
            (
                "\t512\n",
                vec!["own", path, pattern, "1", "1"],
                ", and the largest process of its tree at 1 MiB resident, within that tree's bound of 1 MiB",
            )
        };
        fs::write(&record, format!("{name}\texit 0\t1024{row}")).unwrap();
        let out = bounded(started(&top(), &words), LIMIT);
        let line = format!(
            "the library's test process {name} (exit 0) peaked at 1 MiB resident, within its bound of 1 MiB{tree}\n"
        );
        assert_eq!(
            ended(&out),
            (Some(0), line.as_bytes(), &b""[..]),
            "{pattern}"
        );
    }
    let path = record.to_str().unwrap();
    let refused = bounded(started(&top(), &["check", path, "(?=x)", "1"]), LIMIT);
    assert_eq!(refused.status.code(), Some(2), "{refused:?}");
}

#[test]
fn each_command_ends_alike_under_a_top_that_does_not_exist() {
    let scratch = scratch("peak-tool");
    let base = scratch.0.canonicalize().unwrap();
    fs::write(base.join("peak-rss.txt"), "cargo\texit 0\t1024\n").unwrap();
    let missing = base.join("no-such-top");
    let held = base.to_str().unwrap();
    let verdict = b"the library's test process cargo (exit 0) peaked at 1 MiB resident, within its bound of 1 MiB\n";
    let commands: [(&[&str], Option<i32>, &[u8]); 2] = [
        (
            &["run", "/bin/sh", "-c", "printf ran; exit 3"],
            Some(3),
            b"ran",
        ),
        (&["check", "peak-rss.txt", "cargo", "1"], Some(0), verdict),
    ];
    for (words, code, stdout) in commands {
        for top in [top(), missing.clone()] {
            let mut command = started(&top, words);
            command
                .current_dir(&base)
                .env("PEAK_RSS_RECORD", "peak-rss.txt");
            let out = bounded(command, LIMIT);
            assert_eq!(ended(&out), (code, stdout, &b""[..]), "{words:?} {top:?}");
        }
    }
    let rows = fs::read_to_string(base.join("peak-rss.txt")).unwrap();
    let ran = rows.lines().filter(|row| row.starts_with("sh\texit 3\t"));
    assert_eq!(ran.count(), 2, "{rows}");
    let holds = [top(), missing].map(|top| bounded(started(&top, &["holds", held]), LIMIT));
    assert_eq!(ended(&holds[0]), ended(&holds[1]));
    let refusal = super::hold::landlock_refusal();
    let unlisted = super::hold::unlisted_ancestor();
    let tmp = fs::canonicalize("/tmp").unwrap();
    if refusal.is_none() && unlisted.is_none() && !base.starts_with(&tmp) {
        assert_eq!(ended(&holds[0]), (Some(0), &b""[..], &b""[..]));
    } else {
        eprintln!(
            "holds under a missing top compared without a hold: {refusal:?}, {unlisted:?}, {base:?}"
        );
    }
}

#[test]
fn a_word_list_outside_the_four_commands_is_the_usage_line_and_exit_2() {
    for words in [
        &[][..],
        &["-h"],
        &["holds", "a", "b"],
        &["own", "r", "n", "1"],
        &["own", "r", "n", "1", "2", "3"],
    ] {
        let out = bounded(started(&top(), words), LIMIT);
        assert_eq!(ended(&out), (Some(2), &b""[..], USAGE), "{words:?}");
    }
}

/// Under a soft file size limit of the output file's own length, with SIGXFSZ at its default action,
/// `check` exits 120 and leaves the file's length as it was, where an uncaught SIGXFSZ would end the
/// process; the control's limit leaves room for the line, which `check` then appends with exit 0.
#[test]
fn check_past_the_file_size_limit_of_its_output_exits_120_and_leaves_the_file_as_it_was() {
    let scratch = scratch("peak-tool");
    let record = scratch.0.join("peak-rss.txt");
    fs::write(&record, "cargo\texit 0\t1024\n").unwrap();
    let length = 4096;
    let line = b"the library's test process cargo (exit 0) peaked at 1 MiB resident, within its bound of 1 MiB\n";
    for (name, limit, code, grown) in [
        ("limited", length, 120, 0),
        ("control", 2 * length, 0, line.len()),
    ] {
        let out = scratch.0.join(name);
        File::create_new(&out)
            .and_then(|mut full| full.write_all(&vec![b'x'; length]))
            .expect("the output file is made and filled");
        let fsize = format!("--fsize={limit}:");
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", "exec \"$@\" >>\"$0\""])
            .arg(&out)
            .args(["/usr/bin/env", "--default-signal=XFSZ"])
            .args(["/usr/bin/prlimit", fsize.as_str(), BINARY])
            .arg(top())
            .args(["peak-rss", "check", record.to_str().unwrap(), "cargo", "1"])
            .env_clear();
        let ran = bounded(command, LIMIT);
        assert_eq!(
            (ran.status.code(), ran.status.signal(), &ran.stderr[..]),
            (Some(code), None, &b""[..]),
            "{name}"
        );
        assert_eq!(fs::read(&out).unwrap().len(), length + grown, "{name}");
    }
}
