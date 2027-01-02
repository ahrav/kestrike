//! Outside test sources, a file under `crates/*/src` names `DeviceKind` only
//! under `bind/`, `storage/device/` or `bin/kestrike-bind.rs` of the
//! `kestrike` crate. The check reads each file that a binary takes from
//! outside those trees by a followed `path` attribute
//! (`clients_closed_tests::reached`) as a source outside the listed paths.
//! It reads tokens from the oracle's tokenizer, so a name inside a comment
//! or a string literal yields no token. It skips `tests.rs`, files ending
//! in `_tests.rs` and directories ending in `_tests`.
//!
//! The case that judges the checkout holds `ONE_TREE` of the closed-clients
//! guard from its first statement to its end: its call of `reached` can be
//! the test process's first, which reads that guard's map of the
//! workspace's sources, and the lock bounds how many copies of those
//! sources its holders keep at once in the test process, whose peak resident memory
//! the workspace lane holds to `LIBRARY_PEAK_MIB` of `scripts/rust-lane.sh`,
//! to the copies of one case. The lock's doc names the two cases that hold
//! a copy with no lock.

use std::sync::PoisonError;

use crate::clients_closed_tests::{ONE_TREE, REACHED, reached, reached_outside, reaching};
use crate::oracle::guard_tests::{test_source, tokens, workspace};

const LISTED: [&str; 2] = [
    "crates/kestrike/src/bind/",
    "crates/kestrike/src/storage/device/",
];

const BINARY: &str = "crates/kestrike/src/bin/kestrike-bind.rs";

const KIND: &str = "DeviceKind";

fn findings<'a>(tree: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<String> {
    let mut found: Vec<String> = tree
        .into_iter()
        .filter(|(path, text)| {
            !test_source(path)
                && *path != BINARY
                && !LISTED.iter().any(|listed| path.starts_with(listed))
                && text.contains(KIND)
                && tokens(text).contains(&KIND)
        })
        .map(|(path, _)| format!("{path} names {KIND} outside the listed paths"))
        .collect();
    found.sort();
    found
}

/// The check's findings over the workspace's `src` trees and `outside`, the
/// files that a binary takes from outside them.
fn checked(outside: &[(String, String)]) -> Vec<String> {
    let tree = workspace().iter().chain(outside);
    findings(tree.map(|(path, text)| (path.as_str(), text.as_str())))
}

/// `planted` checks the workspace snapshot using `text` as the sole source at `path`.
fn planted(path: &str, text: &str) -> Vec<String> {
    let tree = workspace()
        .iter()
        .filter(|(held, _)| held != path)
        .map(|(held, source)| (held.as_str(), source.as_str()));
    findings(tree.chain([(path, text)]))
}

#[test]
fn device_kind_is_named_only_under_bind_storage_device_and_the_bind_binary() {
    let _one = ONE_TREE.lock().unwrap_or_else(PoisonError::into_inner);
    let tree = workspace();
    assert_eq!(checked(reached()), Vec::<String>::new());
    for judged in [
        "crates/kestrike/src/index/",
        "crates/kestrike/src/storage/record/",
        "crates/kestrike/src/storage/volume/",
    ] {
        assert!(
            tree.iter()
                .any(|(path, _)| path.starts_with(judged) && !test_source(path)),
            "the check reads the sources under {judged}"
        );
    }
    assert!(
        tree.iter()
            .any(|(path, text)| path.starts_with(LISTED[0]) && tokens(text).contains(&KIND)),
        "the check reads the kind's own module"
    );
    assert!(
        tree.iter()
            .any(|(path, _)| !path.starts_with("crates/kestrike/")),
        "the check reads the sources of the other crates"
    );
}

#[test]
fn a_planted_device_kind_under_index_fails_the_check_by_name_and_passes_under_a_listed_path() {
    let text = "use crate::bind::DeviceKind;\n\npub(crate) fn kind() -> DeviceKind {\n    DeviceKind::Ebs\n}\n";
    let index = "crates/kestrike/src/index/planted_kind.rs";
    for unlisted in [
        index,
        "crates/kestrike/src/storage/planted_kind.rs",
        "crates/kestrike/src/storage/volume/planted_kind.rs",
        "crates/kestrike/src/bin/kestrike-bind.rs.planted.rs",
        "crates/kestrike/src/bin/kestrike-bind-planted.rs",
        "crates/kestrike-tools/src/planted_kind.rs",
        "crates/kestrike/src/index/contests.rs",
        "crates/kestrike/src/index/tests_planted.rs",
        "crates/kestrike/src/index/planted_tests.rs.rs",
        "crates/kestrike/src/index/protests/kind.rs",
    ] {
        assert_eq!(
            planted(unlisted, text),
            [format!(
                "{unlisted} names DeviceKind outside the listed paths"
            )]
        );
    }
    assert_eq!(
        planted(index, "pub(crate) fn kind() -> r#DeviceKind { todo!() }"),
        [format!("{index} names DeviceKind outside the listed paths")],
        "a raw identifier names the kind"
    );
    assert_eq!(
        checked(&reached_outside(&reaching(text))),
        [format!(
            "{REACHED} names DeviceKind outside the listed paths"
        )],
        "a file that a binary takes from outside `src`, which a check of the `src` trees alone passes"
    );
    for listed in [
        "crates/kestrike/src/bind/planted_kind.rs",
        "crates/kestrike/src/storage/device/planted_kind.rs",
        "crates/kestrike/src/bin/kestrike-bind.rs",
    ] {
        assert_eq!(planted(listed, text), Vec::<String>::new(), "{listed}");
    }
    for unjudged in [
        ("crates/kestrike/src/index/planted_kind_tests.rs", text),
        ("crates/kestrike/src/index/planted_tests/kind.rs", text),
        (index, "// DeviceKind\nconst NAME: &str = \"DeviceKind\";\n"),
    ] {
        assert_eq!(
            planted(unjudged.0, unjudged.1),
            Vec::<String>::new(),
            "{unjudged:?}"
        );
    }
}
