//! The two scans that [`super::prune`] starts on each line and each model text, held to the patterns that state
//! them.

use std::ops::Range;

use super::{quoted, words};
use crate::classes;
use crate::python;

/// Every text of up to six characters of [`ALPHABET`], 597,871 in all, gives the words and the strings and
/// comments that the two patterns find in it, in order. The alphabet holds each character that a rule of either
/// scan names, a digit, which continues a word and opens none, and a letter outside ASCII, which does the same.
/// The case rejects a word that a digit or a non-ASCII letter opens, a non-ASCII letter that ends a word, a
/// block comment closed by the `*` that opens it, as in `/*/`, and an opening without an end that is passed over.
#[test]
fn the_scans_of_a_model_match_their_patterns_on_each_short_text() {
    const ALPHABET: [char; 9] = ['"', '/', '*', '\n', 'a', '_', '1', '\u{e9}', ' '];
    let word = classes::compiled(&format!("[A-Za-z_]{}*", *python::WORD));
    let span = classes::compiled(r#"(?s)"[^"]*"|//[^\n]*|/\*.*?\*/|"|/\*"#);
    let mut texts = vec![String::new()];
    let mut from = 0;
    for _ in 0..6 {
        let longer: Vec<String> = texts[from..]
            .iter()
            .flat_map(|text| ALPHABET.map(|c| format!("{text}{c}")))
            .collect();
        from = texts.len();
        texts.extend(longer);
    }
    assert_eq!(texts.len(), 597_871);
    for text in &texts {
        let stated: Vec<&str> = word.find_iter(text).map(|found| found.as_str()).collect();
        assert_eq!(
            words(text).collect::<Vec<_>>(),
            stated,
            "the words of {text:?}"
        );
        let stated: Vec<Range<usize>> = span.find_iter(text).map(|found| found.range()).collect();
        let mut scanned = Vec::new();
        while let Some(found) = quoted(
            text,
            scanned.last().map_or(0, |last: &Range<usize>| last.end),
        ) {
            scanned.push(found);
        }
        assert_eq!(scanned, stated, "the strings and comments of {text:?}");
    }
}
