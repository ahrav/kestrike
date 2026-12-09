//! The harness's two tools give the frozen scripts' results where a write passes the soft file
//! size limit and where SIGCHLD is ignored. Each case starts the built binary and compares its
//! exit, standard output and standard error with what the script gave in the same start.
//!
//! The recorded results come from `chaos/harness/reach.py` and `chaos/harness/run_scenario.py` at
//! `7592e8ab22ec` under Python 3.9.25, started as `python3 -I -B` through the same shell words:
//! `ulimit -f 0` ahead of the program for the limit, and `env --ignore-signal=CHLD` for the
//! ignored signal. The stand-ins of `id`, `gh` and `aws` are the recorder's.
#![cfg(target_os = "linux")]

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use kestrike_tools::temp_dir::make_temp_dir;
use kestrike_tools::tools::{chaos_reach_probe, chaos_run_scenario};

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const ANSWER: &str = "unix user tsw; aws role campaign; github login octo\n";
const ARN: &str = "arn:aws:sts::123456789012:assumed-role/campaign/i-0123456789abcdef0";
const LIMITED: &str = r#"ulimit -f 0; exec "$@""#;
const LEDGER: &str = r#"{"invariants": [], "scenarios": [{"id": "ks-a",
 "judge": "chaos-judge-validity ks-a",
 "load": {"reference": "upload; none", "workers": 1, "batch_s": 1, "for_s": 1},
 "deadline_s": 10, "invariants": []}]}"#;

