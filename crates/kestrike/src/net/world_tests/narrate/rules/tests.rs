//! The rule catalog against the crate's sources: every violation a check
//! can raise names a cataloged text, every cataloged text is one a check
//! raises, and the scan fails closed on a sink whose rule it cannot
//! resolve and on each spelling `scan` names that would hide a sink.
//! Search starts follow lexeme boundaries from the start of each source.
//! Lookup selects a text by its full hash, then checks the recorded
//! length and prefix.

mod syntax;

use litrs::StringLit;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::ops::Range;
use std::path::Path;

use super::{
    CLUSTER, CLUSTER_SHARED, COMPLETE_MISREAD, HISTORY_SHARED, ORACLE, WORLD, listing, resolve,
    scoped, texts,
};
use crate::oracle::guard_tests::{Lexeme, is_pattern_space, lexeme};

/// A source file: its path under `src/` and its text, with its test items
/// blanked, as [`blank_source`] and [`blank_unnamed`] do.
struct Source {
    path: String,
    text: String,
    spans: Box<[Span]>,
}

impl Source {
    fn new(path: &str, text: String) -> Self {
        Self {
            path: path.to_owned(),
            spans: spans(path, &text).into_boxed_slice(),
            text,
        }
    }

    fn code(&self) -> Code<'_> {
        Code {
            path: &self.path,
            text: &self.text,
            spans: &self.spans,
        }
    }
}

#[derive(Clone, Copy)]
struct Span {
    start: usize,
    end: usize,
    kind: Lexeme,
}

fn spans(path: &str, text: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let (kind, end) = lexeme(text, at);
        assert!(
            kind != Lexeme::Unclosed,
            "{path}: unclosed string at byte {at}"
        );
        spans.push(Span {
            start: at,
            end,
            kind,
        });
        at = end;
    }
    spans
}

#[derive(Clone, Copy)]
struct Code<'s> {
    path: &'s str,
    text: &'s str,
    spans: &'s [Span],
}

impl<'s> Code<'s> {
    fn index(self, at: usize) -> Option<usize> {
        self.spans.binary_search_by_key(&at, |span| span.start).ok()
    }

    /// A search starts at a Word or Punct span and ends outside the interior of a Word span.
    fn matches<'p>(
        self,
        range: Range<usize>,
        pattern: &'p str,
    ) -> impl Iterator<Item = usize> + use<'s, 'p> {
        let base = range.start;
        self.text[range]
            .match_indices(pattern)
            .filter_map(move |(offset, _)| self.code_match(base + offset, pattern.len()))
    }

    fn reverse_matches<'p>(
        self,
        range: Range<usize>,
        pattern: &'p str,
    ) -> impl Iterator<Item = usize> + use<'s, 'p> {
        let base = range.start;
        self.text[range]
            .rmatch_indices(pattern)
            .filter_map(move |(offset, _)| self.code_match(base + offset, pattern.len()))
    }

    fn code_match(self, at: usize, len: usize) -> Option<usize> {
        let kind = self.spans[self.index(at)?].kind;
        let end = at + len;
        let following = self.spans.partition_point(|span| span.start < end);
        let whole = !self
            .spans
            .get(following.saturating_sub(1))
            .is_some_and(|span| span.kind == Lexeme::Word && end < span.end);
        (whole && matches!(kind, Lexeme::Word | Lexeme::Punct)).then_some(at)
    }

    fn word(self, at: usize) -> Option<(&'s str, usize)> {
        let span = self.spans[self.index(at)?];
        let text = &self.text[at..span.end];
        (span.kind == Lexeme::Word).then_some((text.strip_prefix("r#").unwrap_or(text), span.end))
    }

    fn keyword(self, at: usize, keyword: &str) -> Option<usize> {
        let (_, end) = self.word(at)?;
        (self.text.get(at..end) == Some(keyword)).then_some(end)
    }

    fn significant_before(self, at: usize) -> impl Iterator<Item = &'s Span> {
        let end = self.spans.partition_point(|span| span.start < at);
        self.spans[..end]
            .iter()
            .rev()
            .filter(|span| !matches!(span.kind, Lexeme::Space | Lexeme::Comment))
    }

    fn constant_header(self, at: usize) -> Option<(&'s str, usize)> {
        let (name, end) = self.word(self.past_space(at + "const".len()))?;
        let colon = self.past_space(end);
        let bytes = self.text.as_bytes();
        if bytes.get(colon) != Some(&b':') {
            return None;
        }
        let mut prefix = self.significant_before(at).peekable();
        let punct = |span: &Span| (span.kind == Lexeme::Punct).then(|| bytes[span.start]);
        while prefix.peek().and_then(|span| punct(span)) == Some(b']') {
            let mut depth = 0;
            for span in prefix.by_ref() {
                match punct(span) {
                    Some(b']') => depth += 1,
                    Some(b'[') => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let mut marker = prefix.next().and_then(punct);
            if marker == Some(b'!') {
                marker = prefix.next().and_then(punct);
            }
            if marker != Some(b'#') {
                return None;
            }
        }
        if matches!(prefix.next().and_then(punct), Some(b'<' | b',')) {
            return None;
        }
        Some((name, self.past_space(colon + 1)))
    }

    fn value_after_type(self, ty: usize) -> Option<usize> {
        let bytes = self.text.as_bytes();
        let mut cursor = self.index(ty)?;
        let mut angles = 0usize;
        while let Some(span) = self.spans.get(cursor) {
            cursor += 1;
            if span.kind != Lexeme::Punct {
                continue;
            }
            match bytes[span.start] {
                b'(' | b'[' | b'{' => cursor = self.index(self.close(span.start))? + 1,
                b'<' => angles += 1,
                b'>' if angles > 0 && bytes[span.start - 1] != b'-' => angles -= 1,
                b'=' if angles == 0 => return Some(span.end),
                b';' | b'}' => return None,
                _ => {}
            }
        }
        None
    }

    fn words<'n>(self, name: &'n str) -> impl Iterator<Item = Range<usize>> + use<'s, 'n> {
        self.text.match_indices(name).filter_map(move |(hit, _)| {
            let start = if self.index(hit).is_some() {
                hit
            } else {
                let start = hit.checked_sub(2)?;
                (self.text.get(start..hit) == Some("r#")).then_some(start)?
            };
            let (word, end) = self.word(start)?;
            (word == name && self.text.get(hit..end) == Some(name)).then_some(start..end)
        })
    }

    fn qualified<'n>(
        self,
        root: &'n str,
        member: &'n str,
    ) -> impl Iterator<Item = Range<usize>> + use<'s, 'n> {
        self.words(root).filter_map(move |root| {
            let sep = self.past_space(root.end);
            if self.text.get(sep..sep + 2) != Some("::") {
                return None;
            }
            let (word, end) = self.word(self.past_space(sep + 2))?;
            (word == member).then_some(root.start..end)
        })
    }

    fn punctuation(self, from: usize, choices: &[u8]) -> Option<usize> {
        let index = self.spans.partition_point(|span| span.start < from);
        self.spans[index..].iter().find_map(|span| {
            (span.kind == Lexeme::Punct && choices.contains(&self.text.as_bytes()[span.start]))
                .then_some(span.start)
        })
    }

    fn past_space(self, at: usize) -> usize {
        let index = self.spans.partition_point(|span| span.start < at);
        self.spans[index..]
            .iter()
            .find(|span| !matches!(span.kind, Lexeme::Space | Lexeme::Comment))
            .map_or(self.text.len(), |span| span.start)
    }

    fn delimited_string(self, at: usize) -> Option<&'s str> {
        let Lexeme::Str { delimiter_end } = self.spans[self.index(at)?].kind else {
            return None;
        };
        Some(&self.text[at..delimiter_end])
    }

    fn cooked(self, at: usize) -> Option<&'s str> {
        self.delimited_string(at)
            .filter(|literal| literal.starts_with('"'))
    }

    fn initializer(self, value: usize) -> Option<&'s str> {
        let start = self.past_space(value);
        let end = self.spans[self.index(start)?].end;
        if self.text.as_bytes().get(self.past_space(end)) != Some(&b';') {
            return None;
        }
        self.cooked(start)
    }

    fn contains_cooked(self, literal: &str) -> bool {
        literal.starts_with('"')
            && self.text.contains(literal)
            && self.spans.iter().any(|span| {
                matches!(span.kind, Lexeme::Str { delimiter_end }
                if self.text.get(span.start..delimiter_end) == Some(literal))
            })
    }

    /// Returns the closing bracket's byte offset. Panics for an invalid opener or an unclosed group.
    fn close(self, open: usize) -> usize {
        let bracket = |at| self.text.as_bytes()[at];
        let index = self
            .index(open)
            .filter(|&i| self.spans[i].kind == Lexeme::Punct)
            .filter(|_| matches!(bracket(open), b'(' | b'[' | b'{'))
            .unwrap_or_else(|| panic!("{}: no opening bracket at byte {open}", self.path));
        let mut depth = 0;
        for span in &self.spans[index..] {
            if span.kind != Lexeme::Punct {
                continue;
            }
            match bracket(span.start) {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return span.start;
                    }
                }
                _ => {}
            }
        }
        panic!("{}: unclosed bracket at byte {open}", self.path)
    }
}

/// How a rule a scanned site forwards reaches it, for a site whose rule is
/// neither written there nor a parameter of its helper.
enum Forward {
    /// The site re-raises a rule another scanned producer raised, or one a
    /// history or reduction catalog declares from them.
    Raised,
    /// The rule is one the named function of the same file returns: every
    /// text and constant written in its body.
    Returns(&'static str),
}

/// Every forwarding site: its file, enclosing function and argument.
const FORWARDS: [(&str, &str, &str, Forward); 14] = [
    (
        "net/world_tests/histories/restarts.rs",
        "judge_recovered",
        "rule",
        Forward::Raised,
    ),
    (
        "net/world_tests/histories/warm_loads.rs",
        "judged",
        "rule",
        Forward::Raised,
    ),
    (
        "net/world_tests/histories/silent_owners.rs",
        "judge_result",
        "rule",
        Forward::Raised,
    ),
    (
        "net/world_tests/histories/incidents/unknowns.rs",
        "u3_judge",
        "rule",
        Forward::Raised,
    ),
    (
        "net/world_tests/histories/incidents.rs",
        "judge_record",
        "rule",
        Forward::Raised,
    ),
    (
        "net/world_tests/bundle.rs",
        "judge_recovery",
        "rule",
        Forward::Raised,
    ),
    (
        "net/world_tests/histories.rs",
        "failure",
        "rule",
        Forward::Raised,
    ),
    (
        "net/world_tests/histories.rs",
        "ends_as_declared",
        "rule",
        Forward::Raised,
    ),
    (
        "net/world_tests/histories.rs",
        "misread_failed",
        "rule",
        Forward::Raised,
    ),
    (
        "net/world_tests/replay.rs",
        "conditions",
        "rule",
        Forward::Raised,
    ),
    ("net/world_tests/schedule.rs", "of", "rule", Forward::Raised),
    (
        "net/world_tests/cluster.rs",
        "collected",
        "rule",
        Forward::Returns("binding_rule"),
    ),
    (
        "net/world_tests/cluster.rs",
        "check",
        "rule",
        Forward::Returns("binding_rule"),
    ),
    (
        "net/world_tests/cluster.rs",
        "take_acknowledgments",
        "rule",
        Forward::Returns("binding_rule"),
    ),
];

/// Every crate source file outside `tests.rs` files and `tests/`
/// directories, with its comments, its test items and the items only they
/// name blanked, read once per process: a file named `*_tests.rs` can hold
/// harness code a recorded world runs.
fn sources() -> &'static [Source] {
    static SOURCES: std::sync::LazyLock<Vec<Source>> = std::sync::LazyLock::new(read_sources);
    &SOURCES
}

