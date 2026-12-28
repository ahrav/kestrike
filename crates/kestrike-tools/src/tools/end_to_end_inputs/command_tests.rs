//! The case of the tool's words.

use std::ffi::OsString;
use std::path::Path;

use super::{USAGE, answer};
use crate::tools::json_field::document::Stop;

/// The help is the tool's one output for `-h` and `--help`, and it states the limit of the
/// build's unit. Every other word list than `check` alone ends at status 2 with the usage on
/// standard error and reads nothing of the top, which stands nowhere here: no word, a second
/// word behind `check`, and another word.
#[test]
fn the_help_is_printed_for_its_word_and_other_words_end_at_status_2_with_the_usage() {
    let top = Path::new("/a top that does not stand");
    let words = |words: &[&str]| -> Vec<OsString> { words.iter().map(OsString::from).collect() };
    for help in ["-h", "--help"] {
        assert_eq!(
            answer(top, &words(&[help]), &Vec::new()),
            Ok(format!("{USAGE}\n"))
        );
    }
    assert!(USAGE.contains("a declaration under a cfg that this build does not set"));
    for other in [
        &[][..],
        &["check", "check"][..],
        &["build"][..],
        &["check", "-h"][..],
    ] {
        assert_eq!(
            answer(top, &words(other), &Vec::new()),
            Err(Stop::exit(2, USAGE)),
            "{other:?}"
        );
    }
}
