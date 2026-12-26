//! A litmus program is a litmus file's initial state, threads and condition, each line compacted by
//! [`compact`]. [`program`] applies the syntax rules of a [`Form`] and names the first rule a text
//! breaks; [`dropped`] finds the fences whose removal turns one program into another.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::LazyLock;

use regex::Regex;

use crate::python::{DIGIT, WORD, is_word};
use crate::text::{Text, is_space, strip_str, words};

/// A fence as its thread's name and its statement position, counted from 1, in that thread's body.
pub type Fence = (String, usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// Each thread is a `Pn(...) {` line, one statement a line and a `}` line.
    C,
    /// Each thread is a column of a table, one instruction a cell.
    AArch64,
}

/// A program's initial state, threads and condition, each line compacted by [`compact`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub state: String,
    pub threads: Vec<Thread>,
    pub condition: String,
}

/// A thread's name (`Pn`), its compacted header line and its compacted statement lines. An AArch64
/// thread's header is its name, and its statements are the nonempty cells of its column.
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

static TABLE_NAME_LINE: LazyLock<Regex> = LazyLock::new(|| compiled(r"AArch64 [A-Za-z0-9_.+-]+"));
static TABLE_STATE: LazyLock<Regex> = LazyLock::new(|| {
    let name = "[A-Za-z_][A-Za-z0-9_]*";
    let location = format!("(?:{name} )?{name}=(?: ?-)?[0-9]+");
    let register = format!("[0-9]+:[XW][0-9]+=(?:{name}|(?: ?-)?[0-9]+)");
    compiled(&format!(r"\{{(?:(?:{location}|{register});)*\}}"))
});
static TABLE_THREADS: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"P{0}+(?:\|P{0}+)*;", *DIGIT)));
static INSTRUCTION: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"([A-Z][A-Z0-9]*)(?: [A-Za-z0-9,\[\]#]+)*"));
static BARRIER: LazyLock<Regex> = LazyLock::new(|| compiled(r"DMB [A-Z]+"));

const MNEMONICS: [&str; 6] = ["DMB", "LDR", "LDRH", "STR", "STRH", "STLRH"];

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

