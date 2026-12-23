//! Direct declarations exclude headers inside the span of a closed inline module.

use std::cell::OnceCell;
use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

use crate::classes::{SPACE, WORD, compiled, word_edges};
use crate::{rust_text, text};

use super::generated::attributed;
use super::items::{identifier, lists};
use super::walk::Walk;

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

fn header_prefix() -> String {
    format!(r"(?:{}{SPACE}+)?mod{SPACE}", visibility())
}
static INLINE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"(?m)^[ \t]*(?:#\[[^\n]*?\]{SPACE}*)*{}{SPACE}*{WORD}+{SPACE}*\{{",
        header_prefix()
    ))
});
/// [`INLINE`] with the `r#` of a raw identifier ahead of the name, as a strict walk reads an
/// inline module's header.
static LISTED_INLINE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"(?m)^[ \t]*(?:#\[[^\n]*?\]{SPACE}*)*{}{SPACE}*(?:r#)?{WORD}+{SPACE}*\{{",
        header_prefix()
    ))
});
static HEADER: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"(?m)^[ \t]*((?:#\[(?:[^\[\]]|\[[^\[\]]*\])*\]{SPACE}*)*){}",
        header_prefix()
    ))
});
static NEVER: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"#\[{SPACE}*cfg{SPACE}*\({SPACE}*any{SPACE}*\({SPACE}*\){SPACE}*\){SPACE}*\]"
    ))
});
static DISABLED: LazyLock<Regex> = LazyLock::new(|| {
    let never = format!(r"(?:any{SPACE}*\({SPACE}*\)|false)");
    compiled(&format!(
        r"#{SPACE}*!?{SPACE}*\[{SPACE}*cfg{SPACE}*\({SPACE}*{never}{SPACE}*\){SPACE}*\]"
    ))
});
/// A `#[path]` attribute whose value is one string literal, with the path between its quotes
/// as the one group. The walk follows a module's path where this matches in the code of its
/// attributes, and gives an empty scope for a module none of whose attributes matches while one
/// holds the word.
pub(super) static PATH: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r##"#\[{SPACE}*path{SPACE}*={SPACE}*(?:r#*)?"([^"]+)"#*{SPACE}*\]"##
    ))
});
/// One direct attribute of a header's run in masked code, whose bracket nests brackets one
/// deep, as [`HEADER`] reads each attribute of the run.
static DIRECT: LazyLock<Regex> = LazyLock::new(|| compiled(r"#\[(?:[^\[\]]|\[[^\[\]]*\])*\]"));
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
/// The head of a `macro_rules!` definition whose rules stand in braces, through the opening
/// brace.
static DEFINITION: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\bmacro_rules{SPACE}*!{SPACE}*(?:r#)?{WORD}+{SPACE}*\{{"
    ))
});

pub(super) enum Declaration<'a> {
    /// An unrecognized path override supplies an empty scope even with components left. It takes
    /// precedence over an unclosed block and gives the empty scope.
    Unknown,
    File(Option<&'a str>),
    Inline(&'a str, Option<&'a str>),
}

/// One declaration of a name with the run of attributes its header owns, as the source writes
/// it: the text a walk's gate weighs ahead of following the declaration.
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
pub(super) fn disabled(attributes: &str) -> bool {
    DISABLED.is_match(attributes)
}

/// Whether the first tokens of `source`, a scope's text, are `#` and `!`, with blanks and
/// comments ahead of them and between them: the head of an inner attribute, or of an
/// interpreter line. A text that fails this holds no inner attribute at its head, so its
/// masked code need not be read for one.
pub(super) fn opens_inner(source: &str) -> bool {
    let marked = behind_trivia(source).strip_prefix('#');
    marked.is_some_and(|rest| behind_trivia(rest).starts_with('!'))
}

