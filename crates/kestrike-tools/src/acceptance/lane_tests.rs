//! Each row of `lane_recorded.json` describes one lane case and records what the recorded command
//! read from the script: a `sentence`, a `result`, or the class of the exception it `raised`.
//! `started` counts child starts, and `argv` holds the first child's arguments. A row with `library`
//! holds the library's outcome where it differs from the script's and names the difference in
//! `stated`; a row with `kept` holds a defect of the script that the library returns as well.
//! `library_started` counts the library's child starts where they differ from the script's.
//! A row with `moved` has its lane directory renamed to that name before the call, and a row whose
//! `image` is false has its stand-in image removed.
//! `<scratch>` in a row stands for the row's own directory, and `<judge>` for the digest of
//! [`lane_judge`]. `switched` records the row differences between `scripts/verify-receipts.py` and
//! `verify-receipts`.
//!
//! When a case starts a child, the child is a stand-in image, a `/bin/sh` script that the case
//! writes into its own scratch directory: the stand-in appends each start to `log`, prints `stdout`
//! and `stderr`, and sources `act`.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::{LANE_JUDGES, LANE_TIMEOUT, LaneAdapter, QUINT, lane_judge, lane_pins};
use crate::acceptance::lane_support::{
    Bench, DOCUMENT, IMAGE, JUDGE, REPORT, adapter_at, directory, judge, made, populate, string_of,
};
use crate::hit_gate::{Kind, Refusal};
use crate::json::{self, Object, Value};
use crate::judges;
use crate::python::hexdigest;
use crate::restart::{Start, started_again};
use crate::text::Text;

const LONG: Duration = Duration::from_secs(60);

const ROLE: &str = "KESTRIKE_LANE_ROLE";
const STARTED: &str = "KESTRIKE_LANE_STARTED";

fn recorded_rows(document: &Value) -> Result<&[Value], String> {
    let Value::Object(document) = document else {
        return Err("the document is no object".into());
    };
    let Some((first, Value::Object(recorded))) = document.iter().next() else {
        return Err("the document opens with no object".into());
    };
    if *first != "recorded" {
        return Err(format!("the document opens with {first}, not recorded"));
    }
    let commit = string_of(recorded.get("commit"));
    if !commit.is_some_and(|commit| {
        commit.len() == 40
            && commit
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    }) {
        return Err("the recorded commit is no 40 hexadecimal digits".into());
    }
    for key in ["python", "command", "input", "switched"] {
        if string_of(recorded.get(key)).is_none_or(str::is_empty) {
            return Err(format!("the recorded {key} is no text"));
        }
    }
    if string_of(document.get("verifier")).is_none() {
        return Err("the document holds no verifier".into());
    }
    match document.get("rows") {
        Some(Value::Array(rows)) => Ok(rows),
        _ => Err("the document holds no rows".into()),
    }
}

fn rows() -> &'static [Value] {
    recorded_rows(&DOCUMENT).expect("the recorded document names its recording")
}

fn row_named(name: &str) -> &'static Object {
    rows()
        .iter()
        .map(fields)
        .find(|row| string_of(row.get("name")) == Some(name))
        .unwrap_or_else(|| panic!("the row {name} is recorded"))
}

fn fields(row: &Value) -> &Object {
    match row {
        Value::Object(row) => row,
        other => panic!("a row is an object, not {other:?}"),
    }
}

fn raw(value: &Value) -> Vec<u8> {
    match value {
        Value::String(text) => text.to_os().expect("a row's text names bytes").into_vec(),
        Value::Object(hex) => {
            let digits = string_of(hex.get("hex")).expect("bytes are a text or a hex text");
            (0..digits.len())
                .step_by(2)
                .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).expect("hex digits"))
                .collect()
        }
        other => panic!("bytes are a text or a hex text, not {other:?}"),
    }
}

fn action(name: &str) -> &'static str {
    match name {
        "swap" => r#"printf '%s' '{"swapped": true}' > lane/receipt.json"#,
        "same" => {
            "/usr/bin/cp lane/receipt.json lane/receipt.new && /usr/bin/mv lane/receipt.new lane/receipt.json"
        }
        "remove" => "/usr/bin/rm lane/receipt.json",
        "repin" => "printf ' ' >> catalog.json",
        "requint" => "printf ' ' >> expected.json",
        "uncatalog" => "/usr/bin/rm catalog.json",
        other => panic!("no action {other}"),
    }
}

/// `ending` takes a row's `status`: an exit code, or `{"signal": n}` for a child that signal `n` ends.
fn ending(status: Option<&Value>) -> String {
    match status {
        None => "exit 0".to_owned(),
        Some(Value::Integer(code)) => format!("exit {code}"),
        Some(Value::Object(signal)) => match signal.get("signal") {
            Some(Value::Integer(number)) => format!("kill -{number} $$"),
            other => panic!("a signal is a number, not {other:?}"),
        },
        Some(other) => panic!("a status is a code or a signal, not {other:?}"),
    }
}

fn credit(adapter: &LaneAdapter, evidence: &Text) -> Result<Value, Refusal> {
    adapter.lane(
        &Text::from("workspace"),
        None,
        evidence,
        &Text::from("c".repeat(40)),
    )
}

