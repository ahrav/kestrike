use super::*;
use crate::fixtures::{Style, keep};
use crate::paths::tests::Scratch;

const DOCUMENT: &str = include_str!("pooled_recorded.json");
const BASE: &str = "7592e8ab22ec6810fe3fce64e2ad1d23224842c1";
const BLOBS: [(&str, &str); 6] = [
    (
        "quint/standbys_fixtures.py",
        "afe2dd30bec6d7e35e05b71e070a6e8145b364c5",
    ),
    (
        "quint/standbys_check.py",
        "d2058c622258a25b280daa90a234e10b947a906a",
    ),
    (
        "quint/tenure_fixtures.py",
        "62a9385853acef3664fb03952a1a6846fe038208",
    ),
    (
        "quint/tenure_check.py",
        "58142041de519358e8daf0b15e22077888bfc561",
    ),
    (
        "quint/loss_fixtures.py",
        "6090775aae059e5aebc25f1fd39c11fddb252a50",
    ),
    (
        "quint/loss_check.py",
        "47e32e7f68c9d1109f5c1d6a5da2e90470361a27",
    ),
];
const KINDS: [&str; 8] = [
    "writes",
    "missing",
    "malformed",
    "format",
    "states",
    "short",
    "equal",
    "child",
];
const FAMILIES: [&str; 3] = ["standbys", "tenure", "loss"];

fn object(value: &Value) -> &Object {
    let Value::Object(object) = value else {
        panic!("expected object")
    };
    object
}

fn array(value: &Value) -> &[Value] {
    let Value::Array(array) = value else {
        panic!("expected array")
    };
    array
}

fn text(value: &Value) -> &str {
    let Value::String(text) = value else {
        panic!("expected text")
    };
    text.to_str().unwrap()
}

fn field<'a>(row: &'a Object, key: &str) -> &'a Value {
    row.get(key).unwrap()
}
fn word<'a>(row: &'a Object, key: &str) -> &'a str {
    text(field(row, key))
}

fn corpus(document: &str) -> Object {
    let Value::Object(data) = json::parse_unique(document).unwrap() else {
        panic!("expected corpus object")
    };
    let provenance = object(field(&data, "recorded"));
    assert_eq!(word(provenance, "commit"), BASE);
    assert_eq!(word(provenance, "blob"), BLOBS[0].1);
    assert_eq!(word(provenance, "python"), "3.9.25");
    assert_eq!(
        word(provenance, "command"),
        "python3 -I -B - < pooled recorder"
    );
    let blobs = object(field(provenance, "blobs"));
    assert_eq!(blobs.len(), BLOBS.len());
    for (path, blob) in BLOBS {
        assert_eq!(word(blobs, path), blob);
    }
    let series = array(field(&data, "series"));
    assert_eq!(
        series
            .iter()
            .map(|row| word(object(row), "family"))
            .collect::<Vec<_>>(),
        FAMILIES
    );
    let rows = array(field(&data, "rows"));
    let matrix = FAMILIES
        .into_iter()
        .flat_map(|family| KINDS.map(|kind| (family, kind)))
        .collect::<Vec<_>>();
    assert_eq!(
        rows.iter()
            .map(|row| (word(object(row), "family"), word(object(row), "kind")))
            .collect::<Vec<_>>(),
        matrix
    );
    let options = array(field(&data, "options"));
    assert_eq!(options.len(), 18);
    assert_eq!(array(field(&data, "binaries")).len(), 8);
    data
}

fn trace(job: &Value) -> Trace {
    let job = object(job);
    let meta = object(field(job, "meta"));
    let seed = u64::from_str_radix(word(meta, "seed").strip_prefix("0x").unwrap(), 16).unwrap();
    let recipe = array(field(meta, "recipe"))
        .iter()
        .map(|x| text(x).to_owned())
        .collect();
    let fields = ["root", "settings", "limits"]
        .into_iter()
        .filter_map(|key| meta.get(key).map(|v| (key, v.clone())))
        .collect();
    Trace::directed(
        word(job, "name").to_owned(),
        seed,
        recipe,
        word(job, "case").to_owned(),
        fields,
    )
}

