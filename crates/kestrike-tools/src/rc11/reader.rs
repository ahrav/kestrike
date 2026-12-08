//! A litmus program is a litmus file's initial state, threads and condition, each line compacted by
//! [`compact`]. [`program`] reads one narrow shape of litmus text and names the first rule a text
//! breaks; [`dropped`] finds the fences whose removal turns one program into another.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::LazyLock;

use regex::Regex;

use crate::python::{DIGIT, WORD, is_word};
use crate::text::{Text, is_space, strip_str, words};

/// A fence as its thread's name and its statement position, counted from 1, in that thread's body.
pub type Fence = (String, usize);

/// A program's initial state, threads and condition, each line compacted by [`compact`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub state: String,
    pub threads: Vec<Thread>,
    pub condition: String,
}

/// A thread's name (`Pn`), its compacted header line and its compacted statement lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thread {
    pub name: String,
    pub header: String,
    pub body: Vec<String>,
}

/// `Unreadable` holds and displays the sentence of the first rule of [`program`] that a text breaks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unreadable(pub String);

impl fmt::Display for Unreadable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unreadable {}

const OPERATOR: &str = "+-*/%&|<>=!^~.:?";

static NAME_LINE: LazyLock<Regex> = LazyLock::new(|| compiled(r"C [A-Za-z0-9_.+-]+"));
static STATE: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"\{(?:[A-Za-z_][A-Za-z0-9_]*=(?: ?-)?[0-9]+;)*\}"));
static INFO_KEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[A-Za-z][A-Za-z0-9_/.-]*[ \t\r]*=").expect("a valid pattern"));
static FENCE: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"atomic_thread_fence\({}+\);", *WORD)));
static THREAD: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"(P{}+)\([^(){{}}/]*\)\{{", *DIGIT)));
static STATEMENT: LazyLock<Regex> = LazyLock::new(|| compiled(r"[^;{}]*;"));

/// `compiled` anchors `pattern` at both ends, so a match is Python's `fullmatch`.
fn compiled(pattern: &str) -> Regex {
    Regex::new(&format!(r"\A(?:{pattern})\z")).expect("a valid pattern")
}

fn opens_with(line: &str, words: &[&str]) -> bool {
    words.iter().any(|word| {
        line.strip_prefix(word)
            .is_some_and(|rest| rest.chars().next().is_none_or(|next| !is_word(next)))
    })
}

fn is_control(line: &str) -> bool {
    opens_with(
        line,
        &["if", "else", "while", "for", "do", "switch", "goto"],
    )
}

fn is_condition(line: &str) -> bool {
    opens_with(line, &["~exists", "exists", "forall"])
}

pub fn is_fence(line: &str) -> bool {
    FENCE.is_match(line)
}

/// `compact` joins the whitespace-separated words of `line` with no space between them, except one
/// space between two word characters or between two operator characters, so two tokens stay apart.
pub fn compact(line: &str) -> String {
    let mut out = String::new();
    for token in words(line) {
        let first = token.chars().next().expect("a word is nonempty");
        if let Some(last) = out.chars().next_back() {
            let joined = is_word(last) && is_word(first);
            let operators = OPERATOR.contains(last) && OPERATOR.contains(first);
            if joined || operators {
                out.push(' ');
            }
        }
        out.push_str(token);
    }
    out
}

fn skip_space(text: &str, mut at: usize) -> usize {
    while let Some(c) = text[at..].chars().next() {
        if !is_space(u32::from(c)) {
            break;
        }
        at += c.len_utf8();
    }
    at
}

fn refused<T>(rule: impl Into<String>) -> Result<T, Unreadable> {
    Err(Unreadable(rule.into()))
}

fn repr(line: &str) -> String {
    Text::from(line).repr()
}

