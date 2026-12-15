use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, Permissions};
use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};

use super::{
    ARGUMENT_LINKS, BLOB_DEPTH, CHECK_LINKS, FROZEN_DEPTH, Files, Refusal, blob_document, git,
    load, load_under, read_failed, read_text, resolved,
};
use crate::environ::Environ;
use crate::fixtures::tests::script;
use crate::heap::limited;
use crate::json::{Text, Value};
use crate::paths::tests::Scratch;
use crate::text::text;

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
fn files_give_a_regular_file_its_mode_and_digests_and_each_ask_the_file_as_it_stands() {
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
    let sha256 = |files: &mut Files, path: &Path| files.sha256_file(path).expect("no refusal");
    assert_eq!(sha256(&mut files, &path).as_deref(), Some(SHA256_ONE));
    let spelled = PathBuf::from(format!("{}/./plain/", scratch.0.display()));
    assert_eq!(sha256(&mut files, &spelled).as_deref(), Some(SHA256_ONE));
    assert_eq!(
        files.blob_id(&path, &Text::new()).expect("no refusal"),
        BLOB_SHA1_ONE
    );
    assert_eq!(
        files.blob_id(&path, &wide()).expect("no refusal"),
        BLOB_SHA256_ONE
    );
    fs::write(&path, b"two").expect("the file changes");
    assert_eq!(sha256(&mut files, &path).as_deref(), Some(SHA256_TWO));
    assert_eq!(sha256(&mut files, &spelled).as_deref(), Some(SHA256_TWO));
    fs::set_permissions(&path, Permissions::from_mode(0o755)).expect("the mode changes");
    assert_eq!(files.tree_mode(&path).expect("no refusal"), "100755");
}

