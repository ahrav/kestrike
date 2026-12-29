//! The case of the tool's words.

use std::ffi::OsString;
use std::path::Path;

use super::answer;

/// The two lines the help opens with.
const OPENING: &str = "usage: end-to-end-inputs check\n       end-to-end-inputs -h\n";

/// What the help states, each phrase as a reader of the help needs it: the five refusals'
/// lines, the three statuses of a check with the status of a line that is not delivered, and
/// each thing a pass leaves unread.
const STATED: [&str; 18] = [
    "refused: an input under crates/kestrike/src: PATH",
    "refused: the input PATH is the same file as the candidate CANDIDATE",
    "refused: the binary target kestrike-end-to-end has its root at PATH, not at ROOT",
    "refused: a second binary, NAME, has its root at PATH",
    "refused: a second binary root outside crates/kestrike/src: NAME at PATH",
    "check refuses, with exit 1 and one line for each on standard output:",
    "check exits 2 with one line on standard error, and never 0",
    "Exit 2 with this text on standard error for other words.",
    "the exit status is 120",
    "A pass prints nothing and exits 0.",
    "  - the library.",
    "  - a declaration under a cfg that this build does not set.",
    "  - a copy.",
    "  - the measuring driver's eight files",
    "  - a file exchanged between the build and the reading of its place.",
    "  - a file that a procedural macro of the unit reads by itself",
    "  - a source that the program selects by a variable of the environment",
    "  - a host shaped against the check",
];

/// The phrases of [`STATED`] that `text` lacks, behind a first entry for a text that does not
/// open with [`OPENING`] or does not end with the help's last line.
fn lacking(text: &str) -> Vec<&'static str> {
    let framed = text.starts_with(OPENING) && text.ends_with("below target.\n");
    let unframed = (!framed).then_some("the opening or the last line");
    let absent = STATED.into_iter().filter(|phrase| !text.contains(phrase));
    unframed.into_iter().chain(absent).collect()
}

/// The help is the tool's one output for `-h` and `--help`: the two usage lines, each
/// refusal's line, the statuses and each thing a pass leaves unread, to the help's last line.
/// Every other word list than `check` alone ends at status 2 with nothing on standard output
/// and that text as whole lines on standard error, under no tool's name, and reads nothing of
/// the top, which stands nowhere here: no word, a second word behind `check`, and another
/// word. The phrases stand in this file, so a help cut down to one of them fails, and so does
/// an ending with another status or with its text on the other stream.
#[test]
fn the_help_is_printed_for_its_word_and_other_words_end_at_status_2_with_the_usage() {
    let top = Path::new("/a top that does not stand");
    let words = |words: &[&str]| -> Vec<OsString> { words.iter().map(OsString::from).collect() };
    for help in ["-h", "--help"] {
        let printed = answer(top, &words(&[help]), &Vec::new());
        let printed = printed.expect("the help is the tool's output");
        assert_eq!(lacking(&printed), Vec::<&str>::new(), "{help}");
    }
    for other in [
        &[][..],
        &["check", "check"][..],
        &["build"][..],
        &["check", "-h"][..],
    ] {
        let stop = answer(top, &words(other), &Vec::new());
        let stop = stop.expect_err("words outside the usage end the tool");
        assert_eq!(
            (stop.code, stop.stdout.as_str(), stop.named),
            (2, "", false),
            "{other:?}"
        );
        assert_eq!(lacking(&stop.stderr), Vec::<&str>::new(), "{other:?}");
    }
}
