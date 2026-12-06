//! The site reading of a scoped file: its production text, its scanned text, its sites in order, and the
//! defects that hide a site from the reading, each as a sentence.
//!
//! A site is one `Ordering` stronger than `Relaxed`, or one fence call, among the tokens of the
//! production text that [`analyzed`] gives. A fence name is an identifier, its `r#` dropped, that holds
//! `fence`; behind `fn` it names a definition and as `$name` before `:` a macro fragment, and neither is
//! a site. Before a parenthesis group it is a call, whose path runs back over `::`, names, a turbofish,
//! generic arguments behind a name, a `$` directly before the fence name, a leading `::` and a leading
//! qualified group. When a plain keyword of [`KEYWORDS`] or `_` precedes a rooted `::`, the path starts
//! at that `::`. A `.` before the path makes the call a method, and a `$` or a name that is no such
//! keyword directly before the path's first token makes its callee one the matcher cannot delimit; each
//! is a defect. A path's leading `<` directly behind a brace group starts the call where
//! [`Members::settled`] reads the group as a statement's end and [`Table::placed`] is false for the
//! call's group; behind every other brace group the `<` may be a comparison, and the callee is one the
//! matcher cannot delimit. A macro fragment is a `$` directly ahead of a name other than `crate`, of a parenthesis
//! group, which is the body of a repetition, or of a brace group; the body of a repetition belongs to
//! the level the repetition stands in. A fragment may stand for any run of tokens, so a fence call is
//! one the matcher cannot delimit where a fragment stands ahead of its name in its statement, the `$`
//! of a `$name(..)` callee apart, or where a `>` stands directly ahead of a `::` of its path in a level
//! that holds a fragment. The statement starts behind the nearest `;` directly in the call's group that
//! is no repetition's separator, or at the group's start; a name with no `;` ahead of it in the body of
//! a repetition has a fragment ahead. The site spans
//! from the path's first token to the call's closing bracket and a `;` whose token starts at that
//! bracket's end. The site reader skips `S::NAME` references to a hook in [`HOOKS`] when the file
//! defines at least one body for the hook and every body contains only doc comments; a body inside the
//! body of a repetition counts as one that holds code. An ordering
//! directly in a fence call's group belongs to the fence; an ordering nested deeper in the fence's
//! arguments is a site of its own.
//!
//! [`read`] counts the sites in the part of a test-only element after its first brace block. It refuses
//! a file whose token table and [`lexemes`] disagree on a string, a char or a comment, at the line of
//! the earliest disagreement.
//!
//! The op of an ordering comes from the atomic method, called as `receiver.method(...)` or as
//! `receiver.method::<..>(...)` with a fragment-free generic argument list, whose argument it is; a
//! fragment in the generic argument list may close the list and name another method, so the call's
//! argument group and the group of every other callee give their orderings no op. The one ordering of
//! a `load`, `store`, `swap` or `fetch_*` call other than `fetch_update` is its
//! last argument: an ordering directly in the call's brackets before it is no site and a defect, and an
//! `S::NAME` mention there is unread. A compare-exchange's success ordering is an `rmw` and its failure
//! ordering a `load`, and `fetch_update`'s set and fetch orderings are an `rmw` and a `load`, each read
//! by argument position up to the first `<`, `>`, `->` or `=>` entry in the call's brackets. Where the
//! own level of an atomic call's brackets holds a macro fragment, every ordering directly in the
//! brackets or directly in a repetition's body there is a defect, since a fragment may stand for a
//! sign, a keyword, a comma or a run of tokens. Where that level holds an outer attribute, a `#`
//! directly ahead of a square group, every ordering directly in the call's brackets is a defect too,
//! since the compiler may drop the argument under the attribute. The op of a
//! strength constant, a `const NAME: Ordering` item, comes from each `S::NAME` mention in the file's
//! scanned text: the mentions must all sit in atomic calls of one op. A path that a fragment builds is a
//! mention with no op: a path to the constant `NAME` with a fragment in its qualifier, as `$any::NAME`,
//! and a path such as `S::$any` mentions every constant when its final name is a fragment and its
//! qualifier is `S` or contains a fragment. The matcher of a `macro_rules!` arm matches input tokens,
//! so [`read`] excludes fragment-built matcher paths from every constant's mentions. A
//! constant with no mention
//! takes its op from the pin the caller gives for the file and a name [`same_name`] reads as the
//! constant's, and is unread
//! without one; [`EXTERNAL`] holds the catalog's pins. A constant counts as one only where `const NAME: Ordering =` and its initializer's
//! `Ordering::` path start on one line at the file's top or directly in a brace group, outside the body
//! of every repetition; otherwise [`read`] counts that path as an ordinary ordering site.
//!
//! The production text spells each ordering variant as part of an `Ordering::` path and names each fence
//! path only in a fence call, a macro fragment, or a forwarder invocation
//! `name!(<type>, std::sync::atomic::fence);`. Each fence site that starts with `$` sits in the brace
//! group of a `macro_rules!` definition whose sole arm is `($name:ty, $fence:path) => {..}`. That macro
//! has at least one production invocation. Each invocation passes `std::sync::atomic::fence` and occurs
//! outside all other macro groups. The invocations form a contiguous token sequence immediately after
//! the definition in the same group. Each invoked forwarder holds a fence site that starts with `$`.
//! Only sites that start with `$` trigger the forwarder requirements. The production-text rules must
//! identify a unique end for each test-only element. Each departure from these rules is a defect.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io;
use std::ops::Range;

use crate::production_text::analyzed;
use crate::rust_text::{Lexeme, lexemes};
use crate::rust_tokens::{self, Bracket, Entry, Kind as Token, LiteralKind, Refusal, Tokens};
use crate::text::{LONE_RETURN, lone_return, newlines};

/// The hooks a strength type defines, which a file mentions as `S::NAME`.
pub const HOOKS: [&str; 5] = [
    "fence_park",
    "fence_clear",
    "fence_pin",
    "fence_retire",
    "fence_certify",
];

/// The op of a strength constant whose consumer lies outside its file, keyed by the defining file and the
/// constant's name: `RELOAD` of `storage/credit.rs` reaches `record_credits` in `storage/lease.rs` as
/// `S::RELOAD`, and both of its `credit::credits` calls load with it.
pub const EXTERNAL: &[Pin] = &[("crates/kestrike/src/storage/credit.rs", "RELOAD", Op::Load)];

/// A strength constant's op pinned by hand: the defining file, the constant's name and the op.
pub type Pin = (&'static str, &'static str, Op);

/// An `Ordering` variant stronger than `Relaxed`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strength {
    SeqCst,
    AcqRel,
    Acquire,
    Release,
}

impl Strength {
    pub fn name(self) -> &'static str {
        match self {
            Self::SeqCst => "SeqCst",
            Self::AcqRel => "AcqRel",
            Self::Acquire => "Acquire",
            Self::Release => "Release",
        }
    }

    fn of(name: &str) -> Option<Self> {
        match name {
            "SeqCst" => Some(Self::SeqCst),
            "AcqRel" => Some(Self::AcqRel),
            "Acquire" => Some(Self::Acquire),
            "Release" => Some(Self::Release),
            _ => None,
        }
    }
}

/// The operation an ordering orders, or `Unread` where the reading reads none.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Op {
    Load,
    Store,
    Rmw,
    Unread,
}

impl Op {
    pub fn name(self) -> &'static str {
        match self {
            Self::Load => "load",
            Self::Store => "store",
            Self::Rmw => "rmw",
            Self::Unread => "unread",
        }
    }
}

/// What a site is: an ordering with the op it orders, or a fence call with the offset of its opening
/// bracket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Ordering { strength: Strength, op: Op },
    Fence { open: usize },
}

/// One site: for an ordering, the span of its `Ordering::Variant` path; for a fence call, the span from
/// its path to the end of the call and a `;` directly after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Site {
    start: usize,
    end: usize,
    kind: Kind,
}

impl Site {
    pub fn start(&self) -> usize {
        self.start
    }

    pub fn end(&self) -> usize {
        self.end
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// The op's name as the catalog spells it: `fence` for a fence call.
    pub fn op_name(&self) -> &'static str {
        match self.kind {
            Kind::Ordering { op, .. } => op.name(),
            Kind::Fence { .. } => "fence",
        }
    }
}

/// The reading of one scoped file. Each defect names the file and, where the defect has one place, its
/// line. Where `read` refuses the file, `refusal` holds its refusal and `sites` and `defects` are empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reading {
    production: String,
    scanned: String,
    sites: Vec<Site>,
    defects: Vec<String>,
    refusal: Option<SourceRefusal>,
}

impl Reading {
    pub fn production(&self) -> &str {
        &self.production
    }

    pub fn scanned(&self) -> &str {
        &self.scanned
    }

    /// The sites in the order of their starts.
    pub fn sites(&self) -> &[Site] {
        &self.sites
    }

    pub fn defects(&self) -> &[String] {
        &self.defects
    }

    pub fn refusal(&self) -> Option<&SourceRefusal> {
        self.refusal.as_ref()
    }
}

/// A scoped file's refusal: the token reader's, the line where the token reader and the test-only
/// reading lex the file differently, or the line of a carriage return that no line feed follows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceRefusal {
    Tokens(Refusal),
    Apart { line: usize },
    Return { line: usize },
}

impl SourceRefusal {
    pub fn line(&self) -> usize {
        match self {
            Self::Tokens(refusal) => refusal.line(),
            Self::Apart { line } | Self::Return { line } => *line,
        }
    }

    /// `lines` takes a Rust source with the file's own line endings and returns it with each `\r\n`
    /// as `\n`.
    ///
    /// # Errors
    ///
    /// If `text` contains a lone `\r`, `lines` returns [`SourceRefusal::Return`] with its line number.
    pub fn lines(text: String) -> Result<String, Self> {
        match lone_return(&text) {
            Some(line) => Err(Self::Return { line }),
            None => Ok(newlines(text)),
        }
    }

    /// `into_error` wraps the refusal in an [`io::ErrorKind::InvalidData`] error from which
    /// [`SourceRefusal::of`] returns it.
    pub fn into_error(self) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidData, self)
    }

    /// The refusal `error` carries, when [`SourceRefusal::into_error`] made it.
    pub fn of(error: &io::Error) -> Option<&Self> {
        error.get_ref().and_then(|inner| inner.downcast_ref())
    }
}

impl std::error::Error for SourceRefusal {}

impl fmt::Display for SourceRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Tokens(refusal) => refusal.reason().fmt(f),
            Self::Apart { .. } => {
                f.write_str("the token reader and the test-only reading lex this file differently")
            }
            Self::Return { .. } => f.write_str(LONE_RETURN),
        }
    }
}

