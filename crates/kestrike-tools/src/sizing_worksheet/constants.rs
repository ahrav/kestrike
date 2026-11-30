//! [`constant`] reads a Rust constant's whole-number value from its single production declaration:
//! in the file that names it, or among the files of that file's crate for a path that starts with
//! `crate::`.
//!
//! [`constant`] accepts the initializer syntax the lister emits: decimal digits, names joined by
//! `::`, a cast as its target type applied to its parenthesized operand, and each binary operation
//! of `+`, `-`, `*`, `/`, `<<` and `>>` inside its own parentheses with one space on each side of
//! the operator. Every value is a `u128`. A result outside `0..=u128::MAX` gives none, and so does
//! a text outside that syntax.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use regex::Regex;

use crate::classes::{compiled, is_word};
use crate::hit_gate::{Form, Kind, Refusal, read_file};
use crate::json::{Object, Value};
use crate::measurement_frame::{Sources, resolve, rust_declarations};
use crate::ownership::status;
use crate::python::{WORD, is_later_digit};
use crate::text::{Text, is_space, text};

/// The longest value text that [`constant`] reads, in code points.
const MAX_EXPRESSION: usize = 2048;

/// `MAX_OPEN` limits the number of simultaneously open parentheses across a declaration path,
/// starting with the first expression.
const MAX_OPEN: usize = 200;

/// `DEPTH` limits how many declarations a name-resolution path can include, counting the first.
const DEPTH: u32 = 8;

/// The parser rejects entries in Python 3.9's `keyword.kwlist` as names.
const KEYWORDS: [&str; 36] = [
    "False",
    "None",
    "True",
    "__peg_parser__",
    "and",
    "as",
    "assert",
    "async",
    "await",
    "break",
    "class",
    "continue",
    "def",
    "del",
    "elif",
    "else",
    "except",
    "finally",
    "for",
    "from",
    "global",
    "if",
    "import",
    "in",
    "is",
    "lambda",
    "nonlocal",
    "not",
    "or",
    "pass",
    "raise",
    "return",
    "try",
    "while",
    "with",
    "yield",
];

/// Each entry pairs a cast target with the largest operand value the cast preserves; `usize` and
/// `isize` hold 64 bits.
const CASTS: [(&str, u128); 12] = [
    ("u8", u8::MAX as u128),
    ("u16", u16::MAX as u128),
    ("u32", u32::MAX as u128),
    ("u64", u64::MAX as u128),
    ("u128", u128::MAX),
    ("i8", i8::MAX as u128),
    ("i16", i16::MAX as u128),
    ("i32", i32::MAX as u128),
    ("i64", i64::MAX as u128),
    ("i128", i128::MAX as u128),
    ("usize", u64::MAX as u128),
    ("isize", i64::MAX as u128),
];

/// A constant's `item` row contains `const`, an optional `pub` or `pub(...)` ahead of it, and the
/// name.
static CONSTANT_ITEM: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\A(?:pub(?:\([^)]*\))? )?const {}+\z",
        WORD.as_str()
    ))
});

const SURROGATE: &str = "surrogates not allowed";

/// `Item` stores a production `const` item's row text and the text after ` = ` in the file's last
/// `value` row for that item, if the lister wrote one.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Item {
    symbol: Text,
    value: Option<Text>,
}

type Items = HashMap<Text, Vec<Item>>;

type Holders = HashMap<Text, Vec<Text>>;

/// `Constants` caches the answers for one root: an anchor's problem by its path text and symbol, a
/// file's production constants by its path text, and a crate's files by constant name under the
/// crate's directory. Each cached answer stays fixed for the value's lifetime, so a file that
/// changes after its first reading keeps its first answer. Each lookup returns any refusal or fault
/// and caches only successful answers. The first call binds the root of its `Sources`, and a call
/// under another root returns a fault.
#[derive(Debug, Default)]
pub struct Constants {
    root: Option<PathBuf>,
    anchors: HashMap<(Text, Text), Option<Text>>,
    files: HashMap<Text, Arc<Items>>,
    crates: HashMap<PathBuf, Arc<Holders>>,
}

impl Constants {
    pub fn new() -> Self {
        Self::default()
    }