/// `program` reads litmus `text` whose first line is `C NAME`, followed by `(* ... *)` comments, the
/// initial state on one `{ NAME = INTEGER; ... }` line, each thread as a `Pn(...) {` line, one
/// straight-line statement a line and a `}` line, and one final `exists`, `~exists` or `forall` line.
/// It rejects a nested or unclosed comment, a brace in a comment, a `KEY=` prefix on a comment line
/// after the comment's first line, `(*`, `*)`, `/*`, `*/` or `//` in the text behind the comments, and
/// `<<` in the condition.
///
/// # Errors
///
/// `program` returns the [`Unreadable`] of the first rule `text` breaks.
pub fn program(text: &str) -> Result<Program, Unreadable> {
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    if !NAME_LINE.is_match(first) {
        return refused("its first line is no `C NAME` line");
    }
    let mut at = skip_space(rest, 0);
    while rest[at..].starts_with("(*") {
        let close = rest[at + 2..].find("*)").map(|found| at + 2 + found);
        let Some(close) = close.filter(|&close| !rest[at + 2..close].contains("(*")) else {
            return refused("a comment before its initial state is unclosed or nested");
        };
        let comment = &rest[at + 2..close];
        let keyed = comment
            .split('\n')
            .skip(1)
            .any(|line| INFO_KEY.is_match(line));
        if comment.contains(['{', '}']) || keyed {
            return refused(
                "a comment before its initial state holds a brace or a line that opens with `KEY=`",
            );
        }
        at = skip_space(rest, close + 2);
    }
    let rest = &rest[at..];
    if rest.contains("(*") || rest.contains("*)") {
        return refused("a `(*` or `*)` stands outside the comments before its initial state");
    }
    let raw: Vec<String> = Text::from(rest)
        .splitlines()
        .iter()
        .map(|line| strip_str(line.to_str().expect("a line of a str is UTF-8")).to_owned())
        .filter(|line| !line.is_empty())
        .collect();
    if raw
        .iter()
        .any(|line| ["/*", "*/", "//"].iter().any(|mark| line.contains(mark)))
    {
        return refused("it holds a C comment");
    }
    let lines: Vec<String> = raw.iter().map(|line| compact(line)).collect();
    if lines.first().is_none_or(|state| !STATE.is_match(state)) {
        return refused("its initial state is no single `{ NAME = INTEGER; ... }` line");
    }
    let mut threads = Vec::new();
    let mut index = 1;
    while let Some(header) = lines.get(index).and_then(|line| THREAD.captures(line)) {
        let name = header[1].to_owned();
        let Some(close) = (index + 1..lines.len()).find(|&at| lines[at] == "}") else {
            return refused(format!("thread {name} has no closing `}}` line"));
        };
        let body = lines[index + 1..close].to_vec();
        check_body(&name, &body)?;
        threads.push(Thread {
            name,
            header: lines[index].clone(),
            body,
        });
        index = close + 1;
    }
    let Some(condition) = lines.get(index) else {
        return refused("it has no condition line");
    };
    if index != lines.len() - 1 || !is_condition(condition) {
        return refused(format!(
            "{} is neither a thread header nor its one final `exists`, `~exists` or `forall` line",
            repr(condition)
        ));
    }
    if condition.contains("<<") {
        return refused("its condition line holds a `<<` trailer");
    }
    Ok(Program {
        state: lines[0].clone(),
        threads,
        condition: condition.clone(),
    })
}

/// `check_body` rejects a line that holds `atomic_thread_fence` where [`is_fence`] fails on it, a
/// nonempty line outside [`STATEMENT`] or opening with a control keyword, and a fence written twice
/// within one run of adjacent fence lines, whose removed positions would be ambiguous.
fn check_body(name: &str, body: &[String]) -> Result<(), Unreadable> {
    let mut run: Vec<&str> = Vec::new();
    for line in body.iter().map(String::as_str).chain([""]) {
        let fence = is_fence(line);
        if line.contains("atomic_thread_fence") && !fence {
            return refused(format!("thread {name} holds a fence that shares its line"));
        }
        if !line.is_empty() && (!STATEMENT.is_match(line) || is_control(line)) {
            return refused(format!(
                "thread {name} holds {}, which is no single straight-line statement",
                repr(line)
            ));
        }
        if fence {
            run.push(line);
            continue;
        }
        if run.iter().collect::<BTreeSet<_>>().len() != run.len() {
            return refused(format!(
                "thread {name} holds the same fence twice among adjacent fence lines"
            ));
        }
        run.clear();
    }
    Ok(())
}

/// `dropped` is the nonempty set of fences of `base` whose removal gives `variant`, positions counted
/// in the base thread's body. It is `None` where the two programs are equal or differ in anything
/// other than removed fence lines: threads pair by their index and keep equal headers, and a variant
/// line pairs with the next base line that equals it.
pub fn dropped(base: &Program, variant: &Program) -> Option<BTreeSet<Fence>> {
    if base.state != variant.state
        || base.condition != variant.condition
        || base.threads.len() != variant.threads.len()
    {
        return None;
    }
    let mut fences = BTreeSet::new();
    for (thread, kept) in base.threads.iter().zip(&variant.threads) {
        if thread.header != kept.header {
            return None;
        }
        let mut at = 0;
        for (position, line) in (1..).zip(&thread.body) {
            if kept.body.get(at) == Some(line) {
                at += 1;
            } else if is_fence(line) {
                fences.insert((thread.name.clone(), position));
            } else {
                return None;
            }
        }
        if at != kept.body.len() {
            return None;
        }
    }
    (!fences.is_empty()).then_some(fences)
}

/// `fence_lines` is every fence of `program`, named as [`dropped`] names one.
pub fn fence_lines(program: &Program) -> BTreeSet<Fence> {
    program
        .threads
        .iter()
        .flat_map(|thread| {
            (1..)
                .zip(&thread.body)
                .filter(|(_, line)| is_fence(line))
                .map(|(position, _)| (thread.name.clone(), position))
        })
        .collect()
}

#[cfg(test)]
#[path = "reader_tests.rs"]
mod tests;
