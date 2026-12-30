//! The cases of the fresh build's record, over a planted directory and messages written in
//! Cargo's form.

use std::fs;
use std::path::Path;

use super::record;
use crate::paths::tests::Scratch;

/// An artifact message in Cargo's form for a target of `kind` named `name`, whose one file
/// stands at `artifact`, with the profile's `test` and the message's `fresh` as given.
fn message(kind: &str, name: &str, artifact: &Path, test: bool, fresh: bool) -> String {
    format!(
        r#"{{"reason":"compiler-artifact","target":{{"kind":["{kind}"],"name":"{name}"}},"profile":{{"test":{test}}},"filenames":["{}"],"executable":null,"fresh":{fresh}}}"#,
        artifact.display()
    )
}

/// A build's directory with the `deps` directory of its debug profile, which holds a file for
/// each name of `names`.
fn planted(label: &str, names: &[&str]) -> Scratch {
    let scratch = Scratch::new(label);
    let deps = scratch.0.join("debug/deps");
    fs::create_dir_all(&deps).expect("the directory is made");
    for name in names {
        fs::write(deps.join(name), "").expect("the file is written");
    }
    scratch
}

const UNIT: &str = "kestrike_end_to_end-0123456789abcdef.d";
const ARTIFACT: &str = "debug/deps/libkestrike_end_to_end-0123456789abcdef.rmeta";

/// The record is the dependency file beside the artifact of the one message that names the
/// bin target, is no test's and reads `fresh` false. The library's message, the binary's test
/// build and the build's other lines beside it change nothing, and the records of other units
/// in the directory are not the unit's.
#[test]
fn the_record_stands_beside_the_artifact_of_the_one_compiled_message_of_the_bin_target() {
    let others = ["kestrike-0123456789abcdef.d", "kestrike_end_to_end.d", UNIT];
    let scratch = planted("end-to-end-inputs-record", &others);
    let artifact = scratch.0.join(ARTIFACT);
    let library = scratch
        .0
        .join("debug/deps/libkestrike-0123456789abcdef.rmeta");
    let tests = scratch
        .0
        .join("debug/deps/libkestrike_end_to_end-fedcba9876543210.rmeta");
    let messages = [
        "warning: a line of the build's own".to_owned(),
        message("lib", "kestrike", &library, false, false),
        message("bin", "kestrike-end-to-end", &tests, true, false),
        message("bin", "kestrike-end-to-end", &artifact, false, false),
        r#"{"reason":"build-finished","success":true}"#.to_owned(),
    ];
    let found = record(messages.join("\n"), &scratch.0);
    assert_eq!(found, Ok(scratch.0.join("debug/deps").join(UNIT)));
}

/// A build that names no compiled unit of the binary gives no record: no message, a message
/// that reads `fresh` true, one with no `fresh` at all, the test build's alone and a binary of
/// another name each read as no compiled unit, and two compiled messages as two. A reader that
/// took a message whatever its `fresh` reads would take the record of an earlier build here.
#[test]
fn a_build_with_another_count_than_one_of_compiled_units_gives_no_record() {
    let scratch = planted("end-to-end-inputs-fresh", &[UNIT]);
    let artifact = scratch.0.join(ARTIFACT);
    let none = "the build left no compiled unit of kestrike-end-to-end";
    let compiled = message("bin", "kestrike-end-to-end", &artifact, false, false);
    let unmarked = compiled.replace(r#","fresh":false"#, "");
    assert_ne!(unmarked, compiled);
    for messages in [
        String::new(),
        message("bin", "kestrike-end-to-end", &artifact, false, true),
        unmarked,
        message("bin", "kestrike-end-to-end", &artifact, true, false),
        message("bin", "kestrike-soak", &artifact, false, false),
        message("lib", "kestrike-end-to-end", &artifact, false, false),
    ] {
        assert_eq!(
            record(messages.clone(), &scratch.0),
            Err(none.to_owned()),
            "{messages}"
        );
    }
    let twice = format!("{compiled}\n{compiled}");
    let two = "the build left 2 compiled units of kestrike-end-to-end, not one";
    assert_eq!(record(twice, &scratch.0), Err(two.to_owned()));
    assert_eq!(
        record(compiled, &scratch.0),
        Ok(scratch.0.join("debug/deps").join(UNIT))
    );
}

/// The unit's record is the one record of its crate name in the artifact's directory, below
/// the build's own directory: a directory with no such record, with a second one, with one of
/// another hash alone, and an artifact outside the build's directory each give a fault, with
/// the count or with the other record's name. A reader that took the newest record of the name
/// would pass the second.
#[test]
fn a_directory_with_another_count_than_one_of_the_unit_s_records_gives_no_record() {
    let fault = |count: usize| {
        Err(format!(
            "the fresh build left {count} records of kestrike_end_to_end, not one"
        ))
    };
    let stale = "kestrike_end_to_end-fedcba9876543210.d";
    for (names, count) in [
        (&[][..], 0),
        (&[UNIT, stale][..], 2),
        (
            &[
                "kestrike_end_to_end-0123456789abcdef.d.tmp",
                "kestrike-0123456789abcdef.d",
            ][..],
            0,
        ),
        (&["kestrike_end_to_end-0123456789abcdef.rmeta"][..], 0),
    ] {
        let scratch = planted("end-to-end-inputs-count", names);
        let compiled = message(
            "bin",
            "kestrike-end-to-end",
            &scratch.0.join(ARTIFACT),
            false,
            false,
        );
        assert_eq!(record(compiled, &scratch.0), fault(count), "{names:?}");
    }
    let scratch = planted("end-to-end-inputs-other", &[stale]);
    let compiled = message(
        "bin",
        "kestrike-end-to-end",
        &scratch.0.join(ARTIFACT),
        false,
        false,
    );
    let other = "the fresh build's one record of kestrike_end_to_end, \
                 kestrike_end_to_end-fedcba9876543210.d, is not the compiled unit's";
    assert_eq!(record(compiled, &scratch.0), Err(other.to_owned()));
    let scratch = planted("end-to-end-inputs-outside", &[UNIT]);
    let elsewhere = planted("end-to-end-inputs-elsewhere", &[UNIT]);
    let outside = message(
        "bin",
        "kestrike-end-to-end",
        &elsewhere.0.join(ARTIFACT),
        false,
        false,
    );
    assert_eq!(record(outside, &scratch.0), fault(0));
}

/// Messages that the reader refuses are a fault with the reader's sentence: a counted message
/// with no file names.
#[test]
fn messages_that_are_not_read_give_a_fault() {
    let scratch = planted("end-to-end-inputs-unread", &[UNIT]);
    let nameless = r#"{"reason":"compiler-artifact","target":{"kind":["bin"],"name":"kestrike-end-to-end"},"profile":{"test":false},"fresh":false}"#;
    let fault = record(nameless.to_owned(), &scratch.0).expect_err("no record is named");
    assert!(
        fault.starts_with("Cargo's messages are not read: "),
        "{fault}"
    );
}