/// The strict and reserved keywords of the 2024 edition that are no path segment: all of them but
/// `crate`, `self`, `super` and `Self` (Rust Reference, Keywords and Paths).
const KEYWORDS: [&str; 48] = [
    "as", "break", "const", "continue", "else", "enum", "extern", "false", "fn", "for", "if",
    "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "static",
    "struct", "trait", "true", "type", "unsafe", "use", "where", "while", "async", "await", "dyn",
    "abstract", "become", "box", "do", "final", "macro", "override", "priv", "typeof", "unsized",
    "virtual", "yield", "try", "gen",
];

#[derive(Clone, Copy)]
struct View<'t> {
    source: &'t str,
    production: &'t str,
    scanned: &'t str,
}

/// The 1-based line of `offset` in `text`; `offset` is at most `text.len()`.
pub fn line_of(text: &str, offset: usize) -> usize {
    text.as_bytes()[..offset]
        .iter()
        .filter(|&&byte| byte == b'\n')
        .count()
        + 1
}

/// The offset of the innermost bracket open at `offset`.
pub(super) fn opener(scanned: &str, offset: usize) -> Option<usize> {
    let mut depth = 0_usize;
    for (index, &byte) in scanned.as_bytes()[..offset].iter().enumerate().rev() {
        match byte {
            b')' | b']' | b'}' => depth += 1,
            b'(' | b'[' | b'{' if depth == 0 => return Some(index),
            b'(' | b'[' | b'{' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// The offset of the `{` that opens the body of an item whose header continues at `index`, or `None` when
/// a `;` outside brackets ends it as a declaration.
pub(super) fn body_open(text: &str, index: usize) -> Option<usize> {
    let mut depth = 0_isize;
    for (position, &byte) in text.as_bytes().iter().enumerate().skip(index) {
        match byte {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth -= 1,
            b'{' if depth == 0 => return Some(position),
            b';' if depth == 0 => return None,
            _ => {}
        }
    }
    None
}

/// The source's text of `start..end` with each character the scanned text blanks as one space.
fn spelled(view: View<'_>, start: usize, end: usize) -> String {
    view.source[start..end]
        .char_indices()
        .map(|(offset, c)| {
            let at = start + offset;
            if view.scanned[at..].starts_with(c) {
                c
            } else {
                ' '
            }
        })
        .collect()
}

/// Whether `name` is an atomic method that takes one ordering, its last argument: `load`, `store`,
/// `swap` or a `fetch_` method other than `fetch_update`.
fn single_ordering(name: &str) -> bool {
    matches!(name, "load" | "store" | "swap")
        || (name.starts_with("fetch_") && name != "fetch_update")
}

pub(super) fn in_production(production: &str, offset: usize) -> bool {
    production
        .as_bytes()
        .get(offset)
        .is_some_and(|&byte| byte != b' ')
}

pub(super) fn direct_entries(tokens: &Tokens, group: Option<usize>) -> Vec<(usize, &Entry)> {
    tokens.direct_entries(group).into_iter().flatten().collect()
}

pub(super) fn ident<'t>(source: &'t str, entry: &Entry) -> Option<&'t str> {
    match entry.kind() {
        Token::Ident { raw } => source[entry.range()].get(if *raw { 2 } else { 0 }..),
        _ => None,
    }
}

pub(super) fn sign<'t>(source: &'t str, entry: &Entry) -> Option<&'t str> {
    matches!(entry.kind(), Token::Punct).then(|| &source[entry.range()])
}

enum Reach {
    Closed(usize),
    Ended,
    Open,
}

/// What [`Members::walk`] reads from a group: the entry ranges of its arguments, the position of a `<`
/// that opens a list no `>` closes, and the position of the `<` of each list it closes, keyed by the
/// position of that list's `>`.
struct Walk {
    arguments: Vec<Range<usize>>,
    open: Option<usize>,
    closes: BTreeMap<usize, usize>,
}

/// What [`Members::statements`] reads from a group whose entries are statements: `ends` maps the
/// position of each brace group at which the walk ends a statement to whether
/// [`Members::settled`] credits it, and `undecided` holds the range of each statement that
/// [`Statement::Runs`] marks as undecided.
struct Statements {
    ends: BTreeMap<usize, bool>,
    undecided: Vec<Range<usize>>,
}

/// How [`Members::statement`] ends the statement at `at`: `Block` holds the position of the brace group
/// that ends it, and `Runs` the position `next` behind its `;`, or the group's length; `undecided` marks
/// a flow statement whose entries up to `next` hold a brace group. `settled` is set where the
/// statement's own tokens show that the compiler ends it at `end`: a brace group behind attributes,
/// doc comments, a label and the words `pub`, `unsafe`, `extern` and `const` alone, a `loop` body,
/// the last body of a flow statement with a [`Members::plain`] header, an item's body, and a
/// braced macro's group. A value of `false` says the tokens do not show it; the compiler may still
/// end the statement there.
enum Statement {
    Block { end: usize, settled: bool },
    Runs { next: usize, undecided: bool },
}

/// How [`Members::angle`] reads one `<`. A `List` closes at the position `close`; `binder` marks the
/// list of a `for` binder, whose `>` a turbofish or a qualified path's `::` never follows, so a `<`
/// behind it is read afresh.
enum Angle {
    List { close: usize, binder: bool },
    Open,
    Shift,
    Sign,
}

pub(super) struct Members<'t> {
    source: &'t str,
    entries: Vec<(usize, &'t Entry)>,
    statement_list: bool,
    statements: OnceCell<Statements>,
}