fn read_sources() -> Vec<Source> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<Source>) {
        let mut paths: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        paths.sort();
        for path in paths {
            if path.is_dir() {
                walk(&path, root, out);
                continue;
            }
            let rel = path
                .strip_prefix(root)
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned();
            let test = rel.ends_with("/tests.rs") || rel.contains("/tests/");
            if rel.ends_with(".rs") && !test {
                let text = std::fs::read_to_string(&path).unwrap();
                out.push(Source::new(&rel, blank_source(&rel, &text)));
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut out = Vec::new();
    walk(&root, &root, &mut out);
    blank_unnamed(&mut out);
    out
}

/// `range` of `bytes` replaced by spaces, newlines kept.
fn blank(bytes: &mut [u8], range: std::ops::RangeInclusive<usize>) {
    for byte in &mut bytes[range] {
        if *byte != b'\n' {
            *byte = b' ';
        }
    }
}

fn blank_source(path: &str, text: &str) -> String {
    let spans = spans(path, text);
    let mut bytes = comment_blanked(text, &spans);
    let uncommented = std::str::from_utf8(&bytes).unwrap();
    let tests = test_ranges(
        Code {
            path,
            text,
            spans: &spans,
        },
        uncommented,
    );
    for range in tests {
        blank(&mut bytes, range);
    }
    String::from_utf8(bytes).unwrap()
}

fn comment_blanked(text: &str, spans: &[Span]) -> Vec<u8> {
    let mut bytes = text.as_bytes().to_vec();
    for span in spans.iter().filter(|span| span.kind == Lexeme::Comment) {
        blank(&mut bytes, span.start..=span.end - 1);
    }
    bytes
}

fn test_ranges(code: Code<'_>, uncommented: &str) -> Vec<std::ops::RangeInclusive<usize>> {
    let text = code.text;
    let mut ranges = Vec::new();
    let mut next = 0;
    for at in code.matches(0..text.len(), "#[test]") {
        if at < next {
            continue;
        }
        let previous = uncommented[..at]
            .chars()
            .rev()
            .find(|&c| c == '\n' || !is_pattern_space(c));
        if previous.is_some_and(|c| c != '\n') {
            continue;
        }
        let open = code
            .punctuation(at, b"{")
            .unwrap_or_else(|| panic!("{}: no body for test at byte {at}", code.path));
        let end = code.close(open);
        ranges.push(at..=end);
        next = end + 1;
    }
    ranges
}

/// Each source path's module, as a `/`-separated path with a trailing
/// `/`: empty for the crate root, `src/mod.rs` included; a `#[path]` file
/// under the module its declaration names; else the file's own path, a
/// `mod.rs` file its directory's. A path-attributed module declaration
/// inside a macro invocation, a macro definition or an attribute is a
/// panic: that text can declare the module, and the walk reads module
/// edges from attached attributes alone.
fn modules(sources: &[Source]) -> std::collections::HashMap<String, String> {
    let mut declared = std::collections::HashMap::new();
    for source in sources {
        let dir = source.path.rsplit_once('/').map_or("", |(dir, _)| dir);
        let code = source.code();
        let mut consumed = 0;
        let mut visible = Vec::new();
        for span in declaration_tokens(code) {
            let at = span.start;
            if &code.text[at..span.end] != "#" {
                continue;
            }
            visible.push(at);
            if at < consumed {
                continue;
            }
            let Some((after, path)) = path_declaration(code, at) else {
                continue;
            };
            consumed = after;
            if let Some((path, name)) = path {
                let target = if dir.is_empty() {
                    path
                } else {
                    format!("{dir}/{path}")
                };
                let owner = (source.path.clone(), name.to_owned());
                let first = declared
                    .entry(target.clone())
                    .or_insert_with(|| owner.clone());
                assert_eq!(first, &owner, "{target}: conflicting path module owners");
            }
        }
        for at in code.matches(0..code.text.len(), "#") {
            if visible.binary_search(&at).is_err()
                && let Some((_, Some((_, name)))) = path_declaration(code, at)
            {
                panic!(
                    "{}: path attribute for module {name} inside a macro or an attribute",
                    source.path
                );
            }
        }
    }
    fn of(path: &str, declared: &std::collections::HashMap<String, (String, String)>) -> String {
        let mut names = Vec::new();
        let mut current = path;
        let mut module = loop {
            if matches!(current, "lib.rs" | "main.rs" | "mod.rs") {
                break String::new();
            }
            let Some((parent, name)) = declared.get(current) else {
                let stem = current
                    .strip_suffix("/mod.rs")
                    .unwrap_or(current.trim_end_matches(".rs"));
                break format!("{stem}/");
            };
            assert!(
                names.len() < declared.len(),
                "{path}: cycle in path module declarations"
            );
            names.push(name);
            current = parent;
        };
        for name in names.into_iter().rev() {
            module.push_str(name);
            module.push('/');
        }
        module
    }
    let paths = sources.iter().map(|source| &source.path);
    paths
        .map(|path| (path.clone(), of(path, &declared)))
        .collect()
}

fn declaration_tokens(code: Code<'_>) -> impl Iterator<Item = &Span> {
    let mut cursor = 0;
    std::iter::from_fn(move || {
        while let Some(span) = code.spans.get(cursor) {
            cursor += 1;
            let at = span.start;
            if span.kind == Lexeme::Word {
                return Some(span);
            }
            if span.kind != Lexeme::Punct {
                continue;
            }
            let bytes = code.text.as_bytes();
            if bytes[at] == b'#' {
                let next = code.past_space(span.end);
                let open = if bytes.get(next) == Some(&b'!') {
                    code.past_space(next + 1)
                } else {
                    next
                };
                if bytes.get(open) == Some(&b'[') {
                    cursor = code.index(code.close(open)).unwrap() + 1;
                    return Some(span);
                }
            } else if matches!(bytes[at], b'(' | b'[' | b'{') && macro_group(code, at) {
                cursor = code.index(code.close(at)).unwrap() + 1;
            }
        }
        None
    })
}

fn macro_group(code: Code<'_>, open: usize) -> bool {
    let mut before = code.significant_before(open);
    let text = |span: &Span| &code.text[span.start..span.end];
    if before.next().is_some_and(|span| text(span) == "!") {
        return before.next().is_some_and(|span| {
            span.kind == Lexeme::Word && !crate::oracle::guard_tests::KEYWORDS.contains(&text(span))
        });
    }
    before.next().is_some_and(|span| text(span) == "!")
        && before
            .next()
            .is_some_and(|span| text(span) == "macro_rules")
}

fn path_declaration(code: Code<'_>, hash: usize) -> Option<(usize, Option<(String, &str)>)> {
    let bytes = code.text.as_bytes();
    let mut open = outer_attribute(code, hash)?;
    let mut path = None;
    let mut conditional = false;
    let mut active = true;
    let item = loop {
        let close = code.close(open);
        let start = code.past_space(open + 1);
        if let Some((name, end)) = code.word(start) {
            let after_name = code.past_space(end);
            if name == "path" && bytes.get(after_name) == Some(&b'=') {
                path = Some((code.past_space(after_name + 1), close));
            } else if name == "cfg" {
                let text = &code.text[after_name..close];
                active &= crate::oracle::guard_tests::tokens(text) != ["(", "any", "(", ")", ")"];
            } else if name == "cfg_attr" {
                conditional |= cfg_attr_path(&code.text[after_name..close]);
            }
        }
        let next = code.past_space(close + 1);
        match outer_attribute(code, next) {
            Some(next_open) => open = next_open,
            None => break next,
        }
    };
    let declaration = (|| {
        if !active || (path.is_none() && !conditional) {
            return None;
        }
        let name_start = code.keyword(past_visibility(code, item), "mod")?;
        let (name, end) = code.word(code.past_space(name_start))?;
        if bytes.get(code.past_space(end)) != Some(&b';') {
            return None;
        }
        assert!(
            !conditional,
            "{}: conditional path for module {name}",
            code.path
        );
        let (value, close) = path?;
        let literal_end = code.index(value).map(|i| code.spans[i].end);
        let literal = code
            .delimited_string(value)
            .filter(|literal| {
                let end = value + literal.len();
                literal_end == Some(end) && code.past_space(end) == close
            })
            .unwrap_or_else(|| {
                panic!(
                    "{}: expected a complete path literal at byte {value}",
                    code.path
                )
            });
        let path = unescape(literal).unwrap_or_else(|error| {
            panic!(
                "{}: invalid path literal at byte {value}: {error}",
                code.path
            )
        });
        Some((path, name))
    })();
    Some((item, declaration))
}

fn cfg_attr_path(text: &str) -> bool {
    let mut pending = vec![text];
    while let Some(text) = pending.pop() {
        let Some(group) = text
            .trim_matches(is_pattern_space)
            .strip_prefix('(')
            .and_then(|text| text.strip_suffix(')'))
        else {
            continue;
        };
        let parts = split(group, false);
        let Some((predicate, applied)) = parts.split_first() else {
            continue;
        };
        if crate::oracle::guard_tests::tokens(predicate) == ["any", "(", ")"] {
            continue;
        }
        for arg in applied {
            let (_, end) = lexeme(arg, 0);
            match &arg[..end] {
                "path" | "r#path" => return true,
                "cfg_attr" => pending.push(arg[end..].trim_matches(is_pattern_space)),
                _ => {}
            }
        }
    }
    false
}

fn past_visibility(code: Code<'_>, at: usize) -> usize {
    let Some(end) = code.keyword(at, "pub") else {
        return at;
    };
    let next = code.past_space(end);
    if code.text.as_bytes().get(next) == Some(&b'(') {
        code.past_space(code.close(next) + 1)
    } else {
        next
    }
}

fn outer_attribute(code: Code<'_>, hash: usize) -> Option<usize> {
    let bytes = code.text.as_bytes();
    if bytes.get(hash) != Some(&b'#') {
        return None;
    }
    let open = code.past_space(hash + 1);
    (bytes.get(open) == Some(&b'[')).then_some(open)
}

/// Each private `fn`, `static` or `const` item `text` declares at its top
/// level or inside an inline `mod` block: its name and byte range. Items
/// inside `impl`, `trait` and function bodies are left out, so a trait
/// method a caller reaches through its trait stays.
fn items(code: Code<'_>) -> Vec<(String, std::ops::RangeInclusive<usize>)> {
    let text = code.text;
    let bytes = text.as_bytes();
    let (mut out, mut blocks, mut group_end) = (Vec::new(), vec![true], 0);
    let mut previous = [None, None];
    for span in code.spans {
        let at = span.start;
        if at < group_end || matches!(span.kind, Lexeme::Comment) {
            continue;
        }
        match bytes[at] {
            b'[' | b'(' if span.kind == Lexeme::Punct => group_end = code.close(at) + 1,
            b'{' if span.kind == Lexeme::Punct => {
                let module = previous[0] == Some((Lexeme::Word, "mod"))
                    && previous[1].is_some_and(|(kind, _)| kind == Lexeme::Word);
                blocks.push(module && blocks.last() == Some(&true));
            }
            b'}' if span.kind == Lexeme::Punct => {
                blocks.pop();
            }
            _ if blocks.last() == Some(&true) && (at == 0 || bytes[at - 1] == b'\n') => {
                let line = text[at..].trim_start_matches(|c| c != '\n' && is_pattern_space(c));
                let item = text.len() - line.len();
                let kind = ["fn ", "static ", "const "]
                    .into_iter()
                    .find(|kind| line.starts_with(kind));
                if let Some(kind) = kind
                    && !visible_function(code, item)
                    && let Some((name, name_end)) = code.word(code.past_space(item + kind.len()))
                {
                    let end = if kind == "fn " {
                        let Some((_, _, open)) = signature(code, name_end) else {
                            continue;
                        };
                        code.close(open)
                    } else {
                        item + item_end_at(text, item, b';')
                    };
                    out.push((name.to_owned(), item..=end));
                }
            }
            _ => {}
        }
        if span.kind != Lexeme::Space {
            previous = [previous[1], Some((span.kind, &text[at..span.end]))];
        }
    }
    out
}

/// `sources` with every private item, as [`items`] finds them, that the
/// code of its module and the module's descendants, the only code a
/// private item is visible to, names only at its definition blanked,
/// repeatedly, so a fixture only blanked tests use, and the helpers only
/// it uses, leave the scan. A name that code repeats, in a literal
/// included, keeps its item.
fn blank_unnamed(sources: &mut [Source]) {
    type Uses = std::collections::HashMap<String, usize>;
    let modules = modules(sources);
    let modules: Vec<&String> = sources
        .iter()
        .map(|source| &modules[&source.path])
        .collect();
    let within: Vec<Vec<usize>> = modules
        .iter()
        .map(|module| {
            let inside = |other: &usize| modules[*other].starts_with(module.as_str());
            (0..modules.len()).filter(inside).collect()
        })
        .collect();
    let words = |source: &Source| {
        let mut uses = Uses::new();
        let count = |uses: &mut Uses, text: &str| {
            let words = text.split(|c: char| !unicode_ident::is_xid_continue(c));
            for word in words.filter(|word| !word.is_empty()) {
                *uses.entry(word.to_owned()).or_default() += 1;
            }
        };
        let code = source.code();
        let mut from = 0;
        for span in code.spans {
            let token = &code.text[span.start..span.end];
            let prefix = match span.kind {
                Lexeme::Word if token.starts_with("r#") => 2,
                Lexeme::Lifetime if token.starts_with("'r#") => 3,
                Lexeme::Str { .. } => token.find('"').unwrap_or(0),
                Lexeme::Char if token.starts_with('b') => 1,
                _ => 0,
            };
            if prefix != 0 {
                count(&mut uses, &code.text[from..span.start]);
                from = span.start + prefix;
            }
        }
        count(&mut uses, &code.text[from..]);
        uses
    };
    let mut uses: Vec<Uses> = sources.iter().map(words).collect();
    loop {
        let mut touched = BTreeSet::new();
        for index in 0..sources.len() {
            let named = |name: &str| {
                let count = |other: &usize| uses[*other].get(name).copied().unwrap_or(0);
                within[index].iter().map(count).sum::<usize>()
            };
            let unnamed: Vec<_> = items(sources[index].code())
                .into_iter()
                .filter(|(name, _)| named(name) == 1)
                .collect();
            if unnamed.is_empty() {
                continue;
            }
            let mut bytes = std::mem::take(&mut sources[index].text).into_bytes();
            for (_, range) in unnamed {
                blank(&mut bytes, range);
            }
            sources[index] = Source::new(&sources[index].path, String::from_utf8(bytes).unwrap());
            touched.insert(index);
        }
        if touched.is_empty() {
            return;
        }
        for index in touched {
            uses[index] = words(&sources[index]);
        }
    }
}

fn skip(text: &str, at: usize) -> usize {
    let (kind, end) = lexeme(text, at);
    assert!(
        kind != Lexeme::Unclosed,
        "unclosed string in fragment at byte {at}"
    );
    end
}

fn let_equals(code: Code<'_>, start: usize, stop: usize) -> usize {
    let text = code.text;
    let eq = start + item_end_at(text, start, b'=');
    let colon = start + item_end_at(text, start, b':');
    if colon < eq.min(stop) {
        code.value_after_type(code.past_space(colon + 1))
            .map_or(stop, |value| (value - 1).min(stop))
    } else {
        eq
    }
}

fn let_pattern(header: &str) -> &str {
    header[..item_end_at(header, 0, b':')].trim_matches(is_pattern_space)
}

fn binding_name(text: &str) -> &str {
    let binding = text.split_once('@').map_or(text, |(binding, _)| binding);
    let name = binding.trim_matches(is_pattern_space);
    let name = after_keyword(name, "ref").unwrap_or(name);
    let name = after_keyword(name, "mut").unwrap_or(name);
    name.strip_prefix("r#").unwrap_or(name)
}

fn parameter_names(text: &str) -> Vec<String> {
    split(text, true)
        .into_iter()
        .map(|part| binding_name(part.split(':').next().unwrap()).to_owned())
        .collect()
}

fn signature(code: Code<'_>, from: usize) -> Option<(usize, usize, usize)> {
    let bytes = code.text.as_bytes();
    let mut after = from;
    let mut angles = 0usize;
    let mut parameters = None;
    for span in &code.spans[code.spans.partition_point(|span| span.start < from)..] {
        let at = span.start;
        if at < after || span.kind != Lexeme::Punct {
            continue;
        }
        match bytes[at] {
            b'<' => angles += 1,
            b'>' if bytes[at - 1] != b'-' => angles = angles.saturating_sub(1),
            b';' if angles == 0 => return None,
            b'(' if parameters.is_none() && angles == 0 => {
                let end = code.close(at);
                parameters = Some((at, end));
                after = end + 1;
            }
            b'{' if angles == 0 => return parameters.map(|(open, end)| (open, end, at)),
            b'(' | b'[' | b'{' => after = code.close(at) + 1,
            _ => {}
        }
    }
    None
}

/// Splits nonempty comma-separated parts at bracket and angle depth zero.
/// At bracket depth zero, `<` opens an angle group in types, after `::`,
/// at the start of a part after `&`, `*`, `!` or `-` prefixes, or inside
/// another angle group. A `>` in `->` belongs to the arrow.
fn split(text: &str, types: bool) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let end = comma_or_end(text, start, types);
        let part = text[start..end].trim_matches(is_pattern_space);
        if !part.is_empty() {
            parts.push(part);
        }
        start = end + 1;
    }
    parts
}

