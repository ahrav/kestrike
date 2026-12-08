use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, Permissions};
use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};

use super::{Contents, EVIDENCE_BOUND, Files, LEDGER_BOUND, Refusal, contents, git, load};
use crate::environ::Environ;
use crate::fixtures::tests::script;
use crate::json::{Text, Value};
use crate::paths::tests::Scratch;

const SHA256_ONE: &str = "7692c3ad3540bb803c020b3aee66cd8887123234ea0c6e7143c0add73ff431ed";
const SHA256_TWO: &str = "3fc4ccfe745870e2c0d99f71f30ff0656c8dedd41cc1d7d3d376b0dbe685e2f3";
const SHA256_OBJECT: &str = "f9d86028c6e0d64e225186f96acb69338b2c59764df79162107f5c4bb34d1310";
const BLOB_SHA1_ONE: &str = "43dd47ea691c90a5fa7827892c70241913351963";
const BLOB_SHA256_ONE: &str = "437613f2000d14882113a8ceeb5e68572589edac29230c9fecd09d682612c4a3";
const BLOB_SHA256_TARGET: &str = "fed183069fe19669f65384b7a5d87b447abf0a29591abf6800df208a55af5b02";

fn wide() -> Text {
    Text::from("0".repeat(64).as_str())
}

fn line(refusal: &Refusal) -> String {
    refusal.line().to_string()
}

fn written(scratch: &Scratch, name: &str, data: &[u8], mode: u32) -> PathBuf {
    let path = scratch.0.join(name);
    fs::write(&path, data).expect("a scratch file");
    fs::set_permissions(&path, Permissions::from_mode(mode)).expect("the mode is set");
    path
}

#[test]
fn files_give_a_regular_file_its_mode_and_digests_and_a_second_ask_the_first_read() {
    let scratch = Scratch::new("chaos-contract-reads");
    let mut files = Files::new();
    for (name, mode, recorded) in [
        ("plain", 0o644, "100644"),
        ("owner", 0o744, "100755"),
        ("group", 0o654, "100644"),
    ] {
        let path = written(&scratch, name, b"one", mode);
        assert_eq!(
            files.tree_mode(&path).expect("no refusal"),
            recorded,
            "{name}"
        );
    }
    let path = scratch.0.join("plain");
    assert_eq!(
        files.sha256_file(&path).expect("no refusal").as_deref(),
        Some(SHA256_ONE)
    );
    fs::write(&path, b"two").expect("the file changes");
    assert_eq!(
        files.sha256_file(&path).expect("no refusal").as_deref(),
        Some(SHA256_ONE)
    );
    let spelled = PathBuf::from(format!("{}/./plain/", scratch.0.display()));
    assert_eq!(
        files.sha256_file(&spelled).expect("no refusal").as_deref(),
        Some(SHA256_ONE)
    );
    assert_eq!(
        files.blob_id(&path, &Text::new()).expect("no refusal"),
        BLOB_SHA1_ONE
    );
    assert_eq!(
        files.blob_id(&path, &wide()).expect("no refusal"),
        BLOB_SHA256_ONE
    );
    assert_eq!(
        Files::new()
            .sha256_file(&path)
            .expect("no refusal")
            .as_deref(),
        Some(SHA256_TWO)
    );
}

#[test]
fn files_answer_a_path_made_after_a_failed_first_read_from_that_read() {
    let scratch = Scratch::new("chaos-contract-reads");
    let path = scratch.0.join("later");
    let mut files = Files::new();
    assert_eq!(files.sha256_file(&path).expect("no refusal"), None);
    written(&scratch, "later", b"one", 0o644);
    assert_eq!(files.sha256_file(&path).expect("no refusal"), None);
    assert_eq!(files.tree_mode(&path).expect("no refusal"), "");
    assert_eq!(
        files.blob_id(&path, &Text::new()).expect("no refusal"),
        "unreadable"
    );
    assert_eq!(
        Files::new()
            .sha256_file(&path)
            .expect("no refusal")
            .as_deref(),
        Some(SHA256_ONE)
    );
}