    fn bound(&mut self, sources: &Sources) -> Result<(), Refusal> {
        match &self.root {
            None => {
                self.root = Some(sources.root().to_path_buf());
                Ok(())
            }
            Some(root) if root == sources.root() => Ok(()),
            Some(root) => Err(Refusal::fault(text!(
                "the constants of the root ",
                Text::from_os(root.as_os_str()).repr(),
                " are asked for under the root ",
                Text::from_os(sources.root().as_os_str()).repr()
            ))),
        }
    }
}

/// `anchored` returns the problem [`resolve`] gives for the producer anchor of `path` and `symbol`,
/// or `None` for a production declaration.
fn anchored(
    sources: &mut Sources,
    constants: &mut Constants,
    path: &Text,
    symbol: &Text,
) -> Result<Option<Text>, Refusal> {
    constants.bound(sources)?;
    let key = (path.clone(), symbol.clone());
    if let Some(problem) = constants.anchors.get(&key) {
        return Ok(problem.clone());
    }
    let mut anchor = Object::new();
    anchor.insert("path", Value::String(path.clone()));
    anchor.insert("symbol", Value::String(symbol.clone()));
    let problem = resolve(sources, &Value::Object(anchor), true, None, None)?;
    constants.anchors.insert(key, problem.clone());
    Ok(problem)
}

/// # Errors
///
/// A refusal of the read or of the lister becomes `Rust source <path>: <sentence>`, with `path` as
/// given. A production `value` row without ` = ` returns a fault, and the faults of the read and
/// the lister pass through.
fn rust_constants(
    sources: &mut Sources,
    constants: &mut Constants,
    path: &Text,
) -> Result<Arc<Items>, Refusal> {
    constants.bound(sources)?;
    if let Some(items) = constants.files.get(path) {
        return Ok(Arc::clone(items));
    }
    let named = Text::from("Rust source");
    let wrapped = |refusal: Refusal| match refusal.kind() {
        Kind::Refused => Refusal::refused(text!("Rust source ", path, ": ", refusal.sentence())),
        Kind::Fault => refusal,
    };
    let data = match path.to_os() {
        Some(name) => read_file(Path::new(&name), Form::Text, &named, None).map_err(wrapped)?,
        None => {
            return Err(wrapped(Refusal::refused(text!(
                named,
                " ",
                path.repr(),
                " is unreadable: ",
                SURROGATE
            ))));
        }
    };
    let rows = rust_declarations(sources, &String::from_utf8_lossy(&data)).map_err(wrapped)?;
    let production = |kind: &'static str| {
        rows.iter()
            .filter(move |row| *row.build() == "production" && *row.kind() == kind)
    };
    let mut values = HashMap::new();
    for row in production("value") {
        let split = row.text().to_str().and_then(|line| line.split_once(" = "));
        let Some((ahead, behind)) = split else {
            return Err(Refusal::fault(text!(
                "the lister wrote the value row ",
                row.text().repr(),
                " with no ` = `"
            )));
        };
        values.insert(Text::from(ahead), Text::from(behind));
    }
    let mut items = Items::new();
    for row in production("item") {
        let named = row
            .text()
            .to_str()
            .is_some_and(|line| CONSTANT_ITEM.is_match(line));
        let Some(name) = row.text().split().pop().filter(|_| named) else {
            continue;
        };
        items.entry(name).or_default().push(Item {
            symbol: row.text().clone(),
            value: values.get(row.text()).cloned(),
        });
    }
    let items = Arc::new(items);
    constants.files.insert(path.clone(), Arc::clone(&items));
    Ok(items)
}

/// A call can start Git, Cargo to build the lister, the lister, and the Python command for a path
/// that ends in `.py`, under the conditions of [`resolve`]: the call is each child's only waiter
/// until the call reaps the child, SIGCHLD stays at its default disposition or at a handler without
/// `SA_NOCLDWAIT`, and SIGPIPE stays ignored until the call returns.
///
/// # Errors
///
/// `declared` returns a fault for a root other than the one `constants` holds. A refusal of the
/// read or of the lister becomes `Rust source <path>: <sentence>`, with `path` as given. The faults
/// of the read, the lister and [`resolve`] pass through.
pub fn declared(
    sources: &mut Sources,
    constants: &mut Constants,
    path: &Text,
    name: &Text,
) -> Result<Vec<(Text, Option<Text>)>, Refusal> {
    let items = rust_constants(sources, constants, path)?;
    let mut found = Vec::new();
    for item in items.get(name).into_iter().flatten() {
        if anchored(sources, constants, path, &item.symbol)?.is_none() {
            found.push((path.clone(), item.value.clone()));
        }
    }
    Ok(found)
}