/// `executable` writes the stand-in at `path` through a child, the one process that holds the
/// file open for writing, so a fork of this process holds no descriptor that makes its `execve`
/// fail with `ETXTBSY`.
fn executable(path: &Path, body: &str) {
    let mut writer = Command::new("sh")
        .args(["-c", r#"cat > "$1" && chmod 700 "$1""#, "sh"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("the stand-in's writer starts");
    let text = format!("#!/bin/sh\n{body}\n");
    std::io::Write::write_all(
        &mut writer.stdin.take().expect("the writer's input is a pipe"),
        text.as_bytes(),
    )
    .expect("the stand-in's text reaches the writer");
    let status = writer.wait().expect("the stand-in's writer is reaped");
    assert!(status.success(), "the stand-in is written: {status}");
}

/// A scratch tree: `bin` with the three stand-ins, and `top` with a ledger of one scenario.
struct Tree(PathBuf);

impl Tree {
    fn new(id: &str) -> Self {
        let scratch = crate::scratch_support::scratch_root();
        let tree = make_temp_dir("chaos-harness-limits-", scratch).expect("the scratch is made");
        for directory in ["bin", "top", "top/chaos"] {
            fs::create_dir(tree.join(directory)).expect("the directory is new");
        }
        fs::write(tree.join("top/chaos/ledger.json"), LEDGER).expect("the ledger");
        executable(&tree.join("bin/id"), id);
        executable(&tree.join("bin/gh"), "echo octo");
        executable(&tree.join("bin/aws"), &format!("echo {ARN}"));
        Self(tree)
    }

    fn tool(&self, leading: &[&str], words: &[&str]) -> Command {
        let (first, rest) = leading.split_first().expect("a leading program");
        let mut command = Command::new(first);
        command.args(rest).arg(BINARY).arg(self.0.join("top"));
        command.args(words).env_clear().stdin(Stdio::null());
        command.env("LC_ALL", "C.UTF-8").env("STAND", &self.0);
        command.env("PATH", self.0.join("bin"));
        command
    }

    fn limited(&self, words: &[&str]) -> Command {
        self.tool(&["/bin/sh", "-c", LIMITED, "sh"], words)
    }

    fn file(&self, name: &str) -> File {
        File::create(self.0.join(name)).expect("the stream's file is made")
    }

    fn held(&self, name: &str) -> String {
        fs::read_to_string(self.0.join(name)).expect("the stream's file reads")
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn said(output: &Output) -> (Option<i32>, String, String) {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (
        output.status.code(),
        text(&output.stdout),
        text(&output.stderr),
    )
}

#[test]
fn the_probe_prints_the_interpreters_lines_for_an_answer_past_the_file_size_limit() {
    let tree = Tree::new("echo tsw");
    let mut probe = tree.limited(&[chaos_reach_probe::NAME, "identity"]);
    let output = probe.stdout(tree.file("out")).output().expect("the probe");
    let lines = "Exception ignored in: <_io.TextIOWrapper name='<stdout>' mode='w' \
                 encoding='utf-8'>\nOSError: [Errno 27] File too large\n";
    assert_eq!(said(&output), (Some(120), String::new(), lines.to_owned()));
    assert_eq!(tree.held("out"), "");
}

#[test]
fn a_command_of_the_probe_starts_with_the_file_size_signal_at_its_default_action() {
    let writes = "/usr/bin/dd if=/dev/zero of=\"$STAND/written\" bs=1 count=1 2>/dev/null\n\
                  [ \"$?\" -eq 153 ] && exec /usr/bin/echo tsw\nexit 9";
    let tree = Tree::new(writes);
    let mut probe = tree.limited(&[chaos_reach_probe::NAME, "identity"]);
    let output = probe.output().expect("the probe");
    assert_eq!(said(&output), (Some(0), ANSWER.to_owned(), String::new()));
    assert_eq!(tree.held("written"), "");
}

#[test]
fn the_harness_keeps_its_exit_where_a_line_passes_the_file_size_limit() {
    let tree = Tree::new("echo tsw");
    let harness = chaos_run_scenario::NAME;
    let mut dry = tree.tool(&["/usr/bin/env"], &[harness, "ks-a", "run-1", "--dry-run"]);
    let line = "ks-a: would sweep upload into chaos/runs/run-1\n";
    let output = dry.output().expect("the harness");
    assert_eq!(said(&output), (Some(0), line.to_owned(), String::new()));
    let mut dry = tree.limited(&[harness, "ks-a", "run-1", "--dry-run"]);
    let output = dry.stdout(tree.file("out")).output().expect("the harness");
    assert_eq!(said(&output), (Some(0), String::new(), String::new()));
    assert_eq!(tree.held("out"), "");
    let mut refused = tree.limited(&[harness, "ks-zz", "run-1", "--dry-run"]);
    let output = refused.stderr(tree.file("err")).output();
    let output = output.expect("the harness");
    assert_eq!(said(&output), (Some(2), String::new(), String::new()));
    assert_eq!(tree.held("err"), "");
}

/// With descriptor 1 or 2 open read-only on a regular file, the frozen scripts gave exit 120 for
/// an answer, a help text, a cause line and a usage error, with the interpreter's two lines on
/// standard error when standard output was read-only, and kept exit 0 for a dry run's
/// line and exit 2 for a refusal.
#[test]
fn a_read_only_standard_stream_gives_the_scripts_exits() {
    let tree = Tree::new("echo tsw");
    drop(tree.file("ro"));
    let read_only = || File::open(tree.0.join("ro")).expect("the file opens for reading");
    let unflushed = "Exception ignored in: <_io.TextIOWrapper name='<stdout>' mode='w' \
                     encoding='utf-8'>\nOSError: [Errno 9] Bad file descriptor\n";
    let (probe, harness) = (chaos_reach_probe::NAME, chaos_run_scenario::NAME);
    let plain = ["/usr/bin/env"];
    let output: [(&[&str], Option<i32>, &str); 3] = [
        (&[probe, "identity"], Some(120), unflushed),
        (&[harness, "--help"], Some(120), unflushed),
        (&[harness, "ks-a", "run-1", "--dry-run"], Some(0), ""),
    ];
    for (words, exit, err) in output {
        let mut tool = tree.tool(&plain, words);
        let ran = tool.stdout(read_only()).output().expect("the tool");
        assert_eq!(
            said(&ran),
            (exit, String::new(), err.to_owned()),
            "{words:?}"
        );
    }
    let error: [(&[&str], Option<i32>); 3] = [
        (&[probe, "aws", "nothing"], Some(120)),
        (&[harness], Some(120)),
        (&[harness, "ks-zz", "run-1", "--dry-run"], Some(2)),
    ];
    for (words, exit) in error {
        let mut tool = tree.tool(&plain, words);
        let ran = tool.stderr(read_only()).output().expect("the tool");
        assert_eq!(
            said(&ran),
            (exit, String::new(), String::new()),
            "{words:?}"
        );
    }
    assert_eq!(tree.held("ro"), "");
}

#[test]
fn the_probe_reads_each_exit_as_0_under_an_ignored_sigchld() {
    let tree = Tree::new("echo tsw; exit 7");
    executable(&tree.0.join("bin/gh"), "echo octo; exit 3");
    executable(&tree.0.join("bin/aws"), &format!("echo {ARN}; exit 5"));
    let words = [chaos_reach_probe::NAME, "identity"];
    let ignored = ["/usr/bin/env", "--ignore-signal=CHLD"];
    let output = tree.tool(&ignored, &words).output().expect("the probe");
    assert_eq!(said(&output), (Some(0), ANSWER.to_owned(), String::new()));
    let default = ["/usr/bin/env", "--default-signal=CHLD"];
    let output = tree.tool(&default, &words).output().expect("the probe");
    let cause = "reach: cannot read the Unix user from id -un\n";
    assert_eq!(said(&output), (Some(2), String::new(), cause.to_owned()));
}
