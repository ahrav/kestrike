use std::collections::BTreeSet;
use std::path::Path;

use super::{listed, walked};
use crate::json::Text;
use crate::paths::tests::Scratch;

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
    let entry = Text::from("deep");
    let mut found = BTreeSet::new();
    walked(&top, &entry, 0, &mut found).expect("992 levels walk");
    let name = format!("deep{}/f", "/a".repeat(992));
    assert_eq!(
        found.into_iter().collect::<Vec<Text>>(),
        [Text::from(name.as_str())]
    );
    std::os::unix::fs::symlink("/", deepest.join("l")).expect("a link to a directory");
    let refused = walked(&top, &entry, 0, &mut BTreeSet::new()).expect_err("a directory there");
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
    walked(&top, &entry, 0, &mut found).expect("a link at level 991 is a file of the walk");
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

/// Each position is the one in the `UnicodeEncodeError` of `os.lstat(Path(root) / path)` under
/// Python 3.9.25 and UTF-8, the codec of this executable, which refuses U+D800.
#[test]
fn below_counts_the_root_s_text_in_the_position_of_a_path_the_codec_refuses() {
    use super::below;

    let path = Text::from_code_points([0x74, 0x2f, 0xd800]).expect("a lone surrogate");
    let refused = |root: &str| {
        let refusal = below(Path::new(root), &path).expect_err("a path without bytes");
        refusal.line().to_string()
    };
    let words = |position: usize| {
        format!(
            "validate_contract: the check itself failed and decided nothing: \
             UnicodeEncodeError: 'utf-8' codec can't encode character '\\ud800' in position \
             {position}: surrogates not allowed"
        )
    };
    for (root, position) in [
        (".", 2),
        ("tree", 7),
        ("../tree", 10),
        ("/", 3),
        ("//", 4),
        ("r\u{e9}", 5),
    ] {
        assert_eq!(refused(root), words(position), "{root}");
    }
    let plain = below(Path::new("tree"), &Text::from("t/a")).expect("a path with bytes");
    assert_eq!(plain, Path::new("tree/t/a"));
}
