//! The digest of a definition of a model. It covers the definition and each definition of the same module that
//! it reaches by name, in the order of their names: the tokens of each, one a line, and an empty line behind it.
//! Comments and blanks are no tokens. TLA+ reads a list of conjuncts or disjuncts by the columns of its bullets, so
//! [`laid`] writes that nesting as marks of its own, and a list laid out anew in the same nesting keeps its digest.
//! [`Texts`] gives the statements of the Verus package their digests by the same rule.

use std::collections::{HashMap, HashSet};

use super::{Definitions, reached, uncommented};
use crate::python::{hexdigest, is_word};

/// The operators of more than one character, the longer ahead of a shorter that opens it. A word behind a `\` is
/// one token with it, and every other character but a blank is one by itself.
const OPERATORS: [&str; 47] = [
    "-+->", "<=>", "|->", "...", "::=", "=>", "==", "=<", "<=", ">=", "/=", "!=", "/\\", "\\/",
    "<<", ">>", "<-", "->", "..", "||", "&&", "++", "--", "**", "//", "^^", "??", "%%", "##", "$$",
    "@@", "!!", ":=", "::", ":>", "<:", "|-", "-|", "|=", "=|", "~>", "-.", "<>", "[]", "^+", "^*",
    "^#",
];

/// The reserved words of TLA+ behind which an expression begins.
const OPENERS: [&str; 15] = [
    "ASSUME",
    "CASE",
    "CHOOSE",
    "DOMAIN",
    "ELSE",
    "ENABLED",
    "EXCEPT",
    "IF",
    "IN",
    "LET",
    "SUBSET",
    "THEN",
    "UNCHANGED",
    "UNION",
    "WITH",
];

/// SANY counts a tab to the next multiple of eight columns.
const TAB: usize = 8;

pub(crate) struct Token<'a> {
    pub(crate) text: &'a str,
    column: usize,
}

/// The tokens of `text`, whose comments are blanked. A string literal is one token, and one that the text's end
/// leaves open runs to that end.
pub(crate) fn tokens<'a>(text: &'a str, operators: &[&str]) -> Vec<Token<'a>> {
    let (mut found, mut column) = (Vec::new(), 0);
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let length = match first {
            '\n' => {
                column = 0;
                rest = &rest[1..];
                continue;
            }
            '\t' => {
                column = (column / TAB + 1) * TAB;
                rest = &rest[1..];
                continue;
            }
            '"' => literal(rest),
            '\\' if rest[1..].starts_with(char::is_alphabetic) => 1 + word(&rest[1..]),
            _ if is_word(first) => word(rest),
            _ => operators
                .iter()
                .find(|operator| rest.starts_with(**operator))
                .map_or(first.len_utf8(), |operator| operator.len()),
        };
        let (text, behind) = rest.split_at(length);
        if !first.is_whitespace() {
            found.push(Token { text, column });
        }
        column += text.chars().count();
        rest = behind;
    }
    found
}

fn word(text: &str) -> usize {
    text.find(|c| !is_word(c)).unwrap_or(text.len())
}

fn literal(text: &str) -> usize {
    let mut escaped = false;
    for (at, c) in text.char_indices().skip(1) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => return at + 1,
            _ => {}
        }
    }
    text.len()
}