#[test]
fn the_pool_stops_claiming_after_failure_and_reports_the_first_declared_failure() {
    use std::sync::mpsc;
    let traces: Vec<_> = ["first", "second", "unclaimed"]
        .map(|name| Trace::new(name.into(), 0, None, 1, |_, _| String::new(), Vec::new()))
        .into();
    let (finished, ready) = mpsc::channel();
    let ready = Mutex::new(ready);
    let seen = Mutex::new(BTreeSet::new());
    let result: Result<Vec<()>, _> = scheduled(&traces, 2, |trace| {
        seen.lock().unwrap().insert(trace.name().to_owned());
        match trace.name() {
            "first" => {
                ready
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(3))
                    .unwrap();
                Err("first".into())
            }
            "second" => {
                finished.send(()).unwrap();
                Err("second".into())
            }
            other => panic!("unexpected job {other}"),
        }
    });
    assert_eq!(result.unwrap_err(), "first");
    assert_eq!(
        seen.into_inner().unwrap(),
        BTreeSet::from(["first".into(), "second".into()])
    );
}

const QUINT: &str = r#"#!/bin/sh
set -eu
name=${PWD##*/}
replies=../../replies
printf '%s\0' "$@" | cmp -s - "$replies/$name.argv" || { echo 'stand-in: argv mismatch' >&2; exit 3; }
cmp -s case.qnt "$replies/$name.case" || { echo 'stand-in: frame mismatch' >&2; exit 3; }
printf '%s\n' "$name" >> "$replies/started"
printf 'discarded stdout\n'
[ ! -f "$replies/$name.exit" ] || exit 9
[ -f "$replies/$name.raw" ] && cp "$replies/$name.raw" quint.itf.json
exit 0
"#;

fn model(family: &'static str) -> Model {
    Model {
        tool: family,
        name: family,
        about: "recorded fixture pool",
        style: Style::Format,
        limit: Duration::from_secs(300),
    }
}
fn replay(document: &Object) -> Result<(), String> {
    for row in array(field(document, "rows")) {
        let row = object(row);
        let family = FAMILIES
            .into_iter()
            .find(|&f| f == word(row, "family"))
            .unwrap();
        let kind = word(row, "kind");
        let series = array(field(document, "series"))
            .iter()
            .map(object)
            .find(|row| word(row, "family") == family)
            .unwrap();
        let jobs = array(field(series, "jobs"));
        let traces: Vec<_> = jobs.iter().map(trace).collect();
        let raw = array(field(row, "raw"));
        assert_eq!((jobs.len(), raw.len()), (2, 2));
        let scratch = Scratch::new("fixture-pool");
        let out = scratch.0.join("out");
        let source = scratch.0.join("quint");
        let quint = scratch.0.join("runner");
        let replies = scratch.0.join("replies");
        fs::create_dir(&source).unwrap();
        fs::create_dir(&replies).unwrap();
        fs::write(source.join(format!("{family}.qnt")), word(series, "model")).unwrap();
        super::super::tests::script(&quint, QUINT);
        for (job, raw) in jobs.iter().map(object).zip(raw) {
            let name = word(job, "name");
            let args = array(field(job, "argv"))
                .iter()
                .map(|arg| format!("{}\0", text(arg)))
                .collect::<String>();
            fs::write(replies.join(format!("{name}.argv")), args).unwrap();
            fs::write(replies.join(format!("{name}.case")), word(job, "case")).unwrap();
            if !matches!(raw, Value::Null) {
                fs::write(replies.join(format!("{name}.raw")), text(raw)).unwrap();
            } else if kind == "child" {
                fs::write(replies.join(format!("{name}.exit")), "9\n").unwrap();
            }
        }
        let style = if family == "tenure" {
            PoolStyle::Tenure
        } else {
            PoolStyle::Standard
        };
        let pool = Pooled {
            model: &model(family),
            output: OutputPolicy::Existing,
            style,
        };
        let options = PooledOptions {
            paths: super::super::args::Options {
                quint: quint.into_os_string(),
                output: out.clone().into_os_string(),
            },
            jobs: 1,
            limit: Some(Duration::from_secs(300)),
        };
        let actual = generate(&pool, &scratch.0, &options, || Ok(traces), keep);
        let code = Value::Integer(Integer::from(u64::from(actual.is_err())));
        if field(row, "exit") != &code {
            return Err(format!("{family}/{kind}: wrong exit, {actual:?}"));
        }
        if let Err(actual) = actual {
            let expected = word(row, "stderr");
            let (matched, identity) = match kind {
                "missing" => (
                    actual.contains("Quint wrote no readable trace: No such file or directory"),
                    "ValueError",
                ),
                "malformed" => (
                    actual.contains("Quint wrote no readable trace:") && actual.contains("byte"),
                    "ValueError",
                ),
                "child" => (
                    actual.ends_with("Quint ended with exit status: 9") && expected == "exit 9",
                    "CalledProcessError",
                ),
                _ => (actual == expected, "ValueError"),
            };
            if !matched || word(row, "refusal") != identity {
                return Err(format!(
                    "{family}/{kind}: {actual:?}, expected {expected:?}"
                ));
            }
            if kind != "missing" && kind != "malformed" && kind != "child" {
                assert_eq!(actual, expected);
            }
        }
        assert_eq!(word(row, "stdout"), "");
        let names = fs::read_to_string(replies.join("started")).unwrap();
        assert_eq!(
            names.lines().collect::<Vec<_>>(),
            jobs.iter()
                .map(|job| word(object(job), "name"))
                .collect::<Vec<_>>()
        );
        let mut files: Vec<_> = fs::read_dir(&out)
            .unwrap()
            .map(|entry| entry.unwrap())
            .filter(|entry| entry.file_type().unwrap().is_file())
            .map(|entry| entry.file_name().into_string().unwrap())
            .collect();
        files.sort_unstable();
        let expected_files = if kind == "writes" {
            array(field(row, "files"))
                .iter()
                .map(text)
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        assert_eq!(files, expected_files, "{family}/{kind}");
        for file in &files {
            assert_eq!(
                fs::read_to_string(out.join(file)).unwrap(),
                word(object(field(series, "files")), file)
            );
        }
        for job in jobs {
            let name = word(object(job), "name");
            assert_eq!(
                fs::read_to_string(out.join(name).join(format!("{family}.qnt"))).unwrap(),
                word(series, "model")
            );
        }
    }
    Ok(())
}

#[test]
fn pooled_option_and_executable_refusals_match_the_recording() {
    let data = corpus(DOCUMENT);
    for row in array(field(&data, "options")).iter().map(object) {
        let tool = word(row, "family");
        let argv: Vec<_> = ["--quint", "/no-such-quint", "--output", "never-created"]
            .into_iter()
            .chain(array(field(row, "args")).iter().map(text))
            .map(OsString::from)
            .collect();
        let Parsed::Refused { code, text } =
            parse_pooled(tool, "", &argv, Duration::from_secs(300))
        else {
            panic!("{tool} accepted {argv:?}");
        };
        assert_eq!(
            Value::Integer(Integer::from(u64::from(code))),
            *field(row, "exit")
        );
        assert_eq!(
            text.lines().last().unwrap(),
            format!("{tool}: error: {}", word(row, "stderr"))
        );
        assert_eq!(word(row, "stdout"), "");
    }
    let scratch = Scratch::new("pooled-which");
    for dir in ["one", "two", "two/directory"] {
        fs::create_dir(scratch.0.join(dir)).unwrap();
    }
    super::super::tests::script(&scratch.0.join("one/q"), "#!/bin/sh\nexit 0\n");
    std::os::unix::fs::symlink(scratch.0.join("one/q"), scratch.0.join("two/q")).unwrap();
    fs::write(scratch.0.join("two/denied"), "").unwrap();
    for row in array(field(&data, "binaries")).iter().map(object) {
        let given = word(row, "given");
        let named = if given.contains('/') {
            scratch.0.join(given).into_os_string()
        } else {
            given.into()
        };
        let search = word(row, "search");
        let search = if search.is_empty() {
            OsString::new()
        } else {
            std::env::join_paths(search.split(':').map(|part| scratch.0.join(part))).unwrap()
        };
        let got = executable(&named, Some(&search));
        match row.get("found") {
            Some(found) => assert_eq!(got.unwrap(), scratch.0.join(text(found))),
            None => assert_eq!(got.unwrap_err(), word(row, "refusal")),
        }
    }
}

#[test]
fn pooled_writers_replay_the_frozen_rows() {
    let document = corpus(DOCUMENT);
    replay(&document).unwrap();
    let wrong = DOCUMENT.replacen(r#""exit":0"#, r#""exit":1"#, 1);
    assert_ne!(wrong, DOCUMENT);
    assert!(
        replay(&corpus(&wrong))
            .unwrap_err()
            .contains("standbys/writes: wrong exit")
    );
}
