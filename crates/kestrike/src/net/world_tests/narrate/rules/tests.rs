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

fn passed(text: &str) -> Vec<(usize, usize)> {
    spans("<fixture>", text)
        .into_iter()
        .filter(|span| {
            matches!(
                span.kind,
                Lexeme::Comment | Lexeme::Str { .. } | Lexeme::Char
            )
        })
        .map(|span| (span.start, span.end - 1))
        .collect()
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

fn close(text: &str, open: usize) -> usize {
    let spans = spans("<fixture>", text);
    Code {
        path: "<fixture>",
        text,
        spans: &spans,
    }
    .close(open)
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

/// Every violation a non-test source can raise resolves to texts, and
/// those texts are exactly the catalog's, and every forwarding entry
/// names a site. The scan reaches every producer
/// family: the observer's, the oracle's, the mixed world's and histories'
/// and the cluster checker's, each through its own helper, so a scan that
/// finds nothing cannot pass.
#[test]
fn every_violation_rule_producer_is_cataloged() {
    let scan = scan(sources());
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
    let corpus = syntax::Corpus::new(&syntax::read(), true);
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

/// A rule raised through an expression the scan cannot resolve to texts,
/// a helper's argument among them, a local not bound to a `match` or
/// `if`, a forwarding site no table entry names, and a helper visible
/// outside its module, whose callers the scan does not search, each fail
/// the scan; so do an `else` branch or a `match` arm of a bound rule that
/// is no text, a parameter an unrelated closure shares a name with, a
/// `match` binding in an earlier function, a constructor spelled with
/// space before its bracket around an unresolved rule, a constructor used
/// as a value, an import of `Failure`'s variants or a rename of `Failure`,
/// a local bound to an unsupported expression that shadows a parameter, an
/// arm whose call merely begins with `return`, a sink followed by `||`
/// whose arguments do not split in two, a commented field above a rule
/// that is no text, and a helper passed as a value.
#[test]
fn an_unsupported_rule_expression_fails_the_catalog() {
    for (text, expected) in [
        (
            "fn f(first: &FirstFailure, at: u32) {\n    first.record(Failure::Violation(\
                Obligation::Bytes, rules()[at]));\n}\n",
            "unsupported expression",
        ),
        (
            "fn f(first: &FirstFailure) {\n    let rule = pick();\n    first.record(\
                Failure::Violation(Obligation::Bytes, rule));\n}\n",
            "unsupported binding",
        ),
        (
            "fn raise(first: &FirstFailure, rule: &'static str) {\n    first.record(\
                Failure::Violation(Obligation::Bytes, rule));\n}\nfn g(first: &FirstFailure) {\n    \
                raise(first, NOT_A_CONSTANT);\n}\n",
            "no string constant NOT_A_CONSTANT",
        ),
        (
            "fn raise(first: &FirstFailure, rule: &'static str) {\n    first.record(\
                Failure::Violation(Obligation::Bytes, rule));\n}\nfn g(first: &FirstFailure) {\n    \
                raise(first, &format!(\"x\"));\n}\n",
            "unsupported expression",
        ),
        (
            "pub(super) fn raise(first: &FirstFailure, rule: &'static str) {\n    first.record(\
                Failure::Violation(Obligation::Bytes, rule));\n}\n",
            "unscanned",
        ),
        (
            "fn judge() -> Violation {\n    Violation {\n        op,\n        rule: if a { \"x\" },\n    }\n}\n",
            "an if without else",
        ),
        (
            "fn f(first: &FirstFailure) {\n    let rule = if a { \"x\" } else { pick() };\n    \
                first.record(Failure::Violation(Obligation::Bytes, rule));\n}\n",
            "unsupported expression",
        ),
        (
            "fn f(first: &FirstFailure) {\n    let rule = match a {\n        1 => \"x\",\n        \
                _ => pick(),\n    };\n    first.record(Failure::Violation(Obligation::Bytes, \
                rule));\n}\n",
            "unsupported expression",
        ),
        (
            "pub fn f(first: &FirstFailure, rule: &'static str) {\n    let g = |rule| rule;\n    \
                first.record(Failure::Violation(Obligation::Bytes, rule));\n}\n",
            "unscanned",
        ),
        (
            "fn e() {\n    let rule = match a {\n        _ => \"x\",\n    };\n}\nfn f(first: \
                &FirstFailure) {\n    first.record(Failure::Violation(Obligation::Bytes, rule));\n}\n",
            "unresolved in f",
        ),
        (
            "use Failure::*;\nfn f() {}\n",
            "imports or renames Failure's variants",
        ),
        (
            "fn f(first: &FirstFailure) {\n    first.record(Some(\"x\").map(|rule| Failure::Violation \
                (Obligation::Bytes, pick())));\n}\n",
            "unsupported expression",
        ),
        (
            "fn f() -> Vec<Failure> {\n    rules().map(Failure::Violation).collect()\n}\n",
            "Failure::Violation not called",
        ),
        (
            "fn f(first: &FirstFailure, rule: &'static str) {\n    let rule = pick();\n    \
                first.record(Failure::Violation(Obligation::Bytes, rule));\n}\n",
            "unsupported binding",
        ),
        (
            "fn f(first: &FirstFailure) {\n    let rule = match a {\n        1 => return_rule(),\n        \
                _ => \"x\",\n    };\n    first.record(Failure::Violation(Obligation::Bytes, rule));\n}\n",
            "unsupported expression",
        ),
        (
            "fn f(first: &FirstFailure) -> bool {\n    matches!(Failure::Violation(Obligation::Bytes)) \
                || first.ok()\n}\n",
            "a violation without two arguments",
        ),
        (
            "fn judge() -> Violation {\n    Violation {\n        op,\n        // the rule\n        \
                rule: pick(),\n    }\n}\n",
            "unsupported expression",
        ),
        (
            "fn raise(first: &FirstFailure, rule: &'static str) {\n    first.record(\
                Failure::Violation(Obligation::Bytes, rule));\n}\nfn g() {\n    \
                let all = [\"x\"].map(raise);\n}\n",
            "raise used other than as a call",
        ),
        (
            "use super::Failure as F;\nfn f() {}\n",
            "imports or renames Failure's variants",
        ),
        (
            "fn f(first: &FirstFailure) {\n    first.record(Failure::Violation(\
                Obligation::Bytes, r\"x\"));\n}\n",
            "unsupported expression",
        ),
        (
            "const RAW: &str = r\"x\";\nfn f(first: &FirstFailure) {\n    first.record(\
                Failure::Violation(Obligation::Bytes, RAW));\n}\n",
            "unsupported initializer for RAW",
        ),
    ] {
        let source = Source::new(
            "net/world_tests/added.rs",
            blank_source("net/world_tests/added.rs", text),
        );
        let scan = scan(&[source]);
        assert!(
            scan.failures
                .iter()
                .any(|failure| failure.ends_with(expected)),
            "{text}: {:?}",
            scan.failures
        );
    }
}

/// The scan reads files named like test files, so harness code a recorded
/// world runs there stays in it, with each `#[test]` function, inline test
/// module and private item only those tests name blanked: a test-only
/// fixture raises no rule and keeps no catalog entry alive, and a helper a
/// runtime item calls stays. A helper defined in a `mod.rs` file is
/// searched for callers in its child modules.
#[test]
fn test_items_leave_the_scan_and_harness_code_stays() {
    let full = sources();
    let put = full.iter().find(|source| source.path == "net/put_tests.rs");
    assert!(put.is_some_and(|put| put.text.contains("fn scene_drawn")));
    let mut added = vec![Source::new(
        "net/added_tests.rs",
        blank_source(
            "net/added_tests.rs",
            "//! A test file.\nstatic FIXTURE: Failure = Failure::Violation(Obligation::Bytes, \"a test-only rule\");\n\
            fn checked() -> Failure {\n    FIXTURE\n}\n#[test]\nfn uses() {\n    checked();\n}\n\
            fn harness(first: &FirstFailure) {\n    first.record(Failure::Violation(\
            Obligation::Bytes, \"a harness rule\"));\n}\npub(crate) fn run() {\n    harness();\n}\n\
            #[cfg(test)]\nmod inner {\n    fn t() { Failure::Violation(Obligation::Bytes, \"inner\"); }\n}\n",
        ),
    )];
    blank_unnamed(&mut added);
    let scanned = self::scan(&added);
    assert!(scanned.failures.is_empty(), "{:?}", scanned.failures);
    assert_eq!(scanned.rules, BTreeSet::from(["a harness rule".to_owned()]));
    let parent = Source::new(
        "net/world_tests/family/mod.rs",
        "fn raise(first: &FirstFailure, rule: &'static str) {\n    first.record(\
            Failure::Violation(Obligation::Bytes, rule));\n}\n"
            .into(),
    );
    let child = Source::new(
        "net/world_tests/family/child.rs",
        "fn g(first: &FirstFailure) {\n    super::raise(first, \"a child's rule\");\n}\n".into(),
    );
    let scanned = self::scan(&[parent, child]);
    assert!(scanned.failures.is_empty(), "{:?}", scanned.failures);
    assert!(
        scanned.rules.contains("a child's rule"),
        "{:?}",
        scanned.rules
    );
}

/// A test function's body opens at the first brace outside a literal, so a
/// brace inside the string of an attribute between `#[test]` and the
/// function is no body: the blanking ends at the function's own close and
/// the item after it stays.
#[test]
fn a_brace_in_a_test_attributes_string_opens_no_body() {
    for text in [
        "#[test]\n#[should_panic(expected = \"a list: [Item { field\")]\n\
            fn t() {\n    plant();\n}\nfn harness() {\n    \"kept\";\n}\n",
        "#[test]\n#[should_panic(expected = r#\"an \"Item {\" field\"#)]\n\
            fn t() {\n    plant();\n}\nfn harness() {\n    \"kept\";\n}\n",
    ] {
        let blanked = blank_source("fixture.rs", text);
        let kept = text.find("fn harness").unwrap();
        assert_eq!(&blanked[kept..], &text[kept..]);
        assert!(blanked[..kept].trim().is_empty(), "{blanked}");
    }
}

#[test]
fn a_raw_string_with_inner_quotes_leaves_no_test_body_behind() {
    for text in [
        r##"#[test]
fn t() {
    let digest = r#""k":""#;
    check(
        &json.replace(digest, r#""k":"0"#),
    );
}
fn harness() {}
"##,
        r##"#[test]
fn t() {
    /* r#" */
    let a = 1;
}
fn harness() {
    let b = r#"x"#;
}
const K: u8 = 0;
"##,
    ] {
        let open = text.find('{').unwrap();
        assert_eq!(close(text, open), text.find("\n}\n").unwrap() + 1, "{text}");
        let blanked = blank_source("fixture.rs", text);
        let kept = text.find("fn harness").unwrap();
        assert_eq!(&blanked[kept..], &text[kept..]);
        assert!(blanked[..kept].trim().is_empty(), "{blanked}");
    }
    let text = "let a = \"/*\";\n/* x\ny */ let b = r\"/*\";\n";
    assert_eq!(
        blank_source("<fixture>", text),
        "let a = \"/*\";\n    \n     let b = r\"/*\";\n"
    );
}

/// The scan reads a raw string as one literal. A raw string that ends in a
/// backslash ends at its own quote. One with `#` marks ends at the first
/// quote its full count of marks follows, whatever quotes and brackets it
/// holds. Raw byte and raw C strings follow the same delimiter rule. An
/// `r` inside an identifier, a literal's suffix, a lifetime's name or a
/// raw identifier belongs to that lexeme, and the quote after it opens an
/// ordinary string. A string that stays open fails the scan.
#[test]
fn a_raw_string_is_one_literal() {
    for (text, literals, closed) in [
        (r#"(r"a\", "b")"#, vec![(1, 5), (8, 10)], 11),
        (r##"f(r#"a ")" b"#, c)"##, vec![(2, 13)], 17),
        (r##"[br#"a"b"#, 0]"##, vec![(1, 9)], 13),
        (r#"(bar"\"", "z")"#, vec![(4, 7), (10, 12)], 13),
        (r###"f(r##"a "#)" b"##, c)"###, vec![(2, 16)], 20),
        (r##"(r#gen, r#"x"#)"##, vec![(8, 13)], 14),
        (r##"(r#"a \"#)"##, vec![(1, 8)], 9),
        (r#"r"a\" (x)"#, vec![(0, 4)], 8),
        (r#"(r"", x)"#, vec![(1, 3)], 7),
        (r#"(b"\"", x)"#, vec![(1, 5)], 9),
        (r#"(c"\"", x)"#, vec![(1, 5)], 9),
        (r##"(cr#"a"b"#, 0)"##, vec![(1, 9)], 13),
        (r#"(_r"\"", x)"#, vec![(3, 6)], 10),
        (r#"(0r"\"", x)"#, vec![(3, 6)], 10),
        (r#"(ér"\"", x)"#, vec![(4, 7)], 11),
        (r#"(abr"\"", x)"#, vec![(4, 7)], 11),
        (r#"('r"a\"b")"#, vec![(3, 8)], 9),
        (r##"(r#r"\"")"##, vec![(4, 7)], 8),
        (r#"("a"r"\"")"#, vec![(1, 4), (5, 8)], 9),
        (r#"("a"br"\"")"#, vec![(1, 5), (6, 9)], 10),
        (r##"(r#"a"#r"\"")"##, vec![(1, 7), (8, 11)], 12),
        (r#"(#r"\")"#, vec![(2, 5)], 6),
        (r##"("a"#r"\")"##, vec![(1, 3), (5, 8)], 9),
        (r##"("a"r#r"\")"##, vec![(1, 4), (6, 9)], 10),
        (r##"(cr#"a"r"b"#, 0)"##, vec![(1, 11)], 15),
        (r##"(/* r#" */ r#"x"#, y)"##, vec![(1, 9), (11, 16)], 20),
        (r#"(/* a /* b */ " */ x)"#, vec![(1, 17)], 20),
        (r#"("/*", x)"#, vec![(1, 4)], 8),
        (r##"("a"r"\""#r"\")"##, vec![(1, 4), (5, 8), (10, 13)], 14),
        (r###"(r##"a"##r"\"")"###, vec![(1, 9), (10, 13)], 14),
        (
            r##"(/* r#" */"a"#r"\")"##,
            vec![(1, 9), (10, 12), (14, 17)],
            18,
        ),
        (r##"(ar#r"\")"##, vec![(4, 7)], 8),
        (r#"(cr"a\", x)"#, vec![(1, 6)], 10),
        (r#"(/*/ x */)"#, vec![(1, 8)], 9),
        (r#"(/* /*/ */ */)"#, vec![(1, 12)], 13),
        (r###"f(r##"a "x# "b"##, c)"###, vec![(2, 16)], 20),
        (r#"('\"', '"', "x")"#, vec![(1, 4), (7, 9), (12, 14)], 15),
        (
            r##"(r#"a"#r#"b"#r"\" "c", '"')"##,
            vec![(1, 7), (9, 11), (13, 16), (18, 20), (23, 25)],
            26,
        ),
        (
            r##"(br#"a"#r"\"" '"')"##,
            vec![(1, 8), (9, 12), (14, 16)],
            17,
        ),
        (r##"('r#r"\" '"')"##, vec![(5, 10)], 12),
        (r#"(/* /* /* */ */ */)"#, vec![(1, 17)], 18),
        (r#"("", x)"#, vec![(1, 2)], 6),
        (r##"f("#bigint")"##, vec![(2, 10)], 11),
        ("(\u{2028}r\"a\\\", \"b\")", vec![(4, 8), (11, 13)], 14),
        (r#"('\'','"')"#, vec![(1, 4), (6, 8)], 9),
        (r#"('é','"')"#, vec![(1, 4), (6, 8)], 9),
        (r##"(r#r#r"\", x)"##, vec![(5, 8)], 12),
    ] {
        assert_eq!(passed(text), literals, "{text}");
        let open = text.find(['(', '[', '{']).unwrap();
        assert_eq!(close(text, open), closed, "{text}");
    }
    for (text, literals) in [
        ("b", vec![]),
        ("br", vec![]),
        ("cr", vec![]),
        ("r#", vec![]),
        ("x r", vec![]),
        (r#"/* r#""#, vec![(0, 5)]),
        (r#"r"a\""#, vec![(0, 4)]),
        (r##"r#"a\"#"##, vec![(0, 6)]),
        (r#"cr"a\""#, vec![(0, 5)]),
        (r#"x // r""#, vec![(2, 6)]),
    ] {
        assert_eq!(passed(text), literals, "{text}");
    }
    for marks in 1..=8 {
        let (full, short) = ("#".repeat(marks), "#".repeat(marks - 1));
        let text = format!("r{full}\"a \"{short} \"b\"{full}");
        assert_eq!(passed(&text), [(0, text.len() - 1)], "{text}");
        let suffixed = format!("{text}r\"\\\"\" '\"'");
        let (string, character) = (text.len() + 1, text.len() + 6);
        assert_eq!(
            passed(&suffixed),
            [
                (0, text.len()),
                (string, string + 3),
                (character, character + 2)
            ],
            "{suffixed}"
        );
    }
    for ahead in (0..0x3000).filter_map(char::from_u32) {
        let (text, at) = (format!("{ahead}r\"\""), ahead.len_utf8());
        let literal = match ahead {
            '"' => continue,
            'b' | 'c' => (0, 3),
            '_' | '\'' => (at + 1, at + 2),
            _ if ahead.is_ascii_digit() || unicode_ident::is_xid_start(ahead) => (at + 1, at + 2),
            _ => (at, at + 2),
        };
        assert_eq!(passed(&text), [literal], "{ahead:?}");
    }
    for open in [r##"(r#"a", "b")"##, r#"("a)"#] {
        assert_eq!(lexeme(open, 1), (Lexeme::Unclosed, open.len()), "{open}");
        let error = std::panic::catch_unwind(|| passed(open)).unwrap_err();
        assert_eq!(
            error.downcast_ref::<String>().unwrap(),
            "<fixture>: unclosed string at byte 1"
        );
    }
    let error = std::panic::catch_unwind(|| close("{ /* }", 0)).unwrap_err();
    assert_eq!(
        error.downcast_ref::<String>().unwrap(),
        "<fixture>: unclosed bracket at byte 0"
    );
    assert_eq!(close("{ /* } */ }", 0), 10);
    let groups = "\"a\"#r\"x\" ".repeat(64);
    let literals: Vec<_> = (0..64)
        .flat_map(|group| [(group * 9, group * 9 + 2), (group * 9 + 4, group * 9 + 7)])
        .collect();
    assert_eq!(passed(&groups), literals);
}

#[test]
fn a_larger_raw_delimiter_keeps_the_candidate_prefix_inside() {
    let replay = r###"(r##"a "#r"\") b"##, tail)"###;
    assert_eq!(passed(replay), [(1, 18)]);
    assert_eq!(close(replay, 0), 25);
    let source = Source::new("fixture.rs", replay.into());
    let candidate = replay.find("#r\"").unwrap() + 1;
    assert_eq!(source.code().index(candidate), None);
    assert_eq!(
        source.code().matches(candidate..replay.len(), ")").next(),
        Some(25)
    );
    let inner = Source::new("fixture.rs", "\"(\"".into());
    let error = std::panic::catch_unwind(|| inner.code().close(1)).unwrap_err();
    assert_eq!(
        error.downcast_ref::<String>().unwrap(),
        "fixture.rs: no opening bracket at byte 1"
    );
}

#[test]
fn test_blanking_ignores_a_marker_inside_a_raw_string() {
    let text = r##"const NOTE: &str = r#"
#[test]
"#;
#[test]
fn actual() {}
fn harness() {}
"##;
    let expected =
        "const NOTE: &str = r#\"\n#[test]\n\"#;\n       \n              \nfn harness() {}\n";
    assert_eq!(blank_source("fixture.rs", text), expected);
}

#[test]
fn catalog_searches_ignore_sinks_aliases_and_helpers_inside_literals() {
    let text = r##"fn record(rule: &str) { Failure::Violation(Obligation::Bytes, rule); }
fn caller() {
    let note = r#"Failure::Violation(Obligation::Bytes, "decoy sink")
Violation { rule: "decoy field" }
use super::Failure as F;
take(record)
record("decoy caller")"#;
    hold!(r#"Violation"# { rule: () });
    record("actual rule");
}
"##;
    let scan = scan(&[Source::new("fixture.rs", text.into())]);
    assert_eq!(scan.failures, Vec::<String>::new());
    assert_eq!(scan.rules, BTreeSet::from(["actual rule".into()]));
    let text = "fn caller() { Failure::Violation\u{200e}(Obligation::Bytes, \"real\"); }";
    let scan = self::scan(&[Source::new("fixture.rs", text.into())]);
    assert!(scan.failures.is_empty(), "{:?}", scan.failures);
    assert_eq!(scan.rules, BTreeSet::from(["real".into()]));
}

#[test]
fn searches_use_whole_code_words_and_opaque_literal_starts() {
    let text = r##"record prefixrecord record_tail "record" r#"record"# record"##;
    let source = Source::new("fixture.rs", text.into());
    let code = source.code();
    let final_word = text.len() - "record".len();
    assert_eq!(
        code.matches(0..text.len(), "record").collect::<Vec<_>>(),
        [0, final_word]
    );
    assert_eq!(
        code.words("record").collect::<Vec<_>>(),
        [0..6, final_word..text.len()]
    );
    assert_eq!(code.matches(0..text.len(), "\"record\"").next(), None);
    assert_eq!(code.matches(0..text.len(), "r#\"record\"#").next(), None);
}

#[test]
fn a_path_attribute_inside_a_literal_does_not_reparent_a_module() {
    let parent = Source::new(
        "parent.rs",
        r##"#[path = "child.rs"]
mod real;
const NOTE: &str = r#"#[path = "child.rs"] mod decoy;"#;
"##
        .into(),
    );
    let child = Source::new("child.rs", String::new());
    assert_eq!(modules(&[parent, child])["child.rs"], "parent/real/");
}

#[test]
fn path_attributes_follow_the_item_through_other_attributes() {
    for text in [
        r#"#[path = r"child.rs"] mod r#real;"#,
        "#[path = \"child.rs\"]\n#[doc = stringify!(mod decoy)]\npub(crate) mod real;",
        "# [path = \"child.rs\"]\n# [doc = \"text\"] pub mod r#real;",
        "fn run() { pass({ #[path = \"child.rs\"] mod real; }); }",
    ] {
        let parent = Source::new("parent.rs", text.into());
        let child = Source::new("child.rs", String::new());
        assert_eq!(
            modules(&[parent, child])["child.rs"],
            "parent/real/",
            "{text}"
        );
    }
}

#[test]
fn a_cyclic_path_module_chain_reports_the_source() {
    let sources = [
        Source::new("a.rs", r#"#[path = r"b.rs"] mod b;"#.into()),
        Source::new("b.rs", r#"#[path = "a.rs"] mod a;"#.into()),
    ];
    let error = std::panic::catch_unwind(|| modules(&sources)).unwrap_err();
    assert_eq!(
        error.downcast_ref::<String>().unwrap(),
        "a.rs: cycle in path module declarations"
    );
}

#[test]
fn only_attached_path_attributes_supply_module_edges() {
    let child = "pub fn run() { super::send(\"child rule\"); }";
    let owner = "#[allow(dead_code)] #[path = \"child.rs\"] mod real;\nfn send(rule: &str) { Failure::Violation(0, rule); }";
    for other in [
        "#[cfg(any())] #[path = \"child.rs\"] mod decoy;",
        "#[path = r\"child.rs\"] #[cfg(any())] mod decoy;",
        "#[path = \"child.rs\"] pub fn hold() {} mod decoy;",
        "#[cfg_attr(test, doc = \"path = decoy\")] mod decoy;",
        "#[cfg_attr(any(), path = \"child.rs\")] mod decoy;",
    ] {
        for reversed in [false, true] {
            let mut sources = [
                Source::new("parent.rs", owner.into()),
                Source::new("child.rs", child.into()),
                Source::new("z.rs", other.into()),
            ];
            if reversed {
                sources.reverse();
            }
            assert_eq!(modules(&sources)["child.rs"], "parent/real/", "{other}");
            blank_unnamed(&mut sources);
            let scan = scan(&sources);
            assert_eq!(scan.rules, [String::from("child rule")].into(), "{other}");
            assert!(scan.failures.is_empty(), "{other}: {:?}", scan.failures);
        }
    }
}

#[test]
fn an_unresolved_or_conflicting_module_path_is_diagnosed() {
    let message = |sources: &[Source]| {
        *std::panic::catch_unwind(|| modules(sources))
            .unwrap_err()
            .downcast::<String>()
            .unwrap()
    };
    let child = "pub fn run() { super::send(\"child rule\"); }";
    for path in [
        "#[cfg_attr(test, path = \"child.rs\")]",
        "#[cfg_attr(test, path = \"child.rs\") \u{200e}]",
        "#[cfg_attr(test, cfg_attr(unix, path = \"child.rs\"))]",
    ] {
        let parent =
            format!("{path} mod real;\nfn send(rule: &str) {{ Failure::Violation(0, rule); }}");
        let sources = [
            Source::new("parent.rs", parent),
            Source::new("child.rs", child.into()),
        ];
        assert_eq!(
            message(&sources),
            "parent.rs: conditional path for module real"
        );
    }
    for (value, diagnostic) in [
        ("\"child.rs\"suffix", "expected a complete"),
        ("concat!(\"child.rs\")", "expected a complete"),
        ("b\"child.rs\"", "invalid"),
    ] {
        let text = format!("#[path = {value}] mod real;");
        let found = message(&[Source::new("parent.rs", text)]);
        assert!(
            found.starts_with(&format!("parent.rs: {diagnostic} path literal at byte 9")),
            "{found}"
        );
    }
    let parent = Source::new("parent.rs", "#[path = \"child.rs\"] mod real;".into());
    let other = Source::new("z.rs", "#[path = r\"child.rs\"] mod other;".into());
    let mut sources = [parent, other];
    for _ in 0..2 {
        assert!(message(&sources).contains("child.rs: conflicting path module owners"));
        sources.swap(0, 1);
    }
}

#[test]
fn function_search_uses_code_outside_literals() {
    let text = r##"const NOTE: &str = r#"fn check() { "decoy" }"#;
fn check(rule: &str) {
    let note = r#"fn decoy(rule: &str) {"#;
    Failure::Violation(Obligation::Bytes, rule);
}
"##;
    let source = Source::new("fixture.rs", text.into());
    let code = source.code();
    let (open, body) = body_of(code, "check").unwrap();
    assert_eq!(open, text.find("{\n    let note").unwrap());
    assert_eq!(body, &text[open..text.len() - 1]);
    let pos = text.find("Failure::Violation").unwrap();
    let (name, params, _, _, _) = enclosing(code, pos).unwrap();
    assert_eq!(
        (name.as_str(), params.as_slice()),
        ("check", &["rule".to_owned()][..])
    );
}

#[test]
fn suffixed_rule_arguments_and_constant_values_decode_without_suffixes() {
    let text = r#"const SAVED: &str = "stored\\nvalue"suffix;
fn check() {
    Failure::Violation(Obligation::Bytes, "inline\\nvalue"suffix);
    Failure::Violation(Obligation::Bytes, SAVED);
}
"#;
    let source = Source::new("fixture.rs", text.into());
    assert_eq!(
        catalog_constants_in(source.code()),
        [("SAVED".into(), "stored\\nvalue".into())]
    );
    let scanned = scan(&[source]);
    assert_eq!(scanned.failures, Vec::<String>::new());
    assert_eq!(
        scanned.rules,
        BTreeSet::from(["inline\\nvalue".into(), "stored\\nvalue".into()])
    );
}

#[test]
fn raw_names_and_unicode_helpers_resolve_whole_words() {
    let text = r#"fn r#raise(itself: u32, rule: &str) {
    r#Failure::r#Violation(0, rule);
}
fn call() {
    raise(0, "plain helper");
    r#raise(0, "raw helper");
    r#Violation { rule: "struct rule" };
    Violation { r#rule: "raw field" };
    Failure::Violation(0, "plain tuple");
    let café = |first: (u32, u32), rule: &str| Failure::Violation(first, rule);
    café ((0, 1), "unicode helper");
    café_extra((0, 1), "other call");
    let typed: fn(&str) = |rule| Failure::Violation(0, rule);
    typed("typed helper");
    let b = |rule| Failure::Violation(0, rule);
    b("single-letter helper");
    let note = (b'x', b"Failure::Violation", c"r#raise");
}
use super::r#Failure as F;"#;
    let scanned = scan(&[Source::new("fixture.rs", text.into())]);
    assert_eq!(
        scanned.rules,
        [
            "plain helper",
            "raw helper",
            "struct rule",
            "raw field",
            "plain tuple",
            "unicode helper",
            "typed helper",
            "single-letter helper"
        ]
        .map(String::from)
        .into()
    );
    assert_eq!(
        scanned.failures,
        ["fixture.rs:19: imports or renames Failure's variants"]
    );
    let catalog = Source::new("catalog.rs", "const r#SAVED: &str = \"value\";".into());
    let rows = catalog_constants_in(catalog.code());
    assert_eq!(rows, [("SAVED".into(), "value".into())]);
    for text in ["check(SAVED)", "check(r#SAVED)"] {
        let source = Source::new("fixture.rs", text.into());
        assert!(raises_by_name(source.code(), &rows[0].0));
    }
    let ending = Source::new("fixture.rs", "r#Expect::r#Violation(0, SAVED)".into());
    assert!(!raises_by_name(ending.code(), &rows[0].0));
}

#[test]
fn only_complete_ordinary_string_tokens_match_a_quoted_spelling() {
    for (text, found) in [
        (r#"("other", ", ")"#, true),
        (r#"("other", "different")"#, false),
        (r##"r#"before ", " after"#"##, false),
        (r#"b", ""#, false),
        (r#"c", ""#, false),
        (r#"", "suffix"#, true),
    ] {
        let source = Source::new("fixture.rs", text.into());
        assert_eq!(source.code().contains_cooked(r#"", ""#), found, "{text}");
    }
}

#[test]
fn source_syntax_accepts_rust_pattern_whitespace() {
    for mark in ['\u{200e}', '\u{200f}'] {
        let text = format!(
            "fn f() {{ Failure::Violation(0,{mark}\"tuple\"); Violation {{{mark}rule:{mark}\"struct\"}}; match x {{ Failure::Violation(0, \"pattern\"){mark}=> (), _ => (), }} }}"
        );
        let scanned = scan(&[Source::new("fixture.rs", text)]);
        assert_eq!(scanned.rules, ["tuple", "struct"].map(String::from).into());
        assert!(scanned.failures.is_empty(), "{:?}", scanned.failures);
        let text = format!("/* lead */{mark}#[test]\npub fn discard() {{}}\npub fn keep() {{}}");
        let kept = text.find("pub fn keep").unwrap();
        let blanked = blank_source("fixture.rs", &text);
        assert!(!blanked.contains("discard"));
        assert_eq!(&blanked[kept..], &text[kept..]);
        for (text, raises) in [
            (format!("use{mark}super::SAVED;"), false),
            (format!("use{mark}super::SAVED{mark}as{mark}OTHER;"), true),
            (format!("use{mark}super::SAVED{mark}asset;"), false),
            (format!("user{mark}super::SAVED;"), true),
        ] {
            let source = Source::new("fixture.rs", text);
            assert_eq!(
                raises_by_name(source.code(), "SAVED"),
                raises,
                "{}",
                source.text
            );
        }
    }
}

#[test]
fn raw_rule_fields_follow_the_same_resolution_as_plain_fields() {
    let text = r#"fn forward(r#rule: &str) { Violation { r#rule }; }
fn caller() {
    forward("shorthand rule");
    Violation { r#rule: "named rule" };
    r#Violation { r#rule: pick() };
}"#;
    let scan = scan(&[Source::new("fixture.rs", text.into())]);
    assert_eq!(
        scan.rules,
        ["shorthand rule", "named rule"].map(String::from).into()
    );
    assert_eq!(
        scan.failures,
        ["fixture.rs:5: \" pick()\": unsupported expression"]
    );
}

#[test]
fn visible_helpers_stay_visible_after_pattern_whitespace() {
    for mark in ['\u{200e}', '\u{200f}'] {
        for (separator, line) in [(" ", 1), ("\n", 2)] {
            let text = format!(
                "{mark}pub(crate){separator}fn forward(rule: &str) {{ Failure::Violation(0, rule); }}"
            );
            let scan = scan(&[Source::new("fixture.rs", text.clone())]);
            assert_eq!(scan.helpers, BTreeSet::new(), "{text}");
            assert_eq!(
                scan.failures,
                [format!(
                    "fixture.rs:{line}: \"rule\": forward is a visible helper, whose callers outside its module go unscanned"
                )]
            );
        }
    }
    let text = "pub fn unrelated() {} fn forward(rule: &str) { Failure::Violation(0, rule); } fn caller() { forward(\"private rule\"); }";
    let scan = scan(&[Source::new("fixture.rs", text.into())]);
    assert_eq!(scan.rules, [String::from("private rule")].into());
    assert!(scan.failures.is_empty(), "{:?}", scan.failures);
}

#[test]
fn visibility_survives_function_qualifiers() {
    for qualifier in ["async", "const", "unsafe", "extern \"C\""] {
        for public in ["pub", "pub(crate)"] {
            let text = format!(
                "{public} {qualifier} fn forward(rule: &str) {{ Failure::Violation(0, rule); }}"
            );
            let scan = scan(&[Source::new("fixture.rs", text)]);
            assert_eq!(scan.helpers, BTreeSet::new());
            assert_eq!(
                scan.failures,
                [
                    "fixture.rs:1: \"rule\": forward is a visible helper, whose callers outside its module go unscanned"
                ]
            );
        }
    }
    let text = "unsafe extern \"C\" fn forward(rule: &str) { Failure::Violation(0, rule); } fn caller() { forward(\"private\"); }";
    let scan = scan(&[Source::new("fixture.rs", text.into())]);
    assert_eq!(scan.rules, [String::from("private")].into());
    assert!(scan.failures.is_empty(), "{:?}", scan.failures);
}

#[test]
fn multiline_visible_helpers_survive_pruning() {
    let make = |path, text| Source::new(path, blank_source(path, text));
    let mut sources = [
        make(
            "owner.rs",
            "pub(crate)\nfn send(rule: &str) { Failure::Violation(0, rule); }",
        ),
        make(
            "caller.rs",
            "pub fn run() { super::owner::send(\"rule\"); }",
        ),
    ];
    blank_unnamed(&mut sources);
    let scan = scan(&sources);
    assert_eq!(scan.helpers, BTreeSet::new());
    assert_eq!(
        scan.failures,
        [
            "owner.rs:2: \"rule\": send is a visible helper, whose callers outside its module go unscanned"
        ]
    );
}

#[test]
fn reference_constants_exclude_const_parameters_and_follow_lifetimes() {
    let text = "hold!(\"marker\"const SAVED: &str = \"decoy\";);\nfn buffer<const SAVED: usize>() {}\nconst r#SAVED:\u{200e}&'static\u{200f}str = \"constant rule\";\nfn caller() { Failure::Violation(0, SAVED); }";
    let source = Source::new("fixture.rs", text.into());
    assert_eq!(
        catalog_constants_in(source.code()),
        [("SAVED".into(), "constant rule".into())]
    );
    let scan = scan(&[source]);
    assert_eq!(scan.rules, [String::from("constant rule")].into());
    assert!(scan.failures.is_empty(), "{:?}", scan.failures);
}

#[test]
fn a_rule_constant_can_use_a_type_alias() {
    let supporting = Source::new("types.rs", "pub type Rule = &'static str;".into());
    let text = "use crate::types::Rule as Label;\nconst RULE_TEXT: Label = \"alias rule\";\nfn buffer<const N: usize, #[allow(unused)] const RULE_TEXT: usize>() {}\nfn caller() { Failure::Violation(0, RULE_TEXT); }";
    let source = Source::new("fixture.rs", text.into());
    assert_eq!(
        catalog_constants_in(source.code()),
        [("RULE_TEXT".into(), "alias rule".into())]
    );
    let scan = scan(&[source, supporting]);
    assert_eq!(scan.rules, [String::from("alias rule")].into());
    assert!(scan.failures.is_empty(), "{:?}", scan.failures);
}

#[test]
fn const_items_follow_inner_attributes() {
    for src in [
        "#![allow(dead_code)]\nconst RULE_TEXT: &str = \"local\";\nfn caller() { Failure::Violation(0, RULE_TEXT); }",
        "fn note() { let _ = stringify!(const RULE_TEXT: &str = \"decoy\";); }\n#[doc = stringify!(const RULE_TEXT: &str = \"attribute\";)]\nconst RULE_TEXT: &str = \"local\";\nfn caller() { Failure::Violation(0, RULE_TEXT); }",
        "mod sub { #![allow(dead_code)] const RULE_TEXT: &str = \"local\"; fn caller() { Failure::Violation(0, RULE_TEXT); } }",
        "fn caller() { #![allow(dead_code)] const RULE_TEXT: &str = \"local\"; Failure::Violation(0, RULE_TEXT); }",
    ] {
        let local = Source::new("fixture.rs", src.into());
        let remote = Source::new("remote.rs", "const RULE_TEXT: &str = \"remote\";".into());
        assert_eq!(
            catalog_constants_in(local.code()),
            [("RULE_TEXT".into(), "local".into())]
        );
        let scan = scan(&[local, remote]);
        assert_eq!(scan.rules, [String::from("local")].into());
        assert!(scan.failures.is_empty(), "{:?}", scan.failures);
    }
}

#[test]
fn constant_assignment_follows_the_whole_type() {
    let head = "const RULE_TEXT: <T as Label<{ let _ = \"decoy\"; 0 }>>::Rule";
    for (value, rule) in [("\"actual\"", Some("actual")), ("pick()", None)] {
        let local = Source::new(
            "fixture.rs",
            format!("{head} = {value};\nfn caller() {{ Failure::Violation(0, RULE_TEXT); }}"),
        );
        let remote = Source::new("remote.rs", "const RULE_TEXT: &str = \"remote\";".into());
        let rows = catalog_constants_in(local.code());
        assert_eq!(
            rows,
            rule.map(|r| ("RULE_TEXT".into(), r.to_owned()))
                .into_iter()
                .collect::<Vec<_>>()
        );
        let history = Source::new(
            "net/world_tests/histories/fixture.rs",
            "fn caller() { Failure::Violation(0, RULE_TEXT); }".into(),
        );
        assert_eq!(
            history_written(&[history], &["actual"], &rows),
            rule.into_iter().collect::<Vec<_>>()
        );
        let scan = scan(&[local, remote]);
        assert_eq!(scan.rules, rule.map(String::from).into_iter().collect());
        if rule.is_some() {
            assert!(scan.failures.is_empty(), "{:?}", scan.failures);
        } else {
            assert_eq!(
                scan.failures,
                ["fixture.rs:2: \"RULE_TEXT\": unsupported initializer for RULE_TEXT"]
            );
        }
    }
}

#[test]
fn an_unsupported_alias_typed_constant_shadows_a_remote_literal() {
    let local = Source::new(
        "fixture.rs",
        "type Rule = &'static str;\nconst RULE_TEXT: Rule = pick();\nfn caller() { Failure::Violation(0, RULE_TEXT); }".into(),
    );
    let remote = Source::new(
        "remote.rs",
        "const RULE_TEXT: &str = \"remote rule\";".into(),
    );
    let scan = scan(&[local, remote]);
    assert!(scan.rules.is_empty(), "{:?}", scan.rules);
    assert_eq!(
        scan.failures,
        ["fixture.rs:3: \"RULE_TEXT\": unsupported initializer for RULE_TEXT"]
    );
}

#[test]
fn a_constant_header_inside_a_macro_or_an_attribute_blocks_the_remote_fallback() {
    let sink = "fn caller() { Failure::Violation(0, RULE_TEXT); }";
    let remote = "const RULE_TEXT: &str = \"remote\";";
    for hidden in [
        "wrap! { const RULE_TEXT: &str = \"hidden\"; }",
        "macro_rules! declare { () => { const RULE_TEXT: &str = \"hidden\"; }; }",
        "#[doc = stringify!(const RULE_TEXT: &str = \"hidden\";)] fn note() {}",
    ] {
        let own = [
            ("fixture.rs", format!("{hidden}\n{sink}")),
            ("remote.rs", remote.into()),
        ];
        let third = [
            ("fixture.rs", format!("\n{sink}")),
            ("remote.rs", remote.into()),
            ("z.rs", hidden.into()),
        ];
        for files in [&own[..], &third[..]] {
            for reversed in [false, true] {
                let mut sources: Vec<_> = files
                    .iter()
                    .map(|(path, text)| Source::new(path, text.clone()))
                    .collect();
                if reversed {
                    sources.reverse();
                }
                let scan = scan(&sources);
                assert!(scan.rules.is_empty(), "{hidden}: {:?}", scan.rules);
                assert_eq!(
                    scan.failures,
                    [
                        "fixture.rs:2: \"RULE_TEXT\": RULE_TEXT is declared inside a macro or an attribute"
                    ],
                    "{hidden}"
                );
            }
        }
        let declared = format!("const RULE_TEXT: &str = \"own\";\n{sink}");
        let scan = scan(&[
            Source::new("z.rs", hidden.into()),
            Source::new("fixture.rs", declared),
        ]);
        assert_eq!(scan.rules, [String::from("own")].into(), "{hidden}");
        assert!(scan.failures.is_empty(), "{hidden}: {:?}", scan.failures);
    }
}

#[test]
fn a_path_attribute_inside_a_macro_or_an_attribute_is_diagnosed() {
    let child = "pub fn run() { super::send(\"child rule\"); }";
    let send = "fn send(rule: &str) { Failure::Violation(0, rule); }";
    let message = |sources: &[Source]| {
        *std::panic::catch_unwind(|| modules(sources))
            .unwrap_err()
            .downcast::<String>()
            .unwrap()
    };
    for hidden in [
        "wrap! { #[path = \"child.rs\"] mod real; }",
        "macro_rules! declare { () => { #[path = \"child.rs\"] mod real; }; }",
        "const NOTE: &str = stringify!(#[path = r\"child.rs\"] mod real;);",
        "#[doc = stringify!(#[path = r\"child.rs\"] mod real;)] pub fn hold() {}",
    ] {
        let sources = [
            Source::new("parent.rs", format!("{hidden}\n{send}")),
            Source::new("child.rs", child.into()),
        ];
        assert_eq!(
            message(&sources),
            "parent.rs: path attribute for module real inside a macro or an attribute",
            "{hidden}"
        );
        let owner = format!("#[path = \"child.rs\"] mod real;\n{send}");
        let mut sources = [
            Source::new("parent.rs", owner),
            Source::new("child.rs", child.into()),
            Source::new("z.rs", hidden.into()),
        ];
        for _ in 0..2 {
            assert_eq!(
                message(&sources),
                "z.rs: path attribute for module real inside a macro or an attribute",
                "{hidden}"
            );
            sources.reverse();
        }
    }
}

#[test]
fn constant_uses_respect_raw_names() {
    for (text, raises) in [
        ("check(r#K_RULE);", true),
        ("use super::r#K_RULE as RENAMED;", true),
        ("use super::r#K_RULE;", false),
        ("Expect::Violation(obligation, r#K_RULE)", false),
    ] {
        let source = Source::new("fixture.rs", text.into());
        assert_eq!(raises_by_name(source.code(), "K_RULE"), raises, "{text}");
    }
}

#[test]
fn declared_endings_and_imports_begin_at_code_boundaries() {
    for (text, raises) in [
        ("OtherExpect::Violation(obligation, K_RULE)", true),
        ("let saved = élK_RULE;", false),
        ("let saved = a\u{301}K_RULE;", false),
        ("let saved = K_RULE\u{301};", false),
    ] {
        let source = Source::new("fixture.rs", text.into());
        assert_eq!(raises_by_name(source.code(), "K_RULE"), raises, "{text}");
    }
}

#[test]
fn declared_endings_and_imports_inside_literals_do_not_exempt_code() {
    for text in [
        "let note = r#\"Expect::Violation(\"#; check(K_RULE);",
        "let note = r#\"\nuse K_RULE\"#; check(K_RULE);",
    ] {
        let source = Source::new("fixture.rs", text.into());
        assert!(raises_by_name(source.code(), "K_RULE"), "{text}");
    }
}

#[test]
fn bindings_and_closures_inside_literals_do_not_shadow_rule_parameters() {
    let text = r##"fn check(rule: &str) {
    let note = r#"let rule = match pick() { _ => "decoy" }; ignored = |rule| {"#;
    Failure::Violation(Obligation::Bytes, rule);
}
fn caller() { check("actual rule"); }
"##;
    let source = Source::new("fixture.rs", text.into());
    let scanned = scan(&[source]);
    assert!(scanned.failures.is_empty(), "{:?}", scanned.failures);
    assert_eq!(scanned.rules, BTreeSet::from(["actual rule".into()]));
}

#[test]
fn rule_literals_decode_rust_escapes_at_each_site() {
    let source = |path, text: &str| Source::new(path, text.into());
    let parent = source("parent.rs", r#"#[path = "\x61.rs"] mod r#type;"#);
    let paths = modules(&[parent, source("a.rs", ""), source("x61.rs", "")]);
    assert_eq!(paths["a.rs"], "parent/type/");
    assert_eq!(paths["x61.rs"], "x61/");
    let text = r#"const SAVED: &str = "a\t\u{62}";
fn caller() { Failure::Violation(0, "c\r\x64"); Failure::Violation(0, SAVED); }"#;
    let fixture = source("fixture.rs", text);
    assert_eq!(
        catalog_constants_in(fixture.code()),
        [("SAVED".into(), "a\tb".into())]
    );
    let scanned = scan(&[fixture]);
    assert_eq!(scanned.rules, ["a\tb", "c\rd"].map(String::from).into());
    assert!(scanned.failures.is_empty(), "{:?}", scanned.failures);
}

#[test]
fn unsupported_selected_constant_cannot_credit_a_prefix_or_another_file() {
    let source = |path, text: &str| Source::new(path, text.into());
    for initializer in [r#"r"raw local""#, r#""prefix".split_at(3).0"#] {
        let local = format!(
            "const SAVED: &str = {initializer};\nfn caller() {{ Failure::Violation(0, SAVED); }}"
        );
        let own = source("fixture.rs", &local);
        let error = std::panic::catch_unwind(|| catalog_constants_in(own.code())).unwrap_err();
        assert_eq!(
            error.downcast_ref::<String>().unwrap(),
            "fixture.rs: unsupported initializer for SAVED at byte 19"
        );
        let scanned = scan(&[
            own,
            source("other.rs", "const SAVED: &str = \"elsewhere\";"),
        ]);
        assert!(scanned.rules.is_empty());
        assert_eq!(
            scanned.failures,
            ["fixture.rs:2: \"SAVED\": unsupported initializer for SAVED"]
        );
    }
    let scanned = scan(&[
        source(
            "fixture.rs",
            "fn caller() { Failure::Violation(0, SAVED); }",
        ),
        source("other.rs", "const SAVED: &str = \"elsewhere\";"),
    ]);
    assert_eq!(scanned.rules, [String::from("elsewhere")].into());
    assert!(scanned.failures.is_empty(), "{:?}", scanned.failures);
}

#[test]
fn attributes_preserve_impl_methods_and_inline_modules_prune_private_items() {
    let text = r#"#[doc = stringify!(mod)] impl Drop for Guard {
    fn drop(&mut self) { Failure::Violation(0, "method rule"); }
}
#[cfg(test)] pub(crate) mod r#type {
    fn unused() { Failure::Violation(0, "pruned rule"); }
}"#;
    let mut sources = [Source::new("fixture.rs", text.into())];
    let items = items(sources[0].code());
    let start = text.find("fn unused").unwrap();
    let end = text.rfind('}').unwrap() - 2;
    assert_eq!(items, [("unused".into(), start..=end)]);
    blank_unnamed(&mut sources);
    let scanned = scan(&sources);
    assert_eq!(scanned.rules, [String::from("method rule")].into());
    assert!(scanned.failures.is_empty(), "{:?}", scanned.failures);
}

#[test]
fn raw_prefixes_do_not_keep_an_unreferenced_private_item() {
    for (note, expected) in [
        ("", None),
        ("let note = \"r\";", Some("private rule")),
        ("r#r();", Some("private rule")),
        ("let note = \"suffix\"r;", Some("private rule")),
    ] {
        let text = format!(
            "fn r() {{ Failure::Violation(0, \"private rule\"); }}\npub fn caller() {{ let r#other = 0; {note} }}"
        );
        let mut sources = [Source::new("fixture.rs", text)];
        blank_unnamed(&mut sources);
        let scan = scan(&sources);
        assert_eq!(scan.rules, expected.map(String::from).into_iter().collect());
        assert!(scan.failures.is_empty(), "{:?}", scan.failures);
    }
}

#[test]
fn literal_and_lifetime_markers_do_not_keep_private_items() {
    for (name, token) in [
        ("r", r#"r"text""#),
        ("r", r##"r#"text"#"##),
        ("r", "'r#name"),
        ("b", r#"b"text""#),
        ("b", "b'x'"),
        ("c", r#"c"text""#),
        ("br", r#"br"text""#),
        ("cr", r#"cr"text""#),
    ] {
        let text = format!(
            "fn {name}() {{ Failure::Violation(0, \"fixture rule\"); }}\npub fn control() {{ quote!({token}); }}"
        );
        let mut sources = [Source::new("fixture.rs", text)];
        blank_unnamed(&mut sources);
        let scan = scan(&sources);
        assert_eq!(scan.rules, BTreeSet::new(), "{token}");
        assert!(scan.failures.is_empty(), "{:?}", scan.failures);
    }
}

#[test]
fn helper_calls_distinguish_generic_arguments_from_argument_commas() {
    let text = r#"fn free<T>(rule: &str) { Failure::Violation(0, rule); }
fn caller(rule: &str) {
    let mut record = |first: (u32, u32), rule: &str| Failure::Violation(first, rule);
    let ref note = |rule: &str| Failure::Violation(0, rule);
    record(select::<A, B>(), "closure rule");
    note("reference closure rule");
    free::<u8>("unresolved rule");
}
fn invoke() { caller("enclosing rule"); }"#;
    let scan = scan(&[Source::new("fixture.rs", text.into())]);
    assert_eq!(
        scan.rules,
        ["closure rule", "reference closure rule"]
            .map(String::from)
            .into()
    );
    assert_eq!(
        scan.failures,
        ["fixture.rs:7: free uses explicit generic arguments"]
    );
}

#[test]
fn qualified_generic_paths_keep_the_rule_argument_slot() {
    let text = r#"fn emit(first: usize, second: &str, rule: &str) { Failure::Violation(0, rule); }
fn caller() {
    emit(<T as Kind<A, B>>::FIRST, "decoy", "qualified");
    emit(&<T as Kind<A, B>>::FIRST, "decoy", "borrowed");
    emit(-<T as Kind<A, B>>::FIRST, "decoy", "negated");
    emit(left < right, "decoy", "comparison");
    Failure::Violation(<T as Kind<A, B>>::FIRST, "direct");
}"#;
    let scan = scan(&[Source::new("fixture.rs", text.into())]);
    assert_eq!(
        scan.rules,
        ["qualified", "borrowed", "negated", "comparison", "direct"]
            .map(String::from)
            .into()
    );
    assert!(scan.failures.is_empty(), "{:?}", scan.failures);
}

#[test]
fn a_range_operand_preserves_the_free_helper_call_kind() {
    let text = r#"fn emit<T>(rule: &str) -> usize { Failure::Violation(0, rule); 0 }
fn caller() {
    let _ = ..emit("range");
    let _ = ..=emit("inclusive");
    let _ = ..emit::<T>("unresolved");
}"#;
    let scan = scan(&[Source::new("fixture.rs", text.into())]);
    assert_eq!(scan.rules, ["range", "inclusive"].map(String::from).into());
    assert_eq!(
        scan.failures,
        ["fixture.rs:5: emit uses explicit generic arguments"]
    );
}

#[test]
fn closure_parameters_and_enclosing_bindings_follow_lexical_order() {
    for binding in ["call", "call @ _", "ref call @ _", "mut call"] {
        for mode in ["", "move "] {
            let text = format!(
                r#"fn caller(rule: &str) {{
    let rule = match choose {{ _ => "outer local" }};
    let {binding} = {mode}|rule: &str| Failure::Violation(0, rule);
    call("closure call");
}}
fn other() {{ caller("function call"); }}"#
            );
            let scan = scan(&[Source::new("fixture.rs", text)]);
            assert_eq!(
                scan.rules,
                [String::from("closure call")].into(),
                "{binding} {mode}"
            );
            assert!(scan.failures.is_empty(), "{:?}", scan.failures);
        }
    }
    for binding in ["mut rule", "ref rule"] {
        let text = format!(
            r#"fn caller() {{
    let {binding} = match choose {{ _ => "outer local" }};
    let call = |rule: &str| Failure::Violation(0, rule);
    call("closure call");
}}"#
        );
        let scan = scan(&[Source::new("fixture.rs", text)]);
        assert_eq!(
            scan.rules,
            [String::from("closure call")].into(),
            "{binding}"
        );
        assert_eq!(
            scan.helpers,
            [("fixture/".into(), "call".into(), 0, false)].into()
        );
        assert!(scan.failures.is_empty(), "{:?}", scan.failures);
    }
    let text = r#"fn caller() {
    let call = |rule: &str| {
        let ref rule = match choose { _ => "inner local" };
        Failure::Violation(0, rule);
    };
    call("closure call");
}"#;
    let scan = scan(&[Source::new("fixture.rs", text.into())]);
    assert_eq!(scan.rules, [String::from("inner local")].into());
    assert!(scan.failures.is_empty(), "{:?}", scan.failures);
}

#[test]
fn the_initializer_uses_the_previous_binding() {
    let text = r#"fn caller(rule: &str) {
    let rule = match choose { _ => { Failure::Violation(0, rule); "initializer" } };
    Failure::Violation(0, rule);
}
fn other() { caller("argument"); }"#;
    let scan = scan(&[Source::new("fixture.rs", text.into())]);
    assert_eq!(
        scan.rules,
        ["argument", "initializer"].map(String::from).into()
    );
    assert!(scan.failures.is_empty(), "{:?}", scan.failures);
}

#[test]
fn qualified_method_calls_report_the_unresolved_site() {
    let text = r#"impl Checker {
    fn record(&self, rule: &str) { Failure::Violation(0, rule); }
    fn check(&self) { Self::record(self, "qualified self"); }
}
fn caller(checker: &Checker) {
    Checker::record(checker, "qualified type");
    checker.record("dot call");
}"#;
    let scanned = scan(&[Source::new("fixture.rs", text.into())]);
    assert_eq!(scanned.rules, [String::from("dot call")].into());
    assert_eq!(
        scanned.failures,
        [
            "fixture.rs:3: record used other than as a call",
            "fixture.rs:6: record used other than as a call"
        ]
    );
}

#[test]
fn function_signatures_ignore_nested_array_semicolons() {
    let text = "trait Shape { fn f() -> [u8; 4]; }\nfn f<T: AsRef<[u8; 4]>>(first: [u8; 4], rule: &str) -> [u8; 4] { Failure::Violation(0, rule); [0; 4] }";
    let source = Source::new("fixture.rs", text.into());
    let sink = text.find("Failure").unwrap();
    let (name, params, method, _, body) = enclosing(source.code(), sink).unwrap();
    assert_eq!(
        (name.as_str(), params, method),
        ("f", vec!["first".to_owned(), "rule".to_owned()], false)
    );
    assert_eq!(
        body_of(source.code(), "f"),
        Some((body, "{ Failure::Violation(0, rule); [0; 4] }"))
    );
    let declaration = Source::new(
        "fixture.rs",
        "trait Shape { fn f() -> [u8; 4]; } fn other() {}".into(),
    );
    assert_eq!(body_of(declaration.code(), "f"), None);
}

#[test]
fn branches_and_arms_skip_literal_braces() {
    let text = r#"fn f() {
    Failure::Violation(0, if note("{") { "then" } else { "else" });
    let rule = match note("{") { _ => "arm" };
    Failure::Violation(0, rule);
}"#;
    let scanned = scan(&[Source::new("fixture.rs", text.into())]);
    assert_eq!(
        scanned.rules,
        ["then", "else", "arm"].map(String::from).into()
    );
    assert!(scanned.failures.is_empty(), "{:?}", scanned.failures);
}

#[test]
fn scrutinee_and_condition_blocks_do_not_supply_rule_bodies() {
    let text = "fn f() { let rule = match\tpick({}) { _ => \"actual arm\" }; Failure::Violation(0, rule); Failure::Violation(0, if\npick({}) { \"then\" } else { \"else\" }); }";
    let scanned = scan(&[Source::new("fixture.rs", text.into())]);
    assert_eq!(
        scanned.rules,
        ["actual arm", "then", "else"].map(String::from).into()
    );
    assert!(scanned.failures.is_empty(), "{:?}", scanned.failures);
    assert_eq!(
        arms(r#"match { pick() } { _ => "actual" }"#),
        Some(vec!["\"actual\""])
    );
    assert_eq!(arms(r#"match pick() { _ => "actual" }.to_owned()"#), None);
    assert_eq!(
        arms("match x { 0 => pick::<A, B>(), _ => <T as Kind<A, B>>::FIRST }"),
        Some(vec!["pick::<A, B>()", "<T as Kind<A, B>>::FIRST"])
    );
    for prefix in ["", "!"] {
        let text = format!(
            "fn f() {{ Failure::Violation(0, if {prefix}if cond {{ true }} else {{ false }} {{ \"then\" }} else {{ \"else\" }}); }}"
        );
        let scan = scan(&[Source::new("fixture.rs", text)]);
        assert_eq!(scan.rules, BTreeSet::new());
        assert!(
            matches!(scan.failures.as_slice(), [failure] if failure.ends_with(": unsupported if condition"))
        );
    }
}

#[test]
fn single_equals_ends_a_pattern_and_double_equals_keeps_a_sink() {
    let text = "fn f() { let Failure::Violation(_, _) =\nfixture(); let Failure::Violation(_, _)=fixture(); let _ = Failure::Violation(0, \"comparison\")==fixture(); }";
    let scan = scan(&[Source::new("fixture.rs", text.into())]);
    assert_eq!(scan.rules, [String::from("comparison")].into());
    assert!(scan.failures.is_empty(), "{:?}", scan.failures);
}

#[test]
fn a_shadowing_binding_survives_unrelated_declarations_and_line_breaks() {
    for (pattern, initializer, expected) in [
        (
            "rule",
            r#"match kind { _ => "local rule" }"#,
            Some("local rule"),
        ),
        ("rule", "pick()", None),
        ("mut rule", "pick()", None),
        ("rule @ _", "pick()", None),
        ("ref rule", "pick()", None),
        (
            "mut\trule",
            "match\tchoose { _ => \"mutable local\" }",
            Some("mutable local"),
        ),
        (
            "ref\u{200e}rule",
            "match\nchoose { _ => \"borrowed local\" }",
            Some("borrowed local"),
        ),
        ("(_first, ref mut r#rule @ _)", "pick()", None),
        (
            "(_first, mut r#rule): (u32, &str)",
            r#"match kind { _ => (0, "tuple rule") }"#,
            Some("tuple rule"),
        ),
        ("(_first, rule): (u32, &str)", "pick()", None),
        (
            "(_first, mut rule)",
            r#"match kind { _ => (0, "mutable tuple rule") }"#,
            Some("mutable tuple rule"),
        ),
        (
            "(_first, r#rule)",
            r#"match kind { _ => (0, "raw tuple rule") }"#,
            Some("raw tuple rule"),
        ),
        (
            "rule: Label<Box<dyn Family<Rule = u8>>>",
            r#"match kind { _ => "typed rule" }"#,
            Some("typed rule"),
        ),
        (
            "(_first, .., mut r#rule): (u32, &str, &str, &str)",
            r#"match kind { _ => (0, "ignored", "wrong", "actual") }"#,
            None,
        ),
        (
            "(_first, ref r#rule, ..): (u32, &str, &str, &str)",
            r#"match kind { _ => (0, "actual", "wrong", "ignored") }"#,
            Some("actual"),
        ),
    ] {
        let text = format!(
            r#"fn f(rule: &str) {{
    let {pattern} =
        {initializer};
    let _later: usize;
    black_box(" = ");
    let failure =
        Failure::Violation(0, rule);
}}
fn caller() {{ f("caller rule"); }}"#
        );
        let scanned = scan(&[Source::new("fixture.rs", text)]);
        assert_eq!(
            scanned.rules,
            expected.map(String::from).into_iter().collect(),
            "{pattern}"
        );
        match expected {
            Some(_) => assert!(scanned.failures.is_empty(), "{:?}", scanned.failures),
            None => assert_eq!(
                scanned.failures,
                ["fixture.rs:7: \"rule\": unsupported binding"]
            ),
        }
    }
}

#[test]
fn unclosed_literals_name_the_source_and_absolute_offset() {
    let text = "fn earlier() {}\nlet label = r##\"open";
    let failed = std::panic::catch_unwind(|| blank_source("fixture.rs", text)).unwrap_err();
    let message = failed.downcast_ref::<String>().unwrap();
    assert_eq!(message, "fixture.rs: unclosed string at byte 28");
}

#[test]
fn a_raw_strings_content_is_no_code_to_a_walker() {
    let text = "fn a(param: [u8; \"{\".len()]) {\n    r#\"\"}\"\"#;\n}\nfn b() {}\n";
    let source = Source::new("fixture.rs", text.into());
    let a_end = text.find("\n}\n").unwrap() + 1;
    let b_start = text.find("fn b()").unwrap();
    assert_eq!(
        items(source.code()),
        [
            ("a".into(), 0..=a_end),
            ("b".into(), b_start..=text.len() - 2)
        ]
    );
    assert_eq!(
        split(r##"a, r#"",""#, b"##, false),
        ["a", r##"r#"",""#"##, "b"]
    );
    assert!(in_scope(r##"r#""}""#; x"##, 0, 11));
    assert!(!in_scope(r##"r#""}""#; } x"##, 0, 13));
    assert_eq!(arrow(r##"r#""=>""# => x"##), Some(10));
    assert_eq!(item_end_at(r##"r#"";""#; x"##, 0, b';'), 8);
    let source = Source::new("fixture.rs", r##"mark(r#"" K_RULE ""#)"##.into());
    assert!(!raises_by_name(source.code(), "K_RULE"));
    let source = Source::new(
        "fixture.rs",
        r##"mark(r#""K_RULE""#); mark(K_RULE)"##.into(),
    );
    assert!(raises_by_name(source.code(), "K_RULE"));
}

/// A file a `#[path]` attribute declares is its declarer's child module,
/// so a helper there is searched for callers in it; an inline test module
/// keeps its helpers a runtime item calls and drops its indented tests.
#[test]
fn path_children_and_inline_test_modules_are_scanned() {
    let declarer = Source::new(
        "net/owner.rs",
        "fn raise(first: &FirstFailure, rule: &'static str) {\n    first.record(\
            Failure::Violation(Obligation::Bytes, rule));\n}\n#[path = \"owner_extra.rs\"]\nmod extra;\n".into(),
    );
    let declared = Source::new(
        "net/owner_extra.rs",
        "fn g(first: &FirstFailure) {\n    super::raise(first, \"a path child's rule\");\n}\n"
            .into(),
    );
    let scanned = scan(&[declarer, declared]);
    assert!(scanned.failures.is_empty(), "{:?}", scanned.failures);
    assert!(
        scanned.rules.contains("a path child's rule"),
        "{:?}",
        scanned.rules
    );
    let mut nested = vec![Source::new(
        "net/nested_tests.rs",
        blank_source(
            "net/nested_tests.rs",
            "//! A test file.\n#[cfg(test)]\npub(crate) mod inner {\n    fn helper(first: &FirstFailure) {\n        \
            first.record(Failure::Violation(Obligation::Bytes, \"a module helper's rule\"));\n    }\n    \
            pub(crate) fn run() {\n        helper();\n    }\n    #[test]\n    fn t() {\n        \
            Failure::Violation(Obligation::Bytes, \"an indented test's rule\");\n    }\n}\n",
        ),
    )];
    blank_unnamed(&mut nested);
    let scanned = scan(&nested);
    assert_eq!(
        scanned.rules,
        BTreeSet::from(["a module helper's rule".to_owned()])
    );
}

/// A forwarded function's rules are each value it returns in `Some(..)`
/// or `then_some(..)`; a returned helper call fails the scan, and so does
/// a forwarded function that returns no such value.
#[test]
fn forwarded_rules_resolve_each_returned_value() {
    let forwarding = |body: &str| {
        Source::new(
            "net/world_tests/cluster.rs",
            format!(
                "fn binding_rule(&self) -> Option<&'static str> {{\n{body}\n}}\nfn check(&self, first: \
            &FirstFailure) {{\n    let rule = match self.binding_rule() {{\n        Some(rule) => rule,\n        \
            None => return,\n    }};\n    first.record(Failure::Violation(Obligation::Bytes, rule));\n}}\n"
            ),
        )
    };
    let scanned = scan(&[forwarding(
        r##"    let note = r#"Some("decoy")"#;
    if a { return Some("x"); }
    if c { return r#Some("raw wrapper"); }
    b.then_some("y")"##,
    )]);
    assert!(scanned.failures.is_empty(), "{:?}", scanned.failures);
    assert_eq!(
        scanned.rules,
        ["x", "raw wrapper", "y"].map(String::from).into()
    );
    let scanned = scan(&[forwarding(
        "    if a { return Some(\"x\"); }\n    Some(pick())",
    )]);
    let failed = |scanned: &Scan, end: &str| scanned.failures.iter().any(|f| f.ends_with(end));
    assert!(
        failed(&scanned, "unsupported expression"),
        "{:?}",
        scanned.failures
    );
    let scanned = scan(&[forwarding("    None")]);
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
/// `oracle`. A history source writes a text when it holds the quoted
/// text or names a catalog constant of it outside its `use`
/// declarations, its comments and its declared endings, as
/// [`history_written`] reads it: a constant handed to `fail` behind the
/// history's own comparison raises the text as the quoted text does, and
/// a constant a history only declares as an ending forwards another
/// producer's verdict. The two restart verdicts, the restore verdict, the
/// publication verdict and the abandonment verdict belong exclusively to
/// the `oracle` scope, and the verdict
/// the handout step takes from the world's read check is scoped `world`
/// then `oracle`.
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
    let world = sources()
        .iter()
        .find(|source| source.path == "net/world_tests.rs")
        .expect("the single-owner world's source");
    let written: BTreeSet<&str> = texts()
        .filter(|text| world.code().contains_cooked(&format!("{text:?}")))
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
    let constants = catalog_constants();
    let histories: BTreeSet<&str> = history_written(sources(), ORACLE, &constants)
        .into_iter()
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
    let clustered = history_written(sources(), CLUSTER, &constants);
    assert_eq!(clustered, CLUSTER_SHARED);
    for text in clustered {
        assert_eq!(scopes_of(text), ["cluster", "history"], "{text}");
    }
    // The cataloged texts the cluster checker's sources write are exactly
    // the cluster scope's.
    let cluster_written: BTreeSet<&str> = texts()
        .filter(|text| {
            sources().iter().any(|source| {
                (source.path == "net/world_tests/cluster.rs"
                    || source.path.starts_with("net/world_tests/cluster/"))
                    && source.code().contains_cooked(&format!("{text:?}"))
            })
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
