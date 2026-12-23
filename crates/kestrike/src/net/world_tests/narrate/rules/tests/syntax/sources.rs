//! The corpus filter retains `*_tests.rs` harness files when their paths
//! contain no `/tests/` segment.

use std::path::Path;

pub(in super::super) fn read() -> Vec<(String, String)> {
    read_within(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"))
}

/// `read_within` returns Rust sources sorted by their paths relative to
/// `root`.
///
/// # Panics
///
/// `read_within` panics if metadata lookup fails, `root` has a file type
/// other than directory (including a symbolic link), or
/// `crate::oracle::guard_tests::sources` panics while walking `root`.
pub(in super::super) fn read_within(root: &Path) -> Vec<(String, String)> {
    let kind = std::fs::symlink_metadata(root).unwrap().file_type();
    assert!(!kind.is_symlink(), "{}: a symbolic link", root.display());
    assert!(kind.is_dir(), "{}: no directory", root.display());
    let mut paths = Vec::new();
    crate::oracle::guard_tests::sources(root, root, &mut paths);
    paths.sort_unstable_by(|(a, _), (b, _)| a.cmp(b));
    paths
}

pub(super) fn excluded(path: &str) -> bool {
    path == "tests.rs"
        || path.ends_with("/tests.rs")
        || path.starts_with("tests/")
        || path.contains("/tests/")
}