fn comma_or_end(text: &str, start: usize, types: bool) -> usize {
    let bytes = text.as_bytes();
    let (mut depth, mut angles, mut at) = (0i32, 0, start);
    while at < bytes.len() {
        let end = skip(text, at);
        match bytes[at] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'<' if depth == 0
                && (types
                    || angles > 0
                    || text[start..at]
                        .chars()
                        .all(|c| is_pattern_space(c) || matches!(c, '&' | '*' | '!' | '-'))
                    || text[..at]
                        .trim_end_matches(is_pattern_space)
                        .ends_with("::")) =>
            {
                angles += 1
            }
            b'>' if depth == 0 && angles > 0 && bytes[at - 1] != b'-' => angles -= 1,
            b',' if depth == 0 && angles == 0 => return at,
            _ => {}
        }
        at = end;
    }
    text.len()
}

fn after_keyword<'s>(text: &'s str, keyword: &str) -> Option<&'s str> {
    let rest = text.strip_prefix(keyword)?;
    rest.starts_with(is_pattern_space)
        .then(|| rest.trim_start_matches(is_pattern_space))
}

fn unescape(literal: &str) -> Result<String, litrs::ParseError> {
    StringLit::parse(literal).map(|value| value.into_value().into_owned())
}

/// Whether `word` is a constant's name.
fn constant(word: &str) -> bool {
    word.len() > 1
        && word
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

/// Whether `word` is a lowercase identifier.
fn identifier(word: &str) -> bool {
    !word.is_empty()
        && word
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// The scan: the texts it resolved, its helpers, and each site it could
/// not resolve.
#[derive(Default)]
struct Scan {
    rules: BTreeSet<String>,
    /// Each helper's module group, name, parameter index and whether it is
    /// a method.
    helpers: BTreeSet<(String, String, usize, bool)>,
    /// The [`FORWARDS`] entries a site used.
    forwarded: BTreeSet<usize>,
    /// Each source path's module, as [`modules`] names it.
    modules: std::collections::HashMap<String, String>,
    failures: Vec<String>,
}

impl Scan {
    /// The string constant `name` names from `path`: the one `path`
    /// declares, else the only one any source declares. Unless `path`
    /// declares exactly one, a header of `name` inside a macro invocation,
    /// a macro definition or an attribute is a failure, whichever source
    /// holds it: that text can declare the constant the site names.
    fn constant(&mut self, sources: &[Source], path: &str, name: &str, site: &str) {
        let mut found = Vec::new();
        let mut hidden = false;
        for source in sources {
            let code = source.code();
            if !code.text.contains(name) || !code.text.contains("const") {
                continue;
            }
            let visible: Vec<usize> = constant_starts(code).collect();
            for at in code.matches(0..code.text.len(), "const") {
                let Some((word, ty)) = code.constant_header(at) else {
                    continue;
                };
                if word != name {
                    continue;
                }
                if visible.binary_search(&at).is_err() {
                    hidden = true;
                    continue;
                }
                let literal = code
                    .value_after_type(ty)
                    .and_then(|value| code.initializer(value));
                found.push((source.path == path, literal));
            }
        }
        let own: Vec<_> = found.iter().filter(|(own, _)| *own).collect();
        if hidden && own.len() != 1 {
            self.failures.push(format!(
                "{site}: {name} is declared inside a macro or an attribute"
            ));
            return;
        }
        match (own.as_slice(), found.as_slice()) {
            ([(_, literal)], _) | ([], [(_, literal)]) => match literal.map(unescape) {
                Some(Ok(text)) => {
                    self.rules.insert(text);
                }
                Some(Err(error)) => self
                    .failures
                    .push(format!("{site}: invalid string constant {name}: {error}")),
                None => self
                    .failures
                    .push(format!("{site}: unsupported initializer for {name}")),
            },
            ([], []) => self
                .failures
                .push(format!("{site}: no string constant {name}")),
            _ => self
                .failures
                .push(format!("{site}: {name} names two constants")),
        }
    }

    /// Resolves `arg`, the rule a sink at `pos` in `source` raises.
    fn argument(&mut self, sources: &[Source], source: &Source, pos: usize, arg: &str) {
        let line = source.text[..pos].matches('\n').count() + 1;
        let site = format!("{}:{line}: {arg:?}", source.path);
        let arg = arg.trim_matches(is_pattern_space);
        if arg.starts_with('"')
            && let (Lexeme::Str { delimiter_end }, end) = lexeme(arg, 0)
            && end == arg.len()
        {
            match unescape(&arg[..delimiter_end]) {
                Ok(value) => {
                    self.rules.insert(value);
                }
                Err(error) => self
                    .failures
                    .push(format!("{site}: invalid string literal: {error}")),
            }
            return;
        }
        let name = arg.strip_prefix("r#").unwrap_or(arg);
        if constant(name) {
            return self.constant(sources, &source.path, name, &site);
        }
        if let Some(condition) = after_keyword(arg, "if") {
            return self.branches(sources, source, pos, condition, &site);
        }
        let arg = name;
        if !identifier(arg) {
            return self
                .failures
                .push(format!("{site}: unsupported expression"));
        }
        let code = source.code();
        let group = self.modules[&source.path].clone();
        let Some((name, params, method, at, body)) = enclosing(code, pos) else {
            return self
                .failures
                .push(format!("{site}: outside every function"));
        };
        let closure = closure(code, body, pos, arg);
        let local_body = closure.as_ref().map_or(body, |(_, _, start)| *start);
        if let Some((bound, init, index)) = binding(code, local_body, pos, arg) {
            return self.bound(sources, source, bound, (init, index), &site);
        }
        if let Some((name, index, _)) = closure {
            self.helpers.insert((group, name, index, false));
            return;
        }
        if let Some(index) = params.iter().position(|param| param == arg) {
            if visible_function(code, at) {
                let reason = "a visible helper, whose callers outside its module go unscanned";
                return self.failures.push(format!("{site}: {name} is {reason}"));
            }
            self.helpers.insert((group, name, index, method));
            return;
        }
        let forward = FORWARDS.iter().position(|(path, function, ident, _)| {
            *path == source.path && *function == name && *ident == arg
        });
        if let Some(at) = forward {
            self.forwarded.insert(at);
        }
        match forward.map(|at| &FORWARDS[at].3) {
            Some(Forward::Raised) => {}
            Some(Forward::Returns(function)) => {
                let Some((open, body)) = body_of(code, function) else {
                    return self
                        .failures
                        .push(format!("{site}: no function {function}"));
                };
                self.returned(sources, source, open, body, &site);
            }
            None => self.failures.push(format!("{site}: unresolved in {name}")),
        }
    }

    /// Resolves each rule the forwarded function `body`, at `open` in
    /// `source`, returns: the argument of each `Some(..)` and
    /// `then_some(..)` in it, each through [`Scan::argument`]. A body that
    /// returns none fails.
    fn returned(
        &mut self,
        sources: &[Source],
        source: &Source,
        open: usize,
        body: &str,
        site: &str,
    ) {
        let mut any = false;
        let code = source.code();
        for wrapper in ["Some", "then_some"] {
            for hit in code
                .words(wrapper)
                .filter(|hit| (open..open + body.len()).contains(&hit.start))
            {
                let paren = code.past_space(hit.end);
                if code.text.as_bytes().get(paren) != Some(&b'(') {
                    continue;
                }
                let value = &code.text[paren + 1..code.close(paren)];
                self.argument(sources, source, paren, value);
                any = true;
            }
        }
        if !any {
            self.failures
                .push(format!("{site}: the forwarded function returns no rule"));
        }
    }

    /// Resolves the rule a `let` at `at` binds: its `if` initializer as an
    /// argument, and each arm of its `match` initializer, the component
    /// `index` of each arm's tuple when the pattern is a tuple, skipping
    /// arms that leave the function or loop. Every other form fails.
    fn bound(
        &mut self,
        sources: &[Source],
        source: &Source,
        at: usize,
        (init, index): (&str, Option<usize>),
        site: &str,
    ) {
        if after_keyword(init, "if").is_some() && index.is_none() {
            return self.argument(sources, source, at, init);
        }
        let Some(arms) = after_keyword(init, "match").and_then(|_| arms(init)) else {
            return self.failures.push(format!("{site}: unsupported binding"));
        };
        for arm in arms {
            let word: String = arm
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '!')
                .collect();
            let diverges = ["return", "continue", "break", "panic!", "unreachable!"];
            if diverges.contains(&word.as_str()) {
                continue;
            }
            let value = match index {
                None => Some(arm),
                Some(index) => arm
                    .strip_prefix('(')
                    .and_then(|tuple| tuple.strip_suffix(')'))
                    .and_then(|tuple| split(tuple, false).get(index).copied()),
            };
            match value {
                Some(value) => self.argument(sources, source, at, value),
                None => self
                    .failures
                    .push(format!("{site}: an arm {arm:?} binds no rule")),
            }
        }
    }

    /// Resolves each branch of `if CONDITION { A } else { B }`, an
    /// argument text after its `if`.
    fn branches(
        &mut self,
        sources: &[Source],
        source: &Source,
        pos: usize,
        text: &str,
        site: &str,
    ) {
        let spans = spans(&source.path, text);
        let code = Code {
            path: &source.path,
            text,
            spans: &spans,
        };
        let condition =
            text.trim_start_matches(|c| is_pattern_space(c) || matches!(c, '&' | '*' | '!' | '-'));
        if code.keyword(text.len() - condition.len(), "if").is_some() {
            return self
                .failures
                .push(format!("{site}: unsupported if condition"));
        }
        let Some((open, end, other)) = outer_braces(code).find_map(|(open, end)| {
            code.keyword(code.past_space(end + 1), "else")
                .map(|other| (open, end, other))
        }) else {
            return self.failures.push(format!("{site}: an if without else"));
        };
        self.argument(sources, source, pos, &text[open + 1..end]);
        let other = text[other..].trim_matches(is_pattern_space);
        let other = other
            .strip_prefix('{')
            .and_then(|inner| inner.strip_suffix('}'))
            .unwrap_or(other);
        self.argument(sources, source, pos, other);
    }
}

/// Whether `text` from `from` to `to` stays inside the block open at
/// `from`: no bracket closes below it.
fn in_scope(text: &str, from: usize, to: usize) -> bool {
    let bytes = text.as_bytes();
    let (mut depth, mut at) = (0i32, from);
    while at < to {
        let end = skip(text, at);
        match bytes[at] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            _ => {}
        }
        if depth < 0 {
            return false;
        }
        at = end;
    }
    true
}

