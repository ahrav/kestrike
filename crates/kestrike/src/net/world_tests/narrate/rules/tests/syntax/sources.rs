//! The corpus filter retains `*_tests.rs` harness files when their paths
//! contain no `/tests/` segment.

pub(in super::super) fn read() -> Vec<(String, String)> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut paths = Vec::new();
    crate::oracle::guard_tests::sources(&root, &root, &mut paths);
    paths.sort_unstable_by(|(a, _), (b, _)| a.cmp(b));
    paths
}

pub(super) fn excluded(path: &str) -> bool {
    path == "tests.rs"
        || path.ends_with("/tests.rs")
        || path.starts_with("tests/")
        || path.contains("/tests/")
}
