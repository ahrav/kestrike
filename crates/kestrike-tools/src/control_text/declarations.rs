//! The declarations of a scope's text: the headers at the text's outer depth alone, so none inside
//! an inline module, a function's body or a macro's input.

use std::cell::OnceCell;
use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

use crate::classes::{SPACE, WORD, compiled, word_edges};
use crate::{rust_text, text};

use super::expected::outer_attributes;
use super::generated::starts_item;
use super::items::{identifier, listing};

/// A blank between two tokens, for a pattern: a character of [`SPACE`], or U+200E or U+200F,
/// which the Rust lexer reads as white space and [`SPACE`] does not hold, as [`blanks`] has
/// them.
pub(super) fn blank() -> String {
    format!(r"(?:{SPACE}|[\u{{200e}}\u{{200f}}])")
}

/// Rust permits whitespace and comments between `pub` and a visibility restriction, and its
/// lexer reads U+200E and U+200F as white space there. The restriction's parentheses hold
/// no parenthesis, as `crate`, `super`, `self` and `in path` hold none: a search gives up on
/// a `pub(` at the next `(`, where a class of any character but `)` reads on to the text's
/// end behind each `pub(` that nothing closes.
pub(super) fn visibility() -> String {
    format!(r"pub(?:{}*\([^()]*\))?", blank())
}

/// `ATTRIBUTE` matches an attribute with up to two nested bracket levels inside `#[...]`.
pub(crate) const ATTRIBUTE: &str = r"#\[(?:[^\[\]]|\[(?:[^\[\]]|\[[^\[\]]*\])*\])*\]";

/// A visibility that ends a text of masked code: the one ahead of an item's keyword, with
/// the blanks between the two as the lexer reads them.
pub(super) static VISIBLE: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\b{}{}*\z", visibility(), blank())));

/// The head of a module's header through its keyword. The blanks between a visibility and
/// the keyword are the lexer's, so the header starts at its visibility in each spelling the
/// build reads as one and owns the run of attributes above it.
fn header_prefix() -> String {
    format!(r"(?:{}{}+)?mod{SPACE}", visibility(), blank())
}
static INLINE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"(?m)^[ \t]*(?:#\[[^\n]*?\]{SPACE}*)*{}{SPACE}*{WORD}+{SPACE}*\{{",
        header_prefix()
    ))
});
/// The head of an inline module's header in masked code, from its line's start through the
/// blanks behind `mod`: the name stands behind it.
static MODULE_HEAD: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"(?m)^[ \t]*(?:#\[[^\n]*?\]{SPACE}*)*{}{SPACE}*",
        header_prefix()
    ))
});
/// Each `mod` of a text's masked code that is a word of its own among ASCII, with the head
/// of its header where the header opens its line: group 1 holds the run of attributes above
/// such a header, from the line's start, and group 2 the character of [`SPACE`] behind the
/// keyword, where one stands there. A match with both groups is a header as the reader of
/// a line's start takes it. At every match [`heads`] asks for a header by its tokens.
static HEADER: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"(?m)(?:^[ \t]*((?:{ATTRIBUTE}{SPACE}*)*)(?:{}{}+)?)?(?-u:\b)mod(?:({SPACE})|(?-u:\b))",
        visibility(),
        blank()
    ))
});

#[cfg(test)]
static DISABLED: LazyLock<Regex> = LazyLock::new(|| {
    let never = format!(r"(?:any{SPACE}*\({SPACE}*\)|false)");
    compiled(&format!(
        r"#{SPACE}*!?{SPACE}*\[{SPACE}*cfg{SPACE}*\({SPACE}*{never}{SPACE}*\){SPACE}*\]"
    ))
});

/// `DIRECT` matches each direct attribute in the run that [`HEADER`] captures in masked code.
static DIRECT: LazyLock<Regex> = LazyLock::new(|| compiled(ATTRIBUTE));
/// A whole direct `path` attribute in masked code, where its one literal is blank.
static MASKED_PATH: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\A#\[{SPACE}*path{SPACE}*={SPACE}*\]\z")));
/// A whole direct `path` attribute in source: group 1 holds the marks of a raw literal, group 2
/// the literal's text and group 3 the marks behind its closing quote.
static WHOLE_PATH: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r##"\A#\[{SPACE}*path{SPACE}*={SPACE}*(?:r(#*))?"([^"]+)"(#*){SPACE}*\]\z"##
    ))
});