impl<'t> Members<'t> {
    pub(super) fn new(source: &'t str, entries: Vec<(usize, &'t Entry)>) -> Self {
        Members::within(source, entries, false)
    }

    fn within(source: &'t str, entries: Vec<(usize, &'t Entry)>, statement_list: bool) -> Self {
        Members {
            source,
            entries,
            statement_list,
            statements: OnceCell::new(),
        }
    }

    pub(super) fn entry(&self, at: usize) -> Option<&'t Entry> {
        self.entries.get(at).map(|&(_, entry)| entry)
    }

    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(super) fn index(&self, at: usize) -> Option<usize> {
        self.entries.get(at).map(|&(index, _)| index)
    }

    pub(super) fn position(&self, index: usize) -> Option<usize> {
        self.entries
            .binary_search_by_key(&index, |&(index, _)| index)
            .ok()
    }

    pub(super) fn sign(&self, at: usize) -> Option<&'t str> {
        self.entry(at).and_then(|entry| sign(self.source, entry))
    }

    pub(super) fn ident(&self, at: usize) -> Option<&'t str> {
        self.entry(at).and_then(|entry| ident(self.source, entry))
    }

    fn keyword(&self, at: usize) -> bool {
        let behind = at.checked_sub(1).and_then(|before| self.sign(before));
        self.bare(at)
            && !matches!(self.ident(at), Some("_" | "true" | "false"))
            && !matches!(behind, Some("." | "$"))
    }

    fn name(&self, at: usize) -> bool {
        self.ident(at).is_some_and(|name| name != "_") && !self.keyword(at)
    }

    fn text(&self, at: usize) -> Option<&'t str> {
        self.entry(at).map(|entry| &self.source[entry.range()])
    }

    fn bracket(&self, at: usize) -> Option<Bracket> {
        match self.entry(at)?.kind() {
            Token::Group { bracket, .. } => Some(*bracket),
            _ => None,
        }
    }

    fn bare(&self, at: usize) -> bool {
        self.entry(at)
            .is_some_and(|entry| matches!(entry.kind(), Token::Ident { raw: false }))
            && self
                .ident(at)
                .is_some_and(|name| name == "_" || KEYWORDS.contains(&name))
    }

    /// Whether an operand may start behind the entry at `before`: a label behind `break`, an attribute's
    /// `[..]` behind `#` or `#!`, a doc comment, or a brace group that ends a statement of a group whose
    /// entries are statements.
    fn opens_after(&self, before: usize) -> bool {
        let prior = before.checked_sub(1);
        match self.entry(before).map(Entry::kind) {
            Some(Token::Lifetime) => prior.is_some_and(|word| self.word(word, "break")),
            Some(Token::DocComment) => true,
            Some(Token::Group {
                bracket: Bracket::Square,
                ..
            }) => prior.is_some_and(|pound| {
                self.sign(pound) == Some("#")
                    || (self.sign(pound) == Some("!")
                        && pound.checked_sub(1).and_then(|at| self.sign(at)) == Some("#"))
            }),
            Some(Token::Group {
                bracket: Bracket::Brace,
                ..
            }) => self.statements().ends.contains_key(&before),
            _ => false,
        }
    }

    fn word(&self, at: usize, word: &str) -> bool {
        self.keyword(at) && self.ident(at) == Some(word)
    }

    fn touches(&self, at: usize, next: &str) -> bool {
        let (Some(entry), Some(after)) = (self.entry(at), self.entry(at + 1)) else {
            return false;
        };
        self.sign(at + 1) == Some(next) && entry.range().end == after.range().start
    }

    fn relational(&self, at: usize) -> bool {
        self.touches(at, "=") || (self.touches(at, "<") && self.touches(at + 1, "="))
    }

    fn paired(&self, close: usize) -> Option<usize> {
        let mut depth = 0_usize;
        let opened = (0..=close).rev().find(|&here| {
            match self.sign(here) {
                Some(">") => depth += 1,
                Some("<") if !self.relational(here) => depth = depth.saturating_sub(1),
                _ => {}
            }
            depth == 0
        })?;
        matches!(self.reach(opened), Reach::Closed(end) if end == close).then_some(opened)
    }

    /// Pass `true` for `ended` when the entry before `at` is a `!` that [`Members::cast_type`] identifies
    /// by position, or a `>` that closed a list. [`Members::walk`] passes `false` behind the `>` of a
    /// `for<..>` binder, so an operand may start there. `continue` takes no operand, so the entry
    /// after `continue` yields `false` from `operand_start`.
    fn operand_start(&self, at: usize, ended: bool) -> bool {
        let Some(before) = at.checked_sub(1) else {
            return true;
        };
        match self.sign(before) {
            Some(">" | "!") => !ended,
            Some("::" | "?" | "#" | "$") => false,
            Some(_) => true,
            None if self.word(before, "continue") => false,
            None => self.keyword(before) || self.opens_after(before),
        }
    }

    fn holds_commas(&self, at: usize) -> bool {
        at.checked_sub(1).is_some_and(|before| {
            self.sign(before) == Some("::") || self.name(before) || self.word(before, "for")
        })
    }

    /// `cast_type` scans a cast's target type from `at`, immediately after `as`. It returns the positions
    /// of path segments' generic argument openers (`<`) in ascending order, and the position of a `!`
    /// that the scan reaches after skipping prefixes in the target or return type. The scan skips these
    /// prefixes: `*`, `&`, `const`, `mut`, `dyn`, a lifetime and a closed `for<..>` binder. It then
    /// takes `!`, or `fn`, which may follow `unsafe` and `extern` with or without a string literal, or
    /// a path that may start with `::` or with a closed `<..>` followed by `::`. The scan recognizes
    /// `::`-separated segments. A segment is a name, or `$` followed by a name that is `crate` or
    /// precedes `::`. A segment's argument list follows its name or its `::`. If a parenthesis group
    /// follows `fn` or occupies a segment's argument-list position and `->` follows the group, the scan
    /// applies the same rules to the return type. If a segment's argument list stays open, the scan
    /// records its `<` and stops.
    fn cast_type(&self, mut at: usize) -> (Vec<usize>, Option<usize>) {
        let mut lists = Vec::new();
        let list = |open: usize| self.sign(open) == Some("<") && !self.relational(open);
        let close_of = |open: usize| match list(open).then(|| self.reach(open)) {
            Some(Reach::Closed(close)) => Some(close),
            _ => None,
        };
        let kind = |at: usize| self.entry(at).map(Entry::kind);
        let prefix = |at: usize| {
            matches!(self.sign(at), Some("*" | "&"))
                || ["const", "mut", "dyn"]
                    .iter()
                    .any(|word| self.word(at, word))
                || matches!(kind(at), Some(Token::Lifetime))
        };
        loop {
            loop {
                let binder = self.word(at, "for").then(|| close_of(at + 1)).flatten();
                match binder {
                    Some(close) => at = close + 1,
                    None if prefix(at) => at += 1,
                    None => break,
                }
            }
            if self.sign(at) == Some("!") {
                return (lists, Some(at));
            }
            let mut pointer = at + usize::from(self.word(at, "unsafe"));
            if self.word(pointer, "extern") {
                pointer += 1;
                let abi = matches!(
                    kind(pointer),
                    Some(Token::Literal {
                        kind: LiteralKind::Str | LiteralKind::RawStr,
                        ..
                    })
                ) && self
                    .text(pointer)
                    .is_some_and(|text| text.ends_with(['"', '#']));
                pointer += usize::from(abi);
            }
            let group = if self.word(pointer, "fn") {
                pointer + 1
            } else {
                match close_of(at) {
                    Some(close) if self.sign(close + 1) == Some("::") => at = close + 2,
                    None if self.sign(at) == Some("::") => at += 1,
                    _ => {}
                }
                loop {
                    let name = at + usize::from(self.sign(at) == Some("$"));
                    let joined = self.sign(name + 1) == Some("::");
                    let whole = name > at && !joined && self.ident(name) != Some("crate");
                    if !self.name(name) || whole {
                        return (lists, None);
                    }
                    let arguments = name + 1 + usize::from(joined);
                    if self.bracket(arguments) == Some(Bracket::Parenthesis) {
                        break arguments;
                    }
                    at = name + 1;
                    if list(arguments) {
                        lists.push(arguments);
                        let Some(close) = close_of(arguments) else {
                            return (lists, None);
                        };
                        at = close + 1;
                    }
                    if self.sign(at) != Some("::") {
                        return (lists, None);
                    }
                    at += 1;
                }
            };
            let returns = self.bracket(group) == Some(Bracket::Parenthesis)
                && self.sign(group + 1) == Some("->");
            if !returns {
                return (lists, None);
            }
            at = group + 2;
        }
    }

    fn reach(&self, at: usize) -> Reach {
        let mut lists = vec![(at, self.holds_commas(at))];
        for here in at + 1..self.entries.len() {
            let Some(&(opened, holds)) = lists.last() else {
                break;
            };
            match self.sign(here) {
                Some("<") if !self.relational(here) => {
                    lists.push((here, self.holds_commas(here)));
                }
                Some(">") => {
                    lists.pop();
                    if lists.is_empty() {
                        return Reach::Closed(here);
                    }
                }
                Some("=>" | ";") => return Reach::Ended,
                Some(",") if here == opened + 1 || !holds => return Reach::Ended,
                _ => {}
            }
        }
        Reach::Open
    }

    /// The arguments of the group. Where [`Members::fragment`] finds a fragment, the walk's pairing
    /// of `<`, `>` and `|` is unknown, and the result holds the first argument alone, and only where
    /// that argument is one entry: the comma behind one leading entry separates whatever the
    /// fragments stand for.
    pub(super) fn split(&self) -> Vec<Range<usize>> {
        let mut arguments = self.walk().arguments;
        if self.fragment().is_some() {
            arguments.truncate(1);
            arguments.retain(|first| first.len() == 1);
        }
        arguments
    }

    /// The position of the first macro fragment directly in the group: a `$` that
    /// [`Members::dollar`] takes as one. A fragment may stand for a sign, a keyword, a comma or a run
    /// of tokens, so the walk cannot know which `<`, `>` and `|` of the group pair.
    pub(super) fn fragment(&self) -> Option<usize> {
        (0..self.len()).find(|&at| self.dollar(at))
    }

    /// The position of the first outer attribute directly in the group: a `#` directly ahead of a
    /// square group. The compiler may drop the argument of a call that stands under one.
    pub(super) fn attribute(&self) -> Option<usize> {
        (0..self.len())
            .find(|&at| self.sign(at) == Some("#") && self.bracket(at + 1) == Some(Bracket::Square))
    }

    /// Whether the `$` at `at` starts a macro fragment, a repetition or a metavariable expression: a
    /// name other than `crate`, a parenthesis group or a brace group stands directly behind it. The
    /// name may be raw, a keyword or `_`. Behind every other `$` of a macro's body the compiler
    /// expects a name.
    fn dollar(&self, at: usize) -> bool {
        let fragment = self.ident(at + 1).is_some_and(|name| name != "crate");
        let group = matches!(
            self.bracket(at + 1),
            Some(Bracket::Parenthesis | Bracket::Brace)
        );
        self.sign(at) == Some("$") && (fragment || group)
    }

    /// The position of the operator `*`, `+` or `?` of the macro repetition whose body is the group
    /// at `body`: directly behind the body, or behind a separator of one entry or of up to three signs.
    /// A `*` or `+` with `=` touching it is the separator `*=` or `+=`.
    fn repeats(&self, body: usize) -> Option<usize> {
        let repetition = body
            .checked_sub(1)
            .is_some_and(|dollar| self.dollar(dollar))
            && self.bracket(body) == Some(Bracket::Parenthesis);
        let operator = |at: usize| match self.sign(at) {
            Some("*" | "+") => !self.touches(at, "="),
            sign => sign == Some("?"),
        };
        let found = (body + 1..=body + 4).find(|&at| operator(at))?;
        let signs = (body + 1..found).all(|at| self.sign(at).is_some());
        (repetition && (signs || found == body + 2)).then_some(found)
    }

    /// `expands` recognizes an identifier other than `crate` immediately after `$`, or the operator of
    /// a macro repetition.
    pub(super) fn expands(&self, at: usize) -> bool {
        match self.sign(at) {
            Some(_) => (at.saturating_sub(4)..at).any(|body| self.repeats(body) == Some(at)),
            None => {
                self.ident(at).is_some()
                    && at.checked_sub(1).is_some_and(|dollar| self.dollar(dollar))
            }
        }
    }

    /// The position where the statement of the entry at `at` starts: behind the nearest `;` ahead of
    /// it directly in the group, or the group's start. A `;` directly behind a repetition's body is
    /// that repetition's separator and starts no statement.
    fn begins(&self, at: usize) -> usize {
        let ends = |here: &usize| {
            self.sign(*here) == Some(";")
                && !here
                    .checked_sub(2)
                    .is_some_and(|dollar| self.repeats(dollar + 1).is_some())
        };
        (0..at).rev().find(ends).map_or(0, |end| end + 1)
    }

    /// Whether a macro fragment stands in the qualifier of the path whose `::` is at `colons`: among
    /// the segments that `::` joins up to that `::`, each a name, a fragment's name, a repetition or
    /// an angle list that closes there. A `>` that pairs with no `<` may close a list that a fragment
    /// of its statement opens, since a generic list holds no `;` at its own level.
    fn built(&self, colons: usize) -> bool {
        let mut at = colons;
        while let Some(last) = at.checked_sub(1) {
            if self.sign(last) == Some(">") {
                let mut depth = 0_usize;
                let open = (self.begins(last)..=last).rev().find(|&here| {
                    match self.sign(here) {
                        Some(">") => depth += 1,
                        Some("<") => depth = depth.saturating_sub(1),
                        _ => {}
                    }
                    depth == 0
                });
                return (open.unwrap_or_else(|| self.begins(last))..last)
                    .any(|here| self.dollar(here));
            }
            if self.expands(last) {
                return true;
            }
            let joined = last
                .checked_sub(1)
                .filter(|&path| self.ident(last).is_some() && self.sign(path) == Some("::"));
            let Some(path) = joined else {
                return false;
            };
            at = path;
        }
        false
    }

    /// `method` returns the written method name when the group at `at` is the argument list of
    /// `.name(..)`, or of `.name::<..>(..)` with a fragment-free type argument list. A fragment in
    /// the list may close it and name another method, so that callee and every other form yield
    /// `None`.
    fn method(&self, at: usize) -> Option<&'t str> {
        let mut name = at.checked_sub(1)?;
        if self.sign(name) == Some(">") {
            let opened = self.paired(name)?;
            let written = !(opened..name).any(|here| self.dollar(here))
                && opened.checked_sub(1).and_then(|path| self.sign(path)) == Some("::");
            name = opened.checked_sub(2).filter(|_| written)?;
        }
        let dot = name.checked_sub(1)?;
        (self.sign(dot) == Some("."))
            .then(|| self.ident(name))
            .flatten()
    }

    /// `angle` classifies the `<` at `at`. `cast` holds the openers that [`Members::cast_type`] returned
    /// for the cast the `<` follows.
    fn angle(&self, at: usize, ended: bool, cast: &[usize]) -> Angle {
        if self.relational(at) {
            return Angle::Sign;
        }
        let binder = at
            .checked_sub(1)
            .is_some_and(|before| self.word(before, "for"));
        let bound = cast.binary_search(&at).is_ok()
            || at
                .checked_sub(1)
                .is_some_and(|before| self.sign(before) == Some("::"));
        let lifetime = at.checked_sub(1).and_then(|before| self.entry(before));
        let lifetime = lifetime.is_some_and(|entry| matches!(entry.kind(), Token::Lifetime))
            && !at
                .checked_sub(2)
                .is_some_and(|word| self.word(word, "continue"));
        if bound || lifetime || self.operand_start(at, ended) {
            match self.reach(at) {
                Reach::Closed(close) if bound || binder || self.sign(close + 1) == Some("::") => {
                    Angle::List { close, binder }
                }
                Reach::Open if bound => Angle::Open,
                _ => Angle::Sign,
            }
        } else if self.touches(at, "<") {
            Angle::Shift
        } else {
            Angle::Sign
        }
    }

    fn walk(&self) -> Walk {
        let (mut arguments, mut open, mut start) = (Vec::new(), None, 0);
        let (mut at, mut closed, mut closes, mut pattern) = (0, false, BTreeMap::new(), false);
        // `cast` and `never` describe the cast behind the last `as` this walk met. `angle` closes each
        // binder, qualified head and segment list that `cast_type` passed over at the same `>`, and
        // `cast_type` stops at the first unclosed list, so the walk meets the next `as` behind every
        // opener in `cast`.
        let (mut cast, mut never) = (Vec::new(), None);
        while at < self.entries.len() {
            let eq = self.sign(at) == Some("=") && (at == 0 || self.sign(at - 1) != Some("."));
            if self.word(at, "let") || (self.word(at, "for") && self.sign(at + 1) != Some("<")) {
                pattern = true;
            } else if eq || self.sign(at) == Some(",") {
                pattern = false;
            }
            // An `as` between the group of a repetition `$(..)` and its operator `*` or `+` is the
            // repetition's separator, so `cast` and `never` keep the cast the walk met before it.
            let separator = at >= 2
                && self.sign(at - 2) == Some("$")
                && self.bracket(at - 1) == Some(Bracket::Parenthesis)
                && matches!(self.sign(at + 1), Some("*" | "+"));
            if self.word(at, "as") && !separator {
                (cast, never) = self.cast_type(at + 1);
            }
            let ended = closed || never.is_some_and(|never| never + 1 == at);
            match self.sign(at) {
                Some("<") => match self.angle(at, ended, &cast) {
                    Angle::List { close, binder } => {
                        closes.insert(close, at);
                        at = close + 1;
                        closed = !binder;
                        continue;
                    }
                    Angle::Open => open = Some(at),
                    Angle::Shift => at += 1,
                    Angle::Sign => {}
                },
                Some("|") if !pattern && self.operand_start(self.attributed(at), ended) => {
                    let end = self.entries.len();
                    let bar = (at + 1..end)
                        .take_while(|&here| {
                            !matches!(self.sign(here), Some("=>" | ";")) && !self.word(here, "if")
                        })
                        .find(|&here| self.sign(here) == Some("|"));
                    if let Some(close) = bar {
                        at = close;
                        if self.sign(close + 1) == Some("->") {
                            let mut depth = 0_usize;
                            let body = (close + 2..end)
                                .take_while(|&here| !matches!(self.sign(here), Some(";" | "=>")))
                                .filter(|&here| {
                                    match self.sign(here) {
                                        Some("<") => depth += 1,
                                        Some(">") => depth = depth.saturating_sub(1),
                                        _ => {}
                                    }
                                    depth == 0
                                })
                                .find(|&here| self.bracket(here) == Some(Bracket::Brace));
                            at = body.unwrap_or(close);
                        }
                    }
                }
                Some("|") if self.touches(at, "|") => at += 1,
                Some(",") => {
                    arguments.push(start..at);
                    start = at + 1;
                }
                _ => {}
            }
            closed = false;
            at += 1;
        }
        arguments.push(start..self.entries.len());
        Walk {
            arguments,
            open,
            closes,
        }
    }

    fn statements(&self) -> &Statements {
        self.statements.get_or_init(|| {
            let mut statements = Statements {
                ends: BTreeMap::new(),
                undecided: Vec::new(),
            };
            // A group that directly holds `=>` lists the arms of a match or of a macro, and its
            // entries are patterns, guards and arm bodies.
            let arms = (0..self.len()).any(|at| self.sign(at) == Some("=>"));
            let mut known = !arms;
            let mut at = 0;
            while self.statement_list && at < self.len() {
                let next = match self.statement(at) {
                    Statement::Block { end, settled } => {
                        known = known && settled && self.unbroken(at, end);
                        statements.ends.insert(end, known);
                        end + 1
                    }
                    Statement::Runs { next, undecided } => {
                        if undecided {
                            statements.undecided.push(at..next);
                        }
                        known = !arms;
                        next
                    }
                };
                at = next.max(at + 1);
            }
            statements
        })
    }

    fn undecided(&self, at: usize) -> bool {
        let ranges = &self.statements().undecided;
        let next = ranges.partition_point(|range| range.end <= at);
        ranges.get(next).is_some_and(|range| range.contains(&at))
    }

    /// Whether the read entries of `from..=end`, the read entry ahead of `from` and the one behind
    /// `end` are neighbours among the direct entries of the group in the token table, with `from`
    /// the group's first entry where no read entry stands ahead of it. A test-only element that
    /// the production text blanks breaks the run where it stood.
    fn unbroken(&self, from: usize, end: usize) -> bool {
        let joined = |at: usize| {
            self.entry(at)
                .zip(self.entry(at + 1))
                .is_some_and(|(entry, next)| entry.place() + 1 == next.place())
        };
        let first = match from.checked_sub(1) {
            Some(before) => joined(before),
            None => self.entry(from).is_some_and(|entry| entry.place() == 0),
        };
        first && (from..=end).all(joined)
    }

    /// Whether the walk credits the brace group at `at` as a settled end, by induction over the
    /// group's statements. A known start is the first entry of a group that holds no `=>` directly,
    /// the entry behind a `;` that ends a statement there, and the entry behind a settled end. A
    /// settled end is the end [`Members::statement`] marks as settled for a statement at a known
    /// start, where [`Members::unbroken`] holds for the statement. [`fence_calls`] reads a `<` behind
    /// a settled end as a path's start and refuses a `<` behind every other brace group.
    fn settled(&self, at: usize) -> bool {
        self.statements().ends.get(&at) == Some(&true)
    }

    /// Whether the header of a flow statement, the entries of `from..end`, shows the compiler the
    /// bodies [`Members::flow_end`] reads. The rule reads the header's direct entries: each brace
    /// group among them stands directly ahead of `else`, and each keyword other than `true` and
    /// `false` is `let`, `in`, `as`, `mut`, `ref`, `else`, an `if` directly behind `else`, or
    /// `await` behind `.`. The operand of `return` or `break` may be a struct literal, a closure
    /// with a return type, which `->` marks, takes a block as its body, a keyword behind `.` may
    /// take a block, and a brace group of a pattern, of a nested flow expression or behind another
    /// keyword may be an operand.
    fn plain(&self, from: usize, end: usize) -> bool {
        (from..end).all(|place| {
            let spelled =
                self.bare(place) && !matches!(self.ident(place), Some("_" | "true" | "false"));
            if self.bracket(place) == Some(Bracket::Brace) {
                self.word(place + 1, "else")
            } else if spelled {
                ["let", "in", "as", "mut", "ref", "else"]
                    .iter()
                    .any(|word| self.word(place, word))
                    || (self.word(place, "if") && self.word(place - 1, "else"))
                    || (self.ident(place) == Some("await") && self.sign(place - 1) == Some("."))
            } else {
                self.sign(place) != Some("->")
            }
        })
    }

    /// The statement at position `at`, past its attributes, doc comments, label and the words `pub`,
    /// `unsafe`, `async`, `extern`, `const` and `move`. A leading brace group, a `loop` body, a flow
    /// statement's last body, an item's body and a braced macro's group end it. An item whose header
    /// ends in `;` runs through that `;`; every remaining statement runs through its first `;` or to the
    /// end of the group.
    fn statement(&self, mut at: usize) -> Statement {
        let first = at;
        loop {
            let inner = usize::from(self.sign(at + 1) == Some("!"));
            if self.sign(at) == Some("#") && self.bracket(at + 1 + inner) == Some(Bracket::Square) {
                at += 2 + inner;
            } else if matches!(self.entry(at).map(Entry::kind), Some(Token::DocComment)) {
                at += 1;
            } else if matches!(self.entry(at).map(Entry::kind), Some(Token::Lifetime))
                && self.sign(at + 1) == Some(":")
            {
                at += 2;
            } else {
                break;
            }
        }
        loop {
            if ["pub", "unsafe", "async", "extern", "const", "move"]
                .iter()
                .any(|word| self.word(at, word))
            {
                at += 1;
                let literal =
                    matches!(self.entry(at).map(Entry::kind), Some(Token::Literal { .. }));
                if literal || self.bracket(at) == Some(Bracket::Parenthesis) {
                    at += 1;
                }
            } else if self.sign(at) == Some("$")
                && self.ident(at + 1).is_some()
                && self.keyword(at + 2)
            {
                at += 2;
            } else {
                break;
            }
        }
        let mut flow = false;
        let (end, settled) = if self.bracket(at) == Some(Bracket::Brace) {
            let operand =
                (first..at).any(|word| self.word(word, "async") || self.word(word, "move"));
            (Some(at), !operand)
        } else if ["if", "match", "while", "for", "loop"]
            .iter()
            .any(|word| self.word(at, word))
        {
            flow = !self.word(at, "loop");
            let end = self.flow_end(at);
            (end, !flow || end.is_some_and(|end| self.plain(at + 1, end)))
        } else if ["fn", "impl", "trait", "mod", "struct", "enum"]
            .iter()
            .any(|word| self.word(at, word))
            || self.text(at) == Some("macro_rules")
            || (self.text(at) == Some("union") && self.name(at + 1))
        {
            match self.item_body(at + 1) {
                Some(place) if self.sign(place) == Some(";") => {
                    return Statement::Runs {
                        next: place + 1,
                        undecided: false,
                    };
                }
                found => {
                    let defined = self.sign(at + 1) == Some("!")
                        && self.ident(at + 2).is_some()
                        && found == Some(at + 3);
                    (found, self.text(at) != Some("macro_rules") || defined)
                }
            }
        } else {
            (self.braced_macro(at), true)
        };
        if let Some(end) = end {
            return Statement::Block { end, settled };
        }
        let next = (at..self.len())
            .find(|&place| self.sign(place) == Some(";"))
            .map_or(self.len(), |semicolon| semicolon + 1);
        Statement::Runs {
            next,
            undecided: flow
                && (first..next).any(|place| self.bracket(place) == Some(Bracket::Brace)),
        }
    }

    /// `flow_end` returns the position of the final brace group in the flow expression starting at
    /// `at`, including any `else if` or `else` chain.
    fn flow_end(&self, at: usize) -> Option<usize> {
        if self.word(at, "loop") {
            return Some(at + 1).filter(|&body| self.bracket(body) == Some(Bracket::Brace));
        }
        let mut end = self.flow_body(at + 1, self.word(at, "for"));
        while let Some(last) = end.filter(|&last| self.word(last + 1, "else")) {
            end = if self.word(last + 2, "if") {
                self.flow_body(last + 3, false)
            } else {
                Some(last + 2).filter(|&block| self.bracket(block) == Some(Bracket::Brace))
            };
        }
        end
    }

    /// A flow statement's body is the first brace group behind an entry that ends an operand, outside a
    /// pattern and before a `;`. A pattern runs from `let`, or from `from` when `pattern` is set, to the
    /// next `=` or `in`. The search steps over a nested flow expression's blocks through
    /// [`Members::flow_end`].
    fn flow_body(&self, from: usize, mut pattern: bool) -> Option<usize> {
        let mut place = from;
        while place < self.len() {
            let nested = !pattern
                && (["if", "match", "while", "loop"]
                    .iter()
                    .any(|word| self.word(place, word))
                    || (self.word(place, "for") && self.sign(place + 1) != Some("<")));
            if self.sign(place) == Some(";") {
                return None;
            } else if nested {
                place = self.flow_end(place)? + 1;
                continue;
            } else if self.word(place, "let") {
                pattern = true;
            } else if self.sign(place) == Some("=") || self.word(place, "in") {
                pattern = false;
            } else if self.bracket(place) == Some(Bracket::Brace)
                && place > from
                && !pattern
                && self.ends_operand(place - 1)
            {
                return Some(place);
            }
            place += 1;
        }
        None
    }

    fn ends_operand(&self, at: usize) -> bool {
        match self.entry(at).map(Entry::kind) {
            Some(Token::Literal { .. } | Token::Group { .. }) => true,
            Some(Token::Ident { .. }) => {
                self.name(at)
                    || (self.ident(at) == Some("_")
                        && at.checked_sub(1).is_some_and(|cast| self.word(cast, "as")))
            }
            _ => match self.sign(at) {
                Some("?" | "..") => true,
                Some(">") => self
                    .paired(at)
                    .and_then(|open| open.checked_sub(1))
                    .is_some_and(|before| self.sign(before) == Some("::")),
                _ => false,
            },
        }
    }

    fn macro_input(&self, at: usize) -> bool {
        at >= 2 && self.sign(at - 1) == Some("!") && self.name(at - 2)
    }

    /// An item's header ends at its first `;` or brace group outside angle signs. The brace group of a
    /// macro invocation `name!{..}` in the header belongs to the header.
    fn item_body(&self, from: usize) -> Option<usize> {
        let mut depth = 0_usize;
        (from..self.len()).find(|&place| {
            match self.sign(place) {
                Some("<") => depth += 1,
                Some(">") => depth = depth.saturating_sub(1),
                _ => {}
            }
            depth == 0
                && (self.sign(place) == Some(";")
                    || (self.bracket(place) == Some(Bracket::Brace) && !self.macro_input(place)))
        })
    }

    fn braced_macro(&self, mut at: usize) -> Option<usize> {
        if self.sign(at) == Some("::") {
            at += 1;
        } else if self.sign(at) == Some("$")
            && self.ident(at + 1) == Some("crate")
            && self.sign(at + 2) == Some("::")
        {
            at += 3;
        }
        while self.name(at) && self.sign(at + 1) == Some("::") {
            at += 2;
        }
        let braced = self.bracket(at + 2) == Some(Bracket::Brace) && self.macro_input(at + 2);
        braced.then_some(at + 2)
    }

    fn attributed(&self, mut at: usize) -> usize {
        while at >= 2
            && self.sign(at - 2) == Some("#")
            && self.bracket(at - 1) == Some(Bracket::Square)
        {
            at -= 2;
        }
        at
    }

    /// The position that ends the header of the `fn` item named at `at`: its body's brace group or its
    /// `;`, behind the parameter group that follows the name and its generic list.
    fn fn_body(&self, at: usize) -> Option<usize> {
        let mut parameters = at + 1;
        if self.sign(parameters) == Some("<") {
            let Reach::Closed(close) = self.reach(parameters) else {
                return None;
            };
            if (parameters..close).any(|place| self.dollar(place)) {
                return None;
            }
            parameters = close + 1;
        }
        if self.bracket(parameters) != Some(Bracket::Parenthesis) {
            return None;
        }
        let next = parameters + 1;
        if self.sign(next) == Some(";") || self.bracket(next) == Some(Bracket::Brace) {
            return Some(next);
        }
        let end = (self.sign(next) == Some("->") || self.word(next, "where"))
            .then(|| self.item_body(next))
            .flatten()?;
        let fragment = (next..end).any(|place| self.dollar(place));
        (!fragment).then_some(end)
    }
}

