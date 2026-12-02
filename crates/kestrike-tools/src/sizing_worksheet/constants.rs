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
use crate::ownership::is_file;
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
#[derive(Debug)]
struct Item {
    symbol: Text,
    value: Option<Arc<Text>>,
}

type Items = HashMap<Text, Vec<Item>>;

type Holders = HashMap<Text, Vec<Text>>;

/// `Constants` caches the answers for one root: an anchor's problem by its path text and symbol, a
/// file's production constants by its path text, and a crate's files by constant name under the
/// text of the crate's directory, so two spellings of one directory hold two tables. Each table keeps the first answer under a key for the value's lifetime:
/// `files` holds the first `Items` successfully produced for each path, and `anchors` holds each
/// `(path, symbol)` pair's first successful `resolve` result. Each lookup returns any refusal or fault
/// and caches only successful answers. The first call binds the root of its `Sources`, and a call
/// under another root returns a fault. Every `Sources` over the bound root shares the cached
/// answers, and each crate-wide lookup finds the crate's directory again before it reads the table.
#[derive(Debug, Default)]
pub struct Constants {
    root: Option<PathBuf>,
    anchors: HashMap<(Text, Text), Option<Text>>,
    files: HashMap<Text, Arc<Items>>,
    crates: HashMap<Text, Arc<Holders>>,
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
///
/// A call can start Git, Cargo to build the lister, the lister, and the Python command for a path
/// that ends in `.py`, under the conditions of [`resolve`]: the call is each child's only waiter
/// until the call reaps the child, SIGCHLD stays at its default disposition or at a handler without
/// `SA_NOCLDWAIT`, and SIGPIPE stays ignored until the call returns.
///
/// # Errors
///
/// `anchored` returns a fault for a root other than the one `constants` holds. The faults of
/// [`resolve`] pass through.
pub(super) fn anchored(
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
    if let Some(items) = constants.files.get(path) {
        return Ok(Arc::clone(items));
    }
    let named = Text::from("Rust source");
    let wrapped = |refusal: Refusal| match refusal.kind() {
        Kind::Refused => Refusal::refused(text!("Rust source ", path, ": ", refusal.sentence())),
        Kind::Fault => refusal,
    };
    let data = match path.to_os() {
        Some(name) => read_file(
            Path::new(&name),
            Form::Text,
            &named,
            Some(sources.blob_limit()),
        )
        .map_err(wrapped)?,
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
        values.insert(Text::from(ahead), Arc::new(Text::from(behind)));
    }
    let mut items = Items::new();
    for row in production("item") {
        if !row
            .text()
            .to_str()
            .is_some_and(|line| CONSTANT_ITEM.is_match(line))
        {
            continue;
        }
        let Some(name) = row.text().split().pop() else {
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

/// `production` returns the value text of each `const` item of the file at `path` under `name`
/// whose anchor [`anchored`] accepts, in the lister's row order, with `None` for an item without a
/// `value` row.
fn production(
    sources: &mut Sources,
    constants: &mut Constants,
    path: &Text,
    name: &Text,
) -> Result<Vec<Option<Arc<Text>>>, Refusal> {
    let items = rust_constants(sources, constants, path)?;
    let mut found = Vec::new();
    for item in items.get(name).into_iter().flatten() {
        if anchored(sources, constants, path, &item.symbol)?.is_none() {
            found.push(item.value.clone());
        }
    }
    Ok(found)
}

/// `declared` returns one pair for each production declaration of the constant `name` in the Rust
/// file at `path`, in the lister's row order: `path` as given, and the declaration's value text or
/// `None` for a declaration without a `value` row. A production declaration is a `const` item of a
/// build without `test` for which [`resolve`] returns no problem; an item with a problem is left
/// out. `path` is the text of an absolute, resolved path below the root of `sources`, as
/// `spelled_path` of the measurement frame gives it: a component of the input's anchor that
/// survives the resolution keeps the anchor's spelling, and a link gives its target's decoded text.
/// [`resolve`] places the file by that text. A relative or
/// unresolved `path` reaches the file reader as given, and the reader uses the process's working
/// directory for a relative path, while [`resolve`] checks `path` under the root of `sources`. The
/// read of the file stands under the blob limit of `sources`.
///
/// A call can start Git, Cargo to build the lister, the lister, and the Python command for a path
/// that ends in `.py`, under the conditions of [`resolve`]: the call is each child's only waiter
/// until the call reaps the child, SIGCHLD stays at its default disposition or at a handler without
/// `SA_NOCLDWAIT`, and SIGPIPE stays ignored until the call returns.
///
/// # Errors
///
/// `declared` returns a fault for a root other than the one `constants` holds and for a production
/// `value` row without ` = `. A refusal of the
/// read or of the lister becomes `Rust source <path>: <sentence>`, with `path` as given. The faults
/// of the read, the lister and [`resolve`] pass through.
pub fn declared(
    sources: &mut Sources,
    constants: &mut Constants,
    path: &Text,
    name: &Text,
) -> Result<Vec<(Text, Option<Text>)>, Refusal> {
    constants.bound(sources)?;
    let found = production(sources, constants, path, name)?;
    Ok(found
        .into_iter()
        .map(|value| (path.clone(), value.map(|value| (*value).clone())))
        .collect())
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
    let Some((directory, shown)) = crate_directory(sources.root(), path)? else {
        return Ok(Arc::default());
    };
    if let Some(holders) = constants.crates.get(&shown) {
        return Ok(Arc::clone(holders));
    }
    let named = Text::from("Rust source");
    let mut holders = Holders::new();
    for (names, file) in rust_files(&directory)? {
        let data = read_file(&file, Form::Path, &named, Some(sources.blob_limit()))?;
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
    constants.crates.insert(shown, Arc::clone(&holders));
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
    if anchor != top || !names.starts_with(&above) {
        return Ok(None);
    }
    for end in (above.len() + 1..names.len()).rev() {
        let parent = &names[..end];
        let mut shown = Text::from(anchor);
        shown.push_text(&Text::join("/", parent));
        let Some(directory) = shown.to_os().map(PathBuf::from) else {
            continue;
        };
        let manifest = is_file(&directory.join("Cargo.toml"))
            .map_err(|error| Refusal::fault(Text::from(error.to_string())))?;
        if manifest {
            return Ok(Some((directory, shown)));
        }
    }
    Ok(None)
}

/// # Errors
///
/// `rust_files` returns a fault for directory-listing errors other than `EACCES` and `EPERM`,
/// `file_type()` errors outside `crate::ownership::ignored`, and errors from `is_file` on `.rs`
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
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => continue,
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
                let regular = is_file(&path)
                    .map_err(|error| Refusal::fault(Text::from(error.to_string())))?;
                if regular {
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
    let named = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_';
    let keyword = "const";
    let mut found = BTreeSet::new();
    let mut from = 0;
    while let Some(offset) = content[from..].find(keyword) {
        let at = from + offset;
        let behind = &content[at + keyword.len()..];
        from = at + 1;
        if content[..at].chars().next_back().is_some_and(word) {
            continue;
        }
        let name = behind.trim_start_matches(|c: char| is_space(u32::from(c)));
        if name.len() == behind.len() || !name.starts_with(|c: char| c.is_ascii_uppercase()) {
            continue;
        }
        let end = name.find(|c: char| !named(c)).unwrap_or(name.len());
        if name[end..].chars().next().is_some_and(word) {
            continue;
        }
        found.insert(Text::from(&name[..end]));
        from = content.len() - name.len() + end;
    }
    found
}

#[derive(Clone, Copy)]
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
enum Node {
    /// Decimal digits, `None` past `u128::MAX`.
    Number(Option<u128>),
    /// A bare name, or the last name of a path whose first name is `crate`.
    Constant {
        name: Text,
        scope: Scope,
        open: usize,
    },
    /// A name outside ASCII alone or in a path, `True`, `False` or `None` as a first name, or a
    /// path whose first name is other than `crate`: a leaf without a value.
    Unread,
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
    /// A name outside ASCII, or `True`, `False` or `None` as a first name.
    Unread,
}

struct Reader {
    chars: Vec<char>,
    at: usize,
}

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
        let rest = self.chars[self.at..].iter().copied();
        let found = expected.chars().count() <= self.chars.len() - self.at
            && rest
                .zip(expected.chars())
                .all(|(held, wanted)| held == wanted);
        if found {
            self.at += expected.chars().count();
        }
        found
    }

    /// `token` reads digits or one name. `first` holds for a name that no `::` precedes. Digits
    /// that hold a nonzero digit behind a leading zero are no token.
    fn token(&mut self, first: bool) -> Option<Token> {
        let start = self.at;
        while self
            .chars
            .get(self.at)
            .is_some_and(|&c| c.is_ascii_alphanumeric() || c == '_' || !c.is_ascii())
        {
            self.at += 1;
        }
        let token: String = self.chars[start..self.at].iter().collect();
        if token.bytes().all(|byte| byte.is_ascii_digit()) {
            let leading = token.starts_with('0') && !token.trim_matches('0').is_empty();
            return (!token.is_empty() && !leading).then_some(Token::Digits(token));
        }
        if token.starts_with(|c: char| c.is_ascii_digit()) {
            return None;
        }
        if !token.is_ascii() || (first && ["True", "False", "None"].contains(&token.as_str())) {
            return Some(Token::Unread);
        }
        (!KEYWORDS.contains(&token.as_str())).then(|| Token::Name(Text::from(token)))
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

    fn deeper(open: usize) -> Option<usize> {
        Some(open + 1).filter(|open| *open <= MAX_OPEN)
    }

    fn expression(&mut self, open: usize) -> Option<Node> {
        if self.eat("(") {
            let open = Self::deeper(open)?;
            let left = self.expression(open)?;
            let operator = self.operator()?;
            let right = self.expression(open)?;
            return self.eat(")").then(|| Node::Binary {
                operator,
                left: Box::new(left),
                right: Box::new(right),
            });
        }
        let first = self.token(true)?;
        if self.eat("(") {
            let held = match first {
                Token::Digits(_) => return None,
                Token::Name(target) => CASTS
                    .iter()
                    .find(|(name, _)| target == *name)
                    .map(|&(_, held)| held),
                Token::Unread => None,
            };
            let operand = self.expression(Self::deeper(open)?)?;
            return self.eat(")").then(|| Node::Cast {
                held,
                operand: Box::new(operand),
            });
        }
        let mut path = match first {
            Token::Digits(digits) => return Some(Node::Number(digits.parse().ok())),
            name => vec![name],
        };
        while self.eat("::") {
            match self.token(false)? {
                Token::Digits(_) => return None,
                name => path.push(name),
            }
        }
        let scope = match path.as_slice() {
            [_] => Scope::File,
            [Token::Name(first), ..] if *first == "crate" => Scope::Crate,
            _ => return Some(Node::Unread),
        };
        let read = path.iter().all(|name| matches!(name, Token::Name(_)));
        Some(match path.pop() {
            Some(Token::Name(name)) if read => Node::Constant { name, scope, open },
            _ => Node::Unread,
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
        Scope::File => production(sources, constants, path, name)?
            .into_iter()
            .map(|value| (path.clone(), value))
            .collect(),
        Scope::Crate => {
            let holders = crate_constants(sources, constants, path)?;
            let mut found = Vec::new();
            for file in holders.get(name).into_iter().flatten() {
                let values = production(sources, constants, file, name)?;
                found.extend(values.into_iter().map(|value| (file.clone(), value)));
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
        Node::Constant { name, scope, open } => {
            evaluated(sources, constants, source, name, depth - 1, *scope, *open)?
        }
        Node::Unread => None,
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
/// the single production declaration that [`declared`] finds in that file. `path` is the text of an
/// absolute, resolved path below the root of `sources`, as `spelled_path` of the measurement frame
/// gives it for the input's anchor. A relative or
/// unresolved `path` reaches the file reader as given, and the reader uses the process's working
/// directory for a relative path, while [`resolve`] checks `path` under the root of `sources`. Each
/// read of a Rust file stands under the blob limit of `sources`. A bare name in a value
/// text is the constant of the declaring file, and a path whose first name is `crate` is the single
/// production declaration of its last name among the files of the declaring file's crate, each one
/// declaration deeper. A path of declarations holds at most [`DEPTH`] of them and at most
/// [`MAX_OPEN`] parentheses open at once, and each value text holds at most [`MAX_EXPRESSION`]
/// code points. `constant` returns `None` for a name with no such declaration or with several, for
/// a declaration without a value text, past those bounds, and for a text outside the lister's syntax.
/// Inside a text, each of these has no value: a cast whose target is outside the twelve of
/// [`CASTS`] or whose operand is above the target's largest value; a sum, a product or a left shift
/// above `u128::MAX`; a difference below zero; a zero divisor; a path whose first name is other
/// than `crate`; and a name or a path with a name outside ASCII. A text with a name among
/// [`KEYWORDS`] is outside the syntax, except `True`, `False` or `None` as a first name, which has
/// no value. `constant` looks up and evaluates a constant again at each reference to it.
///
/// A call can start Git, Cargo to build the lister, the lister, and the Python command for a path
/// that ends in `.py`, under the conditions of [`resolve`]: the call is each child's only waiter
/// until the call reaps the child, SIGCHLD stays at its default disposition or at a handler without
/// `SA_NOCLDWAIT`, and SIGPIPE stays ignored until the call returns.
///
/// # Errors
///
/// `constant` returns a fault for a root other than the one `constants` holds, for a production
/// `value` row without ` = `, and for a `Cargo.toml` whose status cannot be read. A refusal of a Rust
/// file's read or listing becomes `Rust source <path>: <sentence>`, with `path` as given, and the
/// refusal of a read of a crate's file passes through unchanged. The faults of the reads, the walk
/// of a crate, the lister and [`resolve`] pass through.
pub fn constant(
    sources: &mut Sources,
    constants: &mut Constants,
    path: &Text,
    name: &Text,
) -> Result<Option<u128>, Refusal> {
    constants.bound(sources)?;
    evaluated(sources, constants, path, name, DEPTH, Scope::File, 0)
}

#[cfg(test)]
#[path = "constants_tests.rs"]
mod tests;