/// What an open bracket or word waits for.
#[derive(Clone, Copy, PartialEq)]
enum Level<'a> {
    /// A list of junctions, by its bullet and the bullet's column.
    List(&'a str, usize),
    /// A bracket, which its closing one ends with every level behind it.
    Bracket,
    /// `IF`, `THEN` and `LET`, by the word that ends the level.
    Until(&'static str),
    /// `CASE`, whose arms end at a `->` and a `[]`. No word ends it.
    Case,
}

/// The tokens of a TLA+ definition with the nesting of its lists. A bullet where an expression begins opens a list,
/// the same bullet in the same column behind it is its next item, and any other token in that column or left of it
/// ends the list, as does the word or bracket that ends what stands around it. A bullet behind a whole operand is
/// the infix operator.
fn laid(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut levels: Vec<Level> = Vec::new();
    let mut ahead = None;
    for Token { text, column } in tokens(text, &OPERATORS) {
        let bullet = matches!(text, "/\\" | "\\/" | "∧" | "∨");
        let mut item = false;
        while let Some(at) = levels.iter().rposition(|level| *level != Level::Case)
            && let Level::List(opened, from) = levels[at]
            && column <= from
            && !item
        {
            item = bullet && opened == text && column == from;
            levels.truncate(at + usize::from(item));
            out.extend((!item).then(|| "end list".to_owned()));
        }
        let innermost = levels
            .iter()
            .rfind(|level| !matches!(level, Level::List(..)));
        let arm = innermost == Some(&Level::Case)
            && matches!(text, "->" | "[]")
            && ahead.is_some_and(ends);
        let ended = if matches!(text, ")" | "]" | "}" | ">>") {
            levels.iter().rposition(|level| *level == Level::Bracket)
        } else if arm {
            levels
                .iter()
                .rposition(|level| *level == Level::Case)
                .map(|at| at + 1)
        } else {
            levels
                .iter()
                .rposition(|level| matches!(level, Level::Until(word) if *word == text))
        };
        for level in levels.drain(ended.unwrap_or(levels.len())..) {
            out.extend(matches!(level, Level::List(..)).then(|| "end list".to_owned()));
        }
        match text {
            "(" | "[" | "{" | "<<" => levels.push(Level::Bracket),
            "IF" => levels.push(Level::Until("THEN")),
            "THEN" => levels.push(Level::Until("ELSE")),
            "LET" => levels.push(Level::Until("IN")),
            "CASE" => levels.push(Level::Case),
            _ => {}
        }
        out.push(if item {
            format!("item {text}")
        } else if bullet && !ahead.is_some_and(ends) {
            levels.push(Level::List(text, column));
            format!("list {text}")
        } else {
            text.to_owned()
        });
        ahead = Some(text);
    }
    out
}

/// Whether an expression can end with `token`, so that a bullet behind it joins two operands.
fn ends(token: &str) -> bool {
    matches!(
        token,
        ")" | "]" | "}" | ">>" | "'" | "@" | "^+" | "^*" | "^#"
    ) || token.starts_with(|c| c == '"' || is_word(c)) && !OPENERS.contains(&token)
}

/// The words that open an item of a Quint module. `pure` stands ahead of `val` or `def`.
const ITEMS: [&str; 13] = [
    "action", "assume", "const", "def", "export", "import", "nondet", "pure", "run", "temporal",
    "type", "val", "var",
];

/// `text` with each Quint comment blanked, `//` to its line's end and `/*` to the next `*/`.
fn uncommented_quint(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let length = if rest.starts_with("//") {
            rest.find('\n').unwrap_or(rest.len())
        } else if let Some(behind) = rest.strip_prefix("/*") {
            behind.find("*/").map_or(rest.len(), |at| at + 4)
        } else {
            let length = if first == '"' {
                literal(rest)
            } else {
                first.len_utf8()
            };
            out.push_str(&rest[..length]);
            rest = &rest[length..];
            continue;
        };
        out.push(' ');
        rest = &rest[length..];
    }
    out
}