#[derive(Clone, Copy)]
struct Table<'t> {
    source: &'t str,
    production: &'t str,
    tokens: &'t Tokens,
}

impl<'t> Table<'t> {
    fn len(&self) -> usize {
        self.tokens.entries().len()
    }

    fn entry(&self, index: usize) -> Option<&'t Entry> {
        self.tokens.entries().get(index)
    }

    fn ident(&self, index: usize) -> Option<&'t str> {
        self.entry(index)
            .and_then(|entry| ident(self.source, entry))
    }

    fn keyword(&self, index: usize, word: &str) -> bool {
        self.entry(index)
            .is_some_and(|entry| matches!(entry.kind(), Token::Ident { raw: false }))
            && self.ident(index) == Some(word)
    }

    fn sign(&self, index: usize) -> Option<&'t str> {
        self.entry(index).and_then(|entry| sign(self.source, entry))
    }

    fn read(&self, index: usize) -> bool {
        self.entry(index)
            .is_some_and(|entry| in_production(self.production, entry.range().start))
    }

    fn adjacent(&self, from: usize, to: usize) -> bool {
        let group = self.entry(from).map(Entry::group);
        (from..=to).all(|index| self.read(index) && self.entry(index).map(Entry::group) == group)
    }

    fn path(&self, index: usize) -> Option<Strength> {
        let path = self.adjacent(index, index + 2)
            && self.ident(index) == Some("Ordering")
            && self.sign(index + 1) == Some("::");
        path.then(|| self.ident(index + 2).and_then(Strength::of))
            .flatten()
    }

    fn members(&self, group: Option<usize>) -> Members<'t> {
        let entries = direct_entries(self.tokens, group)
            .into_iter()
            .filter(|&(index, _)| self.read(index))
            .collect();
        Members::within(
            self.source,
            entries,
            group.is_none_or(|holder| self.block(holder)),
        )
    }

    /// The index of the direct entry that precedes the entry at `index` in the same group. The entry at
    /// `index - 1` closes the previous entry's subtree, so its chain of groups reaches that entry.
    fn before(&self, index: usize) -> Option<usize> {
        let entry = self.entry(index)?;
        if entry.place() == 0 {
            return None;
        }
        let mut at = index.checked_sub(1)?;
        loop {
            let inner = self.entry(at)?;
            if inner.group() == entry.group() {
                return Some(at);
            }
            at = inner.group()?;
        }
    }

    fn block(&self, holder: usize) -> bool {
        let braced = matches!(
            self.entry(holder).map(Entry::kind),
            Some(Token::Group {
                bracket: Bracket::Brace,
                ..
            })
        );
        braced && !self.input(holder)
    }

    /// Whether the group at `holder` is a macro invocation's input: it follows `!` and an identifier
    /// other than `_`, where a keyword of [`KEYWORDS`] counts as one behind `$`, or it follows `!` and
    /// the operator of a macro repetition, which may stand for the macro's name. The operator stands
    /// directly behind the repetition's body or behind its one-entry separator.
    fn input(&self, holder: usize) -> bool {
        let bang = self
            .before(holder)
            .filter(|&bang| self.sign(bang) == Some("!"));
        bang.and_then(|bang| self.before(bang)).is_some_and(|head| {
            let plain = KEYWORDS.iter().any(|word| self.keyword(head, word))
                && self.before(head).and_then(|at| self.sign(at)) != Some("$");
            let ahead = self.before(head);
            let separated = ahead
                .filter(|&separator| !matches!(self.sign(separator), Some("*" | "+" | "?")))
                .and_then(|separator| self.before(separator));
            let repetition = matches!(self.sign(head), Some("*" | "+" | "?"))
                && [ahead, separated]
                    .iter()
                    .any(|body| body.is_some_and(|body| self.repeated(body)));
            (self.ident(head).is_some_and(|name| name != "_") && !plain) || repetition
        })
    }

    /// Whether the group at `holder` is the matcher of a `macro_rules!` arm: `=>` stands directly
    /// behind it, and the group that holds the arm stands directly behind `macro_rules`, `!` and a
    /// name, which a `$` may precede. Elsewhere, the reader treats a group before `=>` as code.
    fn matcher(&self, holder: usize) -> bool {
        let entries = self.tokens.entries();
        let Some(Token::Group { close, .. }) = self.entry(holder).map(Entry::kind) else {
            return false;
        };
        let next = entries.partition_point(|entry| entry.range().start <= *close);
        let arrow =
            self.sign(next) == Some("=>") && entries[next].group() == entries[holder].group();
        let Some(name) = entries[holder].group().and_then(|body| self.before(body)) else {
            return false;
        };
        let fragment = self.before(name).filter(|&at| self.sign(at) == Some("$"));
        let bang = self
            .before(fragment.unwrap_or(name))
            .filter(|&bang| self.sign(bang) == Some("!"));
        let rules = bang.and_then(|bang| self.before(bang));
        arrow
            && self.ident(name).is_some()
            && rules.is_some_and(|word| self.ident(word) == Some("macro_rules"))
    }

    fn opened(&self, group: Option<usize>) -> Option<usize> {
        match self.entry(group?)?.kind() {
            Token::Group { open, .. } => Some(*open),
            _ => None,
        }
    }

    /// Whether the group at `index` is the body of a macro repetition: a parenthesis group directly
    /// behind a `$`.
    fn repeated(&self, index: usize) -> bool {
        let parenthesis = matches!(
            self.entry(index).map(Entry::kind),
            Some(Token::Group {
                bracket: Bracket::Parenthesis,
                ..
            })
        );
        parenthesis
            && self
                .before(index)
                .is_some_and(|dollar| self.sign(dollar) == Some("$"))
    }

    /// The group whose own level holds the entries of `group`: the body of a macro repetition
    /// belongs to the level that contains the repetition. `None` denotes file scope.
    fn level(&self, mut group: Option<usize>) -> Option<usize> {
        while let Some(body) = group.filter(|&body| self.repeated(body)) {
            group = self.entry(body).and_then(Entry::group);
        }
        group
    }

    /// `called` returns the parenthesis group whose [`Table::level`] holds the entry at `index`, with
    /// the name [`Members::method`] gives for it or `""`.
    fn called(&self, index: usize) -> Option<(usize, &'t str)> {
        let group = self.level(self.entry(index)?.group())?;
        let holder = self.entry(group)?;
        if !matches!(
            holder.kind(),
            Token::Group {
                bracket: Bracket::Parenthesis,
                ..
            }
        ) {
            return None;
        }
        let around = self.members(holder.group());
        let name = around.position(group).and_then(|at| around.method(at));
        Some((group, name.unwrap_or("")))
    }

    /// The op of the ordering at `index`. `Err` holds the atomic method whose call credits it no site,
    /// and the reason.
    fn call_op(&self, index: usize) -> Result<Op, (&'t str, Hidden)> {
        let Some((group, name)) = self.called(index) else {
            return Ok(Op::Unread);
        };
        let members = self.members(Some(group));
        let atomic = single_ordering(name)
            || matches!(
                name,
                "compare_exchange" | "compare_exchange_weak" | "fetch_update"
            );
        let line = |at: usize| members.entry(at).map(Entry::line);
        let fragment = members.fragment().and_then(line).map(Hidden::Fragment);
        let attribute = || members.attribute().and_then(line).map(Hidden::Attribute);
        if let (Some(hidden), true) = (fragment.or_else(attribute), atomic) {
            return Err((name, hidden));
        }
        let Some(at) = members.position(index) else {
            return Ok(Op::Unread);
        };
        let walk = members.walk();
        let (arguments, open) = (walk.arguments, walk.open);
        let argument = arguments.partition_point(|range| range.end <= at);
        if single_ordering(name) {
            let later = arguments.get(argument + 1..).unwrap_or_default();
            let last = later.iter().all(Range::is_empty) && open.is_none_or(|open| open < at);
            return match name {
                _ if !last => Err((name, Hidden::Earlier)),
                "load" => Ok(Op::Load),
                "store" => Ok(Op::Store),
                _ => Ok(Op::Rmw),
            };
        }
        let angled =
            (0..at).any(|here| matches!(members.sign(here), Some("<" | ">" | "->" | "=>")));
        Ok(match (name, angled, argument) {
            (_, true, _) => Op::Unread,
            ("compare_exchange" | "compare_exchange_weak", _, 2) | ("fetch_update", _, 0) => {
                Op::Rmw
            }
            ("compare_exchange" | "compare_exchange_weak", _, 3) | ("fetch_update", _, 1) => {
                Op::Load
            }
            _ => Op::Unread,
        })
    }

    fn constant(&self, index: usize) -> Option<&'t str> {
        let first = index.checked_sub(5)?;
        let holder = self.entry(first).and_then(Entry::group);
        let item = holder.is_none_or(|holder| {
            matches!(
                self.entry(holder).map(Entry::kind),
                Some(Token::Group {
                    bracket: Bracket::Brace,
                    ..
                })
            )
        }) && !self.around(holder).any(|holder| self.repeated(holder));
        let declared = self.adjacent(first, index)
            && item
            && self.keyword(first, "const")
            && !first.checked_sub(1).is_some_and(|before| {
                self.sign(before) == Some("$") && self.adjacent(before, first)
            })
            && self.sign(first + 2) == Some(":")
            && self.ident(first + 3) == Some("Ordering")
            && self.sign(first + 4) == Some("=")
            && self.entry(first).map(Entry::line) == self.entry(index).map(Entry::line);
        declared.then(|| self.ident(first + 1)).flatten()
    }

    /// The ops of the mentions of the strength constant `name`: the op [`Table::call_op`] gives a
    /// written `S::NAME`, and `Unread` for a path a macro fragment builds, which may stand for a
    /// mention the expansion places in another call: a path to this constant's name whose
    /// qualifier [`Members::built`] finds a fragment in, and `S::$any` or such a path to a fragment
    /// for every constant. A `macro_rules!` matcher consumes input tokens, so `mention_ops` skips
    /// paths that fragments build in the matcher.
    fn mention_ops(&self, name: &str) -> BTreeSet<Op> {
        (1..self.len())
            .filter(|&colons| {
                self.sign(colons) == Some("::") && self.adjacent(colons - 1, colons + 1)
            })
            .filter_map(|colons| {
                let fragment = self.sign(colons + 1) == Some("$");
                let same = self
                    .ident(colons + 1)
                    .map_or(Some(false), |mention| same_name(mention, name));
                if !fragment && same == Some(false) {
                    return None;
                }
                let group = self.entry(colons)?.group();
                let members = self.members(group);
                let at = members.position(colons)?;
                let built = members.built(at);
                let strength = self.ident(colons - 1) == Some("S");
                let matched = || self.around(group).any(|holder| self.matcher(holder));
                match (built, strength) {
                    _ if fragment && !members.dollar(at + 1) => None,
                    (false, false) => None,
                    (false, true) if !fragment => {
                        let op = self.call_op(colons - 1).ok();
                        Some(op.filter(|_| same == Some(true)).unwrap_or(Op::Unread))
                    }
                    _ => (!matched()).then_some(Op::Unread),
                }
            })
            .collect()
    }

    /// The group `group` and each group around it, innermost first.
    fn around(&self, group: Option<usize>) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(group, |&holder| self.entry(holder)?.group())
    }

    /// Whether `group` or a group around it is a macro invocation's input, the matcher of a
    /// `macro_rules!` arm, the arm's body, which is the group directly behind the `=>` of a
    /// [`Table::matcher`], or the square group of an attribute, behind `#` or `#!`.
    fn placed(&self, group: Option<usize>) -> bool {
        self.around(group).any(|holder| {
            let arm = self.before(holder).and_then(|arrow| self.before(arrow));
            let square = matches!(
                self.entry(holder).map(Entry::kind),
                Some(Token::Group {
                    bracket: Bracket::Square,
                    ..
                })
            );
            let attribute = self.before(holder).is_some_and(|mark| {
                let inner = self.sign(mark) == Some("!")
                    && self.before(mark).and_then(|pound| self.sign(pound)) == Some("#");
                self.sign(mark) == Some("#") || inner
            });
            self.input(holder)
                || self.matcher(holder)
                || arm.is_some_and(|matcher| self.matcher(matcher))
                || (square && attribute)
        })
    }
}

