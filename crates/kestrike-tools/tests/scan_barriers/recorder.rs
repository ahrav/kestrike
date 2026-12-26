//! `replay_recorded.json` holds what `scripts/scan-barriers.py` of the replay's base commit printed and
//! wrote for each case of a corpus of three sources: the self-test's images and declarations, which
//! that commit's `crates/kestrike-tools/src/scan_barriers/rules_recorded.json` holds under names that
//! begin `T:`; the words the lane `barriers` of `scripts/rust-lane.sh` gave the script; and generated
//! cases, the other rows of `rules_recorded.json` and of `identity_recorded.json` and one case for
//! each refusal and exit of the script. The script ran under `python3 -B`, and the record names the
//! script's blob and the interpreter's version. No code of the tree records the file again. A new
//! expectation stands as a stated difference of its case or in a case of its own, and never in a
//! case's recorded output fields. The
//! case compares the recorded blob ID with that of the checkout's `scripts/scan-barriers.py` where
//! the checkout holds the file.

use std::fs;

use kestrike_tools::red_green::tree::blob_id;
use sha1::Sha1;

use super::replay::{document, object, string};
use super::tree;

const SCRIPT: &str = "scripts/scan-barriers.py";

#[test]
fn the_record_names_the_blob_of_the_script() {
    let recorded = object(document().get("recorded"));
    match fs::read(tree().join(SCRIPT)) {
        Ok(bytes) => assert_eq!(
            blob_id::<Sha1>(&bytes).to_string(),
            string(recorded.get("script"))
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => panic!("{SCRIPT}: {error}"),
    }
}