fn refused(outcome: &Result<Value, Refusal>) -> String {
    match outcome {
        Err(refusal) if refusal.kind() == Kind::Refused => refusal.sentence().to_string(),
        other => panic!("a refusal, not {other:?}"),
    }
}

fn fault(outcome: &Result<Value, Refusal>) -> String {
    match outcome {
        Err(refusal) if refusal.kind() == Kind::Fault => refusal.sentence().to_string(),
        other => panic!("a fault, not {other:?}"),
    }
}

fn placed(text: &Text, top: &Text) -> Text {
    text.replace(&Text::from("<scratch>"), top)
}

fn text_of<'r>(row: &'r Object, key: &str) -> Option<&'r Text> {
    match row.get(key) {
        Some(Value::String(text)) => Some(text),
        None | Some(Value::Null) => None,
        Some(other) => panic!("{key} is a text, not {other:?}"),
    }
}

fn row_bench(row: &Object) -> Bench {
    let bench = Bench::new("lane-row");
    assert_eq!(
        bench.text("lane").repr(),
        format!("'{}'", bench.path("lane").display()),
        "a row's sentence quotes the scratch path as it stands"
    );
    for (key, name) in [
        ("receipt", "lane/receipt.json"),
        ("catalog", "catalog.json"),
        ("quint", "expected.json"),
    ] {
        match row.get(key) {
            None => {}
            Some(Value::Null) => bench.remove(name),
            Some(bytes) => bench.put(name, &raw(bytes)),
        }
    }
    if matches!(row.get("image"), Some(Value::Bool(false))) {
        bench.remove(IMAGE);
    }
    if let Some(moved) = string_of(row.get("moved")) {
        assert!(crate::paths::single(moved.as_ref()), "{moved} is one name");
        fs::rename(bench.path("lane"), bench.path(moved)).expect("the lane moves");
    }
    if let Some(Value::Object(links)) = row.get("links") {
        for (name, target) in links.iter() {
            let name = name.to_str().expect("a link's name is UTF-8");
            assert!(crate::paths::single(name.as_ref()), "{name} is one name");
            symlink(OsString::from_vec(raw(target)), bench.path(name)).expect("the link is made");
        }
    }
    let stdout = row.get("stdout").map(raw).unwrap_or_default();
    bench.put("stdout", &stdout);
    if let Some(stderr) = row.get("stderr") {
        bench.put("stderr", &raw(stderr));
    }
    let during: Vec<&str> = match row.get("during") {
        None => Vec::new(),
        Some(Value::Array(names)) => names
            .iter()
            .map(|name| string_of(Some(name)).expect("an action is a text"))
            .collect(),
        Some(other) => panic!("during is a list, not {other:?}"),
    };
    let mut act: Vec<String> = during.iter().map(|name| action(name).to_owned()).collect();
    if matches!(row.get("outlast"), Some(Value::Bool(true))) {
        act.push("exec /usr/bin/sleep 30".to_owned());
    } else {
        act.push(ending(row.get("status")));
    }
    bench.put("act", format!("{}\n", act.join("\n")).as_bytes());
    bench
}

fn row_outcome(row: &Object, bench: &Bench) -> Result<Value, Refusal> {
    let top = Text::from_os(bench.top().as_os_str());
    let mut adapter = bench.adapter(match row.get("limit") {
        Some(Value::Integer(seconds)) => {
            Duration::from_secs(seconds.to_string().parse().expect("a limit in seconds"))
        }
        _ => LONG,
    });
    if let Some(Value::Array(unpinned)) = row.get("unpinned") {
        for index in unpinned {
            let index: usize = json::text(index).parse().expect("an index");
            adapter.pinned[index] = Text::from("f".repeat(64));
        }
    }
    let evidence =
        text_of(row, "evidence").map_or_else(|| bench.text("lane"), |text| placed(text, &top));
    adapter.lane(
        text_of(row, "job").unwrap_or(&Text::from("workspace")),
        text_of(row, "module"),
        &evidence,
        text_of(row, "revision").unwrap_or(&Text::from("c".repeat(40))),
    )
}

fn agrees(found: &Result<Value, Refusal>, expected: &Value, top: &Text) -> bool {
    let Value::Object(expected) = expected else {
        return false;
    };
    match (found, expected.iter().next()) {
        (Err(refusal), Some((key, Value::String(sentence)))) if *key == "sentence" => {
            refusal.kind() == Kind::Refused && *refusal.sentence() == placed(sentence, top)
        }
        (Err(refusal), Some((key, Value::String(sentence)))) if *key == "fault" => {
            refusal.kind() == Kind::Fault && *refusal.sentence() == placed(sentence, top)
        }
        (Ok(value), Some((key, result))) if *key == "result" => {
            let judge = judge();
            let digest = judge.to_str().expect("a digest is hexadecimal");
            json::text(value) == json::text(result).replace(JUDGE, digest)
        }
        _ => false,
    }
}