pub(super) enum Declaration<'a> {
    /// An unrecognized path override supplies an empty scope even with components left. It takes
    /// precedence over an unclosed block and gives the empty scope.
    Unknown,
    /// The header starts where no item may: an attribute stands ahead of it, outside the
    /// run of attributes the header owns, or a qualifier that the header's item starts at.
    Unowned,
    /// A header that the build can hold as a declaration of its module and from which a
    /// walk reads no scope. One that the reader of a line's start does not take: it opens
    /// no line, as behind another item or behind a closing brace, or a character outside
    /// [`SPACE`] parts its `mod` from its name or its name from its delimiter, U+200E or
    /// U+200F, which the lexer reads as white space. An inline header whose brace never
    /// closes. And a header whose name is the module's word in a spelling that no listing
    /// certifies ([`listing`]), as `mod r#gen` for `gen`. The build holds the declaration
    /// where it compiles the outer attributes ahead of the header: it counts among the
    /// declarations of its module and answers for none.
    Unseen,
    File(Option<&'a str>),
    Inline(&'a str, Option<&'a str>),
}

/// One declaration of a name with the run of attributes its header owns, as the source writes
/// it, which a walk's gate weighs ahead of following the declaration, and the offset of the
/// header's keyword, which says in which file of a spliced text the header stands.
pub(super) type Gated<'a> = (&'a str, usize, Declaration<'a>);

pub(super) fn spaces(c: char) -> bool {
    text::is_space(c as u32)
}

/// Whether `c` is a blank between the tokens of an attribute: a character of [`spaces`], or
/// U+200E or U+200F, which the Rust lexer reads as white space and `str::trim` does not.
pub(super) fn blanks(c: char) -> bool {
    spaces(c) || matches!(c, '\u{200e}' | '\u{200f}')
}

/// Whether `attributes`, the masked code of an item's outer attributes or of a scope's inner
/// attributes, holds `cfg(any())` or `cfg(false)`, which disable the item in every build.
#[cfg(test)]
pub(super) fn disabled(attributes: &str) -> bool {
    let groups = nested(attributes);
    let mut found = DISABLED.find_iter(attributes);
    found.any(|attribute| outermost(&groups, attribute.start()))
}

/// Whether the first tokens of `source`, a scope's text, are `#` and `!`, with blanks and
/// comments ahead of them and between them: the head of an inner attribute. A text that fails this
/// holds no inner attribute at its head, so its masked code need not be read for one.
pub(super) fn opens_inner(source: &str) -> bool {
    let marked = behind_trivia(source, false).strip_prefix('#');
    marked.is_some_and(|rest| behind_trivia(rest, false).starts_with('!'))
}

/// Whether `source`, the text of an included file with its interpreter line blank, opens
/// with an inner attribute in either form the compiler reads: `#` and `!` ([`opens_inner`]),
/// or an inner doc comment, `//!` or `/*!`, behind blanks and other comments. The compiler
/// refuses both in an included file, wherever its include stands.
pub(super) fn opens_with_inner(source: &str) -> bool {
    let head = behind_trivia(source, true);
    head.starts_with("//!") || head.starts_with("/*!") || opens_inner(source)
}

/// `source` behind the blanks and the comments at its head, as masking reads them: a line
/// comment runs to its line feed, and block comments nest. A block comment that never closes
/// takes the rest of the text. With `docs`, an inner doc comment, `//!` or `/*!`, is no
/// comment to pass over: the answer starts at the first one.
fn behind_trivia(mut source: &str, docs: bool) -> &str {
    loop {
        source = source.trim_start_matches(blanks);
        if docs && (source.starts_with("//!") || source.starts_with("/*!")) {
            return source;
        }
        if source.starts_with("//") {
            source = source.find('\n').map_or("", |end| &source[end..]);
        } else if source.starts_with("/*") {
            let Some(end) = block_comment_end(source) else {
                return "";
            };
            source = &source[end..];
        } else {
            return source;
        }
    }
}