/// Returns the helper name, parameter index and body start of the
/// innermost named closure that binds `wanted` at `pos`. Its `let`
/// binding can carry `ref`, `mut`, and a type annotation.
fn closure(
    code: Code<'_>,
    body: usize,
    pos: usize,
    wanted: &str,
) -> Option<(String, usize, usize)> {
    let text = code.text;
    for at in code.reverse_matches(body..pos, "let") {
        let start = code.past_space(at + 3);
        let stop = start + item_end_at(text, start, b';');
        let eq = let_equals(code, start, stop);
        if eq >= pos || eq >= stop {
            continue;
        }
        let name = binding_name(let_pattern(&text[start..eq]));
        if !crate::oracle::guard_tests::is_identifier(name) {
            continue;
        }
        let mut first_bar = code.past_space(eq + 1);
        if let Some(end) = code.keyword(first_bar, "move") {
            first_bar = code.past_space(end);
        }
        if text.as_bytes().get(first_bar) != Some(&b'|') {
            continue;
        }
        let bar = code.punctuation(first_bar + 1, b"|")?;
        let rest = text[bar + 1..].trim_start_matches(is_pattern_space);
        let start = text.len() - rest.len();
        let close = match code.punctuation(start, b"{") {
            Some(open) if rest.starts_with('{') || rest.starts_with("->") => code.close(open),
            _ => start + item_end_at(rest, 0, b';'),
        };
        if close < pos || !in_scope(text, at, pos) {
            continue;
        }
        let names = parameter_names(&text[first_bar + 1..bar]);
        if let Some(index) = names.iter().position(|name| name == wanted) {
            return Some((name.to_owned(), index, start));
        }
    }
    None
}

fn visible_function(code: Code<'_>, function: usize) -> bool {
    let mut prefix = code.significant_before(function).peekable();
    let text = |span: &Span| &code.text[span.start..span.end];
    while prefix.peek().is_some_and(|span| {
        matches!(text(span), "async" | "const" | "extern" | "unsafe")
            || matches!(span.kind, Lexeme::Str { .. })
    }) {
        prefix.next();
    }
    if prefix.peek().is_some_and(|span| text(span) == ")")
        && !prefix.by_ref().any(|span| text(span) == "(")
    {
        return false;
    }
    prefix.next().is_some_and(|span| text(span) == "pub")
}

/// The innermost function definition whose body holds `pos` in `text`:
/// its name, parameter names, whether it takes `self`, the offset of its
/// `fn` and that of its body's opening brace.
fn enclosing(code: Code<'_>, pos: usize) -> Option<(String, Vec<String>, bool, usize, usize)> {
    let text = code.text;
    for at in code.reverse_matches(0..pos, "fn") {
        let Some((name, name_end)) = code.word(code.past_space(at + 2)) else {
            continue;
        };
        let Some((open, params, body)) = signature(code, name_end) else {
            continue;
        };
        if body >= pos || code.close(body) < pos {
            continue;
        }
        let mut names = parameter_names(&text[open + 1..params]);
        let method = names
            .first()
            .is_some_and(|first| crate::oracle::guard_tests::tokens(first).last() == Some(&"self"));
        if method {
            names.remove(0);
        }
        return Some((name.to_owned(), names, method, at, body));
    }
    None
}

/// The nearest `let` after `body` and before `pos` in `text` that binds
/// `name`, alone or in a tuple, in a block still open at `pos`: its
/// offset, its initializer and the name's index in a tuple pattern.
fn binding<'s>(
    code: Code<'s>,
    body: usize,
    pos: usize,
    name: &str,
) -> Option<(usize, &'s str, Option<usize>)> {
    let text = code.text;
    for at in code.reverse_matches(body..pos, "let") {
        let start = code.past_space(at + 3);
        let stop = start + item_end_at(text, start, b';');
        let eq = let_equals(code, start, stop);
        let conditional = code
            .significant_before(at)
            .next()
            .is_some_and(|span| matches!(&text[span.start..span.end], "if" | "while" | "&"));
        if stop >= pos && !conditional {
            continue;
        }
        let pattern = let_pattern(&text[start..stop.min(eq).min(pos)]);
        let (index, unsupported) =
            if let Some(tuple) = pattern.strip_prefix('(').and_then(|p| p.strip_suffix(')')) {
                let parts = split(tuple, false);
                let Some(index) = parts.iter().position(|part| binding_name(part) == name) else {
                    continue;
                };
                (Some(index), parts[..index].contains(&".."))
            } else if binding_name(pattern) == name {
                (None, false)
            } else {
                continue;
            };
        if !in_scope(text, at, pos) {
            continue;
        }
        let init = if !unsupported && eq < stop && eq < pos {
            &text[code.past_space(eq + 1)..stop]
        } else {
            ""
        };
        return Some((at, init, index));
    }
    None
}

fn outer_braces(code: Code<'_>) -> impl Iterator<Item = (usize, usize)> {
    let mut cursor = 0;
    std::iter::from_fn(move || {
        while let Some(span) = code.spans.get(cursor) {
            cursor += 1;
            if span.kind != Lexeme::Punct {
                continue;
            }
            let byte = code.text.as_bytes()[span.start];
            if matches!(byte, b'(' | b'[' | b'{') {
                let close = code.close(span.start);
                cursor = code.index(close).unwrap() + 1;
                if byte == b'{' {
                    return Some((span.start, close));
                }
            }
        }
        None
    })
}

/// The result expression of each arm of the `match` expression `text`,
/// a block's tail for an arm whose result is a block; `None` when an arm
/// has no `=>`.
fn arms(text: &str) -> Option<Vec<&str>> {
    let spans = spans("<match>", text);
    let code = Code {
        path: "<match>",
        text,
        spans: &spans,
    };
    let scrutinee = code.past_space(code.keyword(0, "match")?);
    let (open, close) = outer_braces(code)
        .find(|&(open, close)| open > scrutinee && code.past_space(close + 1) == text.len())?;
    let inner = &text[open + 1..close];
    let bytes = inner.as_bytes();
    let (mut out, mut at) = (Vec::new(), 0);
    while !inner[at..].trim_matches(is_pattern_space).is_empty() {
        let arrow = at + arrow(&inner[at..])?;
        let rest = inner[arrow + 2..].trim_start_matches(is_pattern_space);
        let start = inner.len() - rest.len();
        let end = if rest.starts_with('{') {
            let end = code.close(open + 1 + start) - (open + 1);
            let block = inner[start + 1..end].trim_matches(is_pattern_space);
            let tail = split_statements(block).pop().unwrap_or_default();
            out.push(tail);
            end + 1
        } else {
            let end = comma_or_end(inner, start, false);
            out.push(inner[start..end].trim_matches(is_pattern_space));
            end + 1
        };
        at = end.min(bytes.len());
        if inner[at..].starts_with(',') {
            at += 1;
        }
    }
    Some(out)
}

/// The offset of the first `=>` outside every bracket and literal in
/// `text`.
fn arrow(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let (mut depth, mut at) = (0i32, 0);
    while at + 1 < bytes.len() {
        let end = skip(text, at);
        match bytes[at] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'=' if depth == 0 && bytes.get(at + 1) == Some(&b'>') => return Some(at),
            _ => {}
        }
        at = end;
    }
    None
}

/// The offset, from `from`, of the first `stop` byte outside every bracket
/// and literal in `text`, or of its end.
fn item_end_at(text: &str, from: usize, stop: u8) -> usize {
    let bytes = text.as_bytes();
    let (mut depth, mut at) = (0i32, from);
    while at < bytes.len() {
        let end = skip(text, at);
        match bytes[at] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            byte if byte == stop && depth == 0 => return at - from,
            _ => {}
        }
        at = end;
    }
    bytes.len() - from
}

/// The statements of the block body `text`, split at its top-level `;`,
/// each trimmed, its tail expression last.
fn split_statements(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let end = at + item_end_at(text, at, b';');
        let part = text[at..end].trim_matches(is_pattern_space);
        if !part.is_empty() {
            out.push(part);
        }
        at = end + 1;
    }
    out
}

/// The offset and body of the function `name` in `text`.
fn body_of<'s>(code: Code<'s>, name: &str) -> Option<(usize, &'s str)> {
    for at in code.matches(0..code.text.len(), "fn") {
        if let Some((word, end)) = code.word(code.past_space(at + 2))
            && word == name
            && let Some((_, _, open)) = signature(code, end)
        {
            return Some((open, &code.text[open..=code.close(open)]));
        }
    }
    None
}

/// Whether the parenthesis closing at `end` ends a pattern: a match arm,
/// an alternative or a `let` pattern, rather than an expression.
fn pattern(text: &str, end: usize) -> bool {
    let rest = text[end + 1..].trim_start_matches(|c| c == ')' || is_pattern_space(c));
    let alternative = rest.starts_with('|') && !rest.starts_with("||");
    let assignment = rest
        .strip_prefix('=')
        .is_some_and(|tail| !tail.starts_with('='));
    assignment || alternative
}