#[test]
fn files_answer_a_path_made_after_a_failed_ask_from_the_new_file() {
    let scratch = Scratch::new("chaos-contract-reads");
    let path = scratch.0.join("later");
    let mut files = Files::new();
    assert_eq!(files.sha256_file(&path).expect("no refusal"), None);
    assert_eq!(files.tree_mode(&path).expect("no refusal"), "");
    assert_eq!(
        files.blob_id(&path, &Text::new()).expect("no refusal"),
        "unreadable"
    );
    assert_eq!(files.read_object(&path).expect("no refusal"), None);
    written(&scratch, "later", br#"{"a": 1}"#, 0o644);
    assert_eq!(
        files.sha256_file(&path).expect("no refusal").as_deref(),
        Some(SHA256_OBJECT)
    );
    assert_eq!(files.tree_mode(&path).expect("no refusal"), "100644");
    let (object, digest) = files
        .read_object(&path)
        .expect("no refusal")
        .expect("an object");
    assert_eq!(digest, SHA256_OBJECT);
    assert!(matches!(object.get("a"), Some(Value::Integer(one)) if one.to_string() == "1"));
    fs::write(&path, br#"{"a": 2}"#).expect("the file changes");
    let (object, _) = files
        .read_object(&path)
        .expect("no refusal")
        .expect("an object");
    assert!(matches!(object.get("a"), Some(Value::Integer(two)) if two.to_string() == "2"));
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
fn a_path_with_a_nul_ends_the_check_and_reads_as_no_object() {
    let path = PathBuf::from("a\0b");
    let mut files = Files::new();
    assert_eq!(
        line(&files.tree_mode(&path).expect_err("a NUL")),
        "validate_contract: the check itself failed and decided nothing: ValueError: embedded null byte"
    );
    assert_eq!(Files::new().read_object(&path).expect("no refusal"), None);
    assert_eq!(
        line(&load(&Text::from("a\0b")).expect_err("a NUL")),
        "validate_contract: cannot read a\0b: ValueError: embedded null byte"
    );
}

fn nested(levels: usize) -> Vec<u8> {
    format!(
        "{{\"a\": {}{}}}",
        "[".repeat(levels - 1),
        "]".repeat(levels - 1)
    )
    .into_bytes()
}

const DEEP: &str = "RecursionError: maximum recursion depth exceeded while decoding a JSON array from a \
                    unicode string";

/// Each row gives the case name, ledger bytes, and diagnostic suffix the frozen script printed after
/// `cannot read <path>: ` under Python 3.9.25.
#[test]
fn load_words_each_refusal_as_the_script_does() {
    let scratch = Scratch::new("chaos-contract-reads");
    let digits = |count: usize| format!("{{\"a\": {}}}", "9".repeat(count)).into_bytes();
    let wide = |count: usize| {
        format!(
            "ValueError: Exceeds the limit (4300) for integer string conversion: value has {count} \
             digits; use sys.set_int_max_str_digits() to increase the limit"
        )
    };
    let decode = |words: &str| format!("JSONDecodeError: {words}");
    let rows: Vec<(&str, Vec<u8>, String)> = vec![
        (
            "bytes",
            b"{\"a\": \"\xff\"}".to_vec(),
            "UnicodeDecodeError: 'utf-8' codec can't decode byte 0xff in position 7: invalid start byte"
                .to_owned(),
        ),
        (
            "ends-short",
            b"{\"a\": \"\xe2\x82".to_vec(),
            "UnicodeDecodeError: 'utf-8' codec can't decode bytes in position 7-8: unexpected end of data"
                .to_owned(),
        ),
        (
            "continuation",
            b"{\"a\": \"\xe2\x28\xa1\"}".to_vec(),
            "UnicodeDecodeError: 'utf-8' codec can't decode byte 0xe2 in position 7: invalid continuation byte"
                .to_owned(),
        ),
        ("cut", b"{\"a\": ".to_vec(), decode("Expecting value: line 1 column 7 (char 6)")),
        ("empty", Vec::new(), decode("Expecting value: line 1 column 1 (char 0)")),
        ("wide", digits(4301), wide(4301)),
        ("negative", format!("{{\"a\": -{}}}", "9".repeat(4301)).into_bytes(), wide(4301)),
        ("deep", nested(994), DEEP.to_owned()),
        ("deep-then-bad", format!("{}x", "[".repeat(994)).into_bytes(), DEEP.to_owned()),
        (
            "bad-then-deep",
            format!("[x{}", "[".repeat(994)).into_bytes(),
            decode("Expecting value: line 1 column 2 (char 1)"),
        ),
        (
            "returns",
            b"{\r\n\"a\": x}".to_vec(),
            decode("Expecting value: line 2 column 6 (char 7)"),
        ),
        (
            "wide-char",
            "{\"\u{e9}\": x}".as_bytes().to_vec(),
            decode("Expecting value: line 1 column 7 (char 6)"),
        ),
        (
            "control",
            b"{\"a\": \"b\tc\"}".to_vec(),
            decode("Invalid control character at: line 1 column 9 (char 8)"),
        ),
        (
            "escape",
            b"{\"a\": \"\\q\"}".to_vec(),
            decode("Invalid \\escape: line 1 column 8 (char 7)"),
        ),
        (
            "uescape",
            b"{\"a\": \"\\u12G4\"}".to_vec(),
            decode("Invalid \\uXXXX escape: line 1 column 9 (char 8)"),
        ),
        (
            "open",
            b"{\"a\": \"bc".to_vec(),
            decode("Unterminated string starting at: line 1 column 7 (char 6)"),
        ),
        ("extra", b"{} x".to_vec(), decode("Extra data: line 1 column 4 (char 3)")),
        (
            "comma",
            b"{\"a\": 1 \"b\": 2}".to_vec(),
            decode("Expecting ',' delimiter: line 1 column 9 (char 8)"),
        ),
        (
            "colon",
            b"{\"a\" 1}".to_vec(),
            decode("Expecting ':' delimiter: line 1 column 6 (char 5)"),
        ),
        (
            "key",
            b"{a: 1}".to_vec(),
            decode("Expecting property name enclosed in double quotes: line 1 column 2 (char 1)"),
        ),
        (
            "bom",
            b"\xef\xbb\xbf{}".to_vec(),
            decode("Unexpected UTF-8 BOM (decode using utf-8-sig): line 1 column 1 (char 0)"),
        ),
    ];
    for (name, data, words) in rows {
        let path = written(&scratch, name, &data, 0o644);
        let given = Text::from(path.to_str().expect("a UTF-8 path"));
        assert_eq!(
            line(&load(&given).expect_err(name)),
            format!("validate_contract: cannot read {given}: {words}"),
            "{name}"
        );
        assert_eq!(
            Files::new().read_object(&path).expect("no refusal"),
            None,
            "{name}"
        );
    }
}

#[test]
fn load_reads_a_file_of_any_kind_and_names_the_pure_path_in_a_system_error() {
    let scratch = Scratch::new("chaos-contract-reads");
    let top = scratch.0.to_str().expect("a UTF-8 path");
    fs::create_dir(scratch.0.join("folder")).expect("a directory");
    let refused = |given: &str| line(&load(&Text::from(given)).expect_err(given));
    assert_eq!(
        refused(&format!("{top}/folder")),
        format!(
            "validate_contract: cannot read {top}/folder: IsADirectoryError: [Errno 21] Is a \
             directory: '{top}/folder'"
        )
    );
    assert_eq!(
        refused(&format!("{top}/folder//./absent")),
        format!(
            "validate_contract: cannot read {top}/folder//./absent: FileNotFoundError: [Errno 2] \
             No such file or directory: '{top}/folder/absent'"
        )
    );
    assert_eq!(
        refused("/dev/null"),
        "validate_contract: cannot read /dev/null: JSONDecodeError: Expecting value: line 1 \
         column 1 (char 0)"
    );
    let path = written(&scratch, "list", b"[]", 0o644);
    let given = path.to_str().expect("a UTF-8 path");
    assert_eq!(
        refused(given),
        format!("validate_contract: {given} is not a JSON object")
    );
    assert_eq!(
        line(&read_text(&Text::from(format!("{top}/absent").as_str())).expect_err("absent")),
        format!(
            "validate_contract: cannot read {top}/absent: [Errno 2] No such file or directory: \
             '{top}/absent'"
        )
    );
}

#[test]
fn each_read_takes_the_nesting_the_recursion_limit_leaves_at_its_call() {
    let scratch = Scratch::new("chaos-contract-reads");
    let digits = format!("{{\"a\": {}}}", "9".repeat(4300));
    for (name, data) in [("fits", nested(993)), ("digits", digits.into_bytes())] {
        let path = written(&scratch, name, &data, 0o644);
        let given = Text::from(path.to_str().expect("a UTF-8 path"));
        assert!(load(&given).is_ok(), "{name}");
    }
    let path = written(&scratch, "record", &nested(989), 0o644);
    let read = |path: &Path| Files::new().read_object(path).expect("no refusal");
    assert!(read(&path).is_some());
    let path = written(&scratch, "deep-record", &nested(990), 0o644);
    assert_eq!(read(&path), None);
    let given = Text::from(path.to_str().expect("a UTF-8 path"));
    assert!(load_under(&given, FROZEN_DEPTH).is_ok());
    let path = written(&scratch, "saved-at", &nested(991), 0o644);
    let given = Text::from(path.to_str().expect("a UTF-8 path"));
    assert!(load_under(&given, FROZEN_DEPTH).is_ok());
    let path = written(&scratch, "saved", &nested(992), 0o644);
    let given = Text::from(path.to_str().expect("a UTF-8 path"));
    assert_eq!(
        line(&load_under(&given, FROZEN_DEPTH).expect_err("992 levels")),
        format!("validate_contract: cannot read {given}: {DEEP}")
    );
    let path = written(&scratch, "repeated", br#"{"a": 1, "b": 2, "a": 3}"#, 0o644);
    let (object, _) = load(&Text::from(path.to_str().expect("a UTF-8 path"))).expect("an object");
    let names: Vec<String> = object.iter().map(|(name, _)| name.to_string()).collect();
    assert_eq!(names, ["a", "b"]);
    assert!(matches!(object.get("a"), Some(Value::Integer(three)) if three.to_string() == "3"));
    let constant = |levels: usize, word: &str| {
        let data = format!("{}{word}{}", "[".repeat(levels), "]".repeat(levels));
        let path = written(&scratch, "constant", data.as_bytes(), 0o644);
        let given = Text::from(path.to_str().expect("a UTF-8 path"));
        let refused = line(&load(&given).expect_err("a list"));
        let lead = format!("validate_contract: cannot read {given}: ");
        refused.strip_prefix(&lead).map(str::to_owned)
    };
    let called = "RecursionError: maximum recursion depth exceeded while calling a Python object";
    for word in ["NaN", "Infinity", "-Infinity"] {
        assert_eq!(constant(993, word).as_deref(), Some(called), "{word}");
        assert_eq!(constant(992, word), None, "{word}");
    }
    for word in ["null", "true", "1.5", "\"s\""] {
        assert_eq!(constant(993, word), None, "{word}");
    }
}

#[test]
fn a_decode_error_near_the_ledger_s_limit_is_the_script_s_recursion_error() {
    let scratch = Scratch::new("chaos-contract-reads");
    let words = |data: String| {
        let path = written(&scratch, "near", data.as_bytes(), 0o644);
        let given = Text::from(path.to_str().expect("a UTF-8 path"));
        let refused = line(&load(&given).expect_err("no JSON"));
        let lead = format!("validate_contract: cannot read {given}: ");
        refused.strip_prefix(&lead).expect("the lead").to_owned()
    };
    let arrays = |count: usize| "[".repeat(count);
    let kinds = [
        ("delimiter", 0, "1 2"),
        ("key", 1, "{x"),
        ("colon", 1, "{\"a\" 1"),
        ("control", 0, "\"a\tb\""),
        ("escape", 0, "\"\\q\""),
        ("uescape", 0, "\"\\u12G4\""),
        ("open", 0, "\"abc"),
    ];
    let called = "RecursionError: maximum recursion depth exceeded while calling a Python object";
    let bare = "RecursionError: maximum recursion depth exceeded";
    for (name, objects, tail) in kinds {
        let document = |open: usize| format!("{}{tail}", arrays(open - objects));
        assert!(
            words(document(990)).starts_with("JSONDecodeError: "),
            "{name}"
        );
        assert_eq!(words(document(991)), called, "{name}");
        assert_eq!(words(document(992)), bare, "{name}");
        assert_eq!(words(document(993)), called, "{name}");
    }
    assert_eq!(
        words(format!("{}1 2", arrays(990))),
        "JSONDecodeError: Expecting ',' delimiter: line 1 column 993 (char 992)"
    );
    for open in [991, 992, 993] {
        assert_eq!(
            words(format!("{}x", arrays(open))),
            format!(
                "JSONDecodeError: Expecting value: line 1 column {} (char {open})",
                open + 1
            )
        );
    }
}

#[test]
fn a_blob_keeps_a_byte_outside_utf_8_apart_from_an_escape_ahead_of_it() {
    let member = |blob: &[u8]| {
        let read = blob_document(blob, BLOB_DEPTH).expect("the reader has room");
        let Ok(Value::Object(object)) = read else {
            panic!("an object");
        };
        let Some(Value::String(member)) = object.get("a") else {
            panic!("a text");
        };
        member.code_points().collect::<Vec<u32>>()
    };
    assert_eq!(member(b"{\"a\": \"\\ud83d\xff\"}"), [0xD83D, 0xDCFF]);
    assert_eq!(member(b"{\"a\": \"\\ud83d\\udcff\"}"), [0x1F4FF]);
    assert_eq!(
        member("{\"a\": \"\u{e000}41\\ue00142\u{ff}\"}".as_bytes()),
        [0xE000, 0x34, 0x31, 0xE001, 0x34, 0x32, 0xFF]
    );
    let mut blob = "{\"a\": \"\u{e000}41\\ue00142".as_bytes().to_vec();
    blob.extend_from_slice(b"\xfe\"}");
    assert_eq!(
        member(&blob),
        [0xE000, 0x34, 0x31, 0xE001, 0x34, 0x32, 0xDCFE]
    );
}

#[test]
fn a_blob_reads_a_byte_outside_utf_8_as_its_surrogate() {
    let read = |blob: &[u8]| blob_document(blob, BLOB_DEPTH).expect("the reader has room");
    let Ok(Value::Object(object)) = read(b"{\"a\": \"b\xffc\"}") else {
        panic!("an object");
    };
    let Some(Value::String(member)) = object.get("a") else {
        panic!("a text");
    };
    assert_eq!(
        member.code_points().collect::<Vec<u32>>(),
        [0x62, 0xDCFF, 0x63]
    );
    for blob in [&b"{\"a\": \xff}"[..], b"{\"a\": \"\\\xff\"}", b"{"] {
        assert_eq!(
            read(blob).expect_err("no JSON").class,
            "JSONDecodeError",
            "{blob:?}"
        );
    }
    let deep = format!("{}{}", "[".repeat(993), "]".repeat(993));
    assert_eq!(
        read(deep.as_bytes()).expect_err("993 levels").class,
        "RecursionError"
    );
    assert!(read(&deep.as_bytes()[1..deep.len() - 1]).is_ok());
    let class = |open: usize, tail: &str| {
        let blob = format!("{}{tail}", "[".repeat(open));
        read(blob.as_bytes()).expect_err("no JSON").class
    };
    assert_eq!(class(989, "1 2"), "JSONDecodeError");
    for open in [990, 991, 992] {
        assert_eq!(class(open, "1 2"), "RecursionError", "{open}");
    }
    let constant = |open: usize| format!("{}NaN{}", "[".repeat(open), "]".repeat(open));
    assert_eq!(
        read(constant(992).as_bytes())
            .expect_err("a constant")
            .class,
        "RecursionError"
    );
    assert!(read(constant(991).as_bytes()).is_ok());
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
    assert_eq!(
        line(&refused),
        "validate_contract: the check itself failed and decided nothing: FileNotFoundError: \
         [Errno 2] No such file or directory: 'git'"
    );
}

/// Python 3.9.25 produces the expected code points for the valid blobs and raises
/// `JSONDecodeError` for the truncated `\u` escape when it evaluates
/// `json.loads(blob.decode("utf-8", "surrogateescape"))`.
#[test]
fn a_blob_keeps_each_private_use_code_point_beside_a_byte_outside_utf_8() {
    let read = |blob: &[u8]| {
        let read = blob_document(blob, BLOB_DEPTH).expect("the reader has room");
        let Ok(Value::Object(object)) = read else {
            panic!("an object");
        };
        let members = object.into_members();
        members
            .map(|(name, member)| {
                let Value::String(member) = member else {
                    panic!("a text");
                };
                let name: Vec<u32> = name.code_points().collect();
                (name, member.code_points().collect::<Vec<u32>>())
            })
            .collect::<Vec<_>>()
    };
    let every: String = ('\u{E000}'..='\u{F8FF}').collect();
    let mut blob = format!("{{\"a\": \"{every}").into_bytes();
    blob.extend_from_slice(b"\xff\"}");
    let mut codes: Vec<u32> = (0xE000..=0xF8FF).collect();
    codes.push(0xDCFF);
    assert_eq!(read(&blob), [(vec![0x61], codes)]);

    let mut blob = b"{\"a\": \"\\ue000\\uE000\\\\ue000".to_vec();
    blob.extend_from_slice("\u{e000}zz".as_bytes());
    blob.extend_from_slice(b"\xff\"}");
    let spelled = [
        0xE000, 0xE000, 0x5C, 0x75, 0x65, 0x30, 0x30, 0x30, 0xE000, 0x7A, 0x7A, 0xDCFF,
    ];
    assert_eq!(read(&blob), [(vec![0x61], spelled.to_vec())]);

    let mut blob = b"{\"".to_vec();
    blob.extend_from_slice("\u{e000}41\": \"1\", \"\\ue000".as_bytes());
    blob.extend_from_slice(b"\xff\": \"2\", \"");
    blob.extend_from_slice("\u{e000}41\": \"3\"}".as_bytes());
    assert_eq!(
        read(&blob),
        [
            (vec![0xE000, 0x34, 0x31], vec![0x33]),
            (vec![0xE000, 0xDCFF], vec![0x32]),
        ]
    );

    let mut cut = b"{\"a\": \"\\ue00".to_vec();
    cut.extend_from_slice(b"\xfe\"}");
    let refused = blob_document(&cut, BLOB_DEPTH).expect("the reader has room");
    assert_eq!(refused.expect_err("no JSON").class, "JSONDecodeError");
}

/// Under a limit of 150,000 KiB of address space, the frozen script ends a ledger of 120 MiB with
/// `validate_contract: the check itself failed and decided nothing: MemoryError: ` and exit
/// status 2 (Python 3.9.25).
#[test]
fn a_read_that_cannot_reserve_its_bytes_ends_as_python_s_memory_error() {
    let scratch = Scratch::new("chaos-contract-memory");
    let path = written(&scratch, "wide.json", &vec![b' '; 1 << 20], 0o644);
    let name = Text::from_os(path.as_os_str());
    let limit = 1 << 16;
    let loaded = limited(limit, || load(&name).map(|_| ()));
    let text = limited(limit, || read_text(&name).map(|_| ()));
    let object = limited(limit, || Files::new().read_object(&path).map(|_| ()));
    let words = "validate_contract: the check itself failed and decided nothing: MemoryError: ";
    for refused in [loaded, text, object] {
        assert_eq!(line(&refused.expect_err("refused")), words);
    }
}

/// The frozen script reports `RuntimeError: Symlink loop from '<path>'` when resolving `--root`,
/// the ledger, or `--project` (Python 3.9.25), for a link to itself, for a name below it and for
/// either reached through a link, with the resolved path and the words cut to 200 code points.
#[test]
fn resolved_words_a_link_loop_as_python_s_resolve_does() {
    let scratch = Scratch::new("chaos-contract-loop");
    symlink("loop", scratch.0.join("loop")).expect("a link to itself");
    let top = fs::canonicalize(&scratch.0).expect("the scratch resolves");
    symlink(&top, scratch.0.join("ahead")).expect("a link to the scratch");
    let long = format!("{}/{}", "d".repeat(120), "\u{e9}".repeat(120));
    fs::create_dir_all(scratch.0.join(&long)).expect("two long directories");
    symlink("loop", scratch.0.join(&long).join("loop")).expect("a link to itself");
    let lead = "validate_contract: the check itself failed and decided nothing: RuntimeError: ";
    for (name, end) in [
        ("loop", "loop"),
        ("loop/x", "loop/x"),
        ("ahead/loop", "loop"),
        ("ahead/loop/x", "loop/x"),
    ] {
        let refused = resolved(&scratch.0.join(name), ARGUMENT_LINKS).expect_err("a loop");
        let words = format!("Symlink loop from '{}/{end}'", top.display());
        assert!(words.chars().count() <= 200, "{words}");
        assert_eq!(line(&refused), format!("{lead}{words}"), "{name}");
    }
    let refused =
        resolved(&scratch.0.join(&long).join("loop"), ARGUMENT_LINKS).expect_err("a loop");
    let words = format!("Symlink loop from '{}/{long}/loop'", top.display());
    let cut: String = words.chars().take(200).collect();
    assert!(cut.len() < words.len() && !cut.ends_with('\''));
    assert_eq!(line(&refused), format!("{lead}{cut}"));
}

/// The frozen script under Python 3.9.25 resolves `--root`, the ledger and `--project` through
/// a chain of 992 links, each the target of the one before, and ends in a `RecursionError` at
/// 993; where a check resolves the root for a path's place under it, the counts are 989 and
/// 990. A link whose target is the chain's first link nests one deeper than the chain. The case
/// runs on a thread of `SMALL_STACK` bytes, an eighth of a thread's default stack.
#[test]
fn resolved_ends_a_chain_of_links_where_python_passes_its_recursion_limit() {
    use crate::paths::tests::{SMALL_STACK, on_stack};

    on_stack(SMALL_STACK, chain_of_links);
}

fn chain_of_links() {
    let scratch = Scratch::new("chaos-contract-chain");
    let top = fs::canonicalize(&scratch.0).expect("the scratch resolves");
    fs::write(scratch.0.join("end"), "").expect("the chain's end");
    let chain = |name: &str, count: usize| {
        for at in 0..count {
            let target = match at + 1 {
                next if next < count => format!("{name}{next}"),
                _ => "end".to_owned(),
            };
            symlink(target, scratch.0.join(format!("{name}{at}"))).expect("a link");
        }
        scratch.0.join(format!("{name}0"))
    };
    let words = "validate_contract: the check itself failed and decided nothing: RecursionError: \
                 maximum recursion depth exceeded while calling a Python object";
    for (name, limit) in [("a", ARGUMENT_LINKS), ("c", CHECK_LINKS)] {
        let fits = chain(&format!("{name}-fits-"), limit);
        assert_eq!(resolved(&fits, limit), Ok(top.join("end")), "{limit}");
        let deep = chain(&format!("{name}-deep-"), limit + 1);
        let refused = resolved(&deep, limit).expect_err("one link more");
        assert_eq!(line(&refused), words, "{limit}");
        symlink(&fits, scratch.0.join(format!("{name}-ahead"))).expect("a link to the chain");
        let refused = resolved(&scratch.0.join(format!("{name}-ahead")), limit);
        assert_eq!(line(&refused.expect_err("one link more")), words, "{limit}");
    }
    assert_eq!((ARGUMENT_LINKS, CHECK_LINKS), (992, 989));
}

/// A `read` that the system fails with `ENOMEM` raises `OSError: [Errno 12] Cannot allocate
/// memory` in Python; a buffer the interpreter cannot reserve raises `MemoryError`.
#[test]
fn a_read_the_system_fails_for_memory_is_a_system_error_and_a_failed_reservation_a_memory_error() {
    let system = read_failed(&std::io::Error::from_raw_os_error(libc::ENOMEM));
    assert_eq!(
        (system.class, system.words.to_string().as_str()),
        ("OSError", "[Errno 12] Cannot allocate memory")
    );
    let reserved = read_failed(&std::io::Error::from(std::io::ErrorKind::OutOfMemory));
    assert_eq!(
        (reserved.class, reserved.words.to_string().as_str()),
        ("MemoryError", "")
    );
}

/// In Python 3.9.25, a member named by a byte outside UTF-8 and by the escape of its surrogate
/// is one member with its last value, and an escaped pair stays joined.
#[test]
fn a_blob_s_member_named_by_a_raw_byte_and_by_its_escape_keeps_the_last_value() {
    let read = |blob: &[u8]| {
        let read = blob_document(blob, BLOB_DEPTH).expect("the reader has room");
        read.expect("a document")
    };
    let integer = |value: u64| Value::Integer(crate::json::Integer::from(value));
    let key = Text::from_code_points([0xDCFF]).expect("a surrogate");
    for blob in [
        &b"{\"\xff\": 1, \"\\udcff\": 2, \"\xff\": 3}"[..],
        b"{\"\\udcff\": 1, \"\xff\": 2, \"\\uDCFF\": 3}",
    ] {
        let Value::Object(object) = read(blob) else {
            panic!("an object");
        };
        let members: Vec<(Text, Value)> = object.into_members().collect();
        assert_eq!(members, [(key.clone(), integer(3))], "{blob:?}");
    }
    let Value::Object(object) =
        read(b"{\"a\": [{\"\xff\": 1, \"\\udcff\": 2}], \"b\": \"\\ud83d\\udcff\", \"c\": \"\\udcff\\udcff\xff\"}")
    else {
        panic!("an object");
    };
    let codes = |name: &str| match object.get(name) {
        Some(Value::String(text)) => text.code_points().collect::<Vec<u32>>(),
        other => panic!("{name}: {other:?}"),
    };
    assert_eq!(codes("b"), [0x1F4FF]);
    assert_eq!(codes("c"), [0xDCFF, 0xDCFF, 0xDCFF]);
    let Some(Value::Array(items)) = object.get("a") else {
        panic!("an array");
    };
    let [Value::Object(inner)] = items.as_slice() else {
        panic!("one object");
    };
    let members: Vec<(Text, Value)> = inner.clone().into_members().collect();
    assert_eq!(members, [(key, integer(2))]);
}

/// The frozen script reports `PermissionError: [Errno 13] Permission denied: '/proc/1/cwd'` for
/// `--root /proc/1/cwd` and for `--root /proc/1/cwd/x` (Python 3.9.25, a user who may not inspect
/// process 1). The case asserts where `lstat` reports a link there and `readlink` fails with
/// `EACCES`, and prints that it skipped elsewhere.
#[cfg(target_os = "linux")]
#[test]
fn resolved_names_the_link_it_cannot_read_as_python_s_readlink_does() {
    let link = fs::symlink_metadata("/proc/1/cwd").is_ok_and(|status| status.is_symlink());
    let denied =
        fs::read_link("/proc/1/cwd").is_err_and(|error| error.raw_os_error() == Some(libc::EACCES));
    if !(link && denied) {
        println!("skipped: /proc/1/cwd is no link this user is denied");
        return;
    }
    for path in ["/proc/1/cwd", "/proc/1/cwd/x"] {
        let refused = resolved(Path::new(path), ARGUMENT_LINKS).expect_err("the link is unread");
        assert_eq!(
            line(&refused),
            "validate_contract: the check itself failed and decided nothing: PermissionError: \
             [Errno 13] Permission denied: '/proc/1/cwd'"
        );
    }
}

/// Python 3.9.25 under UTF-8 names the text `Path.read_text` was given, in its pure form, in
/// the error of a failed open and of a directory: `'\udcc3\udca9.json'`, `'a/\udcc3\udca9/x.json'`
/// for `./a//\udcc3\udca9/./x.json` and `'d\udcc3\udca9'` for a directory of the bytes `d\xc3\xa9`.
/// The codec reads the two bytes of the escapes as U+00E9, the name a read by the bytes gives.
#[test]
fn a_read_by_a_text_names_that_text_and_a_read_by_bytes_the_text_the_codec_decodes() {
    use super::{bytes_at, bytes_of, text_of};

    let scratch = Scratch::new("chaos-contract-named");
    fs::create_dir(scratch.0.join("d\u{e9}")).expect("a directory");
    let top = scratch.0.to_str().expect("a UTF-8 path");
    let escapes = Text::from_code_points([0xdcc3, 0xdca9]).expect("two escaped bytes");
    let rows = [
        (
            "",
            ".json",
            "FileNotFoundError",
            "[Errno 2] No such file or directory",
        ),
        (
            "./a//",
            "/./x.json",
            "FileNotFoundError",
            "[Errno 2] No such file or directory",
        ),
        ("d", "", "IsADirectoryError", "[Errno 21] Is a directory"),
    ];
    for (lead, tail, class, words) in rows {
        let given = text!(top, "/", lead, escapes.clone(), tail);
        let pure = format!(
            "{}\\udcc3\\udca9{}",
            lead.replace("./a//", "a/"),
            tail.replace("/./", "/")
        );
        let by_text = bytes_of(&given).expect_err("the read fails");
        assert_eq!(by_text.class, class, "{lead}");
        assert_eq!(
            by_text.words.to_string(),
            format!("{words}: '{top}/{pure}'")
        );
        assert_eq!(text_of(&given).expect_err("the read fails"), by_text);
        let bytes = given.to_os().expect("the escapes have bytes");
        let by_bytes = bytes_at(&bytes).expect_err("the read fails");
        let decoded = pure.replace("\\udcc3\\udca9", "\u{e9}");
        assert_eq!(by_bytes.class, class, "{lead}");
        assert_eq!(
            by_bytes.words.to_string(),
            format!("{words}: '{top}/{decoded}'")
        );
    }
    // Python 3.9.25 encodes the pure form, so the position counts `a/` ahead of U+D800.
    let refused = Text::from_code_points("./a//".chars().map(u32::from).chain([0xd800]))
        .expect("a lone surrogate");
    let raised = bytes_of(&refused).expect_err("a text without bytes");
    assert_eq!(raised.class, "UnicodeEncodeError");
    assert_eq!(
        raised.words.to_string(),
        "'utf-8' codec can't encode character '\\ud800' in position 2: surrogates not allowed"
    );
}