#[test]
fn files_give_a_regular_file_that_fails_to_open_its_mode_and_no_digest() {
    let scratch = Scratch::new("chaos-contract-reads");
    let path = written(&scratch, "sealed", b"one", 0o100);
    if fs::File::open(&path).is_ok() {
        return;
    }
    let mut files = Files::new();
    assert_eq!(files.tree_mode(&path).expect("no refusal"), "100755");
    assert_eq!(files.sha256_file(&path).expect("no refusal"), None);
    assert_eq!(
        files.blob_id(&path, &Text::new()).expect("no refusal"),
        "unreadable"
    );
}

#[test]
fn files_read_a_link_as_its_target_text_and_give_it_no_file_digest() {
    let scratch = Scratch::new("chaos-contract-reads");
    written(&scratch, "target", b"{}", 0o644);
    let link = scratch.0.join("link");
    symlink("target", &link).expect("a link");
    let mut files = Files::new();
    assert_eq!(files.sha256_file(&link).expect("no refusal"), None);
    assert_eq!(files.tree_mode(&link).expect("no refusal"), "120000");
    assert_eq!(files.read_object(&link).expect("no refusal"), None);
    assert_eq!(
        files.blob_id(&link, &Text::new()).expect("an id"),
        crate::red_green::tree::blob_id::<sha1::Sha1>(b"target")
    );
    assert_eq!(
        files.blob_id(&link, &wide()).expect("an id"),
        BLOB_SHA256_TARGET
    );
}

#[test]
fn contents_reads_a_file_of_the_bound_and_refuses_one_byte_more() {
    let scratch = Scratch::new("chaos-contract-reads");
    let path = written(&scratch, "four", b"four", 0o644);
    let opened = || fs::File::open(&path).expect("the file opens");
    assert!(matches!(
        contents(opened(), 4),
        Ok(Contents::Bytes(_, data)) if data == b"four"
    ));
    assert!(matches!(contents(opened(), 3), Ok(Contents::Large)));
    let directory = fs::File::open(&scratch.0).expect("the directory opens");
    assert!(matches!(contents(directory, 4), Ok(Contents::Irregular)));
}

#[test]
fn a_file_past_its_bound_ends_the_check() {
    let scratch = Scratch::new("chaos-contract-reads");
    let evidence = scratch.0.join("evidence");
    fs::File::create(&evidence)
        .and_then(|file| file.set_len(EVIDENCE_BOUND + 1))
        .expect("a sparse file one byte past the evidence bound");
    let mut files = Files::new();
    let expected = format!(
        "validate_contract: {} holds more than {EVIDENCE_BOUND} bytes",
        evidence.display()
    );
    let refused = files.sha256_file(&evidence).expect_err("past the bound");
    assert_eq!(line(&refused), expected);
    fs::write(&evidence, b"one").expect("the file shrinks");
    let refused = files
        .sha256_file(&evidence)
        .expect_err("the first read's refusal");
    assert_eq!(line(&refused), expected);
    assert_eq!(
        Files::new()
            .sha256_file(&evidence)
            .expect("no refusal")
            .as_deref(),
        Some(SHA256_ONE)
    );
    let ledger = scratch.0.join("ledger");
    fs::File::create(&ledger)
        .and_then(|file| file.set_len(LEDGER_BOUND + 1))
        .expect("a sparse file one byte past the ledger bound");
    let given = Text::from(ledger.to_str().expect("a UTF-8 path"));
    let refused = load(&given).expect_err("past the bound");
    assert_eq!(
        line(&refused),
        format!("validate_contract: {given} holds more than {LEDGER_BOUND} bytes")
    );
}