/// Scans `sources` for the violations they can raise. A sink is
/// `Failure::Violation(..)` or a `Violation { .. }` literal, whitespace
/// before the bracket allowed. The scan fails on a `Failure::Violation` it
/// does not see called, a `use` that imports `Failure`'s variants or renames
/// `Failure`, a `type` alias of it, a helper passed as a value, a method
/// helper called by path, and explicit generic arguments on a matching
/// registered helper call. The scan reads lexical source spellings.
fn scan(sources: &[Source]) -> Scan {
    let mut scan = Scan {
        modules: modules(sources),
        ..Scan::default()
    };
    for source in sources {
        let text = &source.text;
        let line = |at: usize| text[..at].matches('\n').count() + 1;
        let code = source.code();
        for hit in code.words("Failure") {
            let next = code.past_space(hit.end);
            let after = &text[next..];
            let before = text[..hit.start].trim_end_matches(is_pattern_space);
            let alias = after.strip_prefix("::").is_some_and(|tail| {
                tail.trim_start_matches(is_pattern_space)
                    .starts_with(['{', '*'])
            }) || code.keyword(next, "as").is_some()
                || before.ends_with('=') && after.starts_with(';');
            if alias {
                let site = format!("{}:{}", source.path, line(hit.start));
                scan.failures
                    .push(format!("{site}: imports or renames Failure's variants"));
            }
        }
        for hit in code.qualified("Failure", "Violation") {
            let at = hit.start;
            let open = code.past_space(hit.end);
            if text.as_bytes().get(open) != Some(&b'(') {
                let site = format!("{}:{}", source.path, line(at));
                scan.failures
                    .push(format!("{site}: Failure::Violation not called"));
                continue;
            }
            let end = code.close(open);
            let args = split(&text[open + 1..end], false);
            if pattern(text, end) {
                continue;
            }
            match args.get(1).filter(|_| args.len() == 2) {
                Some(rule) => scan.argument(sources, source, open, rule),
                None => {
                    let site = format!("{}:{}", source.path, line(at));
                    scan.failures
                        .push(format!("{site}: a violation without two arguments"));
                }
            }
        }
        for hit in code.words("Violation") {
            let at = hit.start;
            let open = code.past_space(hit.end);
            if text.as_bytes().get(open) != Some(&b'{') {
                continue;
            }
            let named = code
                .significant_before(at)
                .next()
                .is_some_and(|span| matches!(&text[span.start..span.end], "struct" | "enum"));
            let end = code.close(open);
            if named || pattern(text, end) {
                continue;
            }
            for field in split(&text[open + 1..end], false) {
                let (name, value) = field.split_once(':').unwrap_or((field, field));
                let name = name.trim_matches(is_pattern_space);
                if name.strip_prefix("r#").unwrap_or(name) == "rule" {
                    scan.argument(sources, source, open, value);
                }
            }
        }
    }
    let mut done = BTreeSet::new();
    while let Some(helper) = scan.helpers.difference(&done).next().cloned() {
        done.insert(helper.clone());
        let (group, name, index, method) = helper;
        let members = sources
            .iter()
            .filter(|source| scan.modules[&source.path].starts_with(group.as_str()));
        let members: Vec<_> = members.collect();
        for source in members {
            let text = &source.text;
            let bytes = text.as_bytes();
            let code = source.code();
            for hit in code.words(&name) {
                let at = hit.start;
                let before = text[..at].trim_end_matches(is_pattern_space);
                let open = code.past_space(hit.end);
                let called = bytes.get(open) == Some(&b'(');
                let site = format!("{}:{}", source.path, text[..at].matches('\n').count() + 1);
                if before
                    .strip_suffix("fn")
                    .is_some_and(|prefix| code.index(prefix.len()).is_some() && prefix.len() != at)
                {
                    continue;
                }
                let qualified_method = method && before.ends_with("::");
                let generic_call = text[open..].starts_with("::")
                    && bytes.get(code.past_space(open + 2)) == Some(&b'<');
                let member = before.ends_with('.') && !before.ends_with("..");
                if (called || generic_call) && !qualified_method && member != method {
                    continue;
                }
                if generic_call {
                    scan.failures
                        .push(format!("{site}: {name} uses explicit generic arguments"));
                    continue;
                }
                if !called || qualified_method {
                    let valued = ["(", ",", "&", "::", "= "]
                        .iter()
                        .any(|end| before.ends_with(end.trim()));
                    if valued || method {
                        scan.failures
                            .push(format!("{site}: {name} used other than as a call"));
                    }
                    continue;
                }
                let args = split(&text[open + 1..code.close(open)], false);
                match args.get(index) {
                    Some(arg) => scan.argument(sources, source, open, arg),
                    None => scan
                        .failures
                        .push(format!("{site}: {name} without its rule")),
                }
            }
        }
    }
    scan
}

/// Every difference between `rules` and `catalog`, each side named.
fn differences(rules: &BTreeSet<String>, catalog: &BTreeSet<String>) -> Vec<String> {
    let mut out: Vec<String> = rules
        .difference(catalog)
        .map(|rule| format!("raised but not cataloged: {rule:?}"))
        .collect();
    out.extend(
        catalog
            .difference(rules)
            .map(|rule| format!("cataloged but never raised: {rule:?}")),
    );
    out
}

fn corpus() -> &'static syntax::Corpus {
    static CORPUS: std::sync::LazyLock<syntax::Corpus> =
        std::sync::LazyLock::new(|| syntax::Corpus::new(&syntax::read(), true));
    &CORPUS
}

/// Every violation a non-test source can raise resolves to texts, and
/// those texts are exactly the catalog's, and every forwarding entry
/// names a site. The scan reaches every producer
/// family: the observer's, the oracle's, the mixed world's and histories'
/// and the cluster checker's, each through its own helper, so a scan that
/// finds nothing cannot pass.
#[test]
fn every_violation_rule_producer_is_cataloged() {
    let scan = corpus().scan();
    assert!(scan.failures.is_empty(), "{:#?}", scan.failures);
    assert_eq!(
        scan.forwarded.len(),
        FORWARDS.len(),
        "a forwarding entry names no site"
    );
    let catalog: BTreeSet<String> = texts().map(str::to_owned).collect();
    assert_eq!(catalog.len(), texts().count(), "a text is cataloged twice");
    let found = differences(&scan.rules, &catalog);
    assert!(found.is_empty(), "{found:#?}");
    for (group, name) in [
        ("net/world_tests/histories/", "fail"),
        ("net/world_tests/cluster/", "violation"),
        ("net/world_tests/cluster/", "foreign"),
        ("oracle/custody/", "fail"),
        ("oracle/clients/", "fail"),
    ] {
        assert!(
            scan.helpers
                .iter()
                .any(|helper| helper.0 == group && helper.1 == name),
            "no helper {name} in {group}: {:?}",
            scan.helpers
        );
    }
    for rule in [
        "a bound slot's record fails its header or chunk checks",
        "a lost fragment's source was released before its receipt",
        "unrelated work stalled or read bytes outside the visible versions",
        "a PUT frame naming a GET changed more than its counter",
        "an owner binds a version it reported as not published",
        "host loss replaced a retained cut with a cold start",
        "no legal order of the key's operations",
        "an upload collected as published without its result",
    ] {
        assert!(scan.rules.contains(rule), "{rule}");
    }
}

#[test]
fn syntax_scan_matches_the_catalog() {
    let corpus = corpus();
    let ast = corpus.scan();
    let legacy = scan(sources());
    assert!(ast.failures.is_empty(), "{:#?}", ast.failures);
    assert!(legacy.failures.is_empty(), "{:#?}", legacy.failures);
    assert_eq!(ast.rules, legacy.rules);
    assert_eq!(ast.forwarded, legacy.forwarded);
    assert_eq!(ast.helpers, legacy.helpers);
    let constants = corpus
        .catalog_constants("net/world_tests/narrate/rules.rs")
        .unwrap();
    assert_eq!(constants, catalog_constants());
    let known: Vec<_> = texts().collect();
    let written: Vec<_> = texts()
        .filter(|text| {
            corpus.writes(
                |path| path.starts_with("net/world_tests/histories"),
                text,
                &constants,
            )
        })
        .collect();
    assert_eq!(written, history_written(sources(), &known, &constants));
}

#[test]
fn opaque_constant_headers_block_remote_rule_credit() {
    for prefix in ["Kind,", "<", "[tag]"] {
        let parent = format!(
            "wrap! {{ {prefix} const RULE_TEXT: &str = \"hidden\"; }}\nfn raise() {{ Failure::Violation(0, RULE_TEXT); }}"
        );
        let remote = "const RULE_TEXT: &str = \"remote\";";
        let input = [
            ("fixture.rs".into(), parent),
            ("remote.rs".into(), remote.into()),
        ];
        let report = syntax::Corpus::new(&input, false).scan();
        assert!(report.rules.is_empty(), "{prefix}: {report:?}");
        assert_eq!(
            report.failures,
            ["fixture.rs:1:1: opaque wrap can declare rule constant RULE_TEXT"]
        );
    }
}

#[test]
fn constant_headers_in_macro_input_block_remote_rule_credit() {
    let sink = "fn caller() { Failure::Violation(0, RULE_TEXT); }";
    let remote = "const RULE_TEXT: &str = \"remote\";";
    let scan = |files: &[(&str, &str)], reversed: bool| {
        let mut input: Vec<_> = files
            .iter()
            .map(|(path, text)| ((*path).to_owned(), (*text).to_owned()))
            .collect();
        if reversed {
            input.reverse();
        }
        syntax::Corpus::new(&input, false).scan()
    };
    for (hidden, place, origin) in [
        (
            "wrap! { const RULE_TEXT: &str = \"hidden\"; }",
            "1:15",
            "wrap",
        ),
        (
            "wrap! { impl Kind { const RULE_TEXT: &str = \"hidden\"; } }",
            "1:27",
            "wrap",
        ),
        (
            "wrap! { fn inner() { const RULE_TEXT: &str = \"hidden\"; } }",
            "1:28",
            "wrap",
        ),
        (
            "outer! { wrap! { const RULE_TEXT: &str = \"hidden\"; } }",
            "1:24",
            "wrap",
        ),
        (
            "macro_rules! declare { () => { const RULE_TEXT: &str = \"hidden\"; }; }",
            "1:1",
            "macro_rules",
        ),
        (
            "#[doc = stringify!(const RULE_TEXT: &str = \"hidden\";)] fn note() {}",
            "1:9",
            "stringify",
        ),
    ] {
        let own = format!("{hidden}\n{sink}");
        let bare = format!("\n{sink}");
        for (files, at) in [
            (
                &[("fixture.rs", own.as_str()), ("remote.rs", remote)][..],
                "fixture.rs",
            ),
            (
                &[
                    ("fixture.rs", bare.as_str()),
                    ("remote.rs", remote),
                    ("z.rs", hidden),
                ][..],
                "z.rs",
            ),
        ] {
            for reversed in [false, true] {
                let report = scan(files, reversed);
                assert!(report.rules.is_empty(), "{hidden}: {report:?}");
                assert_eq!(
                    report.failures,
                    [format!(
                        "{at}:{place}: opaque {origin} can declare rule constant RULE_TEXT"
                    )],
                    "{hidden}"
                );
            }
        }
        let declared = format!("const RULE_TEXT: &str = \"own\";\n{sink}");
        let report = scan(&[("z.rs", hidden), ("fixture.rs", &declared)], false);
        assert_eq!(report.rules, [String::from("own")].into(), "{hidden}");
        assert!(report.failures.is_empty(), "{hidden}: {report:?}");
    }
    let read = format!("const RULE_TEXT: &str = \"own\";\nwrap! {{ {sink} }}");
    let report = scan(&[("fixture.rs", &read)], false);
    assert_eq!(report.rules, [String::from("own")].into());
    assert!(report.failures.is_empty(), "{report:?}");
    let shadowed = "const RULE_TEXT: &str = \"own\";\nwrap! { fn inner() { const RULE_TEXT: &str = \"hidden\"; Failure::Violation(0, RULE_TEXT); } }";
    let report = scan(&[("fixture.rs", shadowed)], false);
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(
        report.failures,
        ["fixture.rs:2:56: a macro's input declares the rule constant"]
    );
}

#[test]
fn path_attributes_in_macro_input_fail_the_scan() {
    let child = "pub fn run() { super::send(\"child rule\"); }";
    let send = "fn send(rule: &str) { Failure::Violation(0, rule); }";
    let corpus = |files: &[(&str, String)]| {
        let input: Vec<_> = files
            .iter()
            .map(|(path, text)| ((*path).to_owned(), text.clone()))
            .collect();
        syntax::Corpus::new(&input, false)
    };
    for (hidden, failure) in [
        (
            "wrap! { #[path = \"child.rs\"] mod real; }",
            "1:34: opaque wrap can hide a module declaration",
        ),
        (
            "wrap! { mod near { #[path = \"../child.rs\"] mod real; } }",
            "1:48: opaque wrap can hide a module declaration",
        ),
        (
            "wrap! { #[path = \"child.rs\"] mod real { fn inner() {} } }",
            "1:34: opaque wrap can hide a module declaration",
        ),
        (
            "macro_rules! declare { () => { #[path = \"child.rs\"] mod real; }; }",
            "1:1: opaque macro_rules can hide a rule sink or module declaration",
        ),
        (
            "const NOTE: &str = stringify!(#[path = r\"child.rs\"] mod real;);",
            "1:20: opaque stringify can hide a rule sink or module declaration",
        ),
        (
            "#[doc = stringify!(#[path = r\"child.rs\"] mod real;)] pub fn hold() {}",
            "1:9: opaque stringify can hide a rule sink or module declaration",
        ),
    ] {
        let own = corpus(&[
            ("parent.rs", format!("{hidden}\n{send}")),
            ("child.rs", child.into()),
        ]);
        assert_eq!(own.modules["child.rs"], "child/", "{hidden}");
        let report = own.scan();
        assert!(report.rules.is_empty(), "{hidden}: {report:?}");
        assert_eq!(
            report.failures,
            [format!("parent.rs:{failure}")],
            "{hidden}"
        );
        let third = corpus(&[
            (
                "parent.rs",
                format!("#[path = \"child.rs\"] mod real;\n{send}"),
            ),
            ("child.rs", child.into()),
            ("z.rs", hidden.into()),
        ]);
        assert_eq!(third.modules["child.rs"], "parent/real/", "{hidden}");
        let report = third.scan();
        assert_eq!(
            report.rules,
            [String::from("child rule")].into(),
            "{hidden}"
        );
        assert_eq!(report.failures, [format!("z.rs:{failure}")], "{hidden}");
    }
}