#[cfg(test)]
thread_local! {
    /// The bytes that [`block_comment_end`] has looked at on this thread.
    static COMMENT_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The offset behind the block comment that opens `source`, whose first two bytes are `/*`,
/// or `None` where it never closes. The read is one pass: from the place it stands at it
/// steps to the next `/` or `*` and reads the two bytes there, so nested comments cost their
/// length, where a search of the rest of the text for each mark at every level costs the
/// square of the depth. Both marks are ASCII, so each offset is a character boundary.
fn block_comment_end(source: &str) -> Option<usize> {
    let bytes = source.as_bytes();
    let (mut depth, mut at) = (0_usize, 0);
    loop {
        let rest = &bytes[at..];
        let mark = rest.iter().position(|byte| matches!(byte, b'/' | b'*'));
        #[cfg(test)]
        COMMENT_READ.with(|read| read.set(read.get() + mark.map_or(rest.len(), |mark| mark + 1)));
        at += mark?;
        match bytes.get(at..at + 2) {
            Some(b"/*") => {
                depth += 1;
                at += 2;
            }
            Some(b"*/") => {
                depth -= 1;
                at += 2;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => at += 1,
        }
    }
}

/// The span of the inner attributes at the head of `code`, a scope text's masked code: each
/// `#![...]` up to its matching `]`. Blanks may stand ahead of the first, between the
/// tokens of each and between two of them. The interpreter line of a file is blank in its text.
fn inner_attributes(code: &str) -> Range<usize> {
    let mut rest = code;
    loop {
        let inner = rest.trim_start_matches(blanks).strip_prefix('#');
        let inner = inner.and_then(|at| at.trim_start_matches(blanks).strip_prefix('!'));
        let listed = |at: &&str| at.trim_start_matches(blanks).starts_with('[');
        let Some(inner) = inner.filter(listed) else {
            break;
        };
        let mut depth = 0_usize;
        let closed = inner.bytes().position(|byte| {
            match byte {
                b'[' => depth += 1,
                b']' => depth -= 1,
                _ => return false,
            }
            depth == 0
        });
        let Some(close) = closed else {
            break;
        };
        rest = &inner[close + 1..];
    }
    0..code.len() - rest.len()
}

pub(super) fn inline_spans(code: &str) -> Vec<Range<usize>> {
    header_spans(code, &INLINE)
}

fn header_spans(code: &str, inline: &Regex) -> Vec<Range<usize>> {
    let mut spans: Vec<Range<usize>> = Vec::new();
    let mut headers = inline.find_iter(code).peekable();
    if headers.peek().is_none() {
        return spans;
    }
    let mut opened = Vec::new();
    for (i, byte) in code.bytes().enumerate() {
        match byte {
            b'{' => opened.push(headers.next_if(|h| h.end() == i + 1).map(|h| {
                let slot = spans.len();
                spans.push(h.start()..0);
                slot
            })),
            b'}' => {
                if let Some(Some(slot)) = opened.pop() {
                    spans[slot].end = i + 1;
                }
            }
            _ => (),
        }
    }
    spans.retain(|s| s.end != 0);
    spans
}

/// The outermost delimiter groups of `code`, a text's masked code: the span between each `{`,
/// `(` or `[` that opens at the text's outer depth and its closing delimiter, or the text's end
/// where it never closes. The body of a function, of a macro's definition or call and of an
/// inline module each stand inside one.
pub(crate) fn nested(code: &str) -> Vec<Range<usize>> {
    let mut groups = Vec::new();
    let (mut depth, mut opened) = (0_usize, 0);
    for (at, byte) in code.bytes().enumerate() {
        match byte {
            b'{' | b'(' | b'[' => {
                if depth == 0 {
                    opened = at;
                }
                depth += 1;
            }
            b'}' | b')' | b']' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    groups.push(opened + 1..at);
                }
            }
            _ => (),
        }
    }
    if depth > 0 {
        groups.push(opened + 1..code.len());
    }
    groups
}

/// Whether `offset` stands at the outer depth of the text whose groups [`nested`] gave.
pub(crate) fn outermost(groups: &[Range<usize>], offset: usize) -> bool {
    let at = groups.partition_point(|group| group.end <= offset);
    groups.get(at).is_none_or(|group| offset < group.start)
}

