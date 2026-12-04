use super::{HASH, Repo, TOOL, summary};

#[test]
fn a_tree_with_no_manifest_is_judged_by_its_paths() {
    let repo = Repo::new("no-manifest");
    repo.git(&["rm", "-q", "--", "Cargo.toml", "crates/demo/Cargo.toml"]);
    repo.git(&["commit", "-q", "-m", "no manifest"]);
    repo.commit(&[("crates/late/benches/hot.rs", "\n")]);
    repo.refused(&["benches-path:crates/late/benches/hot.rs lies under a benches directory"]);
}

#[test]
fn a_byte_that_is_no_utf8_prints_escaped_in_a_quoted_path_that_sorts_by_its_surrogate() {
    let repo = Repo::new("bytes");
    repo.commit_bytes(&[
        (b"bad\xff.folded", b"\n"),
        (b"benches/\xff.rs", b"\n"),
        ("benches/\u{1f600}.rs".as_bytes(), b"\n"),
    ]);
    repo.refused(&[
        "benches-path:'benches/\\udcff.rs' lies under a benches directory",
        "benches-path:benches/\u{1f600}.rs lies under a benches directory",
        "profile-output:'bad\\udcff.folded' is named as folded stacks",
    ]);
}

#[test]
fn a_unit_separator_spaces_an_attribute_line_that_git_grep_selects() {
    let repo = Repo::new("separator");
    let hot = format!("{HASH}\u{1f}[bench]\nfn hot() {{}}\n");
    let gated = format!("{HASH}![feature(\u{1f}test)]\n");
    repo.commit(&[
        ("crates/demo/src/hot.rs", &hot),
        ("crates/demo/src/gated.rs", &gated),
    ]);
    repo.refused(&[
        "bench-line:crates/demo/src/gated.rs line 1 holds #![feature(test)]",
        "bench-line:crates/demo/src/hot.rs line 1 holds #[bench]",
    ]);
}

#[test]
fn an_annotated_tag_is_scanned_as_its_commit_and_a_negated_head_gives_no_verdict() {
    let repo = Repo::new("tag");
    let commit = repo.commit(&[("a.folded", "\n")]);
    repo.git(&["tag", "-a", "-m", "tagged", "v1"]);
    assert_ne!(repo.git(&["rev-parse", "v1"]), commit);
    let run = repo.scan(&["--head", "v1"]);
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr),
        (
            Some(1),
            "refuses profile-output:a.folded is named as folded stacks\n",
            summary(&commit, 1)
        )
    );
    let run = repo.scan(&["--head", "^HEAD"]);
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr),
        (
            Some(2),
            "",
            format!(
                "{TOOL}: git ls-tree -r -z --full-tree ^{commit}: fatal: Not a valid object name \
                 ^{commit}\n"
            )
        )
    );
}