/// `crate_constants` files the path text of each Rust file of the crate that holds `path` under
/// each name that `\bconst\s+([A-Z][A-Z0-9_]*)\b` finds in the file's text, in the order of the
/// files' paths. The crate is the nearest ancestor of `path` strictly below the root of `sources`
/// that holds a regular file `Cargo.toml`; without one the table is empty.
///
/// # Errors
///
/// `crate_constants` propagates file-read refusals and walk faults unchanged.
fn crate_constants(
    sources: &mut Sources,
    constants: &mut Constants,
    path: &Text,
) -> Result<Arc<Holders>, Refusal> {
    constants.bound(sources)?;
    let Some((directory, shown)) = crate_directory(sources.root(), path)? else {
        return Ok(Arc::default());
    };
    if let Some(holders) = constants.crates.get(&directory) {
        return Ok(Arc::clone(holders));
    }
    let named = Text::from("Rust source");
    let mut holders = Holders::new();
    for (names, file) in rust_files(&directory)? {
        let data = read_file(&file, Form::Path, &named, None)?;
        let mut held = shown.clone();
        for name in &names {
            held.push_str("/");
            held.push_text(name);
        }
        for name in constant_names(&String::from_utf8_lossy(&data)) {
            holders.entry(name).or_default().push(held.clone());
        }
    }
    let holders = Arc::new(holders);
    constants.crates.insert(directory, Arc::clone(&holders));
    Ok(holders)
}

/// `parts` splits `path` into its root (`/`, `//`, or the empty string) and its names, skipping
/// empty names and `.` names.
fn parts(path: &Text) -> (&'static str, Vec<Text>) {
    let slash = u32::from('/');
    let mut names = Vec::new();
    let mut name = Vec::new();
    for code in path.code_points().chain([slash]) {
        if code != slash {
            name.push(code);
            continue;
        }
        let part = Text::from_code_points(name.drain(..))
            .expect("each code point of a text is at most U+10FFFF");
        if !part.is_empty() && part != "." {
            names.push(part);
        }
    }
    (crate::paths::root(path.as_bytes()), names)
}

/// `crate_directory` returns the nearest ancestor of `path` below `root` whose `Cargo.toml` is a
/// regular file, links followed, with the ancestor's text. The ancestors are lexical, and the walk
/// up ends at the first one that is `root` or lies outside it.
fn crate_directory(root: &Path, path: &Text) -> Result<Option<(PathBuf, Text)>, Refusal> {
    let (anchor, names) = parts(path);
    let (top, above) = parts(&Text::from_os(root.as_os_str()));
    for end in (0..names.len()).rev() {
        let parent = &names[..end];
        if anchor != top || parent.len() <= above.len() || !parent.starts_with(&above) {
            break;
        }
        let mut shown = Text::from(anchor);
        shown.push_text(&Text::join("/", parent));
        let Some(directory) = shown.to_os().map(PathBuf::from) else {
            continue;
        };
        let manifest = status(&directory.join("Cargo.toml"))
            .map_err(|error| Refusal::fault(Text::from(error.to_string())))?;
        if manifest.is_some_and(|found| found.is_file()) {
            return Ok(Some((directory, shown)));
        }
    }
    Ok(None)
}

fn denied(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(libc::EACCES | libc::EPERM))
}