/// `started_as_recorded` checks the logged start count against `library_started`, or `started` where
/// the row holds none. The first start's arguments come from the row's `argv`; without one,
/// `tree/escaped-spelling` takes the `argv` of `tree/one-code-point` and `receipt/depth-1000` that
/// of `credit/plain`. The check returns an error if a logged start lacks a recorded `argv` or if
/// the selected `argv` is not an array. The first start must use the bench directory and match
/// `argv` after that directory replaces `<scratch>`.
fn started_as_recorded(row: &Object, bench: &Bench) -> Result<(), String> {
    let starts = bench.starts();
    let count = json::text(
        row.get("library_started")
            .or_else(|| row.get("started"))
            .expect("a row counts its starts"),
    );
    if starts.len().to_string() != count {
        return Err(format!("{} starts, recorded {count}", starts.len()));
    }
    let twin = match string_of(row.get("name")) {
        Some("tree/escaped-spelling") => Some("tree/one-code-point"),
        Some("receipt/depth-1000") => Some("credit/plain"),
        _ => None,
    };
    let recorded = row
        .get("argv")
        .or_else(|| twin.and_then(|twin| row_named(twin).get("argv")));
    let argv = match recorded {
        Some(Value::Array(argv)) => argv,
        None if starts.is_empty() => return Ok(()),
        other => {
            return Err(format!(
                "a start is recorded with its arguments, not {other:?}"
            ));
        }
    };
    if starts.is_empty() {
        return Ok(());
    }
    let top = Text::from_os(bench.top().as_os_str());
    let expected: Vec<OsString> = argv
        .iter()
        .map(|part| match part {
            Value::String(part) => placed(part, &top).to_os().expect("an argument names bytes"),
            other => panic!("an argument is a text, not {other:?}"),
        })
        .collect();
    let (directory, logged) = starts[0].split_first().expect("a start logs its directory");
    if directory != bench.top().as_os_str() || logged != expected.as_slice() {
        return Err(format!(
            "started in {directory:?} with {logged:?}, recorded {expected:?}"
        ));
    }
    Ok(())
}

