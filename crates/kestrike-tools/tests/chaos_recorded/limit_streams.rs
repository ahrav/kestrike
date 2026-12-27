//! The harness and probe must preserve the recorded exit, output bytes and file state under each
//! stream limit, signal disposition and locale. A private PATH confines probe lookups to the fixture.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::path::Path;
use std::process::{Command, Stdio};

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::tools::{chaos_reach_probe, chaos_run_scenario};

use super::contract_host::{BINARY, Tree, finished, installed, member, text, unhex};
use super::support::{COMMIT, PYTHON, array, object, probe_words};
use crate::restart::executable;

fn stream(root: &Path, kind: &str) -> Stdio {
    match kind {
        "pipe" => Stdio::piped(),
        "full" => File::options()
            .write(true)
            .open("/dev/full")
            .unwrap()
            .into(),
        "file" => File::create_new(root.join("limited")).unwrap().into(),
        "ro" => File::open(root.join("readonly")).unwrap().into(),
        _ => panic!("unexpected stream: {kind}"),
    }
}

fn one(row: &Object, ledger: &str) {
    let scratch = Tree::made("stream-case");
    let root = scratch.path();
    let field = |key| text(member(row, key));
    let flag = |key| match member(row, key) {
        Value::Bool(value) => *value,
        other => panic!("{key}: {other:?}"),
    };
    fs::create_dir(root.join("chaos")).unwrap();
    let script = "chaos/judges/sample/check.py alpha";
    assert_eq!(ledger.matches(script).count(), 1);
    fs::write(
        root.join("chaos/ledger.json"),
        ledger.replace(script, "chaos-judge-validity alpha"),
    )
    .unwrap();
    File::create_new(root.join("readonly")).unwrap();
    fs::create_dir(root.join("bin")).unwrap();
    let helpers = object(member(row, "scripts")).unwrap();
    assert_eq!(helpers.len(), 3);
    for name in ["aws", "gh", "id"] {
        let body = text(member(helpers, name));
        let body = match name {
            "gh" => format!(
                "case \"$4\" in --include) printf 'HTTP/2.0 200 OK\\nX-OAuth-Scopes: repo\\n\\n{{}}'; \
                 exit;; esac\n{body}"
            ),
            _ => body.to_owned(),
        };
        executable(&root.join("bin").join(name), &format!("#!/bin/sh\n{body}"));
    }
    let locale = field("locale");
    assert!(installed(locale), "missing locale {locale}");
    let mut cmd = Command::new("/usr/bin/env");
    cmd.arg(if flag("ignore") {
        "--ignore-signal=CHLD"
    } else {
        "--default-signal=CHLD"
    });
    if flag("limit") {
        cmd.args(["/bin/sh", "-c", "ulimit -f 0 && exec \"$@\"", "limit"]);
    }
    let tool = match field("tool") {
        "probe" => chaos_reach_probe::NAME,
        "run" => chaos_run_scenario::NAME,
        other => panic!("unexpected command {other}"),
    };
    cmd.arg(BINARY)
        .arg(root)
        .arg(tool)
        .current_dir(root)
        .env_clear()
        .env("LC_ALL", locale);
    cmd.env(
        "PATH",
        root.join(if flag("absent") { "absent" } else { "bin" }),
    );
    for key in ["LOCPATH", "GCONV_PATH"] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    for arg in array(member(row, "args")).unwrap() {
        cmd.arg(OsString::from_vec(unhex(text(arg))));
    }
    cmd.stdin(Stdio::null())
        .stdout(stream(root, field("out")))
        .stderr(stream(root, field("err")));
    let (out, err, exit) = finished(cmd.spawn().unwrap(), field("group"));
    let bytes = |key| {
        let data = unhex(field(key));
        let mut result = Vec::new();
        let mut rest = data.as_slice();
        while let Some(at) = rest.windows(6).position(|s| s == b"<tree>") {
            result.extend_from_slice(&rest[..at]);
            result.extend_from_slice(root.as_os_str().as_bytes());
            rest = &rest[at + 6..];
        }
        result.extend_from_slice(rest);
        result
    };
    let expected = match member(row, "exit") {
        Value::Integer(n) => n.to_string().parse::<i32>().unwrap(),
        other => panic!("{other:?}"),
    };
    let owed = match field("tool") {
        "probe" => probe_words(&bytes("stdout")),
        _ => bytes("stdout"),
    };
    assert_eq!(
        (out, err, exit),
        (owed, bytes("stderr"), Some(expected)),
        "{tool} {locale} {}",
        field("group")
    );
    let mut expected_files = vec!["bin", "chaos", "readonly"];
    if field("out") == "file" || field("err") == "file" {
        expected_files.push("limited");
    }
    if flag("child_file") {
        expected_files.push("child-output");
    }
    let mut names: Vec<_> = fs::read_dir(root)
        .unwrap()
        .map(|p| p.unwrap().file_name())
        .collect();
    expected_files.sort_unstable();
    names.sort_unstable();
    assert_eq!(names, expected_files);
    for name in ["limited", "readonly", "child-output"] {
        if expected_files.contains(&name) {
            assert_eq!(fs::read(root.join(name)).unwrap(), b"");
        }
    }
}

