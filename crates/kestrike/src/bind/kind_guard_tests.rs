//! Outside test sources, a file under `crates/*/src` names `DeviceKind` only
//! under `bind/`, `storage/device/` or `bin/kestrike-bind.rs` of the
//! `kestrike` crate. The check reads tokens from the oracle's tokenizer, so
//! a name inside a comment or a string literal yields no token. It skips
//! `tests.rs`, files ending in `_tests.rs` and directories ending in
//! `_tests`.

use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use crate::oracle::guard_tests::{sources, tokens};

const LISTED: [&str; 2] = [
    "crates/kestrike/src/bind/",
    "crates/kestrike/src/storage/device/",
];

const BINARY: &str = "crates/kestrike/src/bin/kestrike-bind.rs";

const KIND: &str = "DeviceKind";

/// `workspace` caches one snapshot per test process, pairing each `.rs` file under `crates/*/src` with its
/// workspace-relative path and contents.
pub(crate) fn workspace() -> &'static [(String, String)] {
    static FILES: OnceLock<Vec<(String, String)>> = OnceLock::new();
    FILES.get_or_init(|| {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let mut found = Vec::new();
        for entry in fs::read_dir(root.join("crates")).unwrap() {
            let src = entry.unwrap().path().join("src");
            if src.is_dir() {
                sources(&root, &src, &mut found);
            }
        }
        found.sort();
        found
    })
}

pub(crate) fn test_source(path: &str) -> bool {
    let mut parts = path.rsplit('/');
    let name = parts.next().unwrap_or_default();
    name == "tests.rs" || name.ends_with("_tests.rs") || parts.any(|dir| dir.ends_with("_tests"))
}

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
    let tree = workspace();
    let findings = findings(
        tree.iter()
            .map(|(path, text)| (path.as_str(), text.as_str())),
    );
    assert_eq!(findings, Vec::<String>::new());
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