/// Whether the group at `group` of `tokens`, or a group around it, is the matcher of a
/// `macro_rules!` arm: the group directly ahead of the arm's `=>`. The compiler matches a matcher's
/// tokens against an invocation's input.
pub(super) fn in_matcher(source: &str, tokens: &Tokens, group: usize) -> bool {
    let table = Table {
        source,
        production: source,
        tokens,
    };
    table
        .around(Some(group))
        .any(|holder| table.matcher(holder))
}

fn ascii_form(name: &str) -> Option<String> {
    let form = name.replace('\u{212a}', "K");
    form.is_ascii().then_some(form)
}

/// Whether `c` is white space as Rust's lexer reads it (Rust Reference, Whitespace).
pub(super) fn is_rust_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n'
            | '\u{b}'
            | '\u{c}'
            | '\r'
            | ' '
            | '\u{85}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{2028}'
            | '\u{2029}'
    )
}

struct Fences {
    found: Vec<Site>,
    stray: Vec<(usize, &'static str)>,
    forwards: Vec<String>,
}

/// A group's read entries, the open position of each angle list [`Members::walk`] closes there, keyed
/// by the position of the list's `>`, whether the group is the body of a macro repetition, and
/// whether its [`Table::level`] holds a [`Members::fragment`].
struct Walked<'t> {
    members: Members<'t>,
    closes: BTreeMap<usize, usize>,
    body: bool,
    fragment: bool,
}