/// `source` behind the blanks and the comments at its head, as masking reads them: a line
/// comment runs to its line feed, and block comments nest. A block comment that never closes
/// takes the rest of the text.
fn behind_trivia(mut source: &str) -> &str {
    loop {
        source = source.trim_start_matches(blanks);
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
/// `#![...]` up to its matching `]`, after any leading shebang. Blanks may stand between the
/// tokens of each and between two of them.
pub(crate) fn inner_attributes(code: &str) -> Range<usize> {
    let opens = |rest: &str| rest.trim_start_matches(blanks).starts_with('[');
    let head = match code.strip_prefix("#!") {
        Some(rest) if !opens(rest) => rest.split_once('\n').map_or("", |(_, below)| below),
        _ => code,
    };
    let mut rest = head;
    loop {
        let inner = rest.trim_start_matches(blanks).strip_prefix('#');
        let inner = inner.and_then(|at| at.trim_start_matches(blanks).strip_prefix('!'));
        let Some(inner) = inner.filter(|at| opens(at)) else {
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
    code.len() - head.len()..code.len() - rest.len()
}

/// A masked byte and its source byte have the same offset. A literal space in a name
/// consumes one source character, even when its mask occupies several bytes.
pub(super) fn masked_name_end(
    code: &str,
    source: &str,
    mut pos: usize,
    name: &str,
) -> Option<usize> {
    for expected in name.chars() {
        if code[pos..].chars().next()? != expected {
            return None;
        }
        pos += source.get(pos..)?.chars().next()?.len_utf8();
    }
    Some(pos)
}

fn after_name<'a>(tail: &'a str, source: &str, name: &str) -> Option<&'a str> {
    let matched = |start: &'a str| {
        let pos = masked_name_end(tail, source, tail.len() - start.len(), name)?;
        let rest = tail[pos..].trim_start_matches(spaces);
        rest.starts_with([';', '{']).then_some(rest)
    };
    let trimmed = tail.trim_start_matches(spaces);
    if name.starts_with(spaces) {
        return tail[..tail.len() - trimmed.len()]
            .char_indices()
            .rev()
            .find_map(|(i, _)| matched(&tail[i..]));
    }
    matched(trimmed)
}

/// The code behind the module name at the head of `tail`, the masked code behind a header's
/// `mod`, where libtest lists that name as `name` and a `;` or a `{` follows it.
fn after_listed<'a>(tail: &'a str, name: &str) -> Option<&'a str> {
    let written = tail.trim_start_matches(spaces);
    let (raw, word) = identifier(written)?;
    let rest = written[2 * usize::from(raw) + word.len()..].trim_start_matches(spaces);
    (lists(raw, word, name) && rest.starts_with([';', '{'])).then_some(rest)
}

pub(super) fn inline_spans(code: &str) -> Vec<Range<usize>> {
    header_spans(code, &INLINE)
}

/// The spans of [`inline_spans`] with those of the inline modules a raw identifier names: the
/// spans a strict walk reads, since libtest lists a test below `mod r#name { ... }` too.
fn listed_spans(code: &str) -> Vec<Range<usize>> {
    header_spans(code, &LISTED_INLINE)
}

/// Whether masked `code` holds `mod` with a character of [`spaces`] behind it, the keyword
/// and the blank that every match of a module header's pattern holds. A code without them
/// holds no header, so no pattern is run over it.
fn names_module(code: &str) -> bool {
    code.match_indices("mod")
        .any(|(at, _)| code[at + 3..].starts_with(spaces))
}

