//! Distinct path spellings can observe different revisions of one file within a single census.

use super::{
    Store,
    test_support::{top, val},
};
use crate::{paths::tests::Scratch, text::Text};
use std::fs::{self, File};
use std::io::Write;

#[test]
fn analyses_and_spans_share_the_first_read_of_each_spelling() {
    let dir = Scratch::new("census-read");
    let mut store = Store::new(&dir.0);
    let path = val("a.rs");
    let alias = val("./a.rs");
    assert_eq!(store.text(&path).unwrap(), None);
    let file = dir.0.join("a.rs");
    File::create_new(&file)
        .unwrap()
        .write_all(b"fn live() {}")
        .unwrap();
    assert_eq!(store.text(&alias).unwrap(), Some("fn live() {}"));
    assert_eq!(store.text(&path).unwrap(), None);
    fs::remove_file(file).unwrap();
    assert!(!store.parsed(&Text::from("./a.rs")));
    let spans = store.spans(&alias).unwrap();
    assert_eq!(spans[0].name, "live");
    let first = spans.as_ptr();
    assert!(store.parsed(&Text::from("./a.rs")));
    assert_eq!(store.spans(&alias).unwrap().as_ptr(), first);
}

#[test]
fn repeated_globs_keep_the_listing_of_the_first_call() {
    let dir = Scratch::new("census-list");
    let mut store = Store::new(&dir.0);
    let glob = val("*.rs");
    assert!(
        store
            .globbed(std::slice::from_ref(&glob))
            .unwrap()
            .is_empty()
    );
    File::create_new(dir.0.join("a.rs")).unwrap();
    assert_eq!(
        store.globbed(&[glob.clone(), glob.clone()]).unwrap(),
        [Text::from("a.rs"), Text::from("a.rs")]
    );
    assert!(store.globbed(&[glob]).unwrap().is_empty());
}

#[test]
fn a_private_word_is_visible_to_the_declaring_modules_descendants() {
    let mut store = Store::new(&top());
    let path = |name: &str| Text::from(format!("crates/kestrike/src/storage/{name}"));
    let closing = path("closing.rs");
    assert_eq!(
        store.visible(&closing, "    ").unwrap(),
        std::slice::from_ref(&closing)
    );
    let volume = store.visible(&path("volume/mod.rs"), "    ").unwrap();
    assert!(volume.contains(&path("volume/mod.rs")));
    assert!(volume.contains(&path("volume/attach.rs")));
    assert!(!volume.contains(&closing));
    let device = store.visible(&path("device/mod.rs"), "    ").unwrap();
    assert!(device.contains(&path("device/spdk/mod.rs")));
    assert!(device.iter().all(|p| p.starts_with(&path("device/"))));
    let parent = store
        .visible(&path("volume/mod.rs"), "    pub(super) ")
        .unwrap();
    assert!(parent.contains(&closing));
    let native = Text::from("crates/kestrike/src/native/env.rs");
    assert!(!parent.contains(&native));
    assert!(
        store
            .visible(&path("volume/mod.rs"), "    pub(crate) ")
            .unwrap()
            .contains(&native)
    );
}
