//! Reads a definition as the tokens TLC reads, without its comments and the blanks between two tokens, and
//! with its junction lists in brackets.
//!
//! TLA+ gives a column a meaning in one place, the lists of conjuncts and of disjuncts. A `/\` or a `\/`
//! where an expression may begin opens a list at its own column. The same operator at that column begins
//! the list's next item, and every other token at that column or left of it ends the list. A token that
//! no item can hold ends the list at any column, as the `)` of the bracket around the list does and the
//! `THEN` behind it. [`laid_out`] writes `⟦` and `⟧` around each item, so two layouts of the same tokens
//! give the same text where their lists hold the same items, and different texts where they do not.
//!
//! The tokens are the longest ones, as TLA+ takes them, so a blank inside `/\` or `<<` changes the text and
//! a blank beside one does not. Columns count as SANY, the parser that TLC reads a module with, counts
//! them: in UTF-16 code units, with a tab that runs to the next multiple of eight.

use std::cmp::Reverse;
use std::sync::LazyLock;

use regex::Regex;

use super::definitions::{STRING_LITERAL, name_start};
use super::uncommented;
use crate::classes::{NONSPACE, compiled};
use crate::python::{WORD, is_word};

/// The names that a backslash makes an operator.
const NAMED: &str = "A AA E EE X approx asymp bigcirc bullet cap cdot circ cong cup div doteq equiv geq gg \
                     in intersect land leq ll lnot lor neg notin o odot ominus oplus oslash otimes prec \
                     preceq propto sim simeq sqcap sqcup sqsubset sqsubseteq sqsupset sqsupseteq star \
                     subset subseteq succ succeq supset supseteq times union uplus wr";

/// The operators and the brackets of two or more signs.
const SIGNS: &str = r"-+-> -|- (\X) (+) (-) (.) (/) <=> ::= ... |-> >>_ /\ \/ ]_ ⟩_ << >> -> <- :: == ^+ ^*
                      ^# -. [] <> // /= ~> => =< =| ## ^^ -- -| ** ++ <: <= >= .. || |- |= && $$ ?? %% @@
                      !! :> :=";

/// The words that end no expression. Every other word, a number included, can end one.
const KEYWORDS: [&str; 19] = [
    "CASE",
    "CHOOSE",
    "DOMAIN",
    "ELSE",
    "ENABLED",
    "EXCEPT",
    "IF",
    "IN",
    "INSTANCE",
    "LAMBDA",
    "LET",
    "RECURSIVE",
    "SF_",
    "SUBSET",
    "THEN",
    "UNCHANGED",
    "UNION",
    "WF_",
    "WITH",
];

/// Tries a string, a number in base 2, 8 or 16, a fairness operator ahead of its subscript, a word, an
/// operator and any other code point, in this order.
static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    let named = NAMED.split_whitespace().map(|name| format!(r"\{name}"));
    let mut operators: Vec<String> = named
        .chain(SIGNS.split_whitespace().map(str::to_owned))
        .collect();
    operators.sort_by_key(|operator| Reverse(operator.len()));
    let operators: Vec<String> = operators.iter().map(|one| regex::escape(one)).collect();
    compiled(&format!(
        r"{STRING_LITERAL}|\\[bB][01]+|\\[oO][0-7]+|\\[hH][0-9A-Fa-f]+|[WS]F_|{}+|{}|{NONSPACE}",
        *WORD,
        operators.join("|")
    ))
});

/// Whether an expression can end at `word`, so that a `/\` behind it is an operator and opens no list. A
/// word behind a backslash that names no operator is a number.
fn ends(word: &str) -> bool {
    match word {
        ")" | "]" | "}" | ">>" | "⟩" | "'" | "^+" | "^*" | "^#" | "@" => true,
        _ => match word.strip_prefix('\\') {
            Some(name) => {
                name.starts_with(is_word) && !NAMED.split_whitespace().any(|one| one == name)
            }
            None => word.starts_with('"') || value(word),
        },
    }
}

/// A name or a number, and no keyword.
fn value(word: &str) -> bool {
    word.starts_with(is_word) && !KEYWORDS.contains(&word)
}

/// What stands open ahead of a token.
enum Open {
    /// A junction list, by the column of its operators.
    List { column: usize, disjuncts: bool },
    /// The arms of a `CASE`, which end with what they stand in.
    Arms,
    /// The guard of an arm, which its `->` ends.
    Guard,
    /// The names of a quantifier, a `CHOOSE` or a `LAMBDA`, which its `:` ends.
    Names,
    /// A bracket, or the span between two of the words `IF`, `THEN` and `ELSE` or `LET` and `IN`.
    Pair,
}

/// The text of the tokens read so far, and what they leave open.
#[derive(Default)]
struct Layout {
    open: Vec<Open>,
    text: String,
}

