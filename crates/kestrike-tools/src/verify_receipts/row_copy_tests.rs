//! The scratch copy's unit cases: the one-line change of a mutant.

use super::row_copy::mutated;

/// A mutant's old text is replaced where it starts at exactly one place of the file's text. An
/// old text that starts nowhere, at two places, at two places that overlap, or that is empty
/// gives the count of its places and no text.
#[test]
fn a_mutant_line_is_applied_where_its_old_text_stands_exactly_once() {
    let text = "let a = step(1);\nlet b = step(2);\n";
    assert_eq!(
        mutated(text, "step(2)", "step(3)").as_deref(),
        Ok("let a = step(1);\nlet b = step(3);\n")
    );
    assert_eq!(
        mutated(text, "step(1);\nlet b", "x").as_deref(),
        Ok("let a = x = step(2);\n")
    );
    assert_eq!(
        mutated("é = 1; ü = 2;", "ü = 2", "ü = 3").as_deref(),
        Ok("é = 1; ü = 3;")
    );
    for (text, old, count) in [
        (text, "step(4)", 0),
        (text, "step(", 2),
        (text, "", 0),
        ("", "", 0),
        ("", "a", 0),
        ("aaa", "aa", 2),
        ("abab ab", "ab", 3),
    ] {
        assert_eq!(mutated(text, old, "new"), Err(count), "{old:?} in {text:?}");
    }
}
