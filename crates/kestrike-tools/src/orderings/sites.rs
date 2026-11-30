//! The site reading of a scoped file: its production text, its scanned text, its sites in order, and the
//! defects that hide a site from the reading, each as a sentence.
//!
//! A site is one `Ordering` stronger than `Relaxed`, or one fence call, in the production text that
//! [`analyzed`] gives, matched outside comments and literals. A fence call is a call of a path, a leading
//! `::` included, whose last segment holds `fence`, declarations and definitions aside; it spans from the
//! first character of its path to the end of the call and a `;` directly after it. An `r#` directly
//! before the fence name, with `::` before it, is part of the name. One of [`KEYWORDS`] that begins the
//! path with `::` after it is no segment, so the path starts at that `::`. A hook of [`HOOKS`]
//! mentioned as `S::NAME` is no site while the file holds at least one definition of it with a body and
//! every such body is empty. An ordering passed directly to a fence call belongs to the fence; an ordering
//! nested deeper in the fence's arguments is a site of its own.
//!
//! [`read`] counts the sites in the part of a test-only element after its first brace block.
//!
//! The op of an ordering comes from the atomic method, called as `receiver.method(...)`, whose argument it
//! is. The one ordering of a `load`, `store`, `swap` or `fetch_*` call other than `fetch_update` is its
//! last argument: an ordering directly in the call's brackets before it is no site and a defect, and an
//! `S::NAME` mention there is unread. A compare-exchange's success ordering is an `rmw` and its failure
//! ordering a `load`, and `fetch_update`'s set and fetch orderings are an `rmw` and a `load`, each read
//! by argument position up to the first `<`, `>`, `->` or `=>` entry in the call's brackets. The op of a
//! strength constant, a `const NAME: Ordering` item, comes from each `S::NAME` mention in the file's
//! scanned text: the mentions must all sit in atomic calls of one op. A constant with no such mention
//! takes its op from the pin the caller gives for the file and the constant's name, and is unread
//! without one; [`EXTERNAL`] holds the catalog's pins. A constant counts as one only where `const NAME: Ordering =` and its initializer's
//! `Ordering::` path start on one line; otherwise [`read`] counts that path as an ordinary ordering site.
//!
//! The production text spells each ordering variant as part of an `Ordering::` path and names each fence
//! path only in a path call whose callee the reading delimits whole, a macro fragment, or a forwarder
//! invocation `name!(<type>, std::sync::atomic::fence);`. Each fence site that starts with `$` sits in
//! the sole arm of a `macro_rules!` definition: `($name:ty, $fence:path) => {..}`. That macro has at least
//! one production invocation. Each invocation passes `std::sync::atomic::fence` at macro nesting depth
//! zero, and the invocations follow the definition with only blank text between. Each invoked forwarder
//! holds a fence site that starts with `$`. A word or a path segment directly before `$fence` joins the
//! site's path. Only sites that start with `$` trigger the forwarder requirements. The production-text
//! rules must identify a unique end for each test-only element. Each departure from these rules is a
//! defect.
//!
//! Offsets are byte offsets of the source, which the production and scanned texts share. Each fence
//! window spans 200 code points of the source before and after a fence name.
//! Each pattern compiles with Python's classes; [`captures_bounded`] checks Python's `\b` at a match's word
//! edges, and `fence_path` also matches the fence path before a final newline, as Python's `$` does.
//! The word class uses the `regex` crate's Unicode tables, which can assign letters and numbers that the
//! Python interpreter's Unicode tables leave unassigned.

use std::collections::BTreeSet;
use std::ops::Range;
use std::sync::LazyLock;

use regex::{Match, Regex};

