#![cfg(target_os = "linux")]

//! For non-null `port`, `canonical` requires `--server-endpoint` to equal
//! `127.0.0.1:<port>` before masking the port number in both fields.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Stdio;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::hexdigest;

use crate::quint_check::{Outcome, ended, scratch, tool, tree};
use crate::restart::{executable, waitable};

const FROZEN: &str = "7592e8ab22ec6810fe3fce64e2ad1d23224842c1";
const RUNNER: &str = "8747df080ea10438b2836b802fe1524cc37038d0";
const REFUSALS: &[&str] = &[
    "typecheck-error",
    "child-nonzero",
    "unordered-violation",
    "short-search",
];

fn object(value: &Value) -> &Object {
    let Value::Object(value) = value else {
        panic!("expected an object")
    };
    value
}

fn member<'a>(object: &'a Object, key: &str) -> &'a Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("missing fixture member {key}"))
}

fn text(value: &Value) -> &str {
    let Value::String(value) = value else {
        panic!("expected text")
    };
    value.to_str().expect("fixture text is UTF-8")
}

fn array(value: &Value) -> &[Value] {
    let Value::Array(value) = value else {
        panic!("expected an array")
    };
    value
}

fn code(value: &Value) -> i32 {
    let Value::Integer(value) = value else {
        panic!("expected an exit or port integer")
    };
    value.to_string().parse().expect("integer fits i32")
}

fn names(row: &Object) -> Vec<&str> {
    array(member(row, "names")).iter().map(text).collect()
}

fn canonical(results: &str) -> String {
    let Value::Object(mut record) = json::parse_unique(results).expect("strict result JSON") else {
        panic!("expected a result record")
    };
    let Some(Value::Array(results)) = record.get_mut("results") else {
        panic!("missing results")
    };
    for entry in results {
        let Value::Object(row) = entry else {
            panic!("expected a case result")
        };
        let port = member(row, "port");
        if port == &Value::Null {
            continue;
        }
        let port = code(port);
        assert!((1..=65535).contains(&port));
        let Some(Value::Array(argv)) = row.get_mut("command") else {
            panic!("missing argv")
        };
        let at = argv
            .iter()
            .position(|word| text(word) == "--server-endpoint")
            .expect("TLC endpoint")
            + 1;
        assert_eq!(text(&argv[at]), format!("127.0.0.1:{port}"));
        argv[at] = Value::String("127.0.0.1:{port}".into());
        row.insert("port", Value::String("{port}".into()));
    }
    json::text_sorted(&Value::Object(record))
}

fn authority(record: &Object, family: &str, source: &str, model: &str) -> bool {
    let info = object(member(record, "recorded"));
    let blobs = object(member(info, "blobs"));
    text(member(info, "commit")) == FROZEN
        && text(member(info, "python")) == "3.9.25"
        && blobs.len() == 3
        && text(member(blobs, "quint/check.py")) == RUNNER
        && text(member(blobs, &format!("quint/{family}_check.py"))) == source
        && text(member(blobs, &format!("quint/{family}.qnt"))) == model
}

fn required_rows(record: &Object) -> bool {
    let ids: Vec<_> = names(record)
        .into_iter()
        .map(|name| format!("run-{name}"))
        .chain(REFUSALS.iter().map(|id| (*id).to_owned()))
        .collect();
    array(member(record, "rows"))
        .iter()
        .map(|row| text(member(object(row), "id")))
        .eq(ids.iter().map(String::as_str))
}

fn exclusive(path: &Path, data: &[u8]) {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .unwrap()
        .write_all(data)
        .unwrap();
}

fn run(record: &Object, row: &Object, selected: &[&str]) -> Outcome {
    let directory = scratch(text(member(record, "quint")));
    let root = &directory.0;
    executable(&root.join("bin/git"), text(member(record, "git")));
    executable(
        &root.join("bin/python3"),
        "#!/bin/sh\necho 'unexpected Python bridge' >&2\nexit 99\n",
    );
    let logs = object(member(record, "logs"));
    let storage = root.join("logs");
    fs::create_dir(&storage).unwrap();
    for name in selected {
        let [status, log] = array(row.get("override").unwrap_or_else(|| member(logs, name))) else {
            panic!("a case log has one exit status and text")
        };
        let status = code(status);
        assert!((0..=255).contains(&status));
        exclusive(&storage.join(format!("{name}.log")), text(log).as_bytes());
        exclusive(
            &storage.join(format!("{name}.exit")),
            format!("{status}\n").as_bytes(),
        );
    }
    waitable().unwrap_or_else(|reason| panic!("the run is not started: {reason}"));
    let mut cmd = tool(&tree());
    let mut path = root.join("bin").into_os_string();
    path.push(":/usr/bin:/bin");
    cmd.arg("--quint")
        .arg(root.join("quint"))
        .args(["--workers", "2"]);
    for name in selected {
        cmd.args(["--case", name]);
    }
    let child = cmd
        .arg("--output")
        .arg(root.join("out"))
        .current_dir(root)
        .env_clear()
        .env("PATH", path)
        .env("LC_ALL", "C.UTF-8")
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("native CLI starts");
    ended(child, root)
}

fn logged_endpoint(contents: &str) -> String {
    let mut endpoint = false;
    let mut normalized = String::new();
    for line in contents.split_inclusive('\n') {
        if endpoint {
            let port: u16 = line
                .strip_prefix("arg=127.0.0.1:")
                .and_then(|line| line.strip_suffix('\n'))
                .and_then(|port| port.parse().ok())
                .expect("the endpoint argument records the allocated port");
            assert_ne!(port, 0);
            normalized.push_str("arg=127.0.0.1:{port}\n");
        } else {
            normalized.push_str(line);
        }
        endpoint = line == "arg=--server-endpoint\n";
    }
    assert!(!endpoint, "the server endpoint has its argument");
    normalized
}