/// Whether masked `code` closes each delimiter group it opens and closes no other, by a count
/// of its delimiters. Two offsets with such a text between them stand in one scope: no group
/// opens or ends between them that holds one and not the other. A text that fails the count
/// closes a scope it did not open or leaves one open at its end.
pub(super) fn balanced(code: &str) -> bool {
    let mut depth = 0_usize;
    for byte in code.bytes() {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => match depth.checked_sub(1) {
                Some(less) => depth = less,
                None => return false,
            },
            _ => {}
        }
    }
    depth == 0
}

/// Each inline module of `code`, a text's masked code, in source order, as a walk
/// reads its header: the offset of the brace that opens the module and the span of its
/// name. The name is the one identifier behind `mod`, with its `r#` where it is raw and
/// whatever characters continue it, and the brace follows it behind blanks alone.
pub(super) fn inline_modules(code: &str) -> Vec<(usize, Range<usize>)> {
    let mut found = Vec::new();
    for head in MODULE_HEAD.find_iter(code) {
        let Some((raw, word)) = identifier(&code[head.end()..]) else {
            continue;
        };
        let named = head.end()..head.end() + 2 * usize::from(raw) + word.len();
        let brace = code[named.end..].trim_start_matches(spaces);
        if brace.starts_with('{') {
            found.push((code.len() - brace.len(), named));
        }
    }
    found
}

/// The offset of the brace that opens each inline module of `code`, a text's masked code, in
/// source order, by [`inline_modules`].
pub(super) fn module_braces(code: &str) -> Vec<usize> {
    let modules = inline_modules(code).into_iter();
    modules.map(|(brace, _)| brace).collect()
}

/// The delimiters open at increasing offsets of one masked code, read in one pass. Each
/// [`Depths::at`] reads the bytes between the offset of the call before it and its own, so
/// every call for one text together reads the text's prefix once, whatever their number and
/// whatever each one answers.
pub(super) struct Depths<'c> {
    code: &'c str,
    /// The [`module_braces`] of the code, read at the first call.
    braces: OnceCell<Vec<usize>>,
    /// The offset the stack stands at: every byte ahead of it is read.
    read: usize,
    /// Each delimiter open at `read`, with whether it is the brace of an inline module.
    opened: Vec<bool>,
    /// How many of `opened` are no brace of an inline module.
    foreign: usize,
    /// The bytes every call has read, which a case holds to one pass.
    #[cfg(test)]
    scanned: usize,
}

impl<'c> Depths<'c> {
    pub(super) fn new(code: &'c str) -> Self {
        Self {
            code,
            braces: OnceCell::new(),
            read: 0,
            opened: Vec::new(),
            foreign: 0,
            #[cfg(test)]
            scanned: 0,
        }
    }

    /// How many inline modules `offset` of the code stands directly inside: 0 at the text's
    /// outer depth, and the count of the delimiters open at `offset` where each is the brace
    /// of an inline module. `None` where another delimiter is open there: a parenthesis, a
    /// bracket, or a brace that opens no inline module, such as a function's body, a macro's
    /// input or a macro's definition. The offsets of one text are asked in nondecreasing
    /// order; an offset ahead of the last one asked starts the pass again.
    pub(super) fn at(&mut self, offset: usize) -> Option<usize> {
        if offset < self.read {
            (self.read, self.foreign) = (0, 0);
            self.opened.clear();
        }
        let braces = self.braces.get_or_init(|| module_braces(self.code));
        let unread = &self.code.as_bytes()[self.read..offset];
        for (at, byte) in (self.read..offset).zip(unread) {
            match byte {
                b'{' => {
                    let module = braces.binary_search(&at).is_ok();
                    self.foreign += usize::from(!module);
                    self.opened.push(module);
                }
                b'(' | b'[' => {
                    self.foreign += 1;
                    self.opened.push(false);
                }
                b'}' | b')' | b']' if self.opened.pop() == Some(false) => self.foreign -= 1,
                _ => (),
            }
        }
        #[cfg(test)]
        {
            self.scanned += offset - self.read;
        }
        self.read = offset;
        (self.foreign == 0).then_some(self.opened.len())
    }

    /// The bytes every call has read so far.
    #[cfg(test)]
    pub(super) fn scanned(&self) -> usize {
        self.scanned
    }
}