/// A source that raises a rule the catalog lacks, a catalog that lacks a
/// raised rule, and a catalog that holds a rule no source raises, each
/// fail the comparison and name the rule.
#[test]
fn an_omitted_rule_fails_the_catalog() {
    let added = Source::new(
        "net/world_tests/added.rs",
        "fn added(first: &FirstFailure) {\n    first.record(Failure::Violation(\
            Obligation::Bytes, \"a rule no catalog holds\"));\n}\n"
            .into(),
    );
    let scan = scan(&[added]);
    assert!(scan.failures.is_empty(), "{:?}", scan.failures);
    let catalog: BTreeSet<String> = texts().map(str::to_owned).collect();
    let found = differences(&scan.rules, &catalog);
    assert!(
        found
            .iter()
            .any(|line| line == "raised but not cataloged: \"a rule no catalog holds\""),
        "{found:?}"
    );
    let full = self::scan(sources()).rules;
    let omitted = "a lost fragment's source was released before its receipt";
    let mut short = catalog.clone();
    assert!(short.remove(omitted));
    assert_eq!(
        differences(&full, &short),
        [format!("raised but not cataloged: {omitted:?}")]
    );
    let mut extra = catalog.clone();
    extra.insert("a rule no producer raises".to_owned());
    assert_eq!(
        differences(&full, &extra),
        ["cataloged but never raised: \"a rule no producer raises\"".to_owned()]
    );
}

fn ast_fixture(sources: &[(&str, &str)], prune: bool) -> syntax::Corpus {
    let sources: Vec<_> = sources
        .iter()
        .map(|&(path, text)| (path.into(), text.into()))
        .collect();
    syntax::Corpus::new(&sources, prune)
}

fn ast_scan(text: &str) -> syntax::Report {
    ast_fixture(&[("fixture.rs", text)], false).scan()
}

fn assert_ast_rules(report: syntax::Report, expected: &[&str]) {
    assert!(report.failures.is_empty(), "{report:#?}");
    let found: Vec<_> = report.rules.iter().map(String::as_str).collect();
    let mut expected = expected.to_vec();
    expected.sort_unstable();
    assert_eq!(found, expected);
}

