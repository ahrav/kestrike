use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::process::{Command, Stdio};

use super::{named_once, recorded, replay, replayed};
use crate::json::{self, Object, Value};
use crate::measurement_frame::lister::rust_declarations;
use crate::measurement_frame::tracked_tree::{sources, starts};
use crate::paths::tests::{Scratch, names_in};
use crate::python::hexdigest;
use crate::text::Text;

/// `printed` starts the stand-in at `cargo` with no argument and an empty standard input, and
/// returns its standard output.
fn printed(cargo: &Path) -> Vec<u8> {
    let output = Command::new(cargo)
        .stdin(Stdio::null())
        .output()
        .expect("the stand-in starts");
    assert!(
        output.status.success(),
        "{}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

/// An apostrophe closes a single-quoted shell segment, a quotation mark and a backslash need an
/// escape inside a JSON string, and U+2028 ends a line where the frame splits Cargo's output. Under
/// a directory whose name holds all four, and under a plain name beside it, the stand-in prints one
/// line of ASCII that decodes to the record of the lister that `replay` wrote, and a hard link of
/// the stand-in at another path prints the same bytes.
#[test]
fn the_cargo_stand_in_prints_one_record_whatever_characters_its_path_holds() {
    let scratch = Scratch::new("replay-path");
    for name in ["it's \"q\\u\u{2028}x", "plain"] {
        let directory = scratch.0.join(name);
        DirBuilder::new()
            .mode(0o700)
            .create(&directory)
            .expect("the directory is made");
        let cargo = replay(&directory);
        assert_eq!(names_in(&directory.join("cargo")), ["cargo"], "{name}");
        let lister = directory.join("rust/replay");
        assert!(lister.is_file(), "{name}: the replaying lister stands");
        let stdout = printed(&cargo);
        assert!(stdout.is_ascii(), "{name}: {stdout:?}");
        let text = String::from_utf8(stdout.clone()).expect("ASCII is UTF-8");
        assert!(text.ends_with('\n'), "{name}: {text:?}");
        assert_eq!(Text::from(text.as_str()).splitlines().len(), 1, "{name}");
        let expected = format!(
            r#"{{"reason":"compiler-artifact","target":{{"name":"source-anchors"}},"executable":{}}}"#,
            json::text(&Value::String(Text::from_os(lister.as_os_str())))
        );
        let line = text.trim_end_matches('\n');
        assert_eq!(line, expected, "{name}");
        let Ok(Value::Object(record)) = json::parse(line) else {
            panic!("{name}: the line is one JSON object: {text:?}");
        };
        let Some(Value::String(executable)) = record.get("executable") else {
            panic!("{name}: the record names its executable: {text:?}");
        };
        assert_eq!(
            executable.to_os().as_deref(),
            Some(lister.as_os_str()),
            "{name}"
        );
        let linked = scratch.0.join(format!("linked-{}", name.len()));
        fs::hard_link(&cargo, &linked).expect("the stand-in is linked");
        assert_eq!(
            printed(&linked),
            stdout,
            "{name}: the link prints the record"
        );
    }
}

/// Under a directory whose name holds an apostrophe, a quotation mark and a backslash, one listing
/// through the two stand-ins returns the rows recorded for its source, and the lister appends that
/// source's digest to `listed.log` as its one line.
#[test]
fn one_listing_runs_through_stand_ins_built_under_a_name_with_quotes_and_a_backslash() {
    let scratch = Scratch::new("replay-lookup");
    let directory = scratch.0.join("it's \"q\\u");
    DirBuilder::new()
        .mode(0o700)
        .create(&directory)
        .expect("the directory is made");
    let cargo = replay(&directory);
    let mut sources = sources(&directory).with_cargo(cargo.into_os_string());
    let source = "mod a;\n";
    let digest = hexdigest(source.as_bytes());
    let Value::Object(rows) = recorded("rows") else {
        panic!("the recorded rows are an object");
    };
    let listed: String = rust_declarations(&mut sources, source)
        .expect("the source is listed")
        .iter()
        .map(|row| format!("{}\t{}\t{}\n", row.build(), row.kind(), row.text()))
        .collect();
    assert_eq!(listed, "production\tmodule\tmod a\n");
    assert_eq!(
        rows.get(&digest),
        Some(&Value::String(Text::from(listed.as_str())))
    );
    assert_eq!(starts(&directory.join("rust/listed.log")), [digest]);
}

/// `replayed` panics before writing any files if a `rows` or `refused` key fails the 64-digit
/// lowercase hexadecimal check, even if a valid key precedes the invalid key in
/// the same member or in `rows`. When every key passes validation, `replayed` writes the replies.
#[test]
fn a_reply_keyed_by_another_text_than_a_digest_is_written_nowhere() {
    let scratch = Scratch::new("replay-keys");
    let digest = hexdigest(b"mod a;\n");
    let document = |rows: &[&str], refused: &[&str]| {
        let mut document = Object::new();
        for (name, keys) in [("rows", rows), ("refused", refused)] {
            let mut replies = Object::new();
            for key in keys {
                replies.insert(*key, Value::String(Text::from("reply\n")));
            }
            document.insert(name, Value::Object(replies));
        }
        document
    };
    let made = |name: String| {
        let directory = scratch.0.join(name);
        DirBuilder::new()
            .mode(0o700)
            .create(&directory)
            .expect("the directory is made");
        directory
    };
    let (upper, letters) = (digest.to_uppercase(), "g".repeat(64));
    let outside = scratch.0.join("escaped");
    let keys = [
        "../escaped",
        outside.to_str().expect("the scratch path is UTF-8"),
        &digest[1..],
        upper.as_str(),
        letters.as_str(),
    ];
    let mut malformed = vec![document(&[&digest], &[&digest])];
    for key in keys {
        malformed.push(document(&[key], &[]));
        malformed.push(document(&[], &[key]));
        malformed.push(document(&[&digest, key], &[]));
        malformed.push(document(&[], &[&digest, key]));
        malformed.push(document(&[&digest], &[key]));
    }
    for (turn, document) in malformed.iter().enumerate() {
        let directory = made(format!("refused-{turn}"));
        let caught = std::panic::catch_unwind(|| replayed(&directory, document));
        assert!(caught.is_err(), "{document:?}");
        assert!(names_in(&directory).is_empty(), "{document:?}");
    }
    for name in ["escaped", "escaped.refused"] {
        assert!(!scratch.0.join(name).exists(), "{name}");
    }
    for (at, (rows, refused, name)) in [
        (&[digest.as_str()][..], &[][..], digest.clone()),
        (&[][..], &[digest.as_str()][..], format!("{digest}.refused")),
    ]
    .into_iter()
    .enumerate()
    {
        let directory = made(format!("written-{at}"));
        replayed(&directory, &document(rows, refused));
        let reply = fs::read(directory.join("rust").join(name));
        assert_eq!(reply.expect("the reply stands"), b"reply\n");
    }
}

#[test]
fn a_recorded_document_with_two_rows_of_one_name_is_refused() {
    let document = |manifests: &[&str], cases: &[&str]| {
        let manifests = manifests.iter().map(|name| {
            Value::Array(vec![
                Value::String(Text::from(*name)),
                Value::String(Text::new()),
                Value::Object(Object::new()),
            ])
        });
        let cases = cases.iter().map(|name| {
            let mut case = Object::new();
            case.insert("name", Value::String(Text::from(*name)));
            Value::Object(case)
        });
        let mut document = Object::new();
        document.insert("manifest_roots", Value::Array(manifests.collect()));
        document.insert("parent_gates", Value::Array(cases.collect()));
        document
    };
    named_once(&document(&["one", "two"], &["one", "two"]));
    for (manifests, cases) in [
        (&["one", "two", "one"][..], &["one"][..]),
        (&["one"][..], &["two", "two"][..]),
    ] {
        let repeated = document(manifests, cases);
        let caught = std::panic::catch_unwind(|| named_once(&repeated));
        assert!(caught.is_err(), "{repeated:?}");
    }
}
