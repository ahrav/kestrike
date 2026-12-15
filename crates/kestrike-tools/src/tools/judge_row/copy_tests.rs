//! The copy's unit cases: the files every receipt binds stand in the checkout under the names the
//! judge reads them by.

use std::path::Path;

use super::{OWN, PINNED, bound};

#[test]
fn the_pin_files_and_the_judge_s_own_files_stand_in_the_checkout() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let top = top.canonicalize().expect("the checkout's top resolves");
    let digests = bound(&top).expect("the bound files are read");
    for path in PINNED {
        assert!(digests.contains_key(path), "{path} is no bound file");
    }
    for own in ["mod.rs", "copy.rs", "recorded.json"] {
        let path = format!("{OWN}/{own}");
        assert!(digests.contains_key(&path), "{path} is no bound file");
    }
    assert!(digests.values().all(|digest| digest.len() == 64));
}