/// # Errors
///
/// `rust_files` returns a fault for directory-listing errors other than `EACCES` and `EPERM`,
/// `file_type()` errors outside `crate::ownership::ignored`, and errors from `status` on `.rs`
/// entries.
fn rust_files(directory: &Path) -> Result<Vec<(Vec<Text>, PathBuf)>, Refusal> {
    let fault = |error: io::Error, path: &Path| {
        Refusal::fault(text!(
            Text::from_os(path.as_os_str()).repr(),
            ": ",
            error.to_string()
        ))
    };
    let mut pending = vec![(directory.to_path_buf(), Vec::new())];
    let mut found = Vec::new();
    while let Some((folder, names)) = pending.pop() {
        let entries = match fs::read_dir(&folder).and_then(Iterator::collect::<io::Result<Vec<_>>>)
        {
            Ok(entries) => entries,
            Err(error) if denied(&error) => continue,
            Err(error) => return Err(fault(error, &folder)),
        };
        for entry in entries {
            let path = entry.path();
            let mut inner = names.clone();
            inner.push(Text::from_os(&entry.file_name()));
            let entered = match entry.file_type() {
                Ok(kind) => kind.is_dir(),
                Err(error) if crate::ownership::ignored(&error) => false,
                Err(error) => return Err(fault(error, &path)),
            };
            if entered {
                pending.push((path.clone(), inner.clone()));
            }
            if entry.file_name().as_encoded_bytes().ends_with(b".rs") {
                let kind =
                    status(&path).map_err(|error| Refusal::fault(Text::from(error.to_string())))?;
                if kind.is_some_and(|kind| kind.is_file()) {
                    found.push((inner, path));
                }
            }
        }
    }
    found.sort();
    Ok(found)
}