fn comparison(row: &Object, found: &Outcome) -> Result<(), &'static str> {
    if found.code != Some(code(member(row, "code"))) {
        return Err("exit");
    }
    if found.out != text(member(row, "stdout")) {
        return Err("stdout");
    }
    if found.err != text(member(row, "stderr")) {
        return Err("stderr and refusal");
    }
    if !found.made {
        return Err("output directory");
    }
    let results = found
        .files
        .get("out/results.json")
        .ok_or("missing results.json")?;
    if canonical(results) != json::text_sorted(member(row, "results")) {
        return Err("results.json");
    }
    let actual: BTreeMap<_, _> = found
        .files
        .iter()
        .filter_map(|(name, contents)| {
            let tail = name
                .strip_prefix("out/")
                .expect("output relative to scratch");
            if tail.is_empty() || tail == "results.json" {
                return None;
            }
            Some((
                tail,
                if tail.ends_with(".qnt") {
                    hexdigest(contents.as_bytes())
                } else if tail.ends_with("/quint.log") {
                    logged_endpoint(contents)
                } else {
                    contents.to_owned()
                },
            ))
        })
        .collect();
    let recorded: BTreeMap<_, _> = object(member(row, "files"))
        .iter()
        .map(|(name, digest)| (name.to_str().unwrap(), text(digest).to_owned()))
        .collect();
    if actual != recorded {
        return Err("output entries or bytes");
    }
    Ok(())
}

pub(crate) fn check(family: &str, count: usize, source: &str, model: &str, document: &str) {
    let parsed = json::parse_unique(document).expect("the family corpus has unique JSON keys");
    let record = object(&parsed);
    assert_eq!(text(member(record, "family")), family);
    assert!(
        authority(record, family, source, model),
        "the corpus names the frozen sources"
    );
    assert!(required_rows(record), "every named CLI outcome is recorded");
    let mut missing = record.clone();
    missing.insert("rows", Value::Array(vec![]));
    assert!(!required_rows(&missing));
    let mut wrong = record.clone();
    let Some(Value::Object(info)) = wrong.get_mut("recorded") else {
        unreachable!()
    };
    info.insert("commit", Value::String("another commit".into()));
    assert!(!authority(&wrong, family, source, model));
    let rows = array(member(record, "rows"));
    let complete = names(record);
    let distinct: BTreeSet<_> = complete.iter().copied().collect();
    let actual: BTreeSet<_> = object(member(record, "logs"))
        .iter()
        .map(|(key, _)| key.to_str().unwrap())
        .collect();
    assert_eq!(complete.len(), count);
    assert_eq!(distinct.len(), count);
    assert_eq!(actual, distinct);
    assert!(complete.iter().all(|name| {
        name.starts_with(&format!("{family}-"))
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    }));
    for value in rows {
        let row = object(value);
        let id = text(member(row, "id"));
        let selected = names(row);
        assert!(selected.iter().all(|name| distinct.contains(name)));
        assert_eq!(selected.len(), 1);
        let results = array(member(object(member(row, "results")), "results"));
        if let Some(name) = id.strip_prefix("run-") {
            assert_eq!(selected, [name]);
            assert_eq!(code(member(row, "code")), 0);
            assert_eq!(results.len(), 1);
            assert_eq!(text(member(object(&results[0]), "case")), name);
        } else {
            assert!(results.is_empty());
            assert_eq!(code(member(row, "code")), 1);
            assert_eq!(text(member(row, "python_exception")), "RuntimeError");
        }
        let found = run(record, row, &selected);
        comparison(row, &found)
            .unwrap_or_else(|reason| panic!("{family} {id}: {reason}, stderr {:?}", found.err));
        let mut changed = row.clone();
        let Some(Value::Object(result)) = changed.get_mut("results") else {
            unreachable!()
        };
        let complete = member(result, "complete") == &Value::Bool(true);
        result.insert("complete", Value::Bool(!complete));
        assert_eq!(comparison(&changed, &found), Err("results.json"));
    }
}
#[test]
fn stand_in_family_requires_the_recorded_exit_streams_and_files() {
    let wrong = r#"{"family":"stand-in","recorded":{"commit":"another commit","blobs":{}}}"#;
    assert!(std::panic::catch_unwind(|| check("stand-in", 1, "fixture", "model", wrong)).is_err());
    let dir = scratch("#!/bin/sh\nexit 2\n");
    let body = "set -eu; mkdir -p out/probe; printf '%s' sample > out/probe/case.qnt; \
                printf '%s\n' '{\"date\":\"today\",\"results\":[{\"seconds\":0,\"port\":null}]}' > out/results.json; \
                printf '%s\n' 'PASS probe (0.25s)' 'PASS probe (context)' 'stand-in complete'; \
                printf '%s\n' 'stand-in diagnostic' >&2";
    waitable().unwrap();
    let child = std::process::Command::new("/bin/sh")
        .args(["-c", body])
        .current_dir(&dir.0)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut found = ended(child, &dir.0);
    let fixture = json::parse_unique(&format!(
        r#"{{
        "code":0,"stdout":"PASS probe\nPASS probe (context)\nstand-in complete\n","stderr":"stand-in diagnostic\n",
        "results":{{"results":[{{"port":null}}]}},
        "files":{{"probe/":"","probe/case.qnt":"{}"}}
    }}"#,
        hexdigest(b"sample")
    ))
    .unwrap();
    assert_eq!(comparison(object(&fixture), &found), Ok(()));
    assert!(found.files.remove("out/probe/case.qnt").is_some());
    assert_eq!(
        comparison(object(&fixture), &found),
        Err("output entries or bytes")
    );
}
