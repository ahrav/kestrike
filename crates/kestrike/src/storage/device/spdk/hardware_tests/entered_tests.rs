//! What the arguments of `kestrike-measure` enter, as [`entered`] decides it for the program: the line and the
//! status for arguments that are no one word it enters, and the reader or the cell that each word enters.

use std::ffi::OsString;

use super::cell::subcommands::Subcommand;
use super::{Entered, entered, siblings};

/// `kestrike-measure` with no subcommand, and with `--help`, enters nothing: [`entered`], which `measure`
/// asks, gives the line this case states and the status 2. Typed as the one word behind the program's name,
/// `siblings` enters the reader of pairs and no other word of the line does, `siblings-acts` enters the reader
/// of acts and no other word does, and the other words of the line enter the cell and are the words of its
/// table, in the table's order. A word the case tries is taken, by a reader or by the cell, exactly where the
/// line names it.
///
/// The words the case tries are the line's, the cell's table's and the two readers' own, which are the
/// constants their entry functions compare the argument with, and each of those with one letter more and with
/// its last letter gone. The case tries no other word.
///
/// Among the words tried, the case rejects an `entered` whose two readers' answers are exchanged, a line that
/// leaves out a word an entry takes, a line one of whose words enters nothing, and an entry that takes a word
/// by its opening letters. A further variant of [`Entered`] requires another match arm.
#[test]
fn siblings_enters_the_reader_of_pairs_siblings_acts_the_reader_of_acts_and_a_word_is_taken_only_where_the_line_names_it()
 {
    const LINE: &str = "kestrike-measure: give one subcommand of measure, merge, owner, start, stop, fill, \
                        check, kinds-measure, kinds-owner, kinds-start, kinds-stop, kinds-prepare, siblings, \
                        siblings-acts";
    let given = |words: &[&str]| {
        let words: Vec<_> = words.iter().map(OsString::from).collect();
        words.into_iter()
    };
    let listed = Entered::Listed(LINE.to_owned(), 2);
    assert_eq!(entered(|| given(&["/x/kestrike-measure"])), listed);
    let typed = |word: &str| entered(|| given(&["/x/kestrike-measure", word]));
    assert_eq!(typed("--help"), listed, "--help");
    let words = LINE.strip_prefix("kestrike-measure: give one subcommand of ");
    let words: Vec<&str> = words.expect("the line's opening").split(", ").collect();
    let (mut pairs, mut acts, mut cell) = (Vec::new(), Vec::new(), Vec::new());
    for word in &words {
        match typed(word) {
            Entered::Siblings => pairs.push(*word),
            Entered::Acts => acts.push(*word),
            Entered::Cell => cell.push(*word),
            Entered::Listed(..) => panic!("{word}, a word of the line, enters nothing"),
        }
    }
    assert_eq!(pairs, ["siblings"], "the reader of pairs");
    assert_eq!(acts, ["siblings-acts"], "the reader of acts");
    let table: Vec<&str> = Subcommand::ALL.iter().map(|sub| sub.word()).collect();
    assert_eq!(cell, table, "the cell");
    let own = table
        .into_iter()
        .chain([siblings::WORD, siblings::ACTS_WORD]);
    let mut tried: Vec<String> = words
        .iter()
        .copied()
        .chain(own)
        .map(str::to_owned)
        .collect();
    for word in tried.clone() {
        tried.extend([format!("{word}s"), word[..word.len() - 1].to_owned()]);
    }
    for word in &tried {
        let taken = typed(word) != listed;
        let named = words.contains(&word.as_str());
        assert_eq!(
            taken, named,
            "{word} is taken: {taken}; the line names it: {named}"
        );
    }
}