use crate::classes::{Class, SPACE, WORD, bounded_iter, captures_bounded, compiled, is_word};
use crate::production_text::{analyzed, closing};
use crate::rust_text::{Lexeme, ahead, back, lexemes};
use crate::rust_tokens::{self, Bracket, Entry, Kind as Token, Refusal, Tokens};
use crate::text::strip_str;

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
/// line. Where the token reader refuses the file, `refusal` holds its refusal and `sites` and `defects`
/// are empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reading {
    production: String,
    scanned: String,
    sites: Vec<Site>,
    defects: Vec<String>,
    refusal: Option<Refusal>,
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

    pub fn refusal(&self) -> Option<&Refusal> {
        self.refusal.as_ref()
    }
}

static FENCE: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"\$?{WORD}*fence{WORD}*")));

/// A gap between two tokens: a character of [`SPACE`], or U+200E or U+200F, which Rust's lexer also
/// reads as white space.
pub(super) const GAP: &str = r"[\s\x1c-\x1f\x{200e}\x{200f}]";

/// The path before a fence name, at the end of a window. [`fence_path`] also tries the window without a
/// final newline.
static FENCE_PATH: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"(?:::{GAP}*)?(?:(?:<(?:[^<>]|<[^<>]*>)*>|{WORD}+){GAP}*::{GAP}*)*\$?{WORD}*\z"
    ))
});

/// A qualified path's angle group at the start of a text: its `<` and the first `>` outside a nested
/// group, the one [`FENCE_PATH`] reads.
static ANGLE_GROUP: LazyLock<Regex> = LazyLock::new(|| compiled(r"\A<(?:[^<>]|<[^<>]*>)*>"));

/// The combining marks, categories `Mn` and `Mc`, which a Rust identifier may hold after its first
/// character and which [`WORD`] leaves out of a word. A fence path that starts directly behind one,
/// as `b::` of `a\u{338}b::fence(..)` does, gives a callee the matcher cannot delimit; a mark directly
/// before the fence name, with no path between, leaves the site at the name.
static MARK: LazyLock<Class> = LazyLock::new(|| Class::new(r"[\p{Mn}\p{Mc}]"));

/// The first segment of a path and the `::` after it.
static LEADING: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"\A({WORD}+){GAP}*::")));

/// `r#` before a fence name, with `::` before it and a [`GAP`] between.
static RAW_NAME: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"::{GAP}*r#\z")));

/// The strict and reserved keywords of the 2024 edition that are no path segment: all of them but
/// `crate`, `self`, `super` and `Self` (Rust Reference, Keywords and Paths).
const KEYWORDS: [&str; 48] = [
    "as", "break", "const", "continue", "else", "enum", "extern", "false", "fn", "for", "if",
    "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "static",
    "struct", "trait", "true", "type", "unsafe", "use", "where", "while", "async", "await", "dyn",
    "abstract", "become", "box", "do", "final", "macro", "override", "priv", "typeof", "unsized",
    "virtual", "yield", "try", "gen",
];

static FORWARDER: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"({WORD}+){SPACE}*!{SPACE}*\({SPACE}*[{WORD}:<>]+{SPACE}*,{SPACE}*std{SPACE}*::{SPACE}*sync{SPACE}*::{SPACE}*atomic{SPACE}*::{SPACE}*\z"
    ))
});

static ARM: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\A{SPACE}*\({SPACE}*\${WORD}+{SPACE}*:{SPACE}*ty{SPACE}*,{SPACE}*\$fence{SPACE}*:{SPACE}*path{SPACE}*\){SPACE}*=>{SPACE}*\{{"
    ))
});

pub(super) static MACRO: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"(?:macro_rules{SPACE}*!{SPACE}*(?:r#)?{WORD}+|{WORD}+{SPACE}*!){SPACE}*[(\[{{]"
    ))
});

static MACRO_RULES: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"macro_rules!{SPACE}*(?:r#)?({WORD}+){SPACE}*\{{")));

static INVOCATION: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"({WORD}+){SPACE}*!{SPACE}*[(\[{{]")));

static DEFINED: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"fn{SPACE}+\z")));
static STRENGTH_PATH: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"S{SPACE}*::{SPACE}*\z")));
static METHOD_DOT: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"\.{SPACE}*\z")));
static TYPED: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"\A{SPACE}*:")));
static CALL: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"\A{SPACE}*\(")));
static PASSED: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"\A{SPACE}*\){SPACE}*;")));
static ARM_TAIL: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"\A{SPACE}*;?{SPACE}*\z")));

