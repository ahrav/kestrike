//! While the source is present, its bytes identify the expected blob in every recording.

use std::fs;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;

use super::recorded_support::{RECORD, SOURCE, field, object, string};
use crate::json;
use crate::red_green::tree::blob_id;
use sha1::Sha1;

fn recorded_blob(v: &json::Value) -> &str {
    let (key, head) = object(v).iter().next().unwrap();
    assert_eq!(*key, "recorded");
    for key in ["interpreter", "command"] {
        assert!(!string(field(head, key)).trim().is_empty(), "empty {key}");
    }
    let id = string(field(head, "script"));
    assert!(id.len() == 40 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
    id
}

fn check_records(directory: &Path, script: &Path) {
    let head = field(&RECORD, "recorded");
    assert_eq!(string(field(head, "interpreter")), "3.9.25");
    assert_eq!(string(field(head, "unicode")), "13.0.0");
    assert_eq!(string(field(head, "command")), "python3 -I -B -");
    let readers_blob = recorded_blob(&RECORD);
    let blob = match fs::read(script) {
        Ok(bytes) => Some(blob_id::<Sha1>(&bytes)),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => panic!("{}: {e}", script.display()),
    };
    let mut saw_readers = false;
    for entry in fs::read_dir(directory).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        if !name.as_bytes().ends_with(b"_recorded.json") {
            continue;
        }
        let bytes = fs::read_to_string(entry.path()).unwrap();
        let other;
        let id = if name == "readers_recorded.json" {
            assert!(
                bytes == SOURCE,
                "the on-disk reader record differs from the compiled one"
            );
            saw_readers = true;
            readers_blob
        } else {
            other = json::parse_unique(&bytes).unwrap();
            recorded_blob(&other)
        };
        if let Some(live) = &blob {
            assert_eq!(id, live, "{name:?}");
        }
    }
    assert!(
        saw_readers,
        "the reader record must be in the scanned directory"
    );
}

#[test]
fn every_recorded_document_names_the_blob_of_the_script() {
    let package = Path::new(env!("CARGO_MANIFEST_DIR"));
    check_records(
        &package.join("src/scan_tag_compare"),
        &package.join("../../scripts/scan-tag-compare.py"),
    );
}

#[test]
fn absent_source_still_checks_the_recordings() {
    let dir = crate::paths::tests::Scratch::new("operand-records");
    let script = dir.0.join("absent");
    let primary = dir.0.join("readers_recorded.json");
    let check = || check_records(&dir.0, &script);
    let rejects = |message: &str| {
        let panic = std::panic::catch_unwind(check).expect_err("invalid recording passed");
        let actual = panic
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| panic.downcast_ref::<&str>().copied())
            .unwrap();
        assert!(actual.contains(message), "{actual}");
    };
    fs::write(&primary, SOURCE).unwrap();
    check();
    fs::write(&primary, format!("{SOURCE}\n")).unwrap();
    rejects("differs from the compiled one");
    fs::remove_file(&primary).unwrap();
    rejects("reader record must be in the scanned directory");
    fs::write(primary, SOURCE).unwrap();
    fs::write(
        dir.0.join("extra_recorded.json"),
        r#"{"recorded":{"interpreter":"3.9.25"}}"#,
    )
    .unwrap();
    rejects("missing command");
}