#[cfg(test)]
thread_local! {
    /// How often a [`Scan`] has run [`HEADER`] over its code on this thread.
    static HEADER_PASSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// One match of [`HEADER`] in a text's masked code: a `mod` that is a word of its own.
struct Keyword {
    /// Where the match starts: at the line's start for a header that opens its line, and at
    /// the keyword for every other.
    start: usize,
    /// The keyword's offset.
    at: usize,
    /// The length of the character of [`SPACE`] behind the keyword, or 0 where none stands
    /// there.
    space: usize,
    /// The run of attributes above a header that opens its line, from the line's start.
    lined: Option<Range<usize>>,
}

/// The masked code of one scope text with its outermost delimiter groups and its `mod`
/// keywords, which every name's lookup in that text shares. The first lookup that needs
/// the groups computes them, and the first lookup of a name finds the keywords.
pub(super) struct Scan {
    code: String,
    groups: OnceCell<Vec<Range<usize>>>,
    keywords: OnceCell<Vec<Keyword>>,
}

impl Scan {
    pub(super) fn new(source: &str) -> Self {
        Self {
            code: rust_text::code(source),
            groups: OnceCell::new(),
            keywords: OnceCell::new(),
        }
    }

    fn groups(&self) -> &[Range<usize>] {
        self.groups.get_or_init(|| nested(&self.code))
    }

    /// Each match of [`HEADER`] in the code, in source order, by one pass of the pattern
    /// for every name that is looked up in the text: which `mod` keywords a text holds does
    /// not depend on the name asked for. A lookup of one name then reads the name behind
    /// each keyword, and searches the text for none.
    fn keywords(&self) -> &[Keyword] {
        self.keywords.get_or_init(|| {
            #[cfg(test)]
            HEADER_PASSES.with(|passes| passes.set(passes.get() + 1));
            let found = HEADER.captures_iter(&self.code).map(|header| {
                let end = header.get_match().end();
                let space = header.get(2).map_or(0, |space| space.len());
                Keyword {
                    start: header.get_match().start(),
                    at: end - space - "mod".len(),
                    space,
                    lined: header.get(1).map(|run| run.range()),
                }
            });
            found.collect()
        })
    }

    /// The span between the brace at `open`, which stands at the text's outer depth, and the
    /// brace that closes it; `None` where no brace closes it.
    fn braced(&self, open: usize) -> Option<Range<usize>> {
        let groups = self.groups();
        let group = groups.get(groups.partition_point(|group| group.start <= open))?;
        let closed = self.code.as_bytes().get(group.end) == Some(&b'}');
        (group.start == open + 1 && closed).then(|| group.clone())
    }

    /// The inner attributes at the head of the scope text `source`, whose scan this is, as the
    /// source writes them: the text a walk's gate weighs for the scope itself.
    pub(super) fn inner<'a>(&self, source: &'a str) -> &'a str {
        &source[inner_attributes(&self.code)]
    }
}

/// The file a walk takes from the run of attributes that a module's header owns.
enum Override<'a> {
    /// No attribute of the run names `path`: the module's file is its default one.
    Default,
    /// One whole direct `path` attribute names this file.
    File(&'a str),
    /// The run names `path` in a form the reader does not read.
    Unread,
}

/// `owned_path` reads the path override of the header that starts at `start`, whose run of
/// attributes is `run`, a span of `source` and of its masked `code`. One header owns one whole
/// run, and a path is taken from one whole direct attribute alone: `#[path = "<file>"]`, with
/// one literal that runs to the attribute's own closing bracket in masked code. A raw literal
/// names its file byte for byte and closes with the marks it opens with; a cooked literal
/// that holds a backslash is not read, since Rust decodes its escapes. Everything else that
/// names `path` is [`Override::Unread`]: the word
/// inside another attribute's arguments, a second `path` attribute, and a literal the pattern
/// does not read to the closing bracket. So is a header that starts where no item may
/// ([`starts_item`]): behind an attribute ahead of `start`, which heads the run, or behind
/// a qualifier, which carries the run above it to the header and leaves this one with none.
fn owned_path<'a>(source: &'a str, code: &str, run: Range<usize>, start: usize) -> Override<'a> {
    if !starts_item(&code[..start]) {
        return Override::Unread;
    }
    let mut found = Override::Default;
    for direct in DIRECT.find_iter(&code[run.clone()]) {
        let masked = direct.as_str();
        let mut named = masked.match_indices("path");
        if !named.any(|(at, _)| word_edges(masked, at, at + 4)) {
            continue;
        }
        let span = run.start + direct.start()..run.start + direct.end();
        let whole = WHOLE_PATH.captures(&source[span.clone()]);
        let read = whole
            .filter(|_| MASKED_PATH.is_match(masked))
            .and_then(|path| {
                let opened = path.get(1).map(|marks| marks.len());
                let closed = path.get(3).map_or(0, |marks| marks.len());
                let file = path.get(2)?;
                let cooked = opened.is_none() && file.as_str().contains('\\');
                (opened.unwrap_or(0) == closed && !cooked).then_some(file.range())
            });
        match (read, &found) {
            (Some(file), Override::Default) => {
                found = Override::File(&source[span.start + file.start..span.start + file.end]);
            }
            _ => return Override::Unread,
        }
    }
    found
}