impl Layout {
    /// The entries above the innermost one that a token of its own ends.
    fn inner(&self) -> usize {
        let held = |open: &Open| !matches!(open, Open::List { .. } | Open::Arms);
        self.open.iter().rposition(held).map_or(0, |at| at + 1)
    }

    /// Ends each entry from `at` on, and with each list its last item.
    fn end(&mut self, at: usize) {
        for open in self.open.drain(at..) {
            if matches!(open, Open::List { .. }) {
                self.text.push('⟧');
            }
        }
    }

    /// Reads the token `word` at `column`. `ended` is whether an expression can end at the token ahead.
    fn read(&mut self, word: &str, column: usize, ended: bool) {
        let bullet = match word {
            "/\\" | "∧" => Some(false),
            "\\/" | "∨" => Some(true),
            _ => None,
        };
        let inner = self.inner();
        let reached = |open: &Open| matches!(open, Open::List { column: at, .. } if column <= *at);
        let mut next = false;
        if let Some(at) = self.open[inner..].iter().position(reached) {
            let at = inner + at;
            next = matches!(self.open[at], Open::List { column: at, disjuncts }
                if column == at && bullet == Some(disjuncts));
            self.end(at + usize::from(next));
        }
        let holder = inner.checked_sub(1).map(|at| &self.open[at]);
        match word {
            ")" | "]" | "]_" | "}" | ">>" | ">>_" | "⟩" | "⟩_" | "THEN" | "ELSE" | "IN" => {
                self.end(inner.saturating_sub(1));
            }
            ":" if matches!(holder, Some(Open::Names)) => self.end(inner - 1),
            "->" | "→" if matches!(holder, Some(Open::Guard)) => self.end(inner - 1),
            "[]" | "□" if ended => {
                let arms = |open: &Open| matches!(open, Open::Arms);
                if let Some(at) = self.open[inner..].iter().rposition(arms) {
                    self.end(inner + at + 1);
                    self.open.push(Open::Guard);
                }
            }
            ":" | "," => self.end(inner),
            _ if ended && value(word) => self.end(inner),
            _ => {}
        }
        if next {
            self.text.push_str("⟧⟦");
        } else if let Some(disjuncts) = bullet.filter(|_| !ended) {
            self.open.push(Open::List { column, disjuncts });
            self.text.push('⟦');
        }
        if !self.text.is_empty() {
            self.text.push(' ');
        }
        self.text.push_str(word);
        match word {
            "(" | "[" | "{" | "<<" | "⟨" | "IF" | "THEN" | "LET" => self.open.push(Open::Pair),
            r"\A" | r"\AA" | r"\E" | r"\EE" | "∀" | "∃" | "CHOOSE" | "LAMBDA" => {
                self.open.push(Open::Names);
            }
            "CASE" => self.open.extend([Open::Arms, Open::Guard]),
            _ => {}
        }
    }
}

/// The text of `source`, one definition with its comments, and each name that the definition refers to. A
/// field behind a `.` and a field that a record or a set of records names is no such name, and neither is a
/// name that belongs to an instance: one behind a `!`, one that its `WITH` gives a value and its module's.
pub(super) fn laid_out(source: &str) -> (String, Vec<String>) {
    let text = uncommented(source);
    let mut columns = source.chars().scan(0, |next, c| {
        let column = *next;
        *next = match c {
            '\n' => 0,
            '\t' => (column / 8 + 1) * 8,
            _ => column + c.len_utf16(),
        };
        Some(column)
    });
    let mut layout = Layout::default();
    let mut tokens = Vec::new();
    let (mut at, mut ended) = (0, false);
    for token in TOKEN.find_iter(&text) {
        let word = token.as_str();
        let column = columns
            .nth(text[at..token.start()].chars().count())
            .expect("a text without its comments keeps its count of code points");
        at = token.start() + word.chars().next().map_or(0, char::len_utf8);
        layout.read(word, column, ended);
        ended = ends(word);
        tokens.push(word);
    }
    layout.end(0);
    let foreign = |at: usize| {
        let ahead = at.checked_sub(1).map_or("", |at| tokens[at]);
        let behind = tokens.get(at + 1).copied().unwrap_or_default();
        matches!(ahead, "." | "!" | "INSTANCE")
            || matches!(behind, "<-" | "←")
            || (matches!(ahead, "[" | ",") && matches!(behind, "|->" | "↦" | ":"))
    };
    let names = (0..tokens.len())
        .filter(|&at| name_start(tokens[at]) && !foreign(at))
        .map(|at| tokens[at].to_owned())
        .collect();
    (layout.text, names)
}

#[cfg(test)]
#[path = "reading_tests.rs"]
mod tests;
