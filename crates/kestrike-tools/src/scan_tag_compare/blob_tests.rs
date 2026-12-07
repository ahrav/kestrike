//! Each recording names the source's Git blob. A missing source passes only when the index has no entry for that path.

use std::fs;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;

use super::recorded_support::{field, object, string};
use crate::git;
use crate::json;
use crate::red_green::tree::blob_id;
use sha1::Sha1;

#[test]
fn every_recorded_document_names_the_blob_of_the_script() {
    let package = Path::new(env!("CARGO_MANIFEST_DIR"));
    let top = package.join("../..");
    let script = "scripts/scan-tag-compare.py";
    let blob = match fs::read(top.join(script)) {
        Ok(bytes) => blob_id::<Sha1>(&bytes),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let mut env = git::push_environ();
            env.retain(|(k, _)| !git::REPOSITORY_VARIABLES.iter().any(|name| k == name));
            let tracked = git::git(
                &env,
                &[
                    "-C",
                    top.to_str().unwrap(),
                    "ls-files",
                    "--cached",
                    "-z",
                    "--",
                    script,
                ],
            )
            .expect("the checkout index lists");
            assert!(tracked.is_empty(), "tracked source {script}: {e}");
            return;
        }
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
        let v = json::parse_unique(&bytes).unwrap();
        let (key, head) = object(&v).iter().next().unwrap();
        assert_eq!(*key, "recorded", "{name:?}");
        assert_eq!(string(field(head, "script")), blob, "{name:?}");
        saw_readers |= name == "readers_recorded.json";
    }
    assert!(
        saw_readers,
        "the reader record must be in the scanned directory"
    );
}