/// `is_fence` holds for a C `atomic_thread_fence(ORDER);` statement and for an AArch64 `DMB OPTION`
/// instruction.
pub fn is_fence(line: &str) -> bool {
    FENCE.is_match(line) || BARRIER.is_match(line)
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

/// `program` reads litmus `text` whose first line is `C NAME` or, for [`Form::AArch64`], `AArch64 NAME`,
/// followed by `(* ... *)` comments, the initial state, the threads and one final `exists`, `~exists`
/// or `forall` line. A C text holds its state on one `{ NAME = INTEGER; ... }` line and each thread as
/// a `Pn(...) {` line, one straight-line statement a line and a `}` line. An AArch64 text holds its
/// state between a line that opens with `{` and the first line that ends with `}`, as
/// `NAME=INTEGER;` items, each with an optional type word, and `N:REGISTER=VALUE;` items; its threads
/// are the columns of a table whose first row is `P0 | P1 | ... ;` and whose cells each hold one
/// straight-line instruction or nothing.
/// It rejects a nested or unclosed comment, a brace in a comment, a `KEY=` prefix on a comment line
/// after the comment's first line, `(*`, `*)`, `/*`, `*/` or `//` in the text behind the comments, and
/// `<<` in the condition.
///
/// # Errors
///
/// `program` returns the [`Unreadable`] of the first rule `text` breaks.
pub fn program(text: &str, form: Form) -> Result<Program, Unreadable> {
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    let (opening, rule) = match form {
        Form::C => (&*NAME_LINE, "its first line is no `C NAME` line"),
        Form::AArch64 => (
            &*TABLE_NAME_LINE,
            "its first line is no `AArch64 NAME` line",
        ),
    };
    if !opening.is_match(first) {
        return refused(rule);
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
    let (state, threads, index) = match form {
        Form::C => statements(&lines)?,
        Form::AArch64 => table(&lines)?,
    };
    let Some(condition) = lines.get(index) else {
        return refused("it has no condition line");
    };
    if index != lines.len() - 1 || !is_condition(condition) {
        let part = match form {
            Form::C => "thread header",
            Form::AArch64 => "table row",
        };
        return refused(format!(
            "{} is neither a {part} nor its one final `exists`, `~exists` or `forall` line",
            repr(condition)
        ));
    }
    if condition.contains("<<") {
        return refused("its condition line holds a `<<` trailer");
    }
    Ok(Program {
        state,
        threads,
        condition: condition.clone(),
    })
}

/// `statements` returns the state line and the threads of a C text, and the index of the line after
/// the last thread.
fn statements(lines: &[String]) -> Result<(String, Vec<Thread>, usize), Unreadable> {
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
        check_body(&name, &body, Form::C)?;
        threads.push(Thread {
            name,
            header: lines[index].clone(),
            body,
        });
        index = close + 1;
    }
    Ok((lines[0].clone(), threads, index))
}

/// `table` returns the state block and the threads of an AArch64 text, and the index of the line
/// after the last row. Each row ends with `;` and holds one cell for each thread, with `|` between
/// two cells. `table` normalizes `x = -1;` and `x=-1;` to the same state.
fn table(lines: &[String]) -> Result<(String, Vec<Thread>, usize), Unreadable> {
    let block = "its initial state is no `{ ... }` block of `NAME=INTEGER;` and \
                 `N:REGISTER=VALUE;` items";
    let Some(close) = lines.iter().position(|line| line.ends_with('}')) else {
        return refused(block);
    };
    let state = compact(&lines[..=close].join(" "));
    if !TABLE_STATE.is_match(&state) {
        return refused(block);
    }
    let state = state.replace("= -", "=-");
    let names: Vec<String> = match lines.get(close + 1) {
        Some(row) if TABLE_THREADS.is_match(row) => cells(row).map(str::to_owned).collect(),
        _ => Vec::new(),
    };
    let numbered = (0..names.len()).map(|number| format!("P{number}"));
    if names.is_empty() || !names.iter().cloned().eq(numbered) {
        return refused("its table opens with no `P0 | P1 | ... ;` row of its threads in order");
    }
    let mut bodies: Vec<Vec<String>> = vec![Vec::new(); names.len()];
    let mut index = close + 2;
    while let Some(row) = lines.get(index).filter(|row| row.ends_with(';')) {
        let row: Vec<&str> = cells(row).collect();
        if row.len() != names.len() {
            return refused(format!(
                "a table row holds {} cells for {} threads",
                row.len(),
                names.len()
            ));
        }
        for (body, cell) in bodies.iter_mut().zip(row) {
            if !cell.is_empty() {
                body.push(cell.to_owned());
            }
        }
        index += 1;
    }
    let mut threads = Vec::new();
    for (name, body) in names.into_iter().zip(bodies) {
        check_body(&name, &body, Form::AArch64)?;
        threads.push(Thread {
            header: name.clone(),
            name,
            body,
        });
    }
    Ok((state, threads, index))
}

fn cells(row: &str) -> impl Iterator<Item = &str> {
    row.strip_suffix(';')
        .unwrap_or(row)
        .split('|')
        .map(str::trim)
}

/// `check_body` rejects a fence written twice within one run of adjacent fence lines, whose removed
/// positions would be ambiguous. For [`Form::C`] it rejects a line that holds `atomic_thread_fence`
/// where [`is_fence`] fails on it, a nonempty line outside [`STATEMENT`] and one that opens with a
/// control keyword. For [`Form::AArch64`], `check_body` requires each instruction cell to match
/// [`INSTRUCTION`] with a mnemonic of [`MNEMONICS`], and each `DMB` cell to pass [`is_fence`].
fn check_body(name: &str, body: &[String], form: Form) -> Result<(), Unreadable> {
    let mut run: Vec<&str> = Vec::new();
    for line in body.iter().map(String::as_str).chain([""]) {
        let fence = is_fence(line);
        let (holds_fence, straight, kind) = match form {
            Form::C => (
                line.contains("atomic_thread_fence"),
                STATEMENT.is_match(line) && !is_control(line),
                "statement",
            ),
            Form::AArch64 => {
                let mnemonic = INSTRUCTION.captures(line).map(|found| found[1].to_owned());
                (
                    mnemonic.as_deref() == Some("DMB"),
                    mnemonic.is_some_and(|mnemonic| MNEMONICS.contains(&mnemonic.as_str())),
                    "instruction of DMB, LDR, LDRH, STR, STRH or STLRH",
                )
            }
        };
        if holds_fence && !fence {
            return refused(match form {
                Form::C => format!("thread {name} holds a fence that shares its line"),
                Form::AArch64 => format!(
                    "thread {name} holds {}, which is no `DMB OPTION` fence",
                    repr(line)
                ),
            });
        }
        if !line.is_empty() && !straight {
            return refused(format!(
                "thread {name} holds {}, which is no single straight-line {kind}",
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