/// What an item of `model` can rest on with no digest over it: the modules that it extends, imports or instances,
/// and the constants, whose values a configuration or an instance sets. Each kind is one phrase with its names.
pub(crate) fn outside(model: &str, quint: bool) -> Vec<String> {
    let code = if quint {
        uncommented_quint(model)
    } else {
        uncommented(model)
    };
    let (mut modules, mut constants) = (Vec::new(), Vec::new());
    let mut open = "";
    let mut ahead = "";
    for Token { text, column } in tokens(&code, &OPERATORS) {
        if column == 0 || quint && ITEMS.contains(&text) {
            open = text;
        } else if !text.starts_with(is_word) {
        } else if open == "EXTENDS" || matches!(ahead, "import" | "INSTANCE") {
            modules.push(text);
        } else if matches!(open, "CONSTANT" | "CONSTANTS") && text != "_" || ahead == "const" {
            constants.push(text);
        }
        ahead = text;
    }
    let phrase = |kind: &str, names: Vec<&str>| {
        (!names.is_empty()).then(|| format!("{kind} {}", names.join(", ")))
    };
    [
        phrase("the modules", modules),
        phrase("the constants", constants),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The definitions of one model with what the digest of each takes of them.
pub(crate) struct Texts {
    bodies: HashMap<String, String>,
    written: HashMap<String, String>,
}

impl Texts {
    /// The definitions that `found` reads in the TLA+ module `module`.
    pub(crate) fn tla(module: &str, found: &Definitions) -> Self {
        let code: Vec<char> = uncommented(module).chars().collect();
        let spans = found.ordered().iter().map(|definition| {
            let text: String = code[definition.start..definition.end].iter().collect();
            (
                definition.name.clone(),
                definition.body.clone(),
                laid(&text),
            )
        });
        Self::new(spans)
    }

    /// The items of the one module of the Quint model `text`, each from its first word to the next item's. An item
    /// opens with a word of [`ITEMS`] inside no bracket but the module's, and its name is the word behind that one.
    /// Quint gives the layout no meaning.
    ///
    /// # Errors
    ///
    /// `quint` returns a name that two items bear.
    pub(crate) fn quint(text: &str) -> Result<Self, String> {
        let code = uncommented_quint(text);
        let found: Vec<&str> = tokens(&code, &OPERATORS)
            .iter()
            .map(|token| token.text)
            .collect();
        let (mut depth, mut starts, mut end) = (0_usize, Vec::new(), found.len());
        for (at, token) in found.iter().enumerate() {
            match *token {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                word if depth == 1
                    && ITEMS.contains(&word)
                    && (at == 0 || found[at - 1] != "pure") =>
                {
                    starts.push(at);
                }
                _ => {}
            }
            if depth == 0 && *token == "}" {
                end = at;
            }
        }
        let ends = starts.iter().skip(1).copied().chain([end]);
        let mut named = HashSet::new();
        let mut spans = Vec::new();
        for (start, end) in starts.iter().copied().zip(ends) {
            let item = &found[start..end];
            let name = item
                .get(if item[0] == "pure" { 2 } else { 1 })
                .copied()
                .unwrap_or_default();
            if !named.insert(name) {
                return Err(name.to_owned());
            }
            let written = item.iter().map(|token| (*token).to_owned()).collect();
            spans.push((name.to_owned(), item.join(" "), written));
        }
        Ok(Self::new(spans.into_iter()))
    }

    /// The definitions of `spans`, each a name of its own, the text that names what it reaches and its tokens.
    pub(crate) fn new(spans: impl Iterator<Item = (String, String, Vec<String>)>) -> Self {
        let (mut bodies, mut written) = (HashMap::new(), HashMap::new());
        for (name, body, tokens) in spans {
            written.insert(name.clone(), tokens.join("\n") + "\n\n");
            bodies.insert(name, body);
        }
        Self { bodies, written }
    }

    /// The digest of the definition `name`, or nothing where the model defines no such name.
    pub(crate) fn digest(&self, name: &str) -> Option<String> {
        let bodies = self.bodies.iter();
        let bodies = bodies.map(|(name, body)| (name.as_str(), body.as_str()));
        let reached = reached(&bodies.collect(), name);
        let text: String = reached
            .iter()
            .map(|name| self.written[*name].as_str())
            .collect();
        (!text.is_empty()).then(|| hexdigest(text.as_bytes()))
    }
}