fn fence_calls(table: Table<'_>) -> Fences {
    let mut fences = Fences {
        found: Vec::new(),
        stray: Vec::new(),
        forwards: Vec::new(),
    };
    let empty = empty_hooks(table);
    let mut walked: BTreeMap<Option<usize>, Walked<'_>> = BTreeMap::new();
    let mut around = BTreeMap::new();
    for index in 0..table.len() {
        let (Some(entry), Some(name)) = (table.entry(index), table.ident(index)) else {
            continue;
        };
        if !name.contains("fence") || !table.read(index) {
            continue;
        }
        let group = walked.entry(entry.group()).or_insert_with(|| {
            let members = table.members(entry.group());
            let closes = members.walk().closes;
            let body = entry.group().is_some_and(|body| table.repeated(body));
            let fragment = body || members.fragment().is_some();
            Walked {
                members,
                closes,
                body,
                fragment,
            }
        });
        let (members, closes) = (&group.members, &group.closes);
        let Some(at) = members.position(index) else {
            continue;
        };
        let behind =
            |sign: &str| at.checked_sub(1).and_then(|before| members.sign(before)) == Some(sign);
        let declarer = at.checked_sub(1 + usize::from(behind("$")));
        let defined = declarer.is_some_and(|before| members.word(before, "fn"));
        let fragment = behind("$") && members.sign(at + 1) == Some(":");
        // A fragment or a repetition ahead of the name in its statement may hold a part of the
        // callee. A name with no `;` ahead in the body of a repetition can include a callee prefix
        // from outside the repetition, so the matcher treats the callee as expanded. In a level that
        // holds a fragment, a `>` directly ahead of a `::` of the path may close a list that the
        // fragment opens.
        let callee = at - usize::from(behind("$"));
        let start = path_start(members, closes, at);
        let expanded = group.fragment && {
            let statement = members.begins(at);
            let angled = (start.saturating_sub(1)..at).any(|here| {
                members.sign(here) == Some(">") && members.sign(here + 1) == Some("::")
            });
            (group.body && statement == 0)
                || (statement..callee).any(|here| members.dollar(here))
                || angled
        };
        let hook = empty.contains(&name)
            && behind("::")
            && at.checked_sub(2).and_then(|path| members.ident(path)) == Some("S")
            && !expanded
            && !undelimited(members, start);
        if defined || fragment || hook {
            continue;
        }
        let offset = entry.range().start;
        let call = members.entry(at + 1).and_then(|group| match group.kind() {
            Token::Group {
                bracket: Bracket::Parenthesis,
                open,
                close,
            } => Some((*open, *close)),
            _ => None,
        });
        let Some((open, close)) = call else {
            match forwarded(table, members, at, name, &mut around) {
                Some(invoked) => fences.forwards.push(invoked.to_owned()),
                None => fences
                    .stray
                    .push((offset, "a fence path named outside a call")),
            }
            continue;
        };
        if expanded {
            fences
                .stray
                .push((offset, "a fence callee the matcher cannot delimit"));
            continue;
        }
        if start.checked_sub(1).and_then(|before| members.sign(before)) == Some(".") {
            fences.stray.push((offset, "a fence called as a method"));
            continue;
        }
        let boundary = matches!(members.sign(start), Some("::" | "<"));
        let angle = match members.sign(start) {
            Some("<") => Some(start),
            Some("::") => start.checked_sub(1).and_then(|close| members.paired(close)),
            _ => None,
        };
        // A `<` directly behind a brace group may be a comparison. The path's own `<` behind a
        // settled end starts a statement only when `table.placed(entry.group())` is false.
        let braced = angle
            .and_then(|open| open.checked_sub(1))
            .is_some_and(|before| {
                let starts =
                    angle == Some(start) && members.settled(before) && !table.placed(entry.group());
                members.bracket(before) == Some(Bracket::Brace) && !starts
            });
        if undelimited(members, start) || (boundary && members.undecided(at)) || braced {
            fences
                .stray
                .push((offset, "a fence callee the matcher cannot delimit"));
            continue;
        }
        let semicolon = members.sign(at + 2) == Some(";")
            && members
                .entry(at + 2)
                .is_some_and(|after| after.range().start == close + 1);
        fences.found.push(Site {
            start: members
                .entry(start)
                .map_or(offset, |first| first.range().start),
            end: close + 1 + usize::from(semicolon),
            kind: Kind::Fence { open },
        });
    }
    fences
}

