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
    string(field(head, "script"))
}

#[test]
fn every_recorded_document_names_the_blob_of_the_script() {
    let head = field(&RECORD, "recorded");
    assert_eq!(string(field(head, "interpreter")), "3.9.25");
    assert_eq!(string(field(head, "unicode")), "13.0.0");
    assert_eq!(string(field(head, "command")), "python3 -I -B -");
    recorded_blob(&RECORD);
    let package = Path::new(env!("CARGO_MANIFEST_DIR"));
    let top = package.join("../..");
    let script = "scripts/scan-tag-compare.py";
    let blob = match fs::read(top.join(script)) {
        Ok(bytes) => blob_id::<Sha1>(&bytes),
        Err(e) if e.kind() == ErrorKind::NotFound => return,
        Err(e) => panic!("{script}: {e}"),
    };
    let mut saw_readers = false;
    for entry in fs::read_dir(package.join("src/scan_tag_compare")).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        if !name.as_bytes().ends_with(b"_recorded.json") {
            continue;
        }
        let bytes = fs::read_to_string(entry.path()).unwrap();
        if name == "readers_recorded.json" {
            assert!(
                bytes == SOURCE,
                "the on-disk reader record differs from the compiled one"
            );
            saw_readers = true;
        }
        let v = json::parse_unique(&bytes).unwrap();
        assert_eq!(recorded_blob(&v), blob, "{name:?}");
    }
    assert!(
        saw_readers,
        "the reader record must be in the scanned directory"
    );
}
