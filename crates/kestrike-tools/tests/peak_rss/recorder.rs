//! With `PEAK_RSS_REPLAY_BASE` naming the commit the replay pins as its base, each case writes its
//! document beside the replay from that commit's blob of `scripts/peak-rss.py`, which it reads
//! through `git --no-replace-objects` and checks against the blob id Git names for it; the commit
//! is an ancestor of `HEAD`. The script runs under `python3 -B` with
//! `PYTHONDONTWRITEBYTECODE=1`. The recorder trusts the `python3` that `PATH` names, whose release the
//! document records; the host's `/bin/sh`, `/bin/cat`, `true` and `bash`; the kernel's Landlock
//! domain; the recording process's `PATH`, `RUSTUP_HOME` and `CARGO_HOME`; and each document's path
//! in the tree, which it replaces. Without the variable each case checks the committed document
//! in process against the corpus and the replay's pinned script, blob and base.

use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::red_green::tree::blob_id;

use super::corpus;
use super::hold::landlock_refusal;
use super::replay::{
    Arm, BASE, BLOB, DOCUMENTS, SCRIPT, STREAMS, case_inputs, differences, loaded, outcomes,
    path_of, rows, text, verdict_inputs,
};
use super::{Scratch, scratch};
use crate::weaken_orderings::top;

const VARIABLE: &str = "PEAK_RSS_REPLAY_BASE";

fn git(args: &[&str]) -> Result<String, String> {
    let mut command = Command::new("git");
    command
        .arg("--no-replace-objects")
        .arg("-C")
        .arg(top())
        .args(args)
        .stdin(Stdio::null());
    for (name, _) in std::env::vars_os() {
        if name.as_bytes().starts_with(b"GIT_") {
            command.env_remove(name);
        }
    }
    let ran = command
        .output()
        .map_err(|error| format!("git {args:?}: {error}"))?;
    if !ran.status.success() {
        return Err(format!(
            "git {args:?}: {}",
            String::from_utf8_lossy(&ran.stderr).trim_end()
        ));
    }
    String::from_utf8(ran.stdout)
        .map(|out| out.trim_end().to_owned())
        .map_err(|error| format!("git {args:?}: {error}"))
}

struct Script {
    _scratch: Scratch,
    path: PathBuf,
    commit: String,
    python: String,
}

fn script(base: &str) -> Script {
    let commit = git(&[
        "rev-parse",
        "--verify",
        "--end-of-options",
        &format!("{base}^{{commit}}"),
    ])
    .unwrap_or_else(|reason| panic!("{reason}"));
    assert_eq!(commit, BASE, "the recording is made from the pinned base");
    git(&["merge-base", "--is-ancestor", &commit, "HEAD"])
        .unwrap_or_else(|reason| panic!("the base {commit} is no ancestor of HEAD: {reason}"));
    let named = format!("{commit}:{SCRIPT}");
    let blob = git(&["rev-parse", "--verify", "--end-of-options", &named])
        .unwrap_or_else(|reason| panic!("{reason}"));
    let shown = Command::new("git")
        .arg("--no-replace-objects")
        .arg("-C")
        .arg(top())
        .args(["show", &named])
        .stdin(Stdio::null())
        .output()
        .expect("git starts");
    assert!(shown.status.success(), "git show {named}: {shown:?}");
    assert_eq!(
        blob_id::<sha1::Sha1>(&shown.stdout),
        blob,
        "the shown bytes are the blob"
    );
    assert_eq!(blob, BLOB, "the base holds the replayed blob");
    let scratch = scratch("replay-script");
    let path = scratch.0.join("peak-rss.py");
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(&path)
        .expect("the script's copy is made");
    file.write_all(&shown.stdout)
        .expect("the script's copy is written");
    let version = Command::new("python3")
        .arg("--version")
        .output()
        .expect("python3 starts");
    let python = String::from_utf8(version.stdout)
        .expect("the release is text")
        .trim_end()
        .to_owned();
    Script {
        _scratch: scratch,
        path,
        commit,
        python,
    }
}