fn path_start(members: &Members<'_>, closes: &BTreeMap<usize, usize>, at: usize) -> usize {
    let mut start = at;
    if at.checked_sub(1).and_then(|before| members.sign(before)) == Some("$") {
        start = at - 1;
    }
    while let Some(colons) = start
        .checked_sub(1)
        .filter(|&colons| members.sign(colons) == Some("::"))
    {
        let Some(before) = colons.checked_sub(1) else {
            return colons;
        };
        if members.ident(before).is_some() && !members.bare(before) {
            start = before;
            continue;
        }
        let list = closes.get(&before);
        match (list, list.and_then(|&open| open.checked_sub(1))) {
            (Some(&open), Some(prior)) if members.sign(prior) == Some("::") => start = open,
            (Some(_), Some(prior)) if members.name(prior) => start = prior,
            (Some(&open), _) => return open,
            (None, _) => return colons,
        }
    }
    start
}

fn undelimited(members: &Members<'_>, start: usize) -> bool {
    let Some(before) = start.checked_sub(1) else {
        return false;
    };
    let dollar = |at: usize| members.sign(at) == Some("$");
    let keyword = members.bare(before);
    dollar(before)
        || (keyword
            && members.sign(start) == Some("::")
            && before.checked_sub(1).is_some_and(dollar))
        || (members.ident(before).is_some() && !keyword)
}

fn forwarded<'t>(
    table: Table<'t>,
    members: &Members<'t>,
    at: usize,
    name: &str,
    around: &mut BTreeMap<Option<usize>, Members<'t>>,
) -> Option<&'t str> {
    let tail = ["std", "::", "sync", "::", "atomic", "::"];
    let comma = at.checked_sub(tail.len() + 1)?;
    let spelled =
        (0..tail.len()).all(|offset| members.text(comma + 1 + offset) == Some(tail[offset]));
    let passed = name == "fence"
        && at + 1 == members.len()
        && comma > 0
        && members.sign(comma) == Some(",")
        && spelled
        && (0..comma).all(|place| {
            members.ident(place).is_some()
                || matches!(members.sign(place), Some("::" | ":" | "<" | ">"))
        });
    if !passed {
        return None;
    }
    let holder = table.entry(members.index(at)?)?.group()?;
    let outer = table.entry(holder)?.group();
    let around = around.entry(outer).or_insert_with(|| table.members(outer));
    let place = around.position(holder)?;
    let invoked = around.bracket(place) == Some(Bracket::Parenthesis)
        && around.macro_input(place)
        && around.sign(place + 1) == Some(";");
    invoked
        .then(|| around.ident(place.checked_sub(2)?))
        .flatten()
}

fn empty_hooks(table: Table<'_>) -> Vec<&'static str> {
    let mut groups = BTreeMap::new();
    let mut emptiness = BTreeMap::new();
    let mut bodies: BTreeMap<&str, bool> = BTreeMap::new();
    for index in 0..table.len() {
        let (Some(entry), Some(name)) = (table.entry(index), table.ident(index)) else {
            continue;
        };
        if !table.read(index) || !HOOKS.contains(&name) {
            continue;
        }
        let members = groups
            .entry(entry.group())
            .or_insert_with(|| table.members(entry.group()));
        let Some(at) = members
            .position(index)
            .filter(|&at| at > 0 && members.word(at - 1, "fn"))
        else {
            continue;
        };
        let invoked = std::iter::successors(entry.group(), |&holder| table.entry(holder)?.group())
            .any(|holder| table.input(holder) || table.matcher(holder) || table.repeated(holder));
        let end = members.fn_body(at).filter(|_| !invoked);
        if end.is_some_and(|end| members.sign(end) == Some(";")) {
            continue;
        }
        let Some(body) = end.and_then(|end| members.index(end)) else {
            bodies.insert(name, false);
            continue;
        };
        let empty = *emptiness.entry(body).or_insert_with(|| {
            let inner = table.members(Some(body));
            (0..inner.len())
                .all(|at| matches!(inner.entry(at).map(Entry::kind), Some(Token::DocComment)))
        });
        *bodies.entry(name).or_insert(true) &= empty;
    }
    HOOKS
        .into_iter()
        .filter(|hook| bodies.get(hook) == Some(&true))
        .collect()
}

/// A `macro_rules!` definition or an invocation: `group` is the token index of its group and `holder`
/// that of the group holding it, or `None` at the file's top; `place` is the position of its first
/// entry among the holder's read entries and `next` the position behind it and an invocation's `;`.
struct Macro<'t> {
    name: &'t str,
    group: usize,
    holder: Option<usize>,
    place: usize,
    next: usize,
}

/// `definitions` holds the brace-delimited `macro_rules!` definitions and `invocations` the
/// invocations, each sorted by `group`. `groups` holds the group index of every matched definition
/// and invocation.
struct Macros<'t> {
    definitions: Vec<Macro<'t>>,
    invocations: Vec<Macro<'t>>,
    groups: BTreeSet<usize>,
}

fn macros(table: Table<'_>) -> Macros<'_> {
    let mut found = Macros {
        definitions: Vec::new(),
        invocations: Vec::new(),
        groups: BTreeSet::new(),
    };
    let groups = (0..table.len()).filter(|&index| {
        matches!(
            table.entry(index).map(Entry::kind),
            Some(Token::Group { .. })
        )
    });
    for holder in std::iter::once(None).chain(groups.map(Some)) {
        let members = table.members(holder);
        for place in 0..members.len() {
            let group = |at: usize| members.bracket(at).zip(members.index(at));
            let bang = members.sign(place + 1) == Some("!");
            let defined = (members.text(place) == Some("macro_rules") && bang)
                .then(|| Some((members.ident(place + 2)?, group(place + 3)?)))
                .flatten();
            if let Some((name, (bracket, inner))) = defined {
                found.groups.insert(inner);
                if bracket == Bracket::Brace {
                    found.definitions.push(Macro {
                        name,
                        group: inner,
                        holder,
                        place,
                        next: place + 4,
                    });
                }
                continue;
            }
            let invoked = (bang && members.macro_input(place + 2))
                .then(|| Some((members.ident(place)?, group(place + 2)?)))
                .flatten();
            if let Some((name, (_, inner))) = invoked {
                found.groups.insert(inner);
                let after = place + 3;
                found.invocations.push(Macro {
                    name,
                    group: inner,
                    holder,
                    place,
                    next: after + usize::from(members.sign(after) == Some(";")),
                });
            }
        }
    }
    found.definitions.sort_by_key(|definition| definition.group);
    found.invocations.sort_by_key(|invocation| invocation.group);
    found
}

/// Whether `name` and `other` are one identifier for the compiler, which compares identifiers by
/// their NFC form. `Some(true)`: the names are spelled alike, or are equal ASCII names once
/// U+212A, whose NFC form is `K`, reads as `K` in both. `None`: the names differ and each holds
/// another character outside ASCII, so their NFC forms may be equal. `Some(false)`: every other
/// pair. A strength constant's mentions, its pin and a forwarder's invocations compare names here.
/// For example, `same_name("\u{c9}K", "\u{c9}\u{212a}")` returns `None` even though both names
/// normalize to `\u{c9}K`.
fn same_name(name: &str, other: &str) -> Option<bool> {
    if name == other {
        return Some(true);
    }
    if name.is_ascii() && other.is_ascii() {
        return Some(false);
    }
    match (ascii_form(name), ascii_form(other)) {
        (None, None) => None,
        (name, other) => Some(name == other),
    }
}

fn forwarder_defects(table: Table<'_>, fences: &Fences) -> Vec<String> {
    let Macros {
        definitions,
        invocations,
        groups,
    } = macros(table);
    let (mut owners, mut defects) = (BTreeMap::new(), Vec::new());
    for site in &fences.found {
        if table.source.as_bytes()[site.start] != b'$' {
            continue;
        }
        let owner = definitions.iter().find(|definition| {
            table.entry(definition.group).is_some_and(|group| {
                group.range().start < site.start && site.start < group.range().end - 1
            })
        });
        match owner {
            Some(owner) => {
                owners.insert((owner.name, owner.group), owner);
            }
            None => defects.push(format!(
                "line {}: a $fence call lies in no macro_rules! body",
                line_of(table.source, site.start)
            )),
        }
    }
    let passed: BTreeSet<&str> = fences.forwards.iter().map(String::as_str).collect();
    for name in passed.iter().filter(|&&name| {
        !owners
            .keys()
            .any(|&(owner, _)| same_name(owner, name) != Some(false))
    }) {
        defects.push(format!(
            "{name}! receives std::sync::atomic::fence and holds no $fence call"
        ));
    }
    for owner in owners.values() {
        let name = owner.name;
        let apart: BTreeSet<&str> = invocations
            .iter()
            .map(|invocation| invocation.name)
            .chain(passed.iter().copied())
            .filter(|&other| same_name(name, other).is_none())
            .collect();
        if !apart.is_empty() {
            defects.extend(apart.iter().map(|other| {
                format!(
                    "{name}! and {other}! are names outside ASCII that the matcher cannot tell \
                     apart or join"
                )
            }));
            continue;
        }
        let invoked: Vec<&Macro<'_>> = invocations
            .iter()
            .filter(|invocation| same_name(invocation.name, name) == Some(true))
            .collect();
        let nested = |invocation: &&Macro<'_>| {
            let mut around = invocation.holder;
            while let Some(outer) = around {
                if groups.contains(&outer) {
                    return true;
                }
                around = table.entry(outer).and_then(Entry::group);
            }
            false
        };
        if invoked.iter().any(nested) {
            defects.push(format!(
                "{name}! is invoked among another macro's tokens, which the matcher cannot expand"
            ));
        }
        let passing = fences
            .forwards
            .iter()
            .filter(|&forward| same_name(forward, name) == Some(true))
            .count();
        if invoked.is_empty() || passing != invoked.len() {
            defects.push(format!(
                "{name}! holds a $fence call, and {passing} of its {} production invocations pass \
                 std::sync::atomic::fence",
                invoked.len()
            ));
        }
        let mut cursor = one_arm(table, owner.group).then_some(owner.next);
        for invocation in &invoked {
            cursor = cursor
                .filter(|&at| invocation.holder == owner.holder && invocation.place == at)
                .map(|_| invocation.next);
        }
        if cursor.is_none() {
            defects.push(format!(
                "{name}! is not one arm ($name:ty, $fence:path) => {{..}} that its production \
                 invocations directly follow"
            ));
        }
    }
    defects
}

