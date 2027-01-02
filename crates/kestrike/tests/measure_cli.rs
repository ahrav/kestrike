//! The built `kestrike-measure` names every word it enters in its one line, and enters each of its two readers by
//! that reader's own word.
//!
//! The cases start the program through `CARGO_BIN_EXE_kestrike-measure`, which Cargo gives where the feature
//! `measure` builds the binary, so a build without the feature holds no case of this target and its run reads
//! `0 passed`. No lane and no hook builds a test under the feature, so a green check says nothing of these
//! cases. They run by
//!
//! ```text
//! cargo test -p kestrike --features measure --test measure_cli
//! ```
//!
//! No start needs a device or a saved file. A start with no word and a start with `--help` enter nothing, and a
//! start with a reader's word ends at that reader's first line where the variable that names its file is unset.
//!
//! Each expected word is read from the source that owns it: the cell's table of subcommands and the opening of
//! its line from the cell, and each reader's word and variable from the constants its entry compares and reads.
//! The order is the program's: the cell's words as its table states them, then the reader of pairs, then the
//! reader of acts.
#![cfg(all(feature = "measure", target_os = "linux", target_pointer_width = "64"))]

use std::process::{Command, Output, Stdio};

const CELL: &str = include_str!("../src/storage/device/spdk/hardware_tests/cell/subcommands.rs");
const PAIRS: &str = include_str!("../src/storage/device/spdk/hardware_tests/siblings/judge.rs");
const ACTS: &str = include_str!("../src/storage/device/spdk/hardware_tests/siblings/verdict.rs");

/// The status the program ends a list and a reader's usage with, as the decision on the line and each reader's
/// usage text state it.
const LISTED: i32 = 2;

/// The one line of `source` that opens with `ahead` and ends with `behind`, less both and the spaces around it.
fn one(source: &'static str, ahead: &str, behind: &str) -> &'static str {
    let own = |line: &'static str| line.trim().strip_prefix(ahead)?.strip_suffix(behind);
    let mut lines = source.lines().filter_map(own);
    let one = lines
        .next()
        .unwrap_or_else(|| panic!("a line opens with `{ahead}`"));
    assert_eq!(lines.next(), None, "one line opens with `{ahead}`");
    one
}

/// The text of the constant `name` of `source`.
fn constant(source: &'static str, name: &str) -> &'static str {
    one(
        source,
        &format!("pub(crate) const {name}: &str = \""),
        "\";",
    )
}

/// The line the program prints where it enters nothing: the cell's opening and the word of each subcommand of
/// the cell's table, in the table's order, and behind them the word of the reader of pairs and of the reader
/// of acts.
fn line() -> String {
    let table = CELL.split_once("pub(crate) const ALL: [Self; ");
    let table = table.and_then(|(_, behind)| behind.split_once("];"));
    let (table, _) = table.expect("the cell's table of subcommands");
    let named = |line: &'static str| line.trim().strip_prefix("Self::")?.strip_suffix(',');
    let word = |name| one(CELL, &format!("Self::{name} => \""), "\",");
    let mut words: Vec<&str> = table.lines().filter_map(named).map(word).collect();
    assert!(!words.is_empty(), "the cell's table names a subcommand");
    words.extend([constant(PAIRS, "WORD"), constant(ACTS, "WORD")]);
    let opening = one(CELL, "\"kestrike-measure: ", "{}\",");
    format!("kestrike-measure: {opening}{}", words.join(", "))
}

/// The end of the built program started with `words` and no variable.
fn started(words: &[&str]) -> Output {
    let mut program = Command::new(env!("CARGO_BIN_EXE_kestrike-measure"));
    program.env_clear().args(words).stdin(Stdio::null());
    program.output().expect("kestrike-measure starts")
}

/// Started with no word, and with `--help`, the built program writes nothing on standard output, the whole line
/// of [`line`] on standard error and exits 2, with no device.
///
/// The case rejects a program that lists the cell's words alone, which leaves out the two readers' words, and
/// one that ends its list with another status, which `measure-host run` refuses.
#[test]
fn the_built_program_with_no_word_lists_every_word_it_enters_on_standard_error_and_exits_2() {
    let listed = format!("{}\n", line());
    for words in [&[][..], &["--help"]] {
        let ended = started(words);
        assert_eq!(ended.status.code(), Some(LISTED), "{words:?}: the status");
        let printed = String::from_utf8_lossy(&ended.stdout);
        assert_eq!(printed, "", "{words:?}: standard output");
        let said = String::from_utf8_lossy(&ended.stderr);
        assert_eq!(said, listed, "{words:?}: standard error");
    }
}

/// Started with a reader's word and that reader's variable unset, the built program ends in that reader: its
/// first line on standard error names the reader's own word and variable, it writes nothing on standard output
/// and exits 2, with no device and no file read.
///
/// The case rejects a program whose two readers' arms are exchanged: the word of one then ends at the first
/// line of the other.
#[test]
fn the_built_program_enters_each_reader_by_that_reader_s_own_word() {
    for (reader, variable) in [(PAIRS, "PAIRS"), (ACTS, "RECORD")] {
        let (word, variable) = (constant(reader, "WORD"), constant(reader, variable));
        let ended = started(&[word]);
        let said = String::from_utf8_lossy(&ended.stderr);
        let first = said.lines().next().unwrap_or_default();
        let own = format!("{word}: {variable} is unset");
        assert_eq!(first, own, "{word}: the first line of {said:?}");
        assert_eq!(ended.status.code(), Some(LISTED), "{word}: the status");
        let printed = String::from_utf8_lossy(&ended.stdout);
        assert_eq!(printed, "", "{word}: standard output");
    }
}
