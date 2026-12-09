use std::io::Write as _;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;

use crate::chaos_contract::{Arguments, Checker};
use crate::json::{self, Text, Value};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;

use super::history;

fn checker(receipts: &Path) -> Checker {
    let args = Arguments {
        receipts: Some(Text::from(receipts.to_str().expect("a UTF-8 path"))),
        ..Arguments::default()
    };
    let Value::Object(doc) = json::parse(r#"{"scenarios": [], "invariants": []}"#).expect("JSON")
    else {
        panic!("an object");
    };
    Checker::new(doc, args)
}

fn nested(levels: usize) -> String {
    format!("{}{}", "[".repeat(levels), "]".repeat(levels))
}

fn fifo(path: &Path) {
    let made = Command::new("/usr/bin/mkfifo")
        .arg("-m")
        .arg("600")
        .arg(path)
        .output()
        .expect("mkfifo starts");
    assert!(made.status.success(), "{made:?}");
}

/// The frozen script under Python 3.9.25 read a receipt of 991 nested arrays and printed this
/// refusal for one of 992.
#[test]
fn a_receipt_nested_past_the_recursion_limit_ends_the_read_of_the_receipts() {
    let scratch = Scratch::new("chaos-contract-receipt-files");
    let receipts = scratch.0.join("receipts");
    std::fs::create_dir_all(receipts.join("r")).expect("a run directory");
    let given = scratch.0.join("given");
    symlink(&receipts, &given).expect("a link to the receipts");
    let file = receipts.join("r").join("s.json");
    std::fs::write(&file, nested(991)).expect("a receipt");
    let (runs, _) = checker(&given).read_receipts().expect("991 levels read");
    assert_eq!(runs.len(), 1);
    std::fs::write(&file, nested(992)).expect("a receipt");
    let refused = checker(&given)
        .read_receipts()
        .expect_err("992 levels refused");
    let line = format!(
        "validate_contract: cannot read receipts under {}: RecursionError: maximum recursion depth \
         exceeded while decoding a JSON array from a unicode string",
        given.display()
    );
    assert_eq!(refused.line().to_string(), line);
}

#[test]
fn a_receipt_that_fails_to_read_is_refused_with_python_words() {
    let scratch = Scratch::new("chaos-contract-receipt-files");
    let receipts = scratch.0.join("receipts");
    std::fs::create_dir_all(receipts.join("r")).expect("a run directory");
    let file = receipts.join("r").join("s.json");
    let refusal = |data: &[u8]| {
        std::fs::write(&file, data).expect("a receipt");
        let refused = checker(&receipts).read_receipts().expect_err("a refusal");
        let lead = format!(
            "validate_contract: cannot read receipts under {}: ",
            receipts.display()
        );
        let line = refused.line().to_string();
        line.strip_prefix(&lead).expect("the lead").to_owned()
    };
    assert_eq!(
        refusal(b"{\"key\": \xff}"),
        "UnicodeDecodeError: 'utf-8' codec can't decode byte 0xff in position 8: invalid start byte"
    );
    assert_eq!(
        refusal(b"{\"key\": }"),
        "JSONDecodeError: Expecting value: line 1 column 9 (char 8)"
    );
    let called = "RecursionError: maximum recursion depth exceeded while calling a Python object";
    let arrays = |open: usize, tail: &str| format!("{}{tail}", "[".repeat(open)).into_bytes();
    assert_eq!(
        refusal(&arrays(988, "1 2")),
        "JSONDecodeError: Expecting ',' delimiter: line 1 column 991 (char 990)"
    );
    assert_eq!(refusal(&arrays(989, "1 2")), called);
    assert_eq!(
        refusal(&arrays(990, "1 2")),
        "RecursionError: maximum recursion depth exceeded"
    );
    assert_eq!(refusal(&arrays(991, "1 2")), called);
    let closed = |open: usize, word: &str| {
        format!("{}{word}{}", "[".repeat(open), "]".repeat(open)).into_bytes()
    };
    assert_eq!(refusal(&closed(991, "NaN")), called);
    assert_eq!(
        refusal(&arrays(991, "[NaN")),
        "RecursionError: maximum recursion depth exceeded while decoding a JSON array from a \
         unicode string"
    );
    for fits in [closed(990, "NaN"), closed(991, "null")] {
        std::fs::write(&file, fits).expect("a receipt");
        assert!(checker(&receipts).read_receipts().is_ok());
    }
}

#[test]
fn a_history_identity_sorts_keys_and_cuts_lines_where_python_cuts_them() {
    let scratch = Scratch::new("chaos-contract-receipt-files");
    let path = scratch.0.join("history.jsonl");
    let identity = |data: &[u8]| {
        std::fs::write(&path, data).expect("a history");
        history(&path).expect("no refusal")
    };
    let data = " { \"op\" : 1 }\r\n\r\n{\"b\": [2, 1.5], \"a\": null}\u{2028}\
                {\"z\": 1, \"y\": {\"d\": 0, \"c\": 1}}\n   \n";
    let canonical =
        hexdigest(b"{\"op\":1}\n{\"a\":null,\"b\":[2,1.5]}\n{\"y\":{\"c\":1,\"d\":0},\"z\":1}");
    assert_eq!(identity(data.as_bytes()), Some(Text::from(canonical)));
    assert_eq!(identity(b" \n\t\n"), Some(Text::from(hexdigest(b""))));
    let deep = nested(989);
    assert_eq!(
        identity(deep.as_bytes()),
        Some(Text::from(hexdigest(deep.as_bytes())))
    );
    assert_eq!(identity(nested(990).as_bytes()), None);
    assert_eq!(identity(b"{\"a\": 1}\n{bad\n"), None);
    assert_eq!(identity(&[0xff, b'\n']), None);
    std::fs::remove_file(&path).expect("the history leaves");
    assert_eq!(history(&path).expect("no refusal"), None);
}

#[test]
fn a_history_is_read_as_it_stands_through_a_link() {
    let scratch = Scratch::new("chaos-contract-receipt-files");
    let target = scratch.0.join("target");
    std::fs::write(&target, b"{\"a\": 1}\n").expect("a history");
    let link = scratch.0.join("history.jsonl");
    symlink("target", &link).expect("a link");
    let first = Some(Text::from(hexdigest(b"{\"a\":1}")));
    assert_eq!(history(&link).expect("no refusal"), first);
    std::fs::write(&target, b"{\"a\": 2}\n").expect("a second history");
    let second = Some(Text::from(hexdigest(b"{\"a\":2}")));
    assert_eq!(history(&link).expect("no refusal"), second);
}

const PIPED: &str = "KESTRIKE_TOOLS_HISTORY_FIFO";

#[test]
#[ignore = "a child of a_history_is_read_from_a_fifo_with_a_writer, which bounds its time"]
fn history_reads_what_a_fifo_s_writer_sends() {
    let piped = std::path::PathBuf::from(std::env::var_os(PIPED).expect("the parent's FIFO"));
    let sent = piped.clone();
    let writer = std::thread::spawn(move || {
        let mut pipe = std::fs::OpenOptions::new()
            .write(true)
            .open(sent)
            .expect("the FIFO opens for writing");
        pipe.write_all(b"{\"a\": 1}\n").expect("the writer sends");
    });
    assert_eq!(
        history(&piped).expect("no refusal"),
        Some(Text::from(hexdigest(b"{\"a\":1}")))
    );
    writer.join().expect("the writer ends");
}

#[test]
fn a_history_is_read_from_a_fifo_with_a_writer() {
    let name = "chaos_contract::receipt_files::tests::history_reads_what_a_fifo_s_writer_sends";
    let scratch = Scratch::new("chaos-contract-receipt-files");
    let piped = scratch.0.join("piped");
    fifo(&piped);
    let mut child = Command::new(std::env::current_exe().expect("this executable"))
        .args(["--exact", name, "--ignored"])
        .env(PIPED, &piped)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("the child starts");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let status = loop {
        match child.try_wait().expect("the child's status") {
            Some(status) => break Some(status),
            None if std::time::Instant::now() >= deadline => break None,
            None => std::thread::sleep(std::time::Duration::from_millis(20)),
        }
    };
    if status.is_none() {
        child.kill().expect("the child is stopped");
        child.wait().expect("the child is reaped");
    }
    assert!(
        status.is_some_and(|status| status.success()),
        "the exchange over the FIFO ends within 60 seconds: {status:?}"
    );
}

#[test]
fn a_missing_receipt_directory_is_refused_with_python_words() {
    let scratch = Scratch::new("chaos-contract-receipt-files");
    let top = std::fs::canonicalize(&scratch.0).expect("the scratch resolves");
    let absent = top.join("absent");
    let refused = checker(&absent).read_receipts().expect_err("no directory");
    assert_eq!(
        refused.line().to_string(),
        format!(
            "validate_contract: cannot read receipts under {0}: FileNotFoundError: [Errno 2] No \
             such file or directory: '{0}'",
            absent.display()
        )
    );
    for code in 1..=133 {
        let class = crate::python_errors::os_error_class(code);
        assert!(
            crate::chaos_contract::python_text::SYSTEM_CLASSES.contains(&class),
            "{code}: {class}"
        );
    }
}

#[test]
fn the_runs_directory_is_scanned_in_the_order_the_system_lists_it() {
    use std::os::unix::fs::PermissionsExt as _;
    let scratch = Scratch::new("chaos-contract-receipt-files");
    let top = std::fs::canonicalize(&scratch.0).expect("the scratch resolves");
    let receipts = top.join("receipts");
    let runs = top.join("runs");
    std::fs::create_dir(&receipts).expect("the receipts");
    for name in ["b", "a", "c"] {
        std::fs::create_dir_all(runs.join(name)).expect("a run");
    }
    let first = std::fs::read_dir(&runs)
        .expect("the listing")
        .next()
        .expect("an entry")
        .expect("its name")
        .path();
    let sealed = std::fs::Permissions::from_mode(0o400);
    std::fs::set_permissions(&runs, sealed).expect("the runs lose their search permission");
    let searched = std::fs::metadata(&first).is_ok();
    let refused = checker(&receipts).read_receipts();
    let open = std::fs::Permissions::from_mode(0o700);
    std::fs::set_permissions(&runs, open).expect("the runs open again");
    if searched {
        return;
    }
    assert_eq!(
        refused.expect_err("a status call fails").line().to_string(),
        format!(
            "validate_contract: cannot read receipts under {}: PermissionError: [Errno 13] \
             Permission denied: '{}'",
            receipts.display(),
            first.display()
        )
    );
}