fn one_arm(table: Table<'_>, group: usize) -> bool {
    let arm = table.members(Some(group));
    let matcher = table.members(arm.index(0));
    let spelled = [
        Some("$"),
        None,
        Some(":"),
        Some("ty"),
        Some(","),
        Some("$"),
        Some("fence"),
        Some(":"),
        Some("path"),
    ];
    let named = matcher.len() == spelled.len()
        && matcher.ident(1).is_some()
        && spelled
            .iter()
            .enumerate()
            .all(|(at, text)| text.is_none() || matcher.text(at) == *text);
    named
        && arm.bracket(0) == Some(Bracket::Parenthesis)
        && arm.sign(1) == Some("=>")
        && arm.bracket(2) == Some(Bracket::Brace)
        && (arm.len() == 3 || (arm.len() == 4 && arm.sign(3) == Some(";")))
}

/// Why [`Table::call_op`] credits an ordering of an atomic call no site. `Earlier`: a later argument
/// range of a [`single_ordering`] call is nonempty, or `walk.open` is at or after the ordering.
/// `Fragment` and `Attribute` hold the line of the [`Members::fragment`] and of the first outer
/// attribute, a `#` directly ahead of a square group, in the call's own level: a fragment may stand
/// for a sign, a keyword, a comma or a run of tokens, and the compiler may drop the argument under
/// an attribute.
#[derive(Clone, Copy)]
enum Hidden {
    Earlier,
    Fragment(usize),
    Attribute(usize),
}

/// An ordering that [`Table::call_op`] credits no site: its offset, its variant, the atomic method and
/// the reason.
type Misplaced<'t> = (usize, Strength, &'t str, Hidden);

fn ordered_sites<'t>(
    table: Table<'t>,
    fences: &[Site],
    path: &str,
    pins: &[Pin],
) -> (Vec<Site>, Vec<Misplaced<'t>>) {
    let mut found = fences.to_vec();
    let mut hidden = Vec::new();
    for index in 0..table.len() {
        let Some(strength) = table.path(index) else {
            continue;
        };
        let (Some(first), Some(last)) = (table.entry(index), table.entry(index + 2)) else {
            continue;
        };
        let start = first.range().start;
        let opened = table.opened(table.level(first.group()));
        let owned = fences
            .iter()
            .any(|fence| matches!(fence.kind, Kind::Fence { open } if opened == Some(open)));
        if owned {
            continue;
        }
        let op = match table.constant(index) {
            Some(name) => {
                let ops = table.mention_ops(name);
                match ops.len() {
                    0 => {
                        let mut pinned = pins
                            .iter()
                            .filter(|&&(file, constant, _)| {
                                file == path && same_name(name, constant) == Some(true)
                            })
                            .map(|&(_, _, op)| op);
                        let first = pinned.next();
                        first
                            .filter(|&op| pinned.all(|other| other == op))
                            .unwrap_or(Op::Unread)
                    }
                    1 => ops.into_iter().next().expect("one op"),
                    _ => Op::Unread,
                }
            }
            None => match table.call_op(index) {
                Ok(op) => op,
                Err((method, reason)) => {
                    hidden.push((start, strength, method, reason));
                    continue;
                }
            },
        };
        found.push(Site {
            start,
            end: last.range().end,
            kind: Kind::Ordering { strength, op },
        });
    }
    found.sort_by_key(|site| site.start);
    (found, hidden)
}

fn spellings(table: Table<'_>) -> Vec<(usize, usize)> {
    (0..table.len())
        .filter(|&index| table.ident(index) == Some("Ordering"))
        .filter_map(|index| {
            let last = if table.adjacent(index, index + 2)
                && table.sign(index + 1) == Some("::")
                && table.sign(index + 2) == Some("*")
            {
                index + 2
            } else if table.adjacent(index, index + 1) && table.keyword(index + 1, "as") {
                index + 1
            } else {
                return None;
            };
            Some((
                table.entry(index)?.range().start,
                table.entry(last)?.range().end,
            ))
        })
        .collect()
}

/// `Err` holds the line of the earliest [`lexemes`] span or `tokens` entry that breaks one of three
/// agreements: each string or char span lies inside a literal entry; each quoted literal's range, from
/// its quote or raw opener through its closing quote and hashes, equals one such span; and each entry
/// that starts inside a comment span is a doc comment.
///
/// A first `#!` line that `tokens` drops gives `Err(1)` ahead of those mismatches where the production
/// text blanks or cuts a byte of it, and behind them where a span of [`lexemes`] crosses its end.
pub(super) fn lexed_alike(source: &str, tokens: &Tokens) -> Result<(), usize> {
    let spans = lexemes(source);
    let dropped = dropped_line(source, tokens);
    if let Some(line) = &dropped {
        let analysis = analyzed(source);
        let production = analysis.production().as_bytes();
        let blanked = line.clone().any(|at| {
            !source.as_bytes()[at].is_ascii_whitespace() && production.get(at) == Some(&b' ')
        });
        if blanked || analysis.cut().iter().any(|at| line.contains(at)) {
            return Err(1);
        }
    }
    let (mut quoted, mut comments) = (Vec::new(), Vec::new());
    for &(kind, start, end) in &spans {
        match kind {
            Lexeme::String | Lexeme::Char => quoted.push(start..end),
            Lexeme::Comment | Lexeme::Unclosed => comments.push(start..end),
        }
    }
    let literals: Vec<Range<usize>> = tokens
        .entries()
        .iter()
        .filter(|entry| matches!(entry.kind(), Token::Literal { .. }))
        .map(Entry::range)
        .collect();
    let holds = |ranges: &[Range<usize>], inner: &Range<usize>| {
        let at = ranges.partition_point(|range| range.start <= inner.start);
        at.checked_sub(1)
            .is_some_and(|outer| inner.end <= ranges[outer].end)
    };
    let spans_apart = quoted
        .iter()
        .filter(|span| !holds(&literals, span))
        .map(|span| span.start);
    let entries_apart = tokens.entries().iter().filter_map(|entry| {
        let start = entry.range().start;
        let content = match entry.kind() {
            Token::Literal {
                content: Some(content),
                ..
            } => {
                let bytes = source.as_bytes();
                let open = start + usize::from(matches!(bytes[start], b'b' | b'c'));
                let close = content.end + content.start - open - usize::from(bytes[open] == b'r');
                quoted
                    .binary_search_by_key(&open, |span| span.start)
                    .map_or(true, |at| quoted[at].end != close)
            }
            _ => false,
        };
        let commented =
            !matches!(entry.kind(), Token::DocComment) && holds(&comments, &(start..start + 1));
        (content || commented).then(|| entry.range().start)
    });
    if let Some(offset) = spans_apart.chain(entries_apart).min() {
        return Err(line_of(source, offset));
    }
    let crossed = dropped.is_some_and(|line| {
        spans
            .iter()
            .any(|&(_, start, close)| start < line.end && close > line.end)
    });
    if crossed { Err(1) } else { Ok(()) }
}

fn dropped_line(source: &str, tokens: &Tokens) -> Option<Range<usize>> {
    let bom = if source.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    };
    let kept = tokens
        .entries()
        .first()
        .is_some_and(|entry| entry.range().start == bom);
    if kept || !source[bom..].starts_with("#!") {
        return None;
    }
    let end = source[bom..]
        .find('\n')
        .map_or(source.len(), |newline| bom + newline);
    Some(bom..end)
}

/// The reading of the scoped file at `path`, the path relative to the checkout's top, whose text is
/// `text`. A strength constant with no `S::NAME` mention takes its op from the pin in `pins` for `path`
/// and its name.
pub fn read(path: &str, text: &str, pins: &[Pin]) -> Reading {
    let analysis = analyzed(text);
    let view = View {
        source: text,
        production: analysis.production(),
        scanned: analysis.scanned(),
    };
    let scanned = view.scanned;
    let tokens = match rust_tokens::read(text) {
        Ok(tokens) => lexed_alike(text, &tokens)
            .map(|()| tokens)
            .map_err(|line| SourceRefusal::Apart { line }),
        Err(refusal) => Err(SourceRefusal::Tokens(refusal)),
    };
    let tokens = match tokens {
        Ok(tokens) => tokens,
        Err(refusal) => {
            return Reading {
                production: analysis.production().to_owned(),
                scanned: scanned.to_owned(),
                sites: Vec::new(),
                defects: Vec::new(),
                refusal: Some(refusal),
            };
        }
    };
    let table = Table {
        source: text,
        production: view.production,
        tokens: &tokens,
    };
    let mut defects: Vec<String> = spellings(table)
        .into_iter()
        .map(|(start, end)| {
            format!(
                "{path}:{}: {} hides the sites it names from the matcher",
                line_of(text, start),
                spelled(view, start, end)
            )
        })
        .collect();
    let named: BTreeSet<usize> = (0..table.len())
        .filter(|&index| table.path(index).is_some())
        .map(|index| index + 2)
        .collect();
    for index in 0..table.len() {
        let variant = table.read(index)
            && table.ident(index).and_then(Strength::of).is_some()
            && !named.contains(&index);
        if let (true, Some(entry)) = (variant, table.entry(index)) {
            defects.push(format!(
                "{path}:{}: {} outside an Ordering:: path hides its site from the matcher",
                entry.line(),
                table.ident(index).unwrap_or_default()
            ));
        }
    }
    defects.extend(analysis.cut().iter().map(|&offset| {
        format!(
            "{path}:{}: a test-only element whose end the matcher reads more than one way; \
             parenthesize its `<`, `>` or `|`, or move it into a test-only block or module",
            line_of(text, offset)
        )
    }));
    let fences = fence_calls(table);
    defects.extend(fences.stray.iter().map(|&(offset, why)| {
        format!(
            "{path}:{}: {why} hides the sites it names from the matcher",
            line_of(text, offset)
        )
    }));
    defects.extend(
        forwarder_defects(table, &fences)
            .into_iter()
            .map(|defect| format!("{path}: {defect}")),
    );
    let (sites, hidden) = ordered_sites(table, &fences.found, path, pins);
    defects.extend(hidden.into_iter().map(|(offset, strength, method, reason)| {
        let (line, name) = (line_of(text, offset), strength.name());
        match reason {
            Hidden::Fragment(fragment) => format!(
                "{path}:{line}: Ordering::{name} in a {method} call whose arguments the matcher cannot \
                 split beside the macro fragment on line {fragment} hides its site from the matcher"
            ),
            Hidden::Attribute(attribute) => format!(
                "{path}:{line}: Ordering::{name} in a {method} call whose arguments the matcher cannot \
                 count beside the attribute on line {attribute} hides its site from the matcher"
            ),
            Hidden::Earlier => format!(
                "{path}:{line}: Ordering::{name} before the last argument of {method} hides its site \
                 from the matcher"
            ),
        }
    }));
    Reading {
        production: analysis.production().to_owned(),
        scanned: scanned.to_owned(),
        sites,
        defects,
        refusal: None,
    }
}

#[cfg(test)]
#[path = "sites_tests.rs"]
pub(super) mod tests;