#[test]
fn each_row_gives_the_recorded_outcome_and_starts_the_recorded_children() {
    let mut wrong = Vec::new();
    for row in rows().iter().map(fields) {
        let name = string_of(row.get("name")).expect("a row is named");
        let bench = row_bench(row);
        let receipt = fs::metadata(bench.path("lane/receipt.json")).map(|status| status.ino());
        let found = row_outcome(row, &bench);
        if name == "credit/same-bytes" {
            let replaced = fs::metadata(bench.path("lane/receipt.json")).map(|status| status.ino());
            assert_ne!(
                replaced.expect("the receipt stands"),
                receipt.expect("the receipt stood"),
                "{name}: the child replaced the receipt"
            );
        }
        let expected = row
            .get("library")
            .or_else(|| row.get("script"))
            .expect("a row holds an outcome");
        if !agrees(&found, expected, &Text::from_os(bench.top().as_os_str())) {
            wrong.push(format!("{name}: {found:?}, expected {expected:?}"));
        }
        if let Err(reason) = started_as_recorded(row, &bench) {
            wrong.push(format!("{name}: {reason}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_document_without_its_recording_its_verifier_or_its_rows_is_refused() {
    assert!(recorded_rows(&DOCUMENT).is_ok());
    let recorded = format!(
        r#""recorded": {{"commit": "{}", "python": "3.9.25", "command": "c", "input": "i", "switched": "s"}}"#,
        "0".repeat(40)
    );
    for (document, reason) in [
        ("[]".to_owned(), "the document is no object"),
        (
            r#"{"verifier": "v"}"#.to_owned(),
            "the document opens with no object",
        ),
        (
            r#"{"other": {}}"#.to_owned(),
            "the document opens with other, not recorded",
        ),
        (
            r#"{"recorded": {"commit": "abc", "python": "3.9.25", "command": "c"}}"#.to_owned(),
            "the recorded commit is no 40 hexadecimal digits",
        ),
        (
            format!(
                r#"{{"recorded": {{"commit": "{}", "python": "", "command": "c"}}}}"#,
                "0".repeat(40)
            ),
            "the recorded python is no text",
        ),
        (
            format!(
                r#"{{"recorded": {{"commit": "{}", "python": "3.9.25"}}}}"#,
                "0".repeat(40)
            ),
            "the recorded command is no text",
        ),
        (
            format!(
                r#"{{"recorded": {{"commit": "{}", "python": "3.9.25", "command": "c"}}}}"#,
                "0".repeat(40)
            ),
            "the recorded input is no text",
        ),
        (
            format!(
                r#"{{"recorded": {{"commit": "{}", "python": "3.9.25", "command": "c", "input": "i"}}}}"#,
                "0".repeat(40)
            ),
            "the recorded switched is no text",
        ),
        (format!("{{{recorded}}}"), "the document holds no verifier"),
        (
            format!(r#"{{{recorded}, "verifier": "v"}}"#),
            "the document holds no rows",
        ),
    ] {
        let document = json::parse(&document).expect("the document is JSON");
        assert_eq!(recorded_rows(&document).err().as_deref(), Some(reason));
    }
    let whole = format!(r#"{{{recorded}, "verifier": "v", "rows": []}}"#);
    assert_eq!(
        recorded_rows(&json::parse(&whole).expect("JSON")).map(<[Value]>::len),
        Ok(0)
    );
}

#[test]
fn each_row_is_named_once_and_a_library_outcome_differs_by_its_stated_class_alone() {
    let mut names = std::collections::HashSet::new();
    for row in rows().iter().map(fields) {
        let name = string_of(row.get("name")).expect("a row is named");
        assert!(names.insert(name), "{name} is named twice");
        let script = fields(row.get("script").expect("a row holds the script's outcome"));
        let (kind, recorded) = script.iter().next().expect("an outcome has one member");
        if row.get("kept").is_some() {
            assert!(*kind == "result" && row.get("library").is_none(), "{name}");
        }
        let Some(stated) = string_of(row.get("stated")) else {
            assert!(
                row.get("library").is_none(),
                "{name}: a library outcome names its class"
            );
            assert!(
                *kind != "raised",
                "{name}: a raised row holds the library's outcome"
            );
            continue;
        };
        let library = fields(
            row.get("library")
                .expect("a stated row holds the library's outcome"),
        );
        let (library_kind, said) = library.iter().next().expect("an outcome has one member");
        let script_said = string_of(Some(recorded)).unwrap_or_default();
        let said = string_of(Some(said)).unwrap_or_default();
        match stated {
            "read-reason" | "tree-reason" | "parse-reason" | "unassigned" => {
                assert!(*kind == "sentence" && *library_kind == "sentence", "{name}");
            }
            _ => {}
        }
        match stated {
            "read-reason" | "tree-reason" => {
                let at = script_said
                    .find("[Errno ")
                    .expect("the script writes the error");
                let close = at
                    + script_said[at..]
                        .find("] ")
                        .expect("the error number closes");
                let colon = script_said
                    .rfind(": '")
                    .expect("the script writes the path");
                let expected = format!("{}{}", &script_said[..at], &script_said[close + 2..colon]);
                assert_eq!(said, expected, "{name}");
            }
            "parse-reason" => {
                let reason = script_said.find("is not JSON: ").expect("a parse refusal");
                assert!(said.starts_with(&script_said[..reason + 13]), "{name}");
            }
            "unassigned" => assert_eq!(said, unescaped(script_said), "{name}"),
            "depth" | "fault" => {
                assert_eq!(*kind, "raised", "{name}");
                if stated == "fault" {
                    assert_eq!(*library_kind, "fault", "{name}");
                }
            }
            "escaped-spelling" => {
                assert_eq!(*kind, "raised", "{name}");
                let control = row_named("tree/one-code-point");
                assert_eq!(row.get("library"), control.get("script"), "{name}");
            }
            "escaped-name" => {
                let label = script_said.find(" PosixPath(").expect("a read refusal");
                assert!(*kind == "sentence" && *library_kind == "sentence", "{name}");
                assert!(said.starts_with(&script_said[..label + 11]), "{name}");
            }
            "utf8-alone" => {
                assert!(*kind == "result" && *library_kind == "sentence", "{name}");
                assert!(
                    said.ends_with("the bytes are not UTF-8 from byte 0"),
                    "{name}"
                );
            }
            "receipt-depth" => {
                assert!(*kind == "sentence" && *library_kind == "result", "{name}");
                assert!(
                    script_said.contains("is not JSON: maximum recursion depth"),
                    "{name}"
                );
            }
            "unread-judge" => {
                assert!(*kind == "sentence" && *library_kind == "sentence", "{name}");
                let expected = script_said.replace(
                    ", the committed catalog or the lane judge changed",
                    " or the committed catalog changed",
                );
                assert_ne!(expected, script_said, "{name}");
                assert_eq!(said, expected, "{name}");
            }
            other => panic!("{name}: no stated class {other}"),
        }
    }
}

#[test]
fn the_document_holds_its_count_of_rows_and_the_four_kept_ones() {
    assert_eq!(rows().len(), 99);
    let mut kept: Vec<&str> = rows()
        .iter()
        .map(fields)
        .filter(|row| row.get("kept").is_some())
        .map(|row| string_of(row.get("name")).expect("a row is named"))
        .collect();
    kept.sort_unstable();
    assert_eq!(
        kept,
        ["kept/missing", "kept/null", "kept/signal", "kept/status"]
    );
}

fn unescaped(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("\\u") {
        out.push_str(&rest[..at]);
        let code = u32::from_str_radix(&rest[at + 2..at + 6], 16).expect("four hex digits");
        out.push(char::from_u32(code).expect("a scalar value"));
        rest = &rest[at + 6..];
    }
    out.push_str(rest);
    out
}

#[test]
fn the_manifest_path_names_the_checkouts_quint_manifest_and_the_limit_is_900_seconds() {
    assert_eq!(QUINT, "verification/quint/expected.json");
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert!(top.join(QUINT).is_file());
    assert_eq!(LANE_TIMEOUT, Duration::from_secs(900));
}

#[test]
fn lane_pins_gives_the_catalogs_digest_then_the_manifests() {
    let bench = Bench::new("lane-pins");
    assert_eq!(
        lane_pins(&bench.path("catalog.json"), &bench.path("expected.json")),
        Ok([
            Text::from("4112b9a18df6832f78b3cd60888edc481078e0c103e6e091738f525ed4a7ce13"),
            Text::from("4fb3f1e0285f669739cb084d8719889d3d0b0c0820ac80950226c2a0b57e42ec"),
        ])
    );
}

#[test]
fn the_lane_judge_digests_one_line_for_the_walk_and_one_for_the_verifier() {
    assert_eq!(LANE_JUDGES, ["control_text", "verify_receipts"]);
    let mut lines = String::new();
    for judge in LANE_JUDGES {
        let digest = judges::digest(judge).expect("a judge of the build");
        lines.push_str(&format!("{digest}  {judge}\n"));
    }
    let digest = judge();
    assert_eq!(lane_judge(), Ok(digest.clone()));
    assert_eq!(digest, Text::from(hexdigest(lines.as_bytes())));
    for judge in LANE_JUDGES {
        assert_ne!(digest.to_str(), judges::digest(judge), "{judge}");
    }
}

#[test]
fn the_words_of_a_start_are_words_the_verifiers_credit_takes() {
    let bench = Bench::new("lane-words");
    let module = Text::from("m");
    let revision = Text::from("c".repeat(40));
    bench
        .adapter(LONG)
        .lane(
            &Text::from("tlc"),
            Some(&module),
            &bench.text("lane"),
            &revision,
        )
        .expect("the lane is credited");
    let start = &bench.starts()[0];
    assert_eq!(start[2], bench.top().as_os_str());
    assert_eq!(start[3], crate::tools::verify_receipts::NAME);
    let served = |words: &[OsString]| {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let top = bench.path("lane");
        let code = crate::verify_receipts::serve(&top, words, &Vec::new(), &mut out, &mut err);
        let out = String::from_utf8(out).expect("the document is UTF-8");
        (
            code,
            out,
            String::from_utf8(err).expect("the lines are UTF-8"),
        )
    };
    let (code, out, _) = served(&start[4..]);
    let Ok(Value::Object(document)) = json::parse(out.trim_end()) else {
        panic!("the entry prints one document, not {out:?}")
    };
    assert_eq!(string_of(document.get("command")), Some("credit"));
    assert!(document.get("crash").is_some(), "{out}");
    assert_eq!(code, 2);
    let mut more = start[4..].to_vec();
    more.push(OsString::from("--unread"));
    let (code, out, err) = served(&more);
    assert_eq!((code, out.as_str()), (2, ""));
    assert!(err.starts_with("usage: verify-receipts "), "{err}");
}

fn relative_to_working_directory(target: &Path) -> PathBuf {
    let here = std::env::current_dir().expect("the working directory is read");
    let here: Vec<Component> = here.components().collect();
    let there: Vec<Component> = target.components().collect();
    let common = here.iter().zip(&there).take_while(|(a, b)| a == b).count();
    let mut relative = PathBuf::new();
    for _ in common..here.len() {
        relative.push("..");
    }
    for part in &there[common..] {
        relative.push(part);
    }
    relative
}

#[test]
fn the_adapter_binds_the_receipt_the_child_judged_and_names_each_failure() {
    let bench = Bench::new("lane-carried");
    directory(&bench.path("nested"));
    fs::rename(bench.path("lane"), bench.path("nested/lane")).expect("the lane moves");
    let lane = bench.path("nested/lane");
    let relative = relative_to_working_directory(&lane);
    assert!(relative.is_relative(), "{}", relative.display());
    let evidence = Text::from_os(relative.as_os_str());
    let adapter = bench.adapter(LONG);

    let Ok(Value::Object(result)) = credit(&adapter, &evidence) else {
        panic!("the lane is credited")
    };
    assert_eq!(
        string_of(result.get("receipt_sha256")),
        Some(hexdigest(b"{}").as_str())
    );
    assert_eq!(result.get("judge_sha256"), Some(&Value::String(judge())));
    let receipt = lane.join("receipt.json");
    let image = bench.path(IMAGE);
    let revision = "c".repeat(40);
    let expected: Vec<&std::ffi::OsStr> = vec![
        bench.top().as_os_str(),
        image.as_os_str(),
        bench.top().as_os_str(),
        "verify-receipts".as_ref(),
        "credit".as_ref(),
        "--job".as_ref(),
        "workspace".as_ref(),
        "--evidence".as_ref(),
        lane.as_os_str(),
        "--revision".as_ref(),
        revision.as_ref(),
        "--receipt".as_ref(),
        receipt.as_os_str(),
        "--read-only".as_ref(),
    ];
    assert_eq!(bench.starts()[0], expected);

    let changed = format!(
        "the lane receipt of {} or the committed catalog changed while it was judged",
        evidence.repr()
    );
    bench.put(
        "act",
        b"printf '%s' '{\"swapped\": true}' > nested/lane/receipt.json\nexit 0\n",
    );
    assert_eq!(refused(&credit(&adapter, &evidence)), changed);
    bench.put("nested/lane/receipt.json", b"{}");
    bench.put("act", format!("{}\nexit 0\n", action("repin")).as_bytes());
    assert_eq!(refused(&credit(&adapter, &evidence)), changed);
    let adapter = bench.adapter(LONG);

    bench.put("act", b"exec /usr/bin/sleep 30\n");
    let late = bench.adapter(Duration::from_secs(1));
    assert_eq!(
        refused(&credit(&late, &evidence)),
        "verify-receipts credit ran past 1 s"
    );

    bench.put("stdout", b"");
    bench.put("stderr", b"usage\nthe tlc job needs --module\n");
    bench.put("act", b"exit 2\n");
    assert_eq!(
        refused(&credit(&adapter, &evidence)),
        "verify-receipts credited nothing (exit 2): no report; the tlc job needs --module"
    );

    bench.put("stdout", REPORT.as_bytes());
    bench.put("stderr", b"");
    bench.put("act", b"exit 0\n");
    directory(&lane.join("artifacts"));
    symlink(&receipt, lane.join("artifacts/input")).expect("the link is made");
    assert_eq!(
        refused(&credit(&adapter, &evidence)),
        format!(
            "lane evidence {} holds 'artifacts/input', a symbolic link or special file",
            evidence.repr()
        )
    );
    assert_eq!(bench.starts().len(), 5, "the linked entry starts no child");
    fs::remove_file(lane.join("artifacts/input")).expect("the link is removed");
    made(&lane.join("artifacts/input"), b"a regular file");
    credit(&adapter, &evidence).expect("the lane is credited again");
    bench.put(
        "nested/lane/receipt.json",
        br#"{"inputs": {"/dev/zero": "0"}}"#,
    );
    assert_eq!(
        refused(&credit(&adapter, &evidence)),
        format!(
            "the lane receipt of {} names an input outside the repository and its evidence",
            evidence.repr()
        )
    );
    assert_eq!(bench.starts().len(), 6, "the outside input starts no child");
}

fn awaited(path: &Path) -> String {
    let deadline = Instant::now() + LONG;
    loop {
        if let Ok(text) = fs::read_to_string(path) {
            return text;
        }
        assert!(Instant::now() < deadline, "{} is written", path.display());
        std::thread::sleep(Duration::from_millis(10));
    }
}

struct Outlasted {
    outcome: Result<Value, Refusal>,
    took: Duration,
    pid: String,
    alive: bool,
    starts: usize,
}

fn outlasted(limit: Duration) -> Outlasted {
    let bench = Bench::new("lane-limit");
    bench.put(
        "act",
        b"/usr/bin/rm lane/receipt.json\nprintf '%s' \"$$\" > pid.new && /usr/bin/mv pid.new pid\nexec /usr/bin/sleep 30\n",
    );
    let adapter = bench.adapter(limit);
    let evidence = bench.text("lane");
    let began = Instant::now();
    let (outcome, pid, alive) = std::thread::scope(|scope| {
        let call = scope.spawn(|| credit(&adapter, &evidence));
        let pid = awaited(&bench.path("pid"));
        let alive = Path::new(&format!("/proc/{pid}")).exists();
        (call.join().expect("the call returns"), pid, alive)
    });
    let took = began.elapsed();
    assert!(
        !Path::new(&format!("/proc/{pid}")).exists(),
        "the child {pid} was reaped"
    );
    Outlasted {
        outcome,
        took,
        pid,
        alive,
        starts: bench.starts().len(),
    }
}

#[test]
fn a_child_that_outlasts_its_limit_is_ended_at_the_limit_before_any_second_read() {
    let ended = outlasted(Duration::from_secs(1));
    assert_eq!(
        refused(&ended.outcome),
        "verify-receipts credit ran past 1 s"
    );
    assert!(
        ended.took >= Duration::from_secs(1) && ended.took < Duration::from_secs(5),
        "{:?}",
        ended.took
    );
    assert_eq!(ended.starts, 1, "the child starts once");

    let held = outlasted(Duration::from_millis(5500));
    assert_eq!(
        refused(&held.outcome),
        "verify-receipts credit ran past 5 s"
    );
    assert!(
        held.took >= Duration::from_millis(5500) && held.took < Duration::from_secs(20),
        "{:?}",
        held.took
    );
    assert!(
        held.alive,
        "the child {} stood while the call ran",
        held.pid
    );
    assert_eq!(held.starts, 1, "the child starts once");

    let control = Bench::new("lane-limit-control");
    control.put("act", b"/usr/bin/rm lane/receipt.json\nexit 0\n");
    let read = refused(&credit(&control.adapter(LONG), &control.text("lane")));
    assert!(read.starts_with("lane receipt PosixPath("), "{read}");
}

#[test]
fn a_refusal_ahead_of_the_child_starts_none_and_the_credit_starts_one() {
    for (name, count) in [
        ("pins/catalog", 0),
        ("tree/link", 0),
        ("receipt/absent", 0),
        ("receipt/not-json", 0),
        ("inputs/absolute", 0),
        ("credit/plain", 1),
    ] {
        let row = row_named(name);
        let bench = row_bench(row);
        let outcome = row_outcome(row, &bench);
        assert_eq!(bench.starts().len(), count, "{name}: {outcome:?}");
        assert_eq!(
            row.get("started").map(json::text),
            Some(count.to_string()),
            "{name}"
        );
        let status = Command::new(bench.path(IMAGE))
            .current_dir(bench.top())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("the stand-in runs");
        assert!(status.success(), "{name}: {status}");
        assert_eq!(bench.starts().len(), count + 1, "{name}: a start logs");
    }
}

#[test]
fn the_child_gets_the_callers_variables_less_the_step_summary_in_the_top_directory() {
    let bench = Bench::new("lane-environ");
    bench.put("act", b"/usr/bin/cat /proc/$$/environ > environ\nexit 0\n");
    let mut adapter = bench.adapter(LONG);
    directory(&bench.path("held"));
    for name in [IMAGE, "catalog.json", "expected.json"] {
        fs::rename(bench.path(name), bench.path("held").join(name)).expect("the file moves");
    }
    adapter.image = bench.path("held").join(IMAGE);
    adapter.catalog = bench.path("held/catalog.json");
    adapter.quint = bench.path("held/expected.json");
    adapter.environ = vec![
        ("KEPT".into(), "1".into()),
        ("GITHUB_STEP_SUMMARY".into(), "/summary".into()),
        ("GITHUB_STEP_SUMMARY_FILE".into(), "2".into()),
    ];
    credit(&adapter, &bench.text("lane")).expect("the lane is credited");
    let environ = fs::read(bench.path("environ")).expect("the child wrote its variables");
    let mut given: Vec<&[u8]> = environ
        .split(|&byte| byte == 0)
        .filter(|pair| !pair.is_empty())
        .collect();
    given.sort_unstable();
    assert_eq!(
        given,
        [
            b"GITHUB_STEP_SUMMARY_FILE=2".as_slice(),
            b"KEPT=1".as_slice()
        ]
    );
    let start = &bench.starts()[0];
    assert_eq!(start[0], bench.top().as_os_str());
    assert_eq!(start[1], bench.path("held").join(IMAGE).as_os_str());
    assert_eq!(start[2], bench.top().as_os_str());
}

#[test]
fn an_image_that_does_not_start_is_a_fault_beside_one_that_starts() {
    let bench = Bench::new("lane-unstarted");
    let mut adapter = bench.adapter(LONG);
    adapter.image = bench.path("missing");
    assert_eq!(
        fault(&credit(&adapter, &bench.text("lane"))),
        format!(
            "`{}` is not started: No such file or directory (os error 2)",
            adapter.image.display()
        )
    );
    assert!(bench.starts().is_empty());
    adapter.image = bench.path(IMAGE);
    credit(&adapter, &bench.text("lane")).expect("the lane is credited");
    assert_eq!(bench.starts().len(), 1);
}

#[test]
fn a_relative_image_catalog_or_manifest_is_a_fault_ahead_of_the_pins_beside_absolute_ones() {
    let bench = Bench::new("lane-relative");
    for member in ["image", "catalog", "quint"] {
        let mut adapter = bench.adapter(LONG);
        let relative = PathBuf::from("relative.json");
        match member {
            "image" => adapter.image = relative,
            "catalog" => adapter.catalog = relative,
            _ => adapter.quint = relative,
        }
        adapter.pinned = [Text::from("f".repeat(64)), Text::from("f".repeat(64))];
        assert_eq!(
            fault(&credit(&adapter, &bench.text("lane"))),
            format!("the lane adapter's {member} 'relative.json' is a relative path")
        );
    }
    assert!(bench.starts().is_empty());
    credit(&bench.adapter(LONG), &bench.text("lane")).expect("the lane is credited");
    assert_eq!(bench.starts().len(), 1);
}

#[test]
fn a_variable_name_with_an_equals_sign_is_a_fault_beside_one_without() {
    let bench = Bench::new("lane-variable");
    let mut adapter = bench.adapter(LONG);
    adapter.environ = vec![("A=B".into(), "1".into())];
    assert_eq!(
        fault(&credit(&adapter, &bench.text("lane"))),
        format!(
            "`{}` is not started: illegal environment variable name",
            adapter.image.display()
        )
    );
    assert!(bench.starts().is_empty());
    adapter.environ = vec![("AB".into(), "1".into())];
    credit(&adapter, &bench.text("lane")).expect("the lane is credited");
    assert_eq!(bench.starts().len(), 1);
}

#[test]
fn an_evidence_path_that_does_not_resolve_is_a_fault_beside_one_that_resolves() {
    let bench = Bench::new("lane-resolve");
    let adapter = bench.adapter(LONG);
    let lane = bench.path("lane");
    let args = (Text::from("workspace"), Text::from("c".repeat(40)));
    let unresolved = adapter.credited(&args.0, None, &bench.text("lane"), &args.1, &|path| {
        assert_eq!(path, lane);
        Err(io::Error::other("a loop"))
    });
    assert_eq!(
        fault(&unresolved),
        format!(
            "lane evidence {} cannot be resolved: a loop",
            bench.text("lane").repr()
        )
    );
    assert!(bench.starts().is_empty());
    credit(&adapter, &bench.text("lane")).expect("the lane is credited");
    assert_eq!(bench.starts().len(), 1);
}

fn in_role(mode: &str) -> Bench {
    let bench = Bench::new("lane-role");
    made(&bench.path("mode"), mode.as_bytes());
    bench.put("act", b"/usr/bin/readlink /proc/$$/fd/0 > input\nexit 0\n");
    let input = fs::File::open(bench.path("mode")).expect("the mode opens");
    let mut command = Command::new(std::env::current_exe().expect("the test executable is named"));
    command
        .args([
            "--exact",
            "acceptance::lane::tests::role_of_the_lane_cases",
            "--test-threads=1",
        ])
        .env(ROLE, bench.top())
        .stdin(Stdio::from(input));
    let start = Start::of(&mut command, STARTED);
    let output = command.output().expect("the role starts");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    start.expect_taken();
    bench
}

#[test]
fn role_of_the_lane_cases() {
    if started_again(STARTED).is_none() {
        return;
    }
    let top = PathBuf::from(std::env::var_os(ROLE).expect("the role is given a directory"));
    let mode = fs::read_to_string(top.join("mode")).expect("the mode is read");
    let own = fs::read_link("/proc/self/fd/0").expect("standard input is named");
    fs::write(top.join("own"), own.as_os_str().as_encoded_bytes())
        .expect("the role's own input is recorded");
    if mode == "ignored" {
        // SAFETY: This process runs the role alone, and `SIG_IGN` is a valid signal disposition.
        let previous = unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) };
        assert_ne!(previous, libc::SIG_ERR);
    }
    let evidence = Text::from_os(top.join("lane").as_os_str());
    let written = match credit(&adapter_at(&top, LONG), &evidence) {
        Ok(_) => "credited".to_owned(),
        Err(refusal) => format!("{:?}: {}", refusal.kind(), refusal.sentence()),
    };
    fs::write(top.join("result"), written).expect("the result is written");
}

#[test]
fn an_ignored_sigchld_is_a_fault_before_the_start_beside_the_default_that_credits() {
    let bench = in_role("ignored");
    assert_eq!(
        fs::read_to_string(bench.path("result")).expect("the role wrote its result"),
        format!(
            "Fault: `{}` is not started: {}",
            bench.path(IMAGE).display(),
            crate::process::SIGCHLD_IGNORED
        )
    );
    assert!(bench.starts().is_empty());
    let bench = in_role("default");
    assert_eq!(
        fs::read_to_string(bench.path("result")).expect("the role wrote its result"),
        "credited"
    );
    assert_eq!(bench.starts().len(), 1);
}

#[test]
fn a_caller_whose_input_is_a_file_gives_the_child_the_null_device() {
    let bench = in_role("default");
    assert_eq!(
        fs::read(bench.path("own")).expect("the role recorded its input"),
        bench.path("mode").as_os_str().as_encoded_bytes()
    );
    let input = fs::read_to_string(bench.path("input")).expect("the child named its input");
    assert_eq!(input.trim_end(), "/dev/null");
}

#[test]
fn the_lane_role_runs_only_with_the_token_of_its_start() {
    crate::restart::role_needs_its_token(
        module_path!(),
        "role_of_the_lane_cases",
        STARTED,
        &[ROLE],
        &|top| {
            populate(top);
            made(&top.join("mode"), b"default");
        },
        "the mode is read",
    );
    for (name, claims) in [
        (
            "an_ignored_sigchld_is_a_fault_before_the_start_beside_the_default_that_credits",
            2,
        ),
        (
            "a_caller_whose_input_is_a_file_gives_the_child_the_null_device",
            1,
        ),
    ] {
        crate::restart::runs_its_own_rows(module_path!(), name, STARTED, &[ROLE], claims);
    }
}

#[test]
fn the_debug_form_names_each_member_and_counts_the_variables() {
    let bench = Bench::new("lane-debug");
    let mut adapter = bench.adapter(LONG);
    adapter.environ = vec![(OsString::from("TOKEN"), OsString::from("hidden"))];
    let shown = format!("{adapter:?}");
    let LaneAdapter {
        image: _,
        catalog: _,
        quint: _,
        top: _,
        limit: _,
        pinned: _,
        environ,
    } = adapter;
    let members = ["image", "catalog", "quint", "top", "limit", "pinned"];
    for member in members {
        assert!(shown.contains(&format!("{member}: ")), "{member}: {shown}");
    }
    let counted = format!("environ: {} variables }}", environ.len());
    assert!(shown.ends_with(&counted), "{shown}");
    assert!(
        !shown.contains("TOKEN") && !shown.contains("hidden"),
        "{shown}"
    );
    let derived = format!("{environ:?}");
    assert!(
        derived.contains("TOKEN") && derived.contains("hidden"),
        "{derived}"
    );
}

#[test]
fn an_evidence_directory_whose_name_is_no_utf8_is_credited_under_its_bytes() {
    let bench = Bench::new("lane-bytes");
    let lane = bench.top().join(OsString::from_vec(b"la\xffne".to_vec()));
    fs::rename(bench.path("lane"), &lane).expect("the lane moves");
    let adapter = bench.adapter(LONG);
    credit(&adapter, &Text::from_os(lane.as_os_str())).expect("the lane is credited");
    let starts = bench.starts();
    let [start] = starts.as_slice() else {
        panic!("one child starts, not {}", starts.len());
    };
    assert_eq!(start[8], lane.as_os_str());
    assert_eq!(start[12], lane.join("receipt.json").as_os_str());
}