/// The run of outer attributes ahead of the header whose keyword stands at `keyword` in
/// `code`, the masked code of `source`, for a header that the reader of a line's start does
/// not take: the attributes that end at the header's first token, its visibility or its
/// keyword, as [`outer_attributes`] reads them by their tokens, with the blanks and the
/// comments between them and behind the last. Empty where no attribute stands there.
fn unseen_run<'a>(source: &'a str, code: &str, keyword: usize) -> &'a str {
    let ahead = &code[..keyword];
    let item = VISIBLE.find(ahead).map_or(keyword, |seen| seen.start());
    let run = outer_attributes(source, code, item);
    let first = run.last().map_or(item, |attribute| attribute.start);
    &source[first..item]
}

/// The name behind the `mod` at `keyword` of `code`, the masked code of `source`, where the
/// keyword heads a header of the module that libtest lists as `name`, read by its tokens:
/// the keyword is a word of its own and no raw identifier, the lexer's blanks part it from
/// its name, and the name is the identifier there. The answer is the name's span and
/// whether its spelling is certified as that listing ([`listing`]), by the one comparison
/// of the header's name: a header of the module's word in another spelling is one that the
/// build can hold as the module's.
fn heads(source: &str, code: &str, keyword: usize, name: &str) -> Option<(Range<usize>, bool)> {
    let end = keyword + "mod".len();
    let named = code.len() - code[end..].trim_start_matches(blanks).len();
    if !word_edges(code, keyword, end) || code[..keyword].ends_with("r#") || named == end {
        return None;
    }
    let (raw, word) = identifier(&source[named..])?;
    let certified = listing(raw, word, name)?;
    Some((named..named + 2 * usize::from(raw) + word.len(), certified))
}