fn head(script: &Script, seam: &str) -> Object {
    let mut held = Object::new();
    held.insert("script", text(SCRIPT));
    held.insert("base", text(&script.commit));
    held.insert("blob", text(BLOB));
    held.insert("python", text(&script.python));
    held.insert(
        "start",
        text("python3 -B <scratch>/peak-rss.py WORDS, with PYTHONDONTWRITEBYTECODE=1"),
    );
    held.insert("seam", text(seam));
    held.insert(
        "normalized",
        text(
            "the case's directory as {dir}, the script's scratch directory as {script}, the 32 \
             random hexadecimal digits of the probe's file name as {random}, and the peak of each \
             row of a file that the case names under peaks as {peak}",
        ),
    );
    held.insert(
        "unchecked",
        text(
            "python3 on PATH, whose release this head records; the host's /bin/sh, /bin/cat, true \
             and bash; the kernel's Landlock domain; the recording process's PATH, RUSTUP_HOME and \
             CARGO_HOME",
        ),
    );
    held.insert("differences", Value::Object(differences()));
    held
}

fn published(file: &str, head: Object, cases: Vec<Value>) {
    let mut document = Object::new();
    document.insert("recorded", Value::Object(head));
    document.insert("cases", Value::Array(cases));
    let path = path_of(file);
    let beside = path.with_file_name(format!(".{file}.{}", std::process::id()));
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(&beside)
        .unwrap_or_else(|error| panic!("{}: {error}", beside.display()));
    let written = json::indented_in_order_by(&Value::Object(document), 1);
    out.write_all(format!("{written}\n").as_bytes()).unwrap();
    out.sync_all().unwrap();
    fs::rename(&beside, &path).unwrap();
}

fn started(base: &str, cases: &[corpus::Case]) -> (Script, Vec<Object>) {
    assert_eq!(
        landlock_refusal(),
        None,
        "the recorder runs where the kernel offers a domain"
    );
    let script = script(base);
    let got = outcomes(cases, &Arm::Script(&script.path));
    (script, got)
}

fn joined(mut row: Object, got: Object, members: &[&str]) -> Value {
    for (key, value) in got.into_members() {
        if members.contains(&key.to_string().as_str()) {
            row.insert(key, value);
        }
    }
    Value::Object(row)
}

fn command_document(index: usize, cases: &[corpus::Case]) {
    let file = DOCUMENTS[index].1;
    let mut outputs = STREAMS.to_vec();
    outputs.push("files");
    if let Ok(base) = env::var(VARIABLE) {
        let (script, got) = started(&base, cases);
        let seam = format!("bash scripts/tool.sh peak-rss {} ...", DOCUMENTS[index].0);
        let rows = cases
            .iter()
            .zip(got)
            .map(|(case, got)| joined(case_inputs(case), got, &outputs));
        published(file, head(&script, &seam), rows.collect());
    }
    let inputs: Vec<Object> = cases.iter().map(case_inputs).collect();
    rows(&loaded(file), &inputs, &outputs).unwrap_or_else(|reason| panic!("{file}: {reason}"));
}

#[test]
fn the_library_document_holds_the_script_s_check_of_each_record() {
    let file = DOCUMENTS[0].1;
    let corpus = corpus::library();
    if let Ok(base) = env::var(VARIABLE) {
        let cases: Vec<corpus::Case> = corpus.iter().map(corpus::Verdict::case).collect();
        let (script, got) = started(&base, &cases);
        let rows = corpus
            .iter()
            .zip(got)
            .map(|(row, got)| joined(verdict_inputs(row), got, &STREAMS));
        published(
            file,
            head(&script, "kestrike_tools::peak_rss::verdict"),
            rows.collect(),
        );
    }
    let inputs: Vec<Object> = corpus.iter().map(verdict_inputs).collect();
    rows(&loaded(file), &inputs, &STREAMS).unwrap_or_else(|reason| panic!("{file}: {reason}"));
}

#[test]
fn the_run_document_holds_the_script_s_run_of_each_case() {
    command_document(1, &corpus::run());
}

#[test]
fn the_check_document_holds_the_script_s_check_of_each_case() {
    command_document(2, &corpus::check());
}

#[test]
fn the_holds_document_holds_the_script_s_probe_of_each_case() {
    command_document(3, &corpus::holds());
}