#[test]
fn fields_bindings_and_call_slots_follow_their_ast() {
    let text = r#"
        fn send(_: [u8; { 2 }], r#rule: &str) { Violation { r#rule }; }
        fn caller(rule: &str) {
            let mut inside = move |ref r#rule: &str| Violation { r#rule };
            inside("closure");
            let (mut i, rule): (usize, &str) = match check() {
                0 if pair::<A, B>() => (0, "guarded tuple"),
                _ => return,
            };
            send(&mut <Type as Trait<A, B>>::VALUE, rule);
            let _ = 0..send(create::<A, B, C>(), "range");
            send(-<Type as Trait<A, B>>::VALUE, "negated operand");
            let ref rule @ _ = if choose() { "yes" } else { "no" };
            Failure::Violation(0, rule);
            Violation { r#rule: "named" };
        }
        fn second() { caller("shadowed"); }
    "#;
    assert_ast_rules(
        ast_scan(text),
        &[
            "closure",
            "guarded tuple",
            "range",
            "negated operand",
            "yes",
            "no",
            "named",
        ],
    );
}

#[test]
fn initializer_scrutinee_and_condition_read_the_outer_scope() {
    let text = r#"
        fn caller(rule: &str) {
            let rule = if { Failure::Violation(0, rule); check() } { rule } else { "else" };
            let rule: Alias<{ let _ = "type-only"; 0 }> = match { Failure::Violation(0, "scrutinee"); select() } {
                1 => rule,
                _ => "other arm",
            };
            let rule = if !{ if check() { true } else { false } } { rule } else { "outer branch" };
            Failure::Violation(0, rule);
        }
        fn dispatch() { caller("outer"); }
    "#;
    assert_ast_rules(
        ast_scan(text),
        &["outer", "scrutinee", "else", "other arm", "outer branch"],
    );
}

#[test]
fn same_named_closure_and_function_have_separate_callers() {
    let text = r#"
        fn forward(rule: &str) { Failure::Violation(0, rule); }
        fn dispatch() {
            let forward = |r#rule: &str| Violation { r#rule };
            forward("closure");
            { let forward = |_| (); forward("unrelated"); }
            forward("closure again");
        }
        fn other() { forward("function"); }
    "#;
    assert_ast_rules(ast_scan(text), &["closure", "closure again", "function"]);
}

#[test]
fn helpers_refuse_visibility_generic_calls_and_function_values() {
    for space in [" ", "\n", "\u{200e}", "\u{200f}"] {
        for head in [
            "pub(crate) async",
            "pub(super) const",
            "pub unsafe",
            "pub extern \"C\"",
        ] {
            let report = ast_scan(&format!(
                "{head}{space}fn send(rule: &str) {{ Failure::Violation(0, rule); }}"
            ));
            assert!(report.helpers.is_empty());
            assert_eq!(report.failures.len(), 1);
            assert!(
                report.failures[0].ends_with("send is a visible helper"),
                "{report:?}"
            );
        }
    }
    let report = ast_scan(
        r#"
        fn send<T>(rule: &str) { Failure::Violation(0, rule); }
        fn run() { send::<Pair<A, B>>("generic"); take(send); }
    "#,
    );
    assert!(report.rules.is_empty(), "{report:?}");
    assert_eq!(report.failures.len(), 2);
    assert!(
        report.failures[0].ends_with("send uses explicit generic arguments"),
        "{report:?}"
    );
    assert!(
        report.failures[1].ends_with("send used other than as a call"),
        "{report:?}"
    );
}

#[test]
fn type_syntax_and_const_parameters_do_not_displace_a_declaration() {
    let source = r#"
        #![allow(dead_code)]
        type Alias = <T as Rule<{ let _ = "type decoy"; 0 }>>::Label;
        const r#RULE_TEXT: Alias = "actual";
        fn buffer<const N: usize, #[allow(unused)] const RULE_TEXT: usize>() {}
        fn raise() { Failure::Violation(0, r#RULE_TEXT); }
    "#;
    let corpus = ast_fixture(&[("fixture.rs", source)], false);
    assert_eq!(
        corpus.catalog_constants("fixture.rs").unwrap(),
        [("RULE_TEXT".into(), "actual".into())]
    );
    assert_ast_rules(corpus.scan(), &["actual"]);
    for expr in ["lookup()", r#"r"raw""#, r#""prefix".trim()"#] {
        let local = format!(
            "type Rule = &'static str; const RULE_TEXT: Rule = {expr}; fn raise() {{ Failure::Violation(0, RULE_TEXT); }}"
        );
        let remote = "const RULE_TEXT: &str = \"fallback\";";
        let report = ast_fixture(&[("fixture.rs", &local), ("remote.rs", remote)], false).scan();
        assert!(report.rules.is_empty(), "{report:?}");
        assert_eq!(report.failures.len(), 1);
        assert!(
            report.failures[0].ends_with("unsupported initializer for RULE_TEXT"),
            "{report:?}"
        );
    }
}

#[test]
fn nested_modules_use_their_path_directory_and_active_attributes() {
    let parent = concat!(
        r##"
        #![allow(dead_code)]
        const NOTE: &str = r#"#[path = "child.rs"] mod decoy;"#;
        #[path = "generated"]
        mod inline {
            "##,
        r##"#[cfg_attr(all(not(any()), any(test, all())), path = r"child.rs")]
            #[doc = stringify!(mod not_the_owner)]
            pub(crate) mod r#owner;
            #[cfg(not(all()))]
            #[path = "child.rs"]
            mod never;
            fn send(rule: &str) { Violation { rule }; }
        }
    "##
    );
    let child = "mod leaf;";
    let leaf = "pub fn run() { super::super::send(\"nested\"); }";
    let corpus = ast_fixture(
        &[
            ("parent.rs", parent),
            ("generated/child.rs", child),
            ("generated/leaf.rs", leaf),
        ],
        true,
    );
    assert_eq!(corpus.modules["generated/child.rs"], "parent/inline/owner/");
    assert_eq!(
        corpus.modules["generated/leaf.rs"],
        "parent/inline/owner/leaf/"
    );
    assert_ast_rules(corpus.scan(), &["nested"]);
}

#[test]
fn module_identity_refuses_cycles_conflicts_and_unknown_paths() {
    let first = r#"#[path = "b.rs"] mod b;"#;
    for (other, diagnostic) in [
        (r#"#[path = "a.rs"] mod a;"#, "cycle in module declarations"),
        (
            r#"#[path = "b.rs"] mod different;"#,
            "conflicting module owners",
        ),
        (
            r#"#[cfg_attr(test, cfg_attr(not(any()), path = "a.rs"))] mod a;"#,
            "conditional module path",
        ),
        (
            r#"#[path = "a.rs"suffix] mod a;"#,
            "expected a module path literal",
        ),
        (
            r#"#[path = concat!("a.rs")] mod a;"#,
            "expected a module path literal",
        ),
        (
            r#"#[path = b"a.rs"] mod a;"#,
            "expected a module path literal",
        ),
    ] {
        let report = ast_fixture(&[("a.rs", first), ("b.rs", other)], false).scan();
        assert!(
            report
                .failures
                .iter()
                .any(|failure| failure.contains(diagnostic)),
            "{report:?}"
        );
    }
}

#[test]
fn cfg_applies_to_test_functions_statements_arms_and_fields() {
    let source = r#"
        #[test] fn test() { Failure::Violation(0, "test"); }
        #[cfg_attr(not(any()), test)] fn conditional_test() { Failure::Violation(0, "test attr"); }
        #[cfg(test)] pub mod harness {
            pub fn run() {
                #[cfg(all(test, not(true)))]
                Failure::Violation(0, "disabled");
                let rule = match value() {
                    #[cfg(not(any(test, all())))] _ => "disabled arm",
                    _ => "active arm",
                };
                let _ = Tuple { #[cfg(all(not(any()), any()))] 0: Failure::Violation(0, "disabled numbered field"), 1: ok() };
                Violation { #[cfg(not(all()))] rule: "disabled field", r#rule };
            }
        }
    "#;
    assert_ast_rules(
        ast_fixture(&[("fixture.rs", source)], true).scan(),
        &["active arm"],
    );
}

#[test]
fn opaque_token_trees_cannot_credit_or_hide_marked_sinks() {
    let report = ast_scan(
        r#"
        passthrough! { fn raise() { Failure::Violation(0, "parsed item"); } }
    "#,
    );
    assert_ast_rules(report, &["parsed item"]);
    for (source, message) in [
        (
            r#"fn raise() { wrap!([tag], Failure::Violation(0, "hidden")); }"#,
            "opaque wrap can hide a rule sink or module declaration",
        ),
        (
            r#"fn raise() { wrap!([tag], Violation { r#rule: "hidden" }); }"#,
            "opaque wrap can hide a rule sink or module declaration",
        ),
        (
            r#"opaque!(#[path = "child.rs"] mod child; [trailing]);"#,
            "opaque opaque can hide a rule sink or module declaration",
        ),
        (
            r#"#[doc = stringify!(#[path = "child.rs"] mod child;)] fn mark() {}"#,
            "opaque stringify can hide a rule sink or module declaration",
        ),
        (
            r#"fn raise() { wrap!(use Failure::Violation; [tag]); }"#,
            "opaque wrap can hide a rule sink or module declaration",
        ),
        (
            r#"fn send(rule: &str) { Violation { rule }; } fn raise() { wrap!(send("hidden")); }"#,
            "opaque wrap can call helper send",
        ),
    ] {
        let report = ast_scan(source);
        assert!(report.rules.is_empty(), "{report:?}");
        assert_eq!(report.failures.len(), 1, "{report:?}");
        assert!(report.failures[0].starts_with("fixture.rs:1:"));
        assert!(report.failures[0].ends_with(message), "{report:?}");
    }
    for source in [
        r#"macro_rules! phantom { () => { const RULE_TEXT: &str = "candidate"; }; }"#,
        r#"#[doc = stringify!(const RULE_TEXT: &str = "candidate";)] fn mark() {}"#,
    ] {
        let corpus = ast_fixture(
            &[
                (
                    "fixture.rs",
                    "fn raise() { Failure::Violation(0, RULE_TEXT); }",
                ),
                ("b.rs", "const RULE_TEXT: &str = \"remote\";"),
                ("c.rs", source),
            ],
            false,
        );
        let report = corpus.scan();
        assert!(report.rules.is_empty(), "{report:?}");
        assert_eq!(report.failures.len(), 1, "{report:?}");
        assert!(report.failures[0].starts_with("c.rs:1:"));
        assert!(report.failures[0].ends_with("can declare rule constant RULE_TEXT"));
    }
}

#[test]
fn aliases_and_constructor_values_fail_while_patterns_and_literals_stay_inert() {
    assert_ast_rules(
        ast_scan(
            r###"
        fn run() {
            let _ = r##"Failure::Violation(0, "inside a raw string"); use Failure::*;"##;
            let _: (char, char) = ('\'', '"');
            let _ = match check() { Failure::Violation(_, _) => true, _ => false };
            assert!(matches!(check(), Verdict::Violation(_)));
            if check() == Failure::Violation(0, "a real comparison") { return; }
            Violation { rule: "suffixed\x20value"suffix };
        }
    "###,
        ),
        &["a real comparison", "suffixed value"],
    );
    for text in [
        "use crate::r#Failure as F;",
        "use crate::{self as root, r#Failure::{Violation as V}};",
        "use root::Failure::*;",
        "type F = crate::world::Failure;",
        "fn run() { let _ = Failure::Violation; }",
        "fn run() { Failure::Violation(0); }",
    ] {
        let report = ast_scan(text);
        assert!(report.rules.is_empty(), "{report:?}");
        assert_eq!(report.failures.len(), 1, "{text}: {report:?}");
    }
    let report = ast_scan("fn complete() {}\nfn bad() { let _ = r#\"unterminated; }");
    assert_eq!(report.failures.len(), 1, "{report:?}");
    assert!(
        report.failures[0].starts_with("fixture.rs:2:"),
        "{report:?}"
    );
    assert!(report.failures[0].contains("cannot parse Rust source"));
}

#[test]
fn pruning_uses_identifiers_and_literal_values_without_prefixes() {
    let text = r#"
        fn r() { Failure::Violation(0, "raw prefix"); }
        fn b() { Failure::Violation(0, "byte prefix"); }
        fn c() { Failure::Violation(0, "C prefix"); }
        fn used_only_by_test() { Failure::Violation(0, "test dependency"); }
        fn uses_literal_name() { Failure::Violation(0, "retained by name"); }
        #[test] fn test() { used_only_by_test(); }
        pub fn run<'longer>() { take(r#arg, r"", b"", c"", "uses_literal_name"); }
    "#;
    assert_ast_rules(
        ast_fixture(&[("fixture.rs", text)], true).scan(),
        &["retained by name"],
    );
}

#[test]
fn history_names_exempt_unrenamed_imports_and_declared_endings() {
    let constants = [("SAVED".into(), "actual rule".into())];
    for (source, writes) in [
        (
            r##"fn run() { use crate::rules::{r#SAVED}; let _ = r#Expect::r#Violation(0, (&r#SAVED,)); let _ = r#"SAVED and \"actual rule\""#; }"##,
            false,
        ),
        ("fn run() { use crate::rules::{r#SAVED as Kept}; }", true),
        ("fn run() { emit(r#SAVED); }", true),
        ("const SAVED_MORE: &str = \"different\";", false),
        (
            r#"fn run() { show(b"actual rule", c"actual rule", r"actual rule"); }"#,
            false,
        ),
        (r#"fn run() { emit("actual\x20rule"); }"#, true),
        (r#"fn run() { emit("actual rule"suffix); }"#, true),
    ] {
        let corpus = ast_fixture(&[("net/world_tests/histories/check.rs", source)], false);
        assert_eq!(
            corpus.writes(
                |path| path.starts_with("net/world_tests/histories"),
                "actual rule",
                &constants
            ),
            writes,
            "{source}"
        );
    }
}

#[test]
fn declared_forwarding_uses_wrapper_arguments_in_the_named_function() {
    let source = r##"
        const ONE: &str = "rule from a constant";
        impl Cluster {
            fn binding_rule(&self) -> Option<&str> {
                let _ = r#"Some(\"literal decoy\") and then_some(\"decoy\")"#;
                if check() { return Some(ONE); }
                ready().then_some("rule from then_some")
            }
            fn check(&self) {
                if let Some(rule) = self.binding_rule() { Failure::Violation(0, rule); }
            }
        }
    "##;
    let report = ast_fixture(&[("net/world_tests/cluster.rs", source)], false).scan();
    assert_eq!(report.forwarded.len(), 1);
    assert_ast_rules(report, &["rule from a constant", "rule from then_some"]);
}

#[test]
fn unresolved_values_and_calls_cannot_credit_rules() {
    for (source, expected) in [
        (
            r#"fn run() { let mut rule = "old"; loop { Violation { rule }; rule = "new"; } }"#,
            "rule binding can be changed",
        ),
        (
            r#"fn run() { let mut rule = "old"; update(&mut rule); Violation { rule }; }"#,
            "rule binding can be changed",
        ),
        (
            r#"fn run() { let mut rule = "old"; let ref mut alias = rule; *alias = "new"; Violation { rule }; }"#,
            "rule binding can be changed",
        ),
        (
            r#"fn run() { let mut rule = "old"; rule.clone_from(&"new"); Violation { rule }; }"#,
            "rule binding can be changed",
        ),
        (
            r#"struct W(&'static str); fn run() { let mut rule = "old"; W(rule) = W("new"); Violation { rule }; }"#,
            "rule binding can be changed",
        ),
        (
            r#"fn run() { let mut rule = "old"; let slot = &raw mut rule; unsafe { *slot = "new" }; Violation { rule }; }"#,
            "rule binding can be changed",
        ),
        (
            r#"macro_rules! set { ($place:ident) => { $place = "new" }; }
               fn run() { let mut rule = "old"; set!(rule); Violation { rule }; }"#,
            "rule binding can be changed",
        ),
        (
            r#"fn run() { let mut rule = "old"; macro_rules! set { () => { rule = "new" }; } set!(); Violation { rule }; }"#,
            "rule binding can be changed",
        ),
        (
            r#"fn run() { let (i, mut rule): (usize, &str) = (0, "old"); Violation { rule }; }"#,
            "rule binding can be changed",
        ),
        (
            r#"fn run(mut rule: &str) { rule.clone_from(&"new"); Violation { rule }; } fn dispatch() { run("old"); }"#,
            "rule binding can be changed",
        ),
        (
            r#"fn run() { let send = |mut rule: &str| { rule.clone_from(&"new"); Violation { rule }; }; send("old"); }"#,
            "rule binding can be changed",
        ),
        (
            r#"fn run() { match pick() { Some(mut rule) => { Violation { rule }; } None => {} } }"#,
            "rule binding can be changed",
        ),
        (
            r#"fn run() { let mut send = |rule| Violation { rule }; send = replace(); send("old"); }"#,
            "send can be reassigned",
        ),
        (
            "fn show() { Failure::Violation(0, list()[i]); }",
            "unsupported rule expression",
        ),
        (
            "fn show(rule: &str) { let rule = lookup(); Failure::Violation(0, rule); }",
            "unsupported rule expression",
        ),
        (
            "fn show() { Violation { rule: if yes { \"one\" } }; }",
            "if rule expression has no else",
        ),
        (
            "fn other() { let rule = \"decoy\"; } fn show() { Failure::Violation(0, rule); }",
            "unresolved rule rule in show",
        ),
        (
            "fn show() { Failure::Violation(0, RULE_NOT_DECLARED); }",
            "no string constant RULE_NOT_DECLARED",
        ),
        (
            "fn show() { Failure::Violation(0, r\"raw rule\"); }",
            "unsupported rule expression",
        ),
        (
            "impl Checker { fn send(&self, rule: &str) { Violation { rule }; } fn run(&self) { Self::send(self, \"method rule\"); } }",
            "send used as a qualified method call",
        ),
    ] {
        let report = ast_scan(source);
        assert!(report.rules.is_empty(), "{report:?}");
        assert_eq!(report.failures.len(), 1, "{source}: {report:?}");
        assert!(report.failures[0].ends_with(expected), "{report:?}");
    }
    for source in [
        r#"fn run() { let rule = "kept"; consume(rule.len()); Violation { rule }; }"#,
        r#"fn run() { let mut rule = "shadowed"; let rule = "kept"; Violation { rule }; }"#,
        r#"fn run() { let rule = "kept"; { let mut rule = "inner"; rule = "other"; } Violation { rule }; }"#,
    ] {
        assert_ast_rules(ast_scan(source), &["kept"]);
    }
    let report = ast_scan(
        "fn run() { let rule = match choice() { 1 => return_rule(), _ => \"real\" }; Failure::Violation(0, rule); }",
    );
    assert_eq!(report.rules.into_iter().collect::<Vec<_>>(), ["real"]);
    assert_eq!(report.failures.len(), 1);
    assert!(report.failures[0].ends_with("unsupported rule expression"));
}

/// A forwarded function's rules are each value it returns in `Some(..)`
/// or `then_some(..)`; a returned helper call fails the scan, and so does
/// a forwarded function that returns no such value.
#[test]
fn forwarded_rules_resolve_each_returned_value() {
    let forwarding = |body: &str| {
        let source = format!(
            "impl Cluster {{
            fn binding_rule(&self) -> Option<&str> {{ {body} }}
            fn check(&self) {{
                let rule = match self.binding_rule() {{ Some(rule) => rule, None => return }};
                Failure::Violation(0, rule);
            }}
        }}"
        );
        ast_fixture(&[("net/world_tests/cluster.rs", &source)], false).scan()
    };
    let scanned = forwarding(
        r##"    let note = r#"Some("decoy")"#;
        if a { return Some("x"); }
        if c { return r#Some("raw wrapper"); }
        b.then_some("y")"##,
    );
    assert!(scanned.failures.is_empty(), "{:?}", scanned.failures);
    assert_eq!(
        scanned.rules,
        ["x", "raw wrapper", "y"].map(String::from).into()
    );
    let scanned = forwarding("if a { return Some(\"x\"); } Some(pick())");
    let failed =
        |scanned: &syntax::Report, end: &str| scanned.failures.iter().any(|f| f.ends_with(end));
    assert!(
        failed(&scanned, "unsupported rule expression"),
        "{:?}",
        scanned.failures
    );
    let scanned = forwarding("None");
    assert!(
        failed(&scanned, "the forwarded function returns no rule"),
        "{:?}",
        scanned.failures
    );
}

/// A cataloged rule resolves from its full hash, a short and a long rule
/// alike, and a longer rule that shares a cataloged rule's first 41 bytes
/// resolves to nothing: no prefix selects a text. The failure view's tests
/// judge length, prefix, variant and obligation against the resolved text.
#[test]
fn rules_resolve_by_their_full_hash_alone() {
    let hash = |rule: &str| Sha256::digest(rule.as_bytes()).to_vec();
    let long = "unrelated work stalled or read bytes outside the visible versions";
    for rule in ["an unexpected binding", long] {
        assert_eq!(resolve(&hash(rule)), Some(rule));
    }
    assert_eq!(resolve(&hash(&format!("{long} and more"))), None);
    assert_eq!(resolve(&hash(&long[..41])), None);
}

/// The catalog's string constants, each name with its text, read from the
/// catalog's source: a source can raise a cataloged text through such a
/// name without holding the quoted text.
fn catalog_constants() -> Vec<(String, String)> {
    let catalog = sources()
        .iter()
        .find(|source| source.path == "net/world_tests/narrate/rules.rs")
        .expect("the catalog's source");
    catalog_constants_in(catalog.code())
}

fn constant_starts(code: Code<'_>) -> impl Iterator<Item = usize> {
    declaration_tokens(code)
        .filter_map(move |span| (&code.text[span.start..span.end] == "const").then_some(span.start))
}

fn catalog_constants_in(code: Code<'_>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for at in constant_starts(code) {
        let Some((name, ty)) = code.constant_header(at) else {
            continue;
        };
        let Some(value) = code.value_after_type(ty) else {
            continue;
        };
        let Some(literal) = code.initializer(value) else {
            let direct_str = if code.text.as_bytes().get(ty) == Some(&b'&') {
                let mut primitive = code.past_space(ty + 1);
                if let Some(index) = code.index(primitive)
                    && code.spans[index].kind == Lexeme::Lifetime
                {
                    primitive = code.past_space(code.spans[index].end);
                }
                code.word(primitive)
                    .is_some_and(|(word, end)| word == "str" && code.past_space(end) + 1 == value)
            } else {
                false
            };
            assert!(
                !direct_str,
                "{}: unsupported initializer for {name} at byte {value}",
                code.path
            );
            continue;
        };
        let text = unescape(literal).unwrap_or_else(|error| {
            panic!(
                "{}: invalid initializer for {name} at byte {value}: {error}",
                code.path
            )
        });
        out.push((name.to_owned(), text));
    }
    out
}

/// Whether `text` names the constant `name` where the name can raise its
/// text: outside every literal, outside each `use` declaration that does
/// not rename it, and outside the arguments of each
/// `Expect::Violation(..)`, a declared ending. A `use` that renames the
/// constant counts, since the scan does not follow the new name. The
/// sources' comments are blanked before this reads them.
fn raises_by_name(code: Code<'_>, name: &str) -> bool {
    let text = code.text;
    let mut endings = Vec::new();
    for hit in code.qualified("Expect", "Violation") {
        let open = code.past_space(hit.end);
        if text.as_bytes().get(open) == Some(&b'(') {
            endings.push(open..code.close(open));
        }
    }
    let mut imports = Vec::new();
    for at in code.matches(0..text.len(), "use") {
        let line = text[..at].rfind('\n').map_or(0, |start| start + 1);
        let before = text[line..at].trim_matches(is_pattern_space);
        let visibility = before == "pub" || before.starts_with("pub(") && before.ends_with(')');
        if before.is_empty() || visibility {
            imports.push(at..at + item_end_at(text, at, b';'));
        }
    }
    code.spans
        .iter()
        .filter(|span| span.kind == Lexeme::Word)
        .any(|span| {
            let word = &text[span.start..span.end];
            word.strip_prefix("r#").unwrap_or(word) == name
                && !endings.iter().any(|range| range.contains(&span.start))
                && (!imports.iter().any(|range| range.contains(&span.start))
                    || code.keyword(code.past_space(span.end), "as").is_some())
        })
}

/// The texts of `texts`, in their order, that a source of `sources` under
/// `net/world_tests/histories` writes: the source holds the quoted text,
/// or it names a catalog constant of that text as [`raises_by_name`]
/// reads it.
fn history_written<'t>(
    sources: &[Source],
    texts: &[&'t str],
    constants: &[(String, String)],
) -> Vec<&'t str> {
    let histories: Vec<&Source> = sources
        .iter()
        .filter(|source| source.path.starts_with("net/world_tests/histories"))
        .collect();
    let writes = |text: &str| {
        let quoted = format!("{text:?}");
        histories.iter().any(|source| {
            let named = |(name, value): &(String, String)| {
                value == text && raises_by_name(source.code(), name)
            };
            source.code().contains_cooked(&quoted) || constants.iter().any(named)
        })
    };
    texts.iter().copied().filter(|text| writes(text)).collect()
}

/// A history source that hands a catalog constant to `fail` behind a
/// comparison of its own writes the constant's text, as one that holds
/// the quoted text does; so does one that records the constant in a
/// `Failure::Violation`, binds it to a constant of its own or renames it
/// in its `use`, where the scan would lose the name. A source that names
/// the constant in its `use` declaration, its comments and its declared
/// ending alone, and judges through the world's read check, writes
/// nothing. Neither does a longer name that holds the constant's, the
/// name inside a literal, or the raising source outside the histories.
#[test]
fn a_history_source_that_raises_a_catalog_constant_writes_its_text() {
    const USE: &str = "use super::super::narrate::rules::COMPLETE_MISREAD;\n";
    const ENDING: &str = "const CONTROL: History = history(\n    \"added\",\n    &STEPS,\n    \
        Expect::Violation(Obligation::Bytes, COMPLETE_MISREAD),\n);\n";
    let constants = catalog_constants();
    assert!(
        constants
            .iter()
            .any(|(name, text)| name == "COMPLETE_MISREAD" && text == COMPLETE_MISREAD),
        "{constants:?}"
    );
    let source = |path: &str, text: &str| Source::new(path, blank_source(path, text));
    let history = |text: &str| source("net/world_tests/histories/added.rs", text);
    let written = |source: Source| history_written(&[source], ORACLE, &constants);
    let forwarding = format!(
        "//! The control fails through COMPLETE_MISREAD.\n{USE}fn judge(world: &mut Mixed, outcome: \
        Outcome, bytes: &[u8]) -> u64 {{\n    if handout_misread(world, outcome, bytes) {{\n        \
        return 0;\n    }}\n    let count = COMPLETE_MISREAD_COUNT;\n    mark(world, \
        \"COMPLETE_MISREAD\")\n}}\n{ENDING}"
    );
    assert!(written(history(&forwarding)).is_empty());
    let quoted_decoy = format!(r##"fn judge() {{ let note = r#"{COMPLETE_MISREAD:?}"#; }}"##);
    assert!(written(history(&quoted_decoy)).is_empty());
    for prefix in ["b", "c"] {
        let text = format!("fn judge() {{ let note = {prefix}{COMPLETE_MISREAD:?}; }}");
        assert!(written(history(&text)).is_empty(), "{text}");
    }
    let raising = format!(
        "{USE}fn judge(world: &mut Mixed, bytes: &[u8]) -> u64 {{\n    if bytes != object() {{\n        \
        return fail(world, Obligation::Bytes, COMPLETE_MISREAD);\n    }}\n    1\n}}\n{ENDING}"
    );
    assert_eq!(written(history(&raising)), [COMPLETE_MISREAD]);
    assert!(written(source("net/world_tests/added.rs", &raising)).is_empty());
    for text in [
        "fn judge(world: &mut Mixed) -> u64 {\n    fail(world, Obligation::Bytes, \"a complete \
            read returned bytes other than the label's content\")\n}\n",
        "fn judge(first: &FirstFailure) {\n    first.record(Failure::Violation(Obligation::Bytes, \
            COMPLETE_MISREAD));\n}\n",
        "const MISREAD: &str = COMPLETE_MISREAD;\n",
        "use super::super::narrate::rules::COMPLETE_MISREAD as MISREAD;\n",
        "pub(super) use super::super::narrate::rules::{\n    COMPLETE_MISREAD as MISREAD, RULES,\n};\n",
    ] {
        assert_eq!(written(history(text)), [COMPLETE_MISREAD], "{text}");
    }
}

/// The world scope holds exactly the cataloged texts the single-owner
/// world's source writes outside its tests. `HISTORY_SHARED` contains
/// exactly the oracle texts that originate in a history source's own
/// check, and every `HISTORY_SHARED` text is scoped `history` then
/// `oracle`.
/// The cluster texts a history shares are exactly the cluster's texts a
/// history source writes, each scoped `cluster` then `history`.
/// The cluster scope's texts are exactly the cataloged texts the cluster
/// checker's sources write.
/// Every cataloged text has a scope, a text has two scopes only as the
/// world's or a history's and then the oracle's, or as the cluster's and
/// then a history's, and the catalog form prints its version and one line
/// for each scoped text.
#[test]
fn every_rule_has_a_scope_and_the_world_scope_holds_what_its_source_writes() {
    let corpus = corpus();
    let written: BTreeSet<&str> = texts()
        .filter(|text| corpus.writes(|path| path == "net/world_tests.rs", text, &[]))
        .collect();
    assert_eq!(written, WORLD.iter().copied().collect());
    // `HISTORY_SHARED` lists the oracle texts raised by history steps' own
    // checks. Each history in `forwarded` and `misread` declares the
    // verdict its step records from another producer: `restarts.rs` the
    // oracle's restart verdicts, `warm_loads.rs` its restart and restore
    // verdicts, `silent_owners.rs` its publication verdict,
    // `incidents/unknowns.rs` its abandonment verdict, and `histories.rs`
    // the verdict from the world's read check.
    let forwarded = [
        "a recovered candidate was found without admission",
        "a retained entry outside every damage set was lost on host loss",
        "a recorded restore from a checkpoint the store did not name",
        "an attempt that did not publish published",
        "an abandonment of an attempt that was not Unknown",
    ];
    let misread = "a refused read exposed bytes";
    let constants = corpus
        .catalog_constants("net/world_tests/narrate/rules.rs")
        .unwrap();
    let in_history = |path: &str| path.starts_with("net/world_tests/histories");
    let histories: BTreeSet<&str> = ORACLE
        .iter()
        .copied()
        .filter(|text| corpus.writes(in_history, text, &constants))
        .collect();
    assert!(forwarded.iter().all(|text| histories.contains(text)));
    assert!(histories.contains(misread));
    let shared: BTreeSet<&str> = HISTORY_SHARED.iter().copied().collect();
    assert_eq!(shared.len(), HISTORY_SHARED.len());
    assert_eq!(
        shared,
        histories
            .into_iter()
            .filter(|text| !forwarded.contains(text) && *text != misread)
            .collect()
    );
    let scopes: Vec<(&str, &str)> = scoped().collect();
    let scopes_of = |text: &str| -> Vec<&str> {
        scopes
            .iter()
            .filter(|(_, scoped)| *scoped == text)
            .map(|(scope, _)| *scope)
            .collect()
    };
    for text in HISTORY_SHARED {
        assert_eq!(scopes_of(text), ["history", "oracle"], "{text}");
    }
    // A cluster text a history source writes has two producers, the cluster
    // checker and that history's step, and is scoped `cluster` then
    // `history`.
    let clustered: Vec<_> = CLUSTER
        .iter()
        .copied()
        .filter(|text| corpus.writes(in_history, text, &constants))
        .collect();
    assert_eq!(clustered, CLUSTER_SHARED);
    for text in clustered {
        assert_eq!(scopes_of(text), ["cluster", "history"], "{text}");
    }
    // The cataloged texts the cluster checker's sources write are exactly
    // the cluster scope's.
    let cluster_written: BTreeSet<&str> = texts()
        .filter(|text| {
            corpus.writes(
                |path| {
                    path == "net/world_tests/cluster.rs"
                        || path.starts_with("net/world_tests/cluster/")
                },
                text,
                &[],
            )
        })
        .collect();
    assert_eq!(cluster_written, CLUSTER.iter().copied().collect());
    for text in forwarded {
        assert_eq!(scopes_of(text), ["oracle"], "{text}");
    }
    assert_eq!(scopes_of(misread), ["world", "oracle"]);
    for text in texts() {
        let found: Vec<&str> = scopes
            .iter()
            .filter(|(_, scoped)| *scoped == text)
            .map(|(scope, _)| *scope)
            .collect();
        assert!(
            matches!(
                found[..],
                [_] | ["world", "oracle"] | ["history", "oracle"] | ["cluster", "history"]
            ),
            "{text}: {found:?}"
        );
    }
    assert!(
        scopes
            .iter()
            .all(|(_, text)| texts().any(|known| known == *text))
    );
    let distinct: BTreeSet<&(&str, &str)> = scopes.iter().collect();
    assert_eq!(distinct.len(), scopes.len());
    for scope in ["boundary", "world", "cluster", "history", "oracle"] {
        assert!(scopes.iter().any(|(found, _)| *found == scope), "{scope}");
    }
    let printed = listing();
    let mut lines = printed.lines();
    assert_eq!(lines.next(), Some("rules: 1"));
    let rules: Vec<String> = scopes
        .iter()
        .map(|(scope, text)| format!("rule: {scope} {text}"))
        .collect();
    assert_eq!(lines.collect::<Vec<_>>(), rules);
    assert!(printed.ends_with('\n'));
}