/// The scanned text of a file, the source whose code points measure its windows, and the production
/// text, which keeps each literal outside a test-only element. The three share byte offsets.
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

/// The offset past the bracket that closes the one at `start`, or the end of `text`.
pub(super) fn call_end(text: &str, start: usize) -> usize {
    closed_end(text, start).unwrap_or(text.len())
}

/// The offset past the bracket that closes the one at `start`, `None` where `text` ends with that
/// bracket open.
pub(super) fn closed_end(text: &str, start: usize) -> Option<usize> {
    let mut depth = 0_isize;
    for (index, c) in text[start..].char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return Some(start + index + c.len_utf8());
        }
    }
    None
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

/// `text[start..end]`, or the empty text when `start` lies past `end`.
fn between(text: &str, start: usize, end: usize) -> &str {
    text.get(start..end).unwrap_or("")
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

pub(super) struct Members<'t> {
    source: &'t str,
    entries: Vec<(usize, &'t Entry)>,
}

impl<'t> Members<'t> {
    pub(super) fn new(source: &'t str, entries: Vec<(usize, &'t Entry)>) -> Self {
        Members { source, entries }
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
        self.entry(at)
            .is_some_and(|entry| matches!(entry.kind(), Token::Ident { raw: false }))
            && self
                .ident(at)
                .is_some_and(|name| !matches!(name, "true" | "false") && KEYWORDS.contains(&name))
            && !matches!(behind, Some("." | "$"))
    }

    fn name(&self, at: usize) -> bool {
        self.ident(at).is_some_and(|name| name != "_") && !self.keyword(at)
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

    fn operand_start(&self, at: usize, closed: bool) -> bool {
        let Some(before) = at.checked_sub(1) else {
            return true;
        };
        match self.sign(before) {
            Some(">") => !closed,
            Some("::" | "?" | "#" | "$") => false,
            Some(_) => true,
            None => self.keyword(before),
        }
    }

    fn holds_commas(&self, at: usize) -> bool {
        at.checked_sub(1).is_some_and(|before| {
            self.sign(before) == Some("::") || self.name(before) || self.word(before, "for")
        })
    }

    fn behind_as(&self, at: usize) -> bool {
        let mut start = at.checked_sub(1).filter(|&before| self.name(before));
        while let Some(segment) = start {
            match segment.checked_sub(2) {
                Some(name) if self.sign(name + 1) == Some("::") && self.name(name) => {
                    start = Some(name);
                }
                _ => break,
            }
        }
        let Some(first) = start else {
            return false;
        };
        let Some(mut before) = first.checked_sub(1) else {
            return false;
        };
        if self.sign(before) == Some("$") && self.ident(first) != Some("crate") {
            return false;
        }
        if matches!(self.sign(before), Some("::" | "$")) {
            let Some(prior) = before.checked_sub(1) else {
                return false;
            };
            before = prior;
            if self.sign(before) == Some(">") {
                let Some(prior) = self.paired(before).and_then(|opened| opened.checked_sub(1))
                else {
                    return false;
                };
                before = prior;
            }
        }
        loop {
            if self.word(before, "as") {
                return true;
            }
            let prefix = matches!(self.sign(before), Some("*" | "&"))
                || ["const", "mut", "dyn"]
                    .iter()
                    .any(|word| self.word(before, word))
                || self
                    .entry(before)
                    .is_some_and(|entry| matches!(entry.kind(), Token::Lifetime));
            match before.checked_sub(1) {
                Some(prior) if prefix => before = prior,
                _ => return false,
            }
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

    pub(super) fn split(&self) -> (Vec<Range<usize>>, Option<usize>) {
        let (mut arguments, mut open, mut start) = (Vec::new(), None, 0);
        let (mut at, mut closed, mut pattern) = (0, false, false);
        while at < self.entries.len() {
            let eq = self.sign(at) == Some("=") && (at == 0 || self.sign(at - 1) != Some("."));
            if self.word(at, "let") || (self.word(at, "for") && self.sign(at + 1) != Some("<")) {
                pattern = true;
            } else if eq || self.sign(at) == Some(",") {
                pattern = false;
            }
            match self.sign(at) {
                Some("<") if self.relational(at) => {}
                Some("<") => {
                    let binder = at
                        .checked_sub(1)
                        .is_some_and(|before| self.word(before, "for"));
                    let bound = at
                        .checked_sub(1)
                        .is_some_and(|before| self.sign(before) == Some("::"))
                        || self.behind_as(at);
                    let lifetime = at.checked_sub(1).and_then(|before| self.entry(before));
                    let lifetime =
                        lifetime.is_some_and(|entry| matches!(entry.kind(), Token::Lifetime));
                    if bound || lifetime || self.operand_start(at, closed) {
                        match self.reach(at) {
                            Reach::Closed(close)
                                if bound || binder || self.sign(close + 1) == Some("::") =>
                            {
                                at = close + 1;
                                closed = !binder;
                                continue;
                            }
                            Reach::Open if bound => open = Some(at),
                            _ => {}
                        }
                    } else if self.touches(at, "<") {
                        at += 1;
                    }
                }
                Some("|") if !pattern && self.operand_start(self.attributed(at), closed) => {
                    let end = self.entries.len();
                    if let Some(close) = (at + 1..end).find(|&here| self.sign(here) == Some("|")) {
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
                                .find(|&here| {
                                    matches!(
                                        self.entry(here).map(Entry::kind),
                                        Some(Token::Group {
                                            bracket: Bracket::Brace,
                                            ..
                                        })
                                    )
                                });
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
        (arguments, open)
    }

    fn attributed(&self, mut at: usize) -> usize {
        while at >= 2
            && self.sign(at - 2) == Some("#")
            && self
                .entry(at - 1)
                .is_some_and(|group| self.source[group.range()].starts_with('['))
        {
            at -= 2;
        }
        at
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
        Members::new(self.source, entries)
    }

    fn opened(&self, group: Option<usize>) -> Option<usize> {
        match self.entry(group?)?.kind() {
            Token::Group { open, .. } => Some(*open),
            _ => None,
        }
    }

    fn called(&self, index: usize) -> Option<(usize, &'t str)> {
        let group = self.entry(index)?.group()?;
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
        let Some(mut at) = around.position(group) else {
            return Some((group, ""));
        };
        if at > 0 && around.sign(at - 1) == Some(">") {
            match around
                .paired(at - 1)
                .and_then(|opened| opened.checked_sub(1))
            {
                Some(path) if around.sign(path) == Some("::") => at = path,
                _ => return Some((group, "")),
            }
        }
        let name = at
            .checked_sub(2)
            .filter(|&dot| around.sign(dot) == Some("."))
            .and_then(|dot| around.ident(dot + 1));
        Some((group, name.unwrap_or("")))
    }

    fn call_op(&self, index: usize) -> Result<Op, &'t str> {
        let Some((group, name)) = self.called(index) else {
            return Ok(Op::Unread);
        };
        let members = self.members(Some(group));
        let Some(at) = members.position(index) else {
            return Ok(Op::Unread);
        };
        let (arguments, open) = members.split();
        let argument = arguments.partition_point(|range| range.end <= at);
        if single_ordering(name) {
            let later = arguments.get(argument + 1..).unwrap_or_default();
            let last = later.iter().all(Range::is_empty) && open.is_none_or(|open| open < at);
            return match name {
                _ if !last => Err(name),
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
        let declared = self.adjacent(first, index)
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

    fn mention_ops(&self, name: &str) -> BTreeSet<Op> {
        let form = ascii_form(name);
        (0..self.len())
            .filter(|&index| {
                self.adjacent(index, index + 2)
                    && self.ident(index) == Some("S")
                    && self.sign(index + 1) == Some("::")
            })
            .filter_map(|index| {
                let mention = self.ident(index + 2)?;
                let same = mention == name
                    || match (ascii_form(mention), &form) {
                        (Some(mention), Some(form)) => mention == *form,
                        (None, None) => return Some(Op::Unread),
                        _ => false,
                    };
                let dollar = index.checked_sub(1).is_some_and(|before| {
                    self.sign(before) == Some("$") && self.adjacent(before, index)
                });
                same.then(|| {
                    self.call_op(index)
                        .ok()
                        .filter(|_| !dollar)
                        .unwrap_or(Op::Unread)
                })
            })
            .collect()
    }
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

/// Whether an operand may start at `at`. Past white space, `at` stands at the start of the text, after
/// one of `=!&|^+-*/%<>([{,;.`, or after a word of [`KEYWORDS`] other than `true` and `false`. An `r#`
/// prefix makes the word an identifier. A string or char literal of the production text, which the
/// scanned text blanks, and a postfix `.await` each end an operand, so none starts after them.
fn operand_start(view: View<'_>, at: usize) -> bool {
    let prior = view.scanned[..at].trim_end_matches(is_rust_space);
    let literal = lexemes(&view.production[prior.len()..at])
        .iter()
        .any(|(kind, ..)| matches!(kind, Lexeme::String | Lexeme::Char));
    if literal {
        return false;
    }
    match prior.chars().next_back() {
        None => true,
        Some(c) if is_word(c) => {
            let word = prior.trim_end_matches(is_word);
            let name = &prior[word.len()..];
            let awaited = name == "await" && word.trim_end_matches(is_rust_space).ends_with('.');
            !matches!(name, "true" | "false")
                && KEYWORDS.contains(&name)
                && !word.ends_with("r#")
                && !awaited
        }
        Some(c) => "=!&|^+-*/%<>([{,;.".contains(c),
    }
}

/// The hooks of [`HOOKS`] that `scanned` defines with at least one body, each body empty.
fn empty_hooks(scanned: &str) -> Vec<&'static str> {
    let last = back(scanned, scanned.len(), 1);
    HOOKS
        .into_iter()
        .filter(|name| {
            let definition = compiled(&format!(r"fn{SPACE}+{name}"));
            let bodies: Vec<&str> = bounded_iter(&definition, scanned)
                .filter_map(|found| {
                    let brace = body_open(scanned, found.get_match().end())?;
                    let close = closing(scanned, brace).map_or(last, |end| end - 1);
                    Some(between(scanned, brace + 1, close))
                })
                .collect();
            !bodies.is_empty() && bodies.iter().all(|body| strip_str(body).is_empty())
        })
        .collect()
}

/// The span of the fence path at the end of `scanned[window..end]`, as Python's `search` finds it with a `$` that
/// matches at the end and before a final newline: the leftmost start, and at one start the match that
/// runs to the end. White space alone, a line break included, may separate a leading word from a rooted
/// path such as `::std::...`; where that word is one of [`KEYWORDS`], the path
/// starts at the `::` after it: `return ::std::sync::atomic::fence(..)` gives a site that starts at
/// `::std`. A path that ends before a final newline is counted back from the fence name by its length: a
/// callee `<W>::x` on the line above `fence(` gives a site that starts at `W>` and a prefix that ends
/// with `<`. A word with `r#` directly before it in `scanned` is a raw identifier and stays a segment, as
/// does a macro variable whose name follows `$` with optional Rust white space between, and the tail of a
/// longer word that the window opens inside. The
/// scanner treats a word immediately following `'` or `'r#` as a label name and cuts it from the path.
/// A leading angle group whose `<` follows a finished operand, where [`operand_start`] gives false, whose
/// closing `>` is that of `=>` or `->`, or that holds `{`, `}` or `;` at its own depth as
/// [`holds_block_edge`] reads it, reads as a comparison or a shift and is cut the same way, and the path
/// starts at the rooted `::` behind it: `if a < b && n > ::std::sync::atomic::fence(..) {` and
/// `if a < b { match m { X => ::std::sync::atomic::fence(..) } }` each give a site that starts at `::std`.
/// The group of `<[u8; 1] as Gate>::fence()` and of `<Wrap<{ 1 }> as Gate>::fence()` is a qualified
/// path's and stays the path's first segment.
fn fence_path(view: View<'_>, window: usize, end: usize) -> (usize, usize) {
    let scanned = view.scanned;
    let before = &scanned[window..end];
    let span = |found: regex::Match<'_>| (found.start(), found.end());
    let full = FENCE_PATH
        .find(before)
        .map_or((before.len(), before.len()), span);
    let short = before
        .strip_suffix('\n')
        .and_then(|rest| FENCE_PATH.find(rest))
        .map(span);
    let (start, end) = match short {
        Some(short) if short.0 < full.0 => short,
        _ => full,
    };
    let path = &before[start..end];
    let comparison = ANGLE_GROUP.find(path).filter(|group| {
        let group = group.as_str();
        !operand_start(view, window + start)
            || group.ends_with("=>")
            || group.ends_with("->")
            || holds_block_edge(group)
    });
    if let Some(group) = comparison {
        let rooted = path[group.end()..].find("::").unwrap_or(0);
        return (start + group.end() + rooted, end);
    }
    let keyword = LEADING.captures(&before[start..end]).filter(|found| {
        let prior = &scanned[..window + start];
        let word = found.get(1).expect("LEADING has group 1").as_str();
        prior.ends_with('\'')
            || prior.ends_with("'r#")
            || (word == "_" || KEYWORDS.contains(&word))
                && !prior.ends_with("r#")
                && !after_dollar(prior)
                && !prior.chars().next_back().is_some_and(is_word)
    });
    match keyword {
        Some(found) => (start + found.get_match().end() - "::".len(), end),
        None => (start, end),
    }
}

/// Whether `group`, an angle group from its `<` to its `>`, holds `{`, `}` or `;` at its own depth:
/// outside `(..)`, `[..]` and a nested `<..>`.
fn holds_block_edge(group: &str) -> bool {
    let (mut depth, mut angles) = (0_usize, 0_usize);
    group.chars().any(|c| {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            '<' => angles += 1,
            '>' => angles = angles.saturating_sub(1),
            '{' | '}' | ';' => return depth == 0 && angles == 1,
            _ => {}
        }
        false
    })
}

/// Whether a `$` stands before the word that starts at the end of `text`, with white space alone
/// between.
fn after_dollar(text: &str) -> bool {
    text.trim_end_matches(is_rust_space).ends_with('$')
}

/// Whether Python's `\w$` finds a match in `text`: its last character, or the one before a final newline,
/// is a word character. A qualified call `<W>::f()` at the start of a line, after a line that ends in a
/// word, therefore has a callee the matcher cannot delimit.
fn ends_in_word(text: &str) -> bool {
    let mut last = text.chars().rev();
    match last.next() {
        Some('\n') => last.next().is_some_and(is_word),
        found => found.is_some_and(is_word),
    }
}

/// The fence calls of a scanned text, each fence name the reading counts outside a delimited path call,
/// and the macro each forwarder invocation that passes `std::sync::atomic::fence` invokes.
struct Fences {
    found: Vec<Site>,
    stray: Vec<(usize, &'static str)>,
    forwards: Vec<String>,
}

fn fence_calls(view: View<'_>) -> Fences {
    let View {
        source, scanned, ..
    } = view;
    let mut fences = Fences {
        found: Vec::new(),
        stray: Vec::new(),
        forwards: Vec::new(),
    };
    let empty = empty_hooks(scanned);
    for found in bounded_iter(&FENCE, scanned) {
        let name = found.get_match();
        let (start, end) = (name.start(), name.end());
        let window = back(source, start, 200);
        let before = &scanned[window..start];
        let after = &scanned[end..ahead(source, end, 200)];
        if captures_bounded(&DEFINED, before, 0).is_some()
            || (name.as_str().starts_with('$') && TYPED.is_match(after))
        {
            continue;
        }
        if empty.contains(&name.as_str()) && captures_bounded(&STRENGTH_PATH, before, 0).is_some() {
            continue;
        }
        let Some(call) = CALL.find(after) else {
            let forwarder = captures_bounded(&FORWARDER, before, 0);
            match forwarder {
                Some(forwarder) if name.as_str() == "fence" && PASSED.is_match(after) => {
                    let macro_name = forwarder.get(1).expect("FORWARDER has group 1");
                    fences.forwards.push(macro_name.as_str().to_owned());
                }
                _ => fences
                    .stray
                    .push((start, "a fence path named outside a call")),
            }
            continue;
        };
        let path_end = RAW_NAME
            .find(before)
            .map_or(start, |raw| window + raw.start() + "::".len());
        let (path_start, path_stop) = fence_path(view, window, path_end);
        let path_points = source[window + path_start..window + path_stop]
            .chars()
            .count();
        let site_start = back(source, path_end, path_points);
        let prefix = &scanned[window..site_start];
        if METHOD_DOT.is_match(prefix) {
            fences.stray.push((start, "a fence called as a method"));
            continue;
        }
        let variable = after_dollar(&scanned[..site_start]);
        let last = prefix.chars().next_back();
        if variable
            || matches!(last, Some('>' | ':'))
            || (path_points > 0 && last.is_some_and(|c| MARK.contains(c)))
            || ends_in_word(prefix)
        {
            fences
                .stray
                .push((start, "a fence callee the matcher cannot delimit"));
            continue;
        }
        let open = end + call.end() - 1;
        let close = call_end(scanned, open);
        let semicolon = usize::from(scanned.as_bytes().get(close) == Some(&b';'));
        fences.found.push(Site {
            start: site_start,
            end: close + semicolon,
            kind: Kind::Fence { open },
        });
    }
    fences
}

/// The defects of the tie between each `$fence` call, the `macro_rules!` whose body holds it, and that
/// macro's production invocations: each passes `std::sync::atomic::fence`, none lies among another macro's
/// tokens, the body is one arm `($name:ty, $fence:path) => {..}`, and the invocations follow the definition
/// with blank text alone between.
fn forwarder_defects(scanned: &str, fences: &Fences) -> Vec<String> {
    let spans: Vec<(String, usize, usize)> = bounded_iter(&MACRO_RULES, scanned)
        .map(|found| {
            let open = found.get_match().end() - 1;
            let name = found.get(1).expect("MACRO_RULES has group 1").as_str();
            (
                name.to_owned(),
                open,
                closing(scanned, open).unwrap_or(scanned.len()),
            )
        })
        .collect();
    let (mut owners, mut defects) = (BTreeSet::new(), Vec::new());
    for site in &fences.found {
        if scanned.as_bytes()[site.start] != b'$' {
            continue;
        }
        match spans
            .iter()
            .find(|&&(_, low, high)| low < site.start && site.start < high)
        {
            Some(owner) => {
                owners.insert(owner.clone());
            }
            None => defects.push(format!(
                "line {}: a $fence call lies in no macro_rules! body",
                line_of(scanned, site.start)
            )),
        }
    }
    let owned: BTreeSet<&str> = owners.iter().map(|(name, _, _)| name.as_str()).collect();
    let passed: BTreeSet<&str> = fences.forwards.iter().map(String::as_str).collect();
    for name in passed.difference(&owned) {
        defects.push(format!(
            "{name}! receives std::sync::atomic::fence and holds no $fence call"
        ));
    }
    let groups: Vec<(usize, usize)> = bounded_iter(&MACRO, scanned)
        .map(|found| {
            let open = found.get_match().end() - 1;
            (open, call_end(scanned, open))
        })
        .collect();
    for (name, low, high) in &owners {
        let invoked: Vec<(usize, usize)> = named(&INVOCATION, scanned, name, |group| group.end())
            .into_iter()
            .map(|whole| (whole.start(), whole.end() - 1))
            .collect();
        if invoked.iter().any(|&(offset, _)| {
            groups
                .iter()
                .any(|&(first, last)| first < offset && offset < last)
        }) {
            defects.push(format!(
                "{name}! is invoked among another macro's tokens, which the matcher cannot expand"
            ));
        }
        let passing = fences
            .forwards
            .iter()
            .filter(|&forward| forward == name)
            .count();
        if invoked.is_empty() || passing != invoked.len() {
            defects.push(format!(
                "{name}! holds a $fence call, and {passing} of its {} production invocations pass \
                 std::sync::atomic::fence",
                invoked.len()
            ));
        }
        let mut cursor = ARM.find(&scanned[low + 1..]).and_then(|arm| {
            let arm_open = low + 1 + arm.end() - 1;
            let after_arm = closing(scanned, arm_open).unwrap_or(*low);
            let tail = between(scanned, after_arm, back(scanned, *high, 1));
            ARM_TAIL.is_match(tail).then_some(*high)
        });
        for &(offset, open) in &invoked {
            if let Some(at) = cursor {
                let end = call_end(scanned, open);
                cursor = (offset >= at && strip_str(&scanned[at..offset]).is_empty())
                    .then(|| end + usize::from(scanned.as_bytes().get(end) == Some(&b';')));
            }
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

fn named<'h>(
    regex: &Regex,
    text: &'h str,
    name: &str,
    resume: fn(Match<'h>) -> usize,
) -> Vec<Match<'h>> {
    let (mut found, mut at) = (Vec::new(), 0);
    while let Some(candidate) = captures_bounded(regex, text, at) {
        let (whole, group) = (
            candidate.get_match(),
            candidate.get(1).expect("the pattern has group 1"),
        );
        if group.as_str() == name {
            found.push(whole);
            at = whole.end();
        } else {
            at = resume(group);
        }
    }
    found
}

/// An ordering that stands before the last argument of a call of a [`single_ordering`] method: its
/// offset, its variant and the method.
type Misplaced<'t> = (usize, Strength, &'t str);

fn ordered_sites<'t>(
    view: View<'t>,
    tokens: &'t Tokens,
    fences: &[Site],
    path: &str,
    pins: &[Pin],
) -> (Vec<Site>, Vec<Misplaced<'t>>) {
    let table = Table {
        source: view.source,
        production: view.production,
        tokens,
    };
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
        let opened = table.opened(first.group());
        let owned = fences.iter().any(|fence| {
            fence.start <= start
                && start < fence.end
                && matches!(fence.kind, Kind::Fence { open } if opened == Some(open))
        });
        if owned {
            continue;
        }
        let op = match table.constant(index) {
            Some(name) => {
                let ops = table.mention_ops(name);
                match ops.len() {
                    0 => pins
                        .iter()
                        .find(|&&(file, constant, _)| {
                            file == path
                                && (constant == name
                                    || ascii_form(name).is_some_and(|form| form == constant))
                        })
                        .map_or(Op::Unread, |&(_, _, op)| op),
                    1 => ops.into_iter().next().expect("one op"),
                    _ => Op::Unread,
                }
            }
            None => match table.call_op(index) {
                Ok(op) => op,
                Err(method) => {
                    hidden.push((start, strength, method));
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
    let fences = fence_calls(view);
    defects.extend(fences.stray.iter().map(|&(offset, why)| {
        format!(
            "{path}:{}: {why} hides the sites it names from the matcher",
            line_of(text, offset)
        )
    }));
    defects.extend(
        forwarder_defects(scanned, &fences)
            .into_iter()
            .map(|defect| format!("{path}: {defect}")),
    );
    let (sites, hidden) = ordered_sites(view, &tokens, &fences.found, path, pins);
    defects.extend(hidden.into_iter().map(|(offset, strength, method)| {
        format!(
            "{path}:{}: Ordering::{} before the last argument of {method} hides its site from the \
             matcher",
            line_of(text, offset),
            strength.name()
        )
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