/// `constant_names` returns each name that `\bconst\s+([A-Z][A-Z0-9_]*)\b` captures in `content`.
/// A word character at either boundary is one of [`is_word`] that [`is_later_digit`] leaves out,
/// and white space is [`is_space`].
fn constant_names(content: &str) -> BTreeSet<Text> {
    let word = |c: char| is_word(c) && !is_later_digit(u32::from(c));
    let chars: Vec<char> = content.chars().collect();
    let keyword = ['c', 'o', 'n', 's', 't'];
    let mut found = BTreeSet::new();
    let mut at = 0;
    while at + keyword.len() <= chars.len() {
        let opens = chars[at..].starts_with(&keyword) && (at == 0 || !word(chars[at - 1]));
        let spaced = at + keyword.len();
        let mut start = spaced;
        while opens && start < chars.len() && is_space(u32::from(chars[start])) {
            start += 1;
        }
        if start > spaced && chars.get(start).is_some_and(char::is_ascii_uppercase) {
            let mut end = start + 1;
            while chars
                .get(end)
                .is_some_and(|&c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
            {
                end += 1;
            }
            if chars.get(end).is_none_or(|&c| !word(c)) {
                found.insert(Text::from(chars[start..end].iter().collect::<String>()));
                at = end;
                continue;
            }
        }
        at += 1;
    }
    found
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Operator {
    Add,
    Subtract,
    Multiply,
    Divide,
    Left,
    Right,
}

impl Operator {
    /// `apply` returns `None` where the result leaves `0..=u128::MAX` and for a zero divisor. A
    /// left shift of a nonzero value by 128 or more leaves that range, and a right shift by 128
    /// or more gives 0.
    fn apply(self, left: u128, right: u128) -> Option<u128> {
        match self {
            Self::Add => left.checked_add(right),
            Self::Subtract => left.checked_sub(right),
            Self::Multiply => left.checked_mul(right),
            Self::Divide => left.checked_div(right),
            Self::Left if left == 0 => Some(0),
            Self::Left => u32::try_from(right)
                .ok()
                .filter(|&count| count <= left.leading_zeros())
                .map(|count| left << count),
            Self::Right => Some(
                u32::try_from(right)
                    .ok()
                    .and_then(|count| left.checked_shr(count))
                    .unwrap_or(0),
            ),
        }
    }
}

/// One node of a read value text. `open` counts the parentheses open at a name along the path of
/// declarations, so the parser starts at that count when reading the name's own text.
#[derive(Debug, PartialEq, Eq)]
enum Node {
    /// Decimal digits, `None` past `u128::MAX`.
    Number(Option<u128>),
    /// A bare name, `None` for a name outside ASCII or a raw identifier.
    Name { name: Option<Text>, open: usize },
    /// The last name of a path whose first name is `crate`, `None` where a name of the path is
    /// outside ASCII or a raw identifier.
    Rooted { name: Option<Text>, open: usize },
    /// A path whose first name is other than `crate`.
    Elsewhere,
    /// A cast, with the largest value of its target in [`CASTS`] or `None` for another target.
    Cast {
        held: Option<u128>,
        operand: Box<Node>,
    },
    Binary {
        operator: Operator,
        left: Box<Node>,
        right: Box<Node>,
    },
}

enum Token {
    Digits(String),
    Name(Text),
    /// A raw identifier or a name outside ASCII.
    Unread,
}

impl Token {
    fn name(self) -> Option<Option<Text>> {
        match self {
            Self::Digits(_) => None,
            Self::Name(name) => Some(Some(name)),
            Self::Unread => Some(None),
        }
    }
}

struct Reader {
    chars: Vec<char>,
    at: usize,
}

/// `read` returns the tree of `text` in the lister's syntax, or `None` for a text outside it, for a
/// name among [`KEYWORDS`], and where `open` and the parentheses of `text` pass [`MAX_OPEN`] at once.
/// Reading recurses once for each parenthesis.
fn read(text: &str, open: usize) -> Option<Node> {
    let mut reader = Reader {
        chars: text.chars().collect(),
        at: 0,
    };
    let node = reader.expression(open)?;
    (reader.at == reader.chars.len()).then_some(node)
}

impl Reader {
    fn eat(&mut self, expected: &str) -> bool {
        let wanted: Vec<char> = expected.chars().collect();
        let found = self.chars[self.at..].starts_with(&wanted);
        if found {
            self.at += wanted.len();
        }
        found
    }

    fn token(&mut self) -> Option<Token> {
        let start = self.at;
        while self
            .chars
            .get(self.at)
            .is_some_and(|&c| c.is_ascii_alphanumeric() || c == '_' || c == '#' || !c.is_ascii())
        {
            self.at += 1;
        }
        let token: String = self.chars[start..self.at].iter().collect();
        let first = token.chars().next()?;
        if token.bytes().all(|byte| byte.is_ascii_digit()) {
            return Some(Token::Digits(token));
        }
        if first.is_ascii_digit() {
            return None;
        }
        if token.is_ascii() && !token.contains('#') {
            return (!KEYWORDS.contains(&token.as_str())).then(|| Token::Name(Text::from(token)));
        }
        let raw = token
            .strip_prefix("r#")
            .is_some_and(|rest| !rest.is_empty() && !rest.contains('#'));
        (raw || !token.contains('#')).then_some(Token::Unread)
    }

    fn operator(&mut self) -> Option<Operator> {
        let operators = [
            (" + ", Operator::Add),
            (" - ", Operator::Subtract),
            (" * ", Operator::Multiply),
            (" / ", Operator::Divide),
            (" << ", Operator::Left),
            (" >> ", Operator::Right),
        ];
        operators
            .into_iter()
            .find_map(|(spelled, operator)| self.eat(spelled).then_some(operator))
    }

    fn expression(&mut self, open: usize) -> Option<Node> {
        if self.eat("(") {
            let open = open + 1;
            if open > MAX_OPEN {
                return None;
            }
            let left = self.expression(open)?;
            let operator = self.operator()?;
            let right = self.expression(open)?;
            return self.eat(")").then(|| Node::Binary {
                operator,
                left: Box::new(left),
                right: Box::new(right),
            });
        }
        let first = self.token()?;
        if self.eat("(") {
            let target = first.name()?;
            let open = open + 1;
            if open > MAX_OPEN {
                return None;
            }
            let held = target.and_then(|target| {
                CASTS
                    .iter()
                    .find(|(name, _)| target == *name)
                    .map(|&(_, held)| held)
            });
            let operand = self.expression(open)?;
            return self.eat(")").then(|| Node::Cast {
                held,
                operand: Box::new(operand),
            });
        }
        if let Token::Digits(digits) = &first {
            return Some(Node::Number(digits.parse().ok()));
        }
        let mut names = vec![first.name()?];
        while self.eat("::") {
            names.push(self.token()?.name()?);
        }
        let rooted = matches!(names.first(), Some(Some(first)) if *first == "crate");
        Some(match names.len() {
            1 => Node::Name {
                name: names.pop().flatten(),
                open,
            },
            _ if rooted => Node::Rooted {
                name: names
                    .iter()
                    .all(Option::is_some)
                    .then(|| names.pop().flatten())
                    .flatten(),
                open,
            },
            _ => Node::Elsewhere,
        })
    }
}

#[derive(Clone, Copy)]
enum Scope {
    File,
    Crate,
}

/// `evaluated` looks `name` up in the file at `path` or across its crate, then reads and evaluates
/// the single declaration's value text at `depth`, with `open` parentheses already open.
fn evaluated(
    sources: &mut Sources,
    constants: &mut Constants,
    path: &Text,
    name: &Text,
    depth: u32,
    scope: Scope,
    open: usize,
) -> Result<Option<u128>, Refusal> {
    let found = match scope {
        Scope::File => declared(sources, constants, path, name)?,
        Scope::Crate => {
            let holders = crate_constants(sources, constants, path)?;
            let mut found = Vec::new();
            for file in holders.get(name).into_iter().flatten() {
                found.extend(declared(sources, constants, file, name)?);
            }
            found
        }
    };
    let [(source, Some(text))] = found.as_slice() else {
        return Ok(None);
    };
    if depth == 0 || text.len() > MAX_EXPRESSION {
        return Ok(None);
    }
    let Some(node) = text.to_str().and_then(|text| read(text, open)) else {
        return Ok(None);
    };
    value(sources, constants, source, &node, depth)
}

/// `value` evaluates `node` of the value text that the file at `source` declares at `depth`. A
/// binary operation evaluates its left operand, then its right, and a cast evaluates its operand
/// whatever its target.
fn value(
    sources: &mut Sources,
    constants: &mut Constants,
    source: &Text,
    node: &Node,
    depth: u32,
) -> Result<Option<u128>, Refusal> {
    Ok(match node {
        Node::Number(number) => *number,
        Node::Name {
            name: Some(name),
            open,
        } => evaluated(
            sources,
            constants,
            source,
            name,
            depth - 1,
            Scope::File,
            *open,
        )?,
        Node::Rooted {
            name: Some(name),
            open,
        } => evaluated(
            sources,
            constants,
            source,
            name,
            depth - 1,
            Scope::Crate,
            *open,
        )?,
        Node::Name { name: None, .. } | Node::Rooted { name: None, .. } | Node::Elsewhere => None,
        Node::Cast { held, operand } => value(sources, constants, source, operand, depth)?
            .filter(|operand| held.is_some_and(|held| *operand <= held)),
        Node::Binary {
            operator,
            left,
            right,
        } => {
            let left = value(sources, constants, source, left, depth)?;
            let right = value(sources, constants, source, right, depth)?;
            left.zip(right)
                .and_then(|(left, right)| operator.apply(left, right))
        }
    })
}

/// `constant` returns the value of the Rust constant `name` as the file at `path` names it, from
/// the single production declaration that [`declared`] finds in that file. A bare name in a value
/// text is the constant of the declaring file, and a path whose first name is `crate` is the single
/// production declaration of its last name among the files of the declaring file's crate, each one
/// declaration deeper. A path of declarations holds at most [`DEPTH`] of them and at most
/// [`MAX_OPEN`] parentheses open at once, and each value text holds at most [`MAX_EXPRESSION`]
/// code points. `constant` returns `None` for a name with no such declaration or with several, for
/// a declaration without a value text, past those bounds, and for a text outside the lister's syntax.
///
/// A call can start Git, Cargo to build the lister, the lister, and the Python command for a path
/// that ends in `.py`, under the conditions of [`resolve`]: the call is each child's only waiter
/// until the call reaps the child, SIGCHLD stays at its default disposition or at a handler without
/// `SA_NOCLDWAIT`, and SIGPIPE stays ignored until the call returns.
///
/// # Errors
///
/// `constant` returns a fault for a root other than the one `constants` holds. A refusal of a Rust
/// file's read or listing becomes `Rust source <path>: <sentence>`, with `path` as given, and the
/// refusal of a read of a crate's file passes through unchanged. The faults of the reads, the walk
/// of a crate, the lister and [`resolve`] pass through.
pub fn constant(
    sources: &mut Sources,
    constants: &mut Constants,
    path: &Text,
    name: &Text,
) -> Result<Option<u128>, Refusal> {
    evaluated(sources, constants, path, name, DEPTH, Scope::File, 0)
}

#[cfg(test)]
#[path = "constants_tests.rs"]
mod tests;