#[test]
fn a_path_with_a_nul_ends_the_check_and_reads_as_no_object() {
    let path = PathBuf::from("a\0b");
    let mut files = Files::new();
    assert_eq!(
        line(&files.tree_mode(&path).expect_err("a NUL")),
        "validate_contract: the check itself failed and decided nothing: ValueError: embedded null byte"
    );
    assert_eq!(Files::new().read_object(&path).expect("no refusal"), None);
}

#[test]
fn load_and_read_object_read_each_document_as_the_parse_classes_it() {
    let scratch = Scratch::new("chaos-contract-reads");
    let deep = |levels: usize| {
        let inner = levels - 1;
        format!("{{\"a\": {}{}}}", "[".repeat(inner), "]".repeat(inner))
    };
    let digits = |count: usize| format!("{{\"a\": {}}}", "9".repeat(count));
    let refused = [
        ("list", b"[]".to_vec(), "{} is not a JSON object"),
        (
            "bytes",
            b"{\"a\": \"\xff\"}".to_vec(),
            "cannot read {}: UnicodeDecodeError: the bytes are no UTF-8 from offset 7",
        ),
        (
            "cut",
            b"{\"a\": ".to_vec(),
            "cannot read {}: JSONDecodeError: ",
        ),
        (
            "wide",
            digits(4301).into_bytes(),
            "cannot read {}: ValueError: ",
        ),
        (
            "deep",
            deep(257).into_bytes(),
            "cannot read {}: ValueError: the document nests deeper than the parser reads",
        ),
    ];
    for (name, data, words) in refused {
        let path = written(&scratch, name, &data, 0o644);
        let given = Text::from(path.to_str().expect("a UTF-8 path"));
        let expected = format!(
            "validate_contract: {}",
            words.replace("{}", &given.to_string())
        );
        let found = line(&load(&given).expect_err(name));
        assert!(found.starts_with(&expected), "{name}: {found}");
        assert_eq!(
            Files::new().read_object(&path).expect("no refusal"),
            None,
            "{name}"
        );
    }
    for (name, data) in [("at-bound", deep(256)), ("digits", digits(4300))] {
        let path = written(&scratch, name, data.as_bytes(), 0o644);
        let given = Text::from(path.to_str().expect("a UTF-8 path"));
        assert!(load(&given).is_ok(), "{name}");
        assert!(
            Files::new()
                .read_object(&path)
                .expect("no refusal")
                .is_some(),
            "{name}"
        );
    }
    let path = written(&scratch, "repeated", br#"{"a": 1, "b": 2, "a": 3}"#, 0o644);
    let (object, _) = load(&Text::from(path.to_str().expect("a UTF-8 path"))).expect("an object");
    let names: Vec<String> = object.iter().map(|(name, _)| name.to_string()).collect();
    assert_eq!(names, ["a", "b"]);
    assert!(matches!(object.get("a"), Some(Value::Integer(three)) if three.to_string() == "3"));
    let path = written(&scratch, "object", br#"{"a": 1}"#, 0o644);
    let (_, digest) = Files::new()
        .read_object(&path)
        .expect("no refusal")
        .expect("an object");
    assert_eq!(digest, SHA256_OBJECT);
    let mut files = Files::new();
    assert_eq!(
        files.sha256_file(&path).expect("no refusal").as_deref(),
        Some(SHA256_OBJECT)
    );
    assert!(files.read_object(&path).expect("no refusal").is_some());
    let mut changed = Files::new();
    changed.sha256_file(&path).expect("no refusal");
    fs::write(&path, br#"{"a": 2}"#).expect("the file changes");
    assert_eq!(changed.read_object(&path).expect("no refusal"), None);
    let mut first = Files::new();
    let (object, digest) = first
        .read_object(&path)
        .expect("no refusal")
        .expect("an object");
    fs::write(&path, br#"{"a": 1}"#).expect("the file changes back");
    assert_ne!(digest, SHA256_OBJECT);
    assert_eq!(first.sha256_file(&path).expect("no refusal"), Some(digest));
    assert_eq!(
        first
            .read_object(&path)
            .expect("no refusal")
            .map(|(object, _)| object),
        Some(object)
    );
    for given in ["ledger.json/", "ledger.json/."] {
        written(&scratch, "ledger.json", br#"{"a": 1}"#, 0o644);
        let spelled = format!("{}/{given}", scratch.0.display());
        assert!(load(&Text::from(spelled.as_str())).is_ok(), "{given}");
    }
    let mut slashed = Files::new();
    let spelled = PathBuf::from(format!("{}/", path.display()));
    assert_eq!(
        slashed
            .sha256_file(&spelled)
            .expect("no refusal")
            .as_deref(),
        Some(SHA256_OBJECT)
    );
    fs::write(&path, b"one").expect("the file changes");
    assert_eq!(
        slashed.sha256_file(&path).expect("no refusal").as_deref(),
        Some(SHA256_OBJECT)
    );
    for given in [scratch.0.to_str().expect("a UTF-8 path"), "/dev/null"] {
        assert_eq!(
            line(&load(&Text::from(given)).expect_err(given)),
            format!(
                "validate_contract: cannot read {given}: OSError: the path names no regular file"
            )
        );
    }
}

fn stand_in(scratch: &Scratch, body: &str) -> Environ {
    let directory = scratch.0.join("bin");
    DirBuilder::new()
        .mode(0o700)
        .create(&directory)
        .expect("the stand-in's directory is made");
    script(&directory.join("git"), &format!("#!/bin/sh\n{body}\n"));
    vec![(OsString::from("PATH"), directory.into_os_string())]
}

fn asked(body: &str, arguments: &[&OsStr]) -> (Result<Result<Vec<u8>, Text>, Refusal>, bool) {
    let scratch = Scratch::new("chaos-contract-git");
    let environ = stand_in(&scratch, &format!(": > \"$0.ran\"\n{body}"));
    let answer = git(&environ, &scratch.0, arguments);
    (answer, scratch.0.join("bin/git.ran").exists())
}

#[test]
fn git_gives_the_output_of_a_success_and_the_first_line_of_a_failure() {
    let reason = |body: &str| match asked(body, &[OsStr::new("status")]) {
        (Ok(Err(reason)), true) => reason.to_string(),
        (other, ran) => panic!("{body}: {other:?}, ran {ran}"),
    };
    assert!(matches!(
        asked("printf 'a\\377b'", &[OsStr::new("status")]),
        (Ok(Ok(bytes)), true) if bytes == b"a\xffb"
    ));
    assert_eq!(
        reason("printf '\\n  first  \\nsecond\\n' >&2\nexit 1"),
        "first  "
    );
    assert_eq!(reason("exit 1"), "git gave no reason");
    assert_eq!(reason("printf '%0300d' 0 >&2\nexit 1"), "0".repeat(200));
    assert_eq!(reason("printf 'a\\377' >&2\nexit 1"), "a\u{fffd}");
    assert_eq!(reason("kill -TERM $$"), "git gave no reason");
}

#[test]
fn git_refuses_an_argument_with_a_nul_before_the_child_starts() {
    let (answer, ran) = asked("exit 0", &[OsStr::new("show"), OsStr::new("a\0b")]);
    assert_eq!(
        line(&answer.expect_err("a NUL")),
        "validate_contract: the check itself failed and decided nothing: ValueError: embedded null byte"
    );
    assert!(!ran);
    assert!(matches!(
        asked("exit 0", &[OsStr::new("show"), OsStr::new("ab")]),
        (Ok(Ok(_)), true)
    ));
}

#[test]
fn git_refuses_where_no_git_starts() {
    let scratch = Scratch::new("chaos-contract-git");
    let environ = vec![(OsString::from("PATH"), scratch.0.clone().into_os_string())];
    let refused = git(&environ, Path::new("/"), &[OsStr::new("status")]).expect_err("no git");
    assert!(
        line(&refused).starts_with(
            "validate_contract: the check itself failed and decided nothing: OSError: "
        ),
        "{}",
        line(&refused)
    );
}