fn header_spans(code: &str, inline: &Regex) -> Vec<Range<usize>> {
    let mut spans: Vec<Range<usize>> = Vec::new();
    if !names_module(code) {
        return spans;
    }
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
pub(super) fn nested(code: &str) -> Vec<Range<usize>> {
    groups(code, true)
}

/// The outermost parenthesis and bracket groups of `code`, a text's masked code, by the rule of
/// [`nested`], and the braces of each `macro_rules!` definition that opens outside them, inside
/// which every delimiter counts toward depth. No other brace counts. Parenthesized or bracketed
/// macro input and the rules of a macro's definition fall within a group. An inline module's
/// braces preserve the surrounding depth.
pub(super) fn enclosed(code: &str) -> Vec<Range<usize>> {
    groups(code, false)
}

fn groups(code: &str, braces: bool) -> Vec<Range<usize>> {
    let mut groups = Vec::new();
    let (mut depth, mut opened) = (0_usize, 0);
    // Braces count for `braces` and, without it, from the brace that opens a macro definition's
    // rules at depth 0 to the delimiter that closes that group.
    let mut counted = braces;
    let unread = if braces { "" } else { code };
    let mut rules = DEFINITION.find_iter(unread).map(|m| m.end() - 1).peekable();
    for (at, byte) in code.bytes().enumerate() {
        if !counted && depth == 0 && byte == b'{' {
            while rules.next_if(|&open| open < at).is_some() {}
            counted = rules.next_if_eq(&at).is_some();
        }
        match byte {
            b'{' | b'}' if !counted => (),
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
                    counted = braces;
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
pub(super) fn outermost(groups: &[Range<usize>], offset: usize) -> bool {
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

/// The offset of the brace that opens each inline module of `code`, a text's masked code, in
/// source order: the brace that ends a header a strict walk reads, a raw identifier's among
/// them.
pub(super) fn module_braces(code: &str) -> Vec<usize> {
    let headers = LISTED_INLINE.find_iter(code);
    headers.map(|header| header.end() - 1).collect()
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

/// The masked code of one scope text with the spans of its closed inline modules, its
/// outermost delimiter groups and its module headers, which every name's lookup in that text
/// shares. The first lookup that needs the groups computes them, the first strict lookup the
/// spans a strict walk reads, and the first lookup of a name the headers.
pub(super) struct Scan {
    code: String,
    spans: Vec<Range<usize>>,
    listed: OnceCell<Vec<Range<usize>>>,
    groups: OnceCell<Vec<Range<usize>>>,
    headers: OnceCell<Vec<Header>>,
}

/// One match of [`HEADER`] in a masked code: the offsets it starts and ends at, and the span
/// of the attributes it captures.
struct Header {
    start: usize,
    end: usize,
    attrs: Range<usize>,
}

/// `spans` without each span that ends at or ahead of the end of one before it: an enclosing
/// lookup partitions by end offset, so only increasing ends belong in its index.
fn increasing(mut spans: Vec<Range<usize>>) -> Vec<Range<usize>> {
    let mut end = 0;
    spans.retain(|s| {
        if s.end <= end {
            return false;
        }
        end = s.end;
        true
    });
    spans
}

impl Scan {
    pub(super) fn new(source: &str) -> Self {
        let code = rust_text::code(source);
        let spans = increasing(inline_spans(&code));
        Self {
            code,
            spans,
            listed: OnceCell::new(),
            groups: OnceCell::new(),
            headers: OnceCell::new(),
        }
    }

    fn groups(&self) -> &[Range<usize>] {
        self.groups.get_or_init(|| nested(&self.code))
    }

    /// The match of [`HEADER`] at each line of the code where one starts, in the code's
    /// order: what a search from the line behind each match's start finds, so a header that
    /// starts on a later line of an earlier header's attributes stands in the list as well.
    /// The matches depend on the code alone, so one pass serves every name's lookup.
    fn headers(&self) -> &[Header] {
        self.headers.get_or_init(|| {
            let code = &self.code;
            let mut headers = Vec::new();
            let mut at = 0;
            while let Some(found) = HEADER.captures_at(code, at) {
                let header = found.get_match();
                let attrs = found.get(1).expect("the header captures its attributes");
                headers.push(Header {
                    start: header.start(),
                    end: header.end(),
                    attrs: attrs.range(),
                });
                let Some(line) = code[header.start()..].find('\n') else {
                    break;
                };
                at = header.start() + line + 1;
            }
            headers
        })
    }

    /// The spans of the text's closed inline modules as `walk` reads them: for a strict walk
    /// with the modules a raw identifier names.
    fn spans(&self, walk: Walk) -> &[Range<usize>] {
        if walk.strict() {
            self.listed
                .get_or_init(|| increasing(listed_spans(&self.code)))
        } else {
            &self.spans
        }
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

/// The file a strict walk takes from the run of attributes that a module's header owns.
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
/// names `path` is [`Override::Unread`]: a run whose head stands ahead of `start`, the word
/// inside another attribute's arguments, a second `path` attribute, and a literal the pattern
/// does not read to the closing bracket.
fn owned_path<'a>(source: &'a str, code: &str, run: Range<usize>, start: usize) -> Override<'a> {
    if attributed(&code[..start]) {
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

/// `scan` is the [`Scan`] of `source`. A strict walk follows the declaration whose name libtest
/// lists as `name`: its NFC form, with `r#` kept ahead of a word every edition reserves alone,
/// so `mod r#probe` is `probe`, and another spelling of the segment names no module. It reads
/// an inline module's header with the `r#` of a raw identifier. The walk over a package's
/// roots compares the name as written. For [`Walk::Placed`], only declarations at the text's
/// outer depth contribute modules to the scope, and each declaration stands with the run of
/// attributes its header owns, which the walk's gate weighs; every other walk passes over a
/// declaration under `cfg(any())`. A strict walk takes a module's path override by [`owned_path`], and a run that
/// names `path` in a form it does not read is [`Declaration::Unknown`], never another
/// attribute's argument and never the default file. The walk over a package's roots takes the
/// first `path` attribute its pattern finds in the run, with a cooked literal as written.
pub(super) fn declarations<'a>(
    source: &'a str,
    scan: &Scan,
    name: &str,
    walk: Walk,
) -> Vec<Gated<'a>> {
    let code = &scan.code;
    let spans = scan.spans(walk);
    let enclosing = |offset| {
        spans
            .get(spans.partition_point(|s| s.end <= offset))
            .filter(|s| s.contains(&offset))
    };
    let mut result = Vec::new();
    // Behind a declaration of `name` the lookup goes on at the offset after its delimiter: it
    // passes over each kept header that starts ahead of that offset, as the match at a later
    // line of the declaration's own attributes does.
    let mut at = 0;
    for header in scan.headers() {
        if header.start < at {
            continue;
        }
        let tail = &code[header.end..];
        let rest = if walk.strict() {
            after_listed(tail, name)
        } else {
            after_name(tail, &source[header.end..], name)
        };
        let Some(rest) = rest else {
            continue;
        };
        let delimiter = code.len() - rest.len();
        at = delimiter + 1;
        let attrs = &code[header.attrs.clone()];
        let placed = walk == Walk::Placed;
        if enclosing(header.start).is_some_and(|r| r.start < header.start)
            || !placed && NEVER.is_match(attrs)
            || placed && !outermost(scan.groups(), header.start)
        {
            continue;
        }
        let run = &source[header.attrs.clone()];
        let path = if walk.strict() {
            match owned_path(source, code, header.attrs.clone(), header.start) {
                Override::Default => None,
                Override::File(path) => Some(path),
                Override::Unread => {
                    result.push((run, header.start, Declaration::Unknown));
                    continue;
                }
            }
        } else {
            PATH.captures_iter(run)
                .find(|p| code.as_bytes()[header.attrs.start + p.get_match().start()] == b'#')
                .and_then(|p| p.get(1))
                .map(|m| m.as_str())
        };
        if path.is_none()
            && attrs
                .match_indices("path")
                .any(|(i, _)| word_edges(attrs, i, i + 4))
        {
            result.push((run, header.start, Declaration::Unknown));
        } else if rest.starts_with(';') {
            result.push((run, header.start, Declaration::File(path)));
        } else if walk == Walk::Placed {
            // The pattern of an inline module's span takes no decomposed name, so a placed
            // walk takes the module's text from the group its brace opens.
            if let Some(body) = scan.braced(delimiter) {
                result.push((run, header.start, Declaration::Inline(&source[body], path)));
            }
        } else if let Some(r) = enclosing(delimiter) {
            result.push((
                run,
                header.start,
                Declaration::Inline(&source[at..r.end - 1], path),
            ));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use crate::rust_text::code;

    use super::{
        COMMENT_READ, Declaration, Depths, Scan, Walk, declarations, inline_spans, opens_inner,
    };

    /// The headers kept for one scan answer each name as a search of the code for that name
    /// does. The header of `outer` owns two lines of attributes, so the pattern also matches
    /// at its second and at its third line: a read that took each kept match with no regard
    /// for where the search behind a found declaration starts would declare `outer` three
    /// times, once with one attribute and once with none. The attribute of `after` holds a
    /// line that reads as a header of its own, `mod inside;`, which the search for `inside`
    /// reaches from the line behind the attribute's first: a list of one match for each
    /// `mod` a match ends at would hold the match of `after` alone there and declare no
    /// `inside`.
    #[test]
    fn the_headers_of_one_scan_answer_each_name_as_its_own_search_does() {
        let source =
            "#[cfg(test)]\n#[allow(dead_code)]\nmod outer;\n#[doc(\nmod inside;\n)]\nmod after;\n";
        let scan = Scan::new(source);
        let found = |name: &str| -> Vec<(&str, usize)> {
            declarations(source, &scan, name, Walk::Roots)
                .into_iter()
                .map(|(run, at, declaration)| {
                    assert!(matches!(declaration, Declaration::File(None)), "{name}");
                    (run, at)
                })
                .collect()
        };
        // Each name is asked again behind the others and reads the one kept list.
        for _ in 0..2 {
            assert_eq!(found("outer"), [("#[cfg(test)]\n#[allow(dead_code)]\n", 0)]);
            assert_eq!(found("inside"), [("", 51)]);
            assert_eq!(found("after"), [("#[doc(\nmod inside;\n)]\n", 44)]);
            assert!(found("absent").is_empty());
            assert_eq!(found("inside"), [("", 51)]);
        }
    }

    /// A header's `mod` stands ahead of any character of the pattern's blank class, a line
    /// feed, a tab and U+001C among them, so a code is passed over only where no `mod` has
    /// such a character behind it: a check for `mod` and a space would find no module in the
    /// first three texts.
    #[test]
    fn an_inline_module_is_found_behind_any_blank_after_its_keyword() {
        for (text, span) in [
            ("mod\nheld {\n}\n", Some(0..12)),
            ("mod\theld {}\n", Some(0..11)),
            ("mod\u{1c}held {}\n", Some(0..11)),
            ("mod held {}\n", Some(0..11)),
            ("model! {}\nfn remodel() {}\n", None),
        ] {
            let spans: Vec<_> = span.into_iter().collect();
            assert_eq!(inline_spans(text), spans, "{text:?}");
        }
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

    /// `Walk::Placed` uses delimiter groups to skip `local` because `outer` encloses it.
    /// `Walk::Roots` and `Walk::Listing` find `local` and defer group computation.
    #[test]
    fn a_scan_computes_its_delimiter_groups_on_its_first_placed_lookup() {
        let source = "fn outer() {\n    mod local;\n}\nmod direct;\n";
        let found = |scan: &Scan, name: &str, walk| declarations(source, scan, name, walk).len();
        for first in [Walk::Roots, Walk::Listing] {
            let scan = Scan::new(source);
            assert_eq!(found(&scan, "local", first), 1);
            assert_eq!(found(&scan, "direct", first), 1);
            assert!(scan.groups.get().is_none(), "{first:?}");
            assert_eq!(found(&scan, "local", Walk::Placed), 0);
            assert!(scan.groups.get().is_some(), "{first:?}");
            assert_eq!(found(&scan, "direct", Walk::Placed), 1);
            assert_eq!(found(&scan, "local", first), 1);
        }
        let scan = Scan::new(source);
        assert_eq!(found(&scan, "local", Walk::Placed), 0);
        assert_eq!(found(&scan, "local", Walk::Roots), 1);
    }
}
