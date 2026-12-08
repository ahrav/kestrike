use std::collections::BTreeSet;

use super::{digest_of, listed, walked};
use crate::json::Text;
use crate::paths::tests::Scratch;

#[test]
fn digest_of_over_the_checkout_s_files_is_the_build_s_digest() {
    let top = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for library in ["chaos_harness", "chaos_judges"] {
        let read = |path: &str| std::fs::read(top.join(path)).ok();
        assert_eq!(
            digest_of(library, read).as_deref(),
            crate::judges::digest(library),
            "{library}"
        );
        assert_eq!(
            crate::judges::tree_digest(library, &top).ok().as_deref(),
            crate::judges::digest(library),
            "{library}"
        );
    }
    assert_eq!(digest_of("chaos_harness", |_| None), None);
}

#[test]
fn a_library_is_kept_where_frozen_paths_cover_each_of_its_hashed_files() {
    use crate::chaos_contract::tools::{PACKAGE, kept};
    for library in ["chaos_harness", "chaos_judges"] {
        let files = crate::judges::files(library).expect("the build lists the library");
        let every: Vec<Text> = files
            .iter()
            .map(|path| Text::from(format!("{PACKAGE}/{path}")))
            .collect();
        assert!(kept(library, &every), "{library}");
        assert!(!kept(library, &every[1..]), "{library}");
        assert!(!kept(library, &[]), "{library}");
    }
    assert!(!kept("chaos_contract", &[Text::from("crates/")]));
    assert!(kept("chaos_judges", &[Text::from("crates/")]));
}

#[test]
fn a_walk_ends_where_python_passes_its_recursion_limit() {
    let scratch = Scratch::new("chaos-contract-freeze");
    let top = scratch.0.join("deep");
    let mut deepest = top.clone();
    for _ in 0..992 {
        deepest.push("a");
    }
    std::fs::create_dir_all(&deepest).expect("992 directories below the entry");
    std::fs::write(deepest.join("f"), b"").expect("a file at the last level");
    let mut found = BTreeSet::new();
    walked(&top, b"deep", 0, &mut found).expect("992 levels walk");
    let name = format!("deep{}/f", "/a".repeat(992));
    assert_eq!(
        found.into_iter().collect::<Vec<Text>>(),
        [Text::from(name.as_str())]
    );
    std::os::unix::fs::symlink("/", deepest.join("l")).expect("a link to a directory");
    let refused = walked(&top, b"deep", 0, &mut BTreeSet::new()).expect_err("a directory there");
    assert_eq!(
        refused.line().to_string(),
        "validate_contract: the check itself failed and decided nothing: RecursionError: maximum \
         recursion depth exceeded while calling a Python object"
    );
    std::fs::remove_file(deepest.join("l")).expect("the link leaves");
    std::fs::remove_file(deepest.join("f")).expect("the file leaves");
    std::fs::remove_dir(&deepest).expect("the last level leaves");
    deepest.pop();
    std::os::unix::fs::symlink("/", deepest.join("l")).expect("a link to a directory");
    let mut found = BTreeSet::new();
    walked(&top, b"deep", 0, &mut found).expect("a link at level 991 is a file of the walk");
    assert_eq!(found.len(), 1);
}

#[test]
fn a_listing_record_reads_its_words_over_the_whole_record_and_refuses_fewer_than_three() {
    let read = |record: &str| {
        listed(&Text::from(record))
            .map(|(path, mode, id)| [path, mode, id].map(|text| text.to_string()))
    };
    assert_eq!(
        read("100644 blob abc\tpath with space").expect("a record"),
        ["path with space", "100644", "abc"].map(String::from)
    );
    assert_eq!(
        read("100644 blob\tx y").expect("a record whose path gives the third word"),
        ["x y", "100644", "x"].map(String::from)
    );
    let refused = read("100644\tx").expect_err("two words");
    assert_eq!(
        refused.line().to_string(),
        "validate_contract: the check itself failed and decided nothing: IndexError: list index out of range"
    );
}

#[test]
fn a_listing_record_cuts_its_path_at_the_first_tab_and_takes_three_words() {
    let read = |record: &str| {
        listed(&Text::from(record))
            .map(|(path, mode, id)| [path, mode, id].map(|text| text.to_string()))
    };
    assert_eq!(
        read("100644 blob abc\tdir\tname").expect("a path that holds a tab"),
        ["dir\tname", "100644", "abc"].map(String::from)
    );
    assert_eq!(
        read("100644 blob\tx").expect("three words"),
        ["x", "100644", "x"].map(String::from)
    );
}
