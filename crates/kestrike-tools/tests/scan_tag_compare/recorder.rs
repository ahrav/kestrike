//! `the_script_s_runs_are_recorded` writes `replay_recorded.json`: it runs `scripts/scan-tag-compare.py`
//! from its blob at [`BASE`] under `/usr/bin/python3 -B` on each case of the corpus that
//! `SCAN_TAG_COMPARE_CORPUS` names, in a top whose `root/` holds the blobs at [`BASE`] of the files that
//! `ROOT` lists, and writes each case with the script's standard output, standard error, exit code and
//! written files' digests, the blob ids and the base, to a new file at `SCAN_TAG_COMPARE_RECORD`.
//!
//! The recorder loads each `ROOT` file by its blob id at [`BASE`] and checks `SCRIPT`'s id against
//! `SCRIPT_BLOB`. It trusts the interpreter `/usr/bin/python3` and its standard library, `git`, `cat`,
//! `sh` and `timeout`, the case's own stand-ins, and the locale `C.UTF-8`. The recorder resolves `git`
//! for blob loading through its inherited `PATH`.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

use kestrike_tools::json::{self, Object, Value};
use regex::Regex;

use super::replay::{
    BASE, DECLARATION, SCRIPT, SCRIPT_BLOB, SOURCES, list, outputs, ran, spelled, staged,
};

const ROOT: [&str; 9] = [
    SCRIPT,
    "scripts/scan-barriers.py",
    "scripts/judge-rc11.py",
    "scripts/hit-gate.py",
    DECLARATION,
    "scripts/test-inventory.json",
    "scripts/test-registry.json",
    "verification/obligations.json",
    "verification/barriers/expected.json",
];
const PYTHON: &str = "/usr/bin/python3";

fn git(words: &[&str]) -> Vec<u8> {
    let tree = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new("git")
        .arg("--no-replace-objects")
        .arg("-C")
        .arg(tree)
        .args(words)
        .stdin(Stdio::null())
        .output()
        .expect("git starts");
    assert!(
        output.status.success(),
        "git {words:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn texted(value: &str) -> Value {
    Value::String(value.into())
}

fn portable_inputs(row: &mut Object, kernel: &Regex) {
    let Some(Value::Object(files)) = row.get_mut("files") else {
        panic!("a case holds its files");
    };
    for path in [
        "evidence/build.json",
        "evidence/extents.json",
        "evidence/identity.json",
        "evidence/pins.txt",
    ] {
        if let Some(Value::Object(file)) = files.get_mut(path)
            && let Some(Value::String(text)) = file.get_mut("text")
        {
            let portable = text
                .to_str()
                .expect("recorded text is UTF-8")
                .replace("/build/home/", "/build/<build-home>/");
            *text = kernel
                .replace_all(&portable, "${1}<kernel>")
                .as_ref()
                .into();
        }
    }
}

#[test]
#[ignore = "the recorder of replay_recorded.json, which starts python3 on the script's blob at the base: run it with --ignored and SCAN_TAG_COMPARE_CORPUS and SCAN_TAG_COMPARE_RECORD set"]
fn the_script_s_runs_are_recorded() {
    let corpus =
        std::env::var("SCAN_TAG_COMPARE_CORPUS").expect("SCAN_TAG_COMPARE_CORPUS names the corpus");
    let record =
        std::env::var("SCAN_TAG_COMPARE_RECORD").expect("SCAN_TAG_COMPARE_RECORD names the record");
    let Value::Object(document) =
        json::parse_unique(&std::fs::read_to_string(corpus).expect("the corpus is read"))
            .expect("the corpus is JSON")
    else {
        panic!("the corpus is an object")
    };
    let (mut blobs, mut root) = (Object::new(), Vec::new());
    for path in ROOT {
        let blob = String::from_utf8(git(&["rev-parse", &format!("{BASE}:{path}")]))
            .expect("an object id");
        let blob = blob.trim();
        root.push((path.to_owned(), git(&["cat-file", "blob", blob])));
        blobs.insert(path, texted(blob));
    }
    assert_eq!(blobs.get(SCRIPT), Some(&texted(SCRIPT_BLOB)));
    let mut counts: BTreeMap<String, usize> = SOURCES
        .iter()
        .map(|source| ((*source).to_owned(), 0))
        .collect();
    let mut recorded = Vec::new();
    let kernel = Regex::new(r"(host Linux )[0-9][A-Za-z0-9_.+-]*").expect("the regex compiles");
    for case in list(&document, "cases") {
        let Value::Object(case) = case else {
            panic!("a case is an object")
        };
        let mut row = case.clone();
        portable_inputs(&mut row, &kernel);
        let top = staged(&root, &row);
        let leading = [
            OsString::from("-B"),
            top.0.join("root").join(SCRIPT).into_os_string(),
        ];
        let run = ran(PYTHON, &leading, &row, &top.0);
        row.insert("stdout", spelled(&run.stdout));
        row.insert("stderr", spelled(&run.stderr));
        row.insert("exit", texted(&run.exit));
        let stderr = String::from_utf8_lossy(&run.stderr);
        if stderr.contains("Traceback (most recent call last):\n") {
            row.insert("difference", texted("traceback"));
        } else if stderr.contains("scan-tag-compare.py")
            || String::from_utf8_lossy(&run.stdout).contains("usage: scan-tag-compare.py")
        {
            row.insert("difference", texted("usage"));
        } else if stderr.contains(" (char ") {
            row.insert("difference", texted("json-statement"));
        } else if stderr.contains("refused: [Errno") && stderr.contains("/.report.json.") {
            row.insert("difference", texted("write-refusal"));
        }
        let (written, _) = outputs(&row, &top.0);
        row.insert("written", Value::Object(written));
        let source = super::replay::text(case, "source").to_owned();
        *counts.get_mut(&source).expect("a known source") += 1;
        recorded.push(Value::Object(row));
    }
    let version = Command::new(PYTHON)
        .arg("-V")
        .output()
        .expect("the interpreter starts");
    let mut provenance = Object::new();
    provenance.insert("base", texted(BASE));
    provenance.insert("blobs", Value::Object(blobs));
    provenance.insert(
        "python",
        texted(String::from_utf8_lossy(&version.stdout).trim()),
    );
    provenance.insert(
        "declaration",
        spelled(
            &root
                .iter()
                .find(|(path, _)| path == DECLARATION)
                .expect("held")
                .1,
        ),
    );
    let mut held = Object::new();
    for (source, count) in counts {
        held.insert(source.as_str(), texted(&count.to_string()));
    }
    provenance.insert("counts", Value::Object(held));
    let mut out = Object::new();
    out.insert("recorded", Value::Object(provenance));
    out.insert("cases", Value::Array(recorded));
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(&record)
        .and_then(|mut file| {
            file.write_all(json::indented_in_order_by(&Value::Object(out), 1).as_bytes())
        })
        .expect("the record is written");
}