#[test]
fn each_stream_limit_signal_and_locale_matches_the_frozen_exit_and_bytes() {
    let data = json::parse_unique(include_str!("limit_stream_rows.json")).unwrap();
    let doc = object(&data).unwrap();
    assert_eq!(text(member(doc, "commit")), COMMIT);
    assert_eq!(text(member(doc, "python")), PYTHON);
    assert_eq!(
        text(member(doc, "command")),
        "python3 -I -B record_limits.py"
    );
    let ledger = text(member(doc, "ledger"));
    let mut seen = BTreeMap::new();
    for value in array(member(doc, "rows")).unwrap() {
        let row = object(value).unwrap();
        *seen.entry(text(member(row, "group"))).or_insert(0) += 1;
        one(row, ledger);
    }
    assert_eq!(
        seen,
        BTreeMap::from([
            ("answer-limit", 1),
            ("child-signal", 1),
            ("run-limit", 3),
            ("readonly", 6),
            ("child-exit", 2),
            ("missing-exec", 1),
            ("codec-stream", 24),
            ("codec-args", 20)
        ])
    );
}

/// When the locale's codec can encode the session name from `aws` stderr, the fence command
/// includes it in stdout. Otherwise, the command reports `UnicodeEncodeError` on stderr and exits
/// with status 2.
#[test]
fn a_fence_answer_the_locale_s_codec_lacks_is_exit_2_and_one_it_holds_is_encoded() {
    let data = json::parse_unique(include_str!("limit_stream_rows.json")).unwrap();
    let doc = object(&data).unwrap();
    let ledger = text(member(doc, "ledger"));
    let rows = array(member(doc, "rows")).unwrap();
    let recorded = rows.iter().filter_map(object).find(|row| {
        let field = |key| text(member(row, key));
        field("group") == "codec-stream" && field("tool") == "probe" && field("out") == "pipe"
    });
    let recorded = recorded.expect("the document holds a probe row of the codec group");
    let hex = |bytes: &[u8]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
    let word = |text: &[u8]| Value::String(hex(text).into());
    let line = |user: &str, session: &str| {
        format!(
            "aws: [ERROR]: An error occurred (AccessDenied) when calling the ListBuckets \
             operation: User: {user}/{session} is not authorized"
        )
    };
    let lacking = b"reach: stopped by UnicodeEncodeError\n";
    let held = |session: &[u8]| {
        let user = "arn:aws:sts::<account>:assumed-role/<role>";
        let mut answer = line(user, "").into_bytes();
        let tail = answer.split_off(answer.len() - " is not authorized".len());
        answer.extend_from_slice(session);
        answer.extend_from_slice(&tail);
        answer.extend_from_slice(b"\naws exit 254\n");
        answer
    };
    let cases: [(&str, &str, &str, Option<&[u8]>); 9] = [
        ("en_US.iso88591", r"s\320\266", "pipe", None),
        ("en_US.iso88591", r"s\320\266", "full", None),
        ("ru_RU.koi8r", r"s\303\261", "pipe", None),
        ("ru_RU.koi8r", r"s\303\261", "full", None),
        ("zh_CN.gb2312", r"s\303\261", "pipe", None),
        ("zh_CN.gb2312", r"s\303\261", "full", None),
        ("en_US.iso88591", r"s\303\261", "pipe", Some(b"s\xf1")),
        ("ru_RU.koi8r", r"s\320\266", "pipe", Some(b"s\xd6")),
        (
            "en_US.utf8",
            r"s\320\266",
            "pipe",
            Some("s\u{436}".as_bytes()),
        ),
    ];
    for (locale, session, out, encoded) in cases {
        let (exit, stdout, stderr) = match encoded {
            Some(session) => (1, held(session), b"".as_slice()),
            None => (2, Vec::new(), lacking.as_slice()),
        };
        let mut row = recorded.clone();
        let user = "arn:aws:sts::%s:assumed-role/sample";
        let aws = format!(
            "printf '{}\\n' \"$(printf '%012d' 0)\" '{session}' >&2\nexit 254\n",
            line(user, "%b")
        );
        match row.get_mut("scripts") {
            Some(Value::Object(scripts)) => scripts.insert("aws", Value::String(aws.into())),
            other => panic!("a row holds its stand-ins: {other:?}"),
        }
        let args = [b"aws".as_slice(), b"s3api", b"list-buckets"];
        row.insert("args", Value::Array(args.into_iter().map(word).collect()));
        for (key, value) in [("locale", locale), ("out", out)] {
            row.insert(key, Value::String(value.into()));
        }
        row.insert("exit", json::parse(&exit.to_string()).unwrap());
        row.insert("stdout", word(&stdout));
        row.insert("stderr", word(stderr));
        one(&row, ledger);
    }
}