/// `scan` is the [`Scan`] of `source`. The walk follows the declaration whose name libtest
/// lists as `name`: its NFC form, with `r#` kept ahead of a word every edition reserves alone,
/// so `mod r#probe` is `probe`, and another spelling of the segment names no module. It reads
/// an inline module's header with the `r#` of a raw identifier. Only declarations at the text's
/// outer depth contribute modules to the scope, and each declaration stands with the run of
/// attributes its header owns, which the walk's gate weighs. A module's path override is the one of
/// [`owned_path`], and a run that
/// names `path` in a form that function does not read is [`Declaration::Unknown`], never another
/// attribute's argument and never the default file.
///
/// The headers that are read so open their line, with a character of [`SPACE`] behind `mod`,
/// and spell the name as the listing certifies it.
/// The compiler reads a header wherever an item may start and across any white space of its
/// lexer, so every other header of the name's word at the text's outer depth, read by its
/// tokens ([`heads`]), is a declaration too: [`Declaration::Unseen`], with the run of
/// [`unseen_run`]. So is a header that is read so and whose brace never closes. One pass of
/// [`HEADER`] over the text finds them all, for every name that is looked up in the text
/// ([`Scan::keywords`]), and each header's name is parsed and compared
/// with `name` once.
/// The answer is in source order, each declaration at the offset of its header's keyword.
pub(super) fn declarations<'a>(source: &'a str, scan: &Scan, name: &str) -> Vec<Gated<'a>> {
    let code = &scan.code;
    let mut result = Vec::new();
    for found in scan.keywords() {
        let (keyword, space) = (found.at, found.space);
        let Some((named, certified)) = heads(source, code, keyword, name) else {
            continue;
        };
        // The reader of a line's start takes a header that opens its line, with a space
        // behind its keyword and its name and its delimiter behind spaces alone, under a
        // spelling of the name that the listing certifies.
        let lined = found.lined.clone().filter(|_| space > 0 && certified);
        let taken = lined.and_then(|attrs| {
            let rest = code[named.end..].trim_start_matches(spaces);
            let behind = keyword + "mod".len() + space;
            let spaced = code[behind..named.start].chars().all(spaces);
            (spaced && rest.starts_with([';', '{'])).then_some((attrs, rest))
        });
        let unseen = |result: &mut Vec<Gated<'a>>| {
            let run = unseen_run(source, code, keyword);
            result.push((run, keyword, Declaration::Unseen));
        };
        let Some((attrs, rest)) = taken else {
            if outermost(scan.groups(), keyword) {
                unseen(&mut result);
            }
            continue;
        };
        let delimiter = code.len() - rest.len();
        if !outermost(scan.groups(), found.start) {
            continue;
        }
        let run = &source[attrs.clone()];
        let path = match owned_path(source, code, attrs.clone(), found.start) {
            Override::Default => None,
            Override::File(path) => Some(path),
            Override::Unread => {
                let unread = if starts_item(&code[..found.start]) {
                    Declaration::Unknown
                } else {
                    Declaration::Unowned
                };
                result.push((run, keyword, unread));
                continue;
            }
        };
        let masked = &code[attrs];
        if path.is_none()
            && masked
                .match_indices("path")
                .any(|(i, _)| word_edges(masked, i, i + 4))
        {
            result.push((run, keyword, Declaration::Unknown));
        } else if rest.starts_with(';') {
            result.push((run, keyword, Declaration::File(path)));
        } else if let Some(body) = scan.braced(delimiter) {
            // The pattern of an inline module's span takes no decomposed name, so the module's
            // text is the group its brace opens.
            result.push((run, keyword, Declaration::Inline(&source[body], path)));
        } else {
            // A brace that never closes: the build holds the header, and no scope is read.
            unseen(&mut result);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use crate::rust_text::code;

    use super::super::items::COMPARED;
    use super::{
        COMMENT_READ, Declaration, Depths, HEADER_PASSES, Scan, declarations, opens_inner,
    };

    /// Which headers a scope text holds does not depend on the name that is looked up in
    /// it, so the pattern of a header runs over the text once for every name: each lookup
    /// reads the name behind each keyword that the one pass found. A reader that runs the
    /// pattern for each name reads a text of many modules once a module, and gives the same
    /// declarations.
    #[test]
    fn the_headers_of_a_text_are_found_by_one_pass_for_every_name() {
        let source = "mod a {\n}\n#[cfg(test)]\nmod b;\nfn f() {} mod c {}\nmod r#mod;\n";
        let scan = Scan::new(source);
        let before = HEADER_PASSES.get();
        for (name, kind) in [
            ("a", "inline"),
            ("b", "file"),
            ("c", "unseen"),
            ("r#mod", "file"),
            ("d", "none"),
            ("a", "inline"),
        ] {
            let found = declarations(source, &scan, name);
            let read = match &found[..] {
                [] => "none",
                [(_, _, Declaration::Inline(..))] => "inline",
                [(_, _, Declaration::File(None))] => "file",
                [(_, _, Declaration::Unseen)] => "unseen",
                _ => "other",
            };
            assert_eq!(read, kind, "{name}");
        }
        assert_eq!(HEADER_PASSES.get() - before, 1, "the passes of six lookups");
    }

    /// One header's name is parsed and compared with the listed name once, whatever the
    /// walk then takes the header for. The comparison is of normal forms, so a name the
    /// source writes decomposed costs a normalization each time: a read that asks first
    /// whether the header is the module's and then, of the same token, where its name ends
    /// compares twice, and gives the same declaration.
    #[test]
    fn a_header_s_name_is_compared_with_the_listed_name_once() {
        let source = "mod cafe\u{301} {\n    fn held() {}\n}\n";
        let scan = Scan::new(source);
        let before = COMPARED.get();
        let found = declarations(source, &scan, "caf\u{e9}");
        let compared = COMPARED.get() - before;
        assert!(matches!(
            &found[..],
            [("", 0, Declaration::Inline("\n    fn held() {}\n", None))]
        ));
        assert_eq!(compared, 1, "the comparisons of one header's name");
        let before = COMPARED.get();
        assert_eq!(declarations(source, &scan, "cafe").len(), 0);
        assert_eq!(
            COMPARED.get() - before,
            1,
            "the comparisons of another name"
        );
    }

    /// The read of a scope's head steps from each comment mark to the next of either kind,
    /// so the bytes it looks at for a head of nested block comments stay within twice the
    /// head's length, where a search of the rest of the text for both marks at every level
    /// looks at the square of the depth. The answer is the token check's own: a gate behind
    /// the comments is found and a function behind them is none, as for a plain head, a
    /// line comment, comments between `#` and `!`, and a block comment that never closes.
    #[test]
    fn a_head_of_nested_block_comments_is_read_in_one_pass() {
        for (head, opens) in [
            ("", false),
            ("fn f() {}", false),
            ("#[cfg(any())]", false),
            ("#![cfg(any())]", true),
            ("// note\n#![cfg(any())]", true),
            ("// #![cfg(any())]", false),
            ("/* a /* b */ c */ #![cfg(any())]", true),
            ("/* a /* b */ c */ fn f() {}", false),
            ("/**/#/*/ */ // b\n ! [cfg(any())]", true),
            ("/* a */* b */ #![cfg(any())]", false),
            ("/* never closed #![cfg(any())]", false),
            ("/* /* closed once */ #![cfg(any())]", false),
            ("/*/ #![cfg(any())]", false),
            ("/* \u{e9}*\u{e9}/ */ #![cfg(any())]", true),
        ] {
            assert_eq!(opens_inner(head), opens, "{head}");
        }
        let levels = 4_096;
        let nested = format!("{}{}", "/* a ".repeat(levels), "b */ ".repeat(levels));
        for (tail, opens) in [("#![cfg(any())]\n", true), ("fn f() {}\n", false)] {
            let text = format!("{nested}{tail}");
            let before = COMMENT_READ.get();
            assert_eq!(opens_inner(&text), opens, "{tail}");
            let read = COMMENT_READ.get() - before;
            assert!(read <= 2 * text.len(), "{read} of {}", text.len());
            // The read steps from mark to mark and counts each byte it passes, a mark's
            // first byte among them: a count below the head's marks is another read's.
            assert!(read >= 2 * levels, "{read} for {} marks", 2 * levels);
        }
    }

    /// The depth of every include of one root is read in one pass over the root: each call
    /// reads the bytes between the call before it and its own offset, for an include inside
    /// an opaque token tree, which answers `None`, as for one at the root's scope or inside
    /// inline modules. The bytes all the calls read number the last offset asked, where a
    /// scan from the root's first byte at each call reads the sum of the offsets.
    #[test]
    fn the_depths_of_many_includes_cost_one_pass_over_the_root() {
        let call = "include!(\"part.rs\");\n";
        let unit = format!(
            "{call}mod held {{\n{call}mod deeper {{\n{call}}}\n}}\nfn body() {{\n{call}}}\nkeep! {{\n{call}}}\nlist![\n{call}];\n"
        );
        let root = unit.repeat(64);
        let masked = code(&root);
        let offsets: Vec<usize> = root.match_indices("include!").map(|(at, _)| at).collect();
        let mut depths = Depths::new(&masked);
        let found: Vec<Option<usize>> = offsets.iter().map(|&at| depths.at(at)).collect();
        let expected = [Some(0), Some(1), Some(2), None, None, None];
        assert_eq!(found.len(), 64 * expected.len());
        for (at, depth) in found.iter().enumerate() {
            assert_eq!(*depth, expected[at % expected.len()], "include {at}");
        }
        assert_eq!(depths.scanned(), *offsets.last().unwrap());
        // An offset ahead of the last one asked is answered by a new pass.
        assert_eq!(depths.at(offsets[1]), Some(1));
    }

    #[test]
    fn a_scan_computes_its_delimiter_groups_on_the_first_lookup_of_a_declared_name() {
        let source = "fn outer() {\n    mod local;\n}\nmod direct;\n";
        let scan = Scan::new(source);
        let found = |name: &str| declarations(source, &scan, name).len();
        assert_eq!(found("absent"), 0);
        assert!(scan.groups.get().is_none());
        assert_eq!(found("local"), 0);
        assert!(scan.groups.get().is_some());
        assert_eq!(found("direct"), 1);
    }
}
