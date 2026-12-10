//! The rule catalog against the crate's sources: every violation a check
//! can raise names a cataloged text, every cataloged text is one a check
//! raises, and the scan fails closed on a sink whose rule it cannot
//! resolve and on each spelling `scan` names that would hide a sink.
//! Search starts follow lexeme boundaries from the start of each source.
//! `Source::code` panics with the source path and 1-based line number of
//! the first raw identifier.
//! Lookup selects a text by its full hash, then checks the recorded
//! length and prefix.

use std::collections::BTreeSet;
use std::ops::Range;
use std::path::Path;
use std::sync::OnceLock;

use sha2::{Digest, Sha256};

use super::{
    CLUSTER, CLUSTER_SHARED, COMPLETE_MISREAD, HISTORY_SHARED, ORACLE, WORLD, listing, resolve,
    scoped, texts,
};
use crate::oracle::guard_tests::{Lexeme, lexeme};

/// A source file: its path under `src/` and its text, with its test items
/// blanked, as [`blank_tests`] and [`blank_unnamed`] do.
struct Source {
    path: String,
    text: String,
    spans: OnceLock<Vec<Span>>,
}

impl Source {
    fn new(path: &str, text: String) -> Self {
        Self {
            path: path.to_owned(),
            text,
            spans: OnceLock::new(),
        }
    }

    fn code(&self) -> Code<'_> {
        let indexed = || {
            let spans = spans(&self.path, &self.text);
            let raw = |span: &&Span| {
                span.kind == Lexeme::Word && self.text[span.start..span.end].starts_with("r#")
            };
            if let Some(span) = spans.iter().find(raw) {
                let line = self.text[..span.start].matches('\n').count() + 1;
                panic!("{}:{line}: a raw identifier", self.path);
            }
            spans
        };
        Code {
            path: &self.path,
            text: &self.text,
            spans: self.spans.get_or_init(indexed),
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

    fn matches<'p>(
        self,
        range: Range<usize>,
        pattern: &'p str,
    ) -> impl Iterator<Item = usize> + use<'s, 'p> {
        let base = range.start;
        self.text[range]
            .match_indices(pattern)
            .filter_map(move |(offset, _)| {
                let at = base + offset;
                let kind = self.spans[self.index(at)?].kind;
                let end = at + pattern.len();
                let whole = !pattern.ends_with(|c: char| c == '_' || c.is_ascii_alphanumeric())
                    || end == self.text.len()
                    || self.index(end).is_some();
                (whole && matches!(kind, Lexeme::Word | Lexeme::Punct)).then_some(at)
            })
    }

    fn find(self, from: usize, pattern: &str) -> Option<usize> {
        self.matches(from..self.text.len(), pattern).next()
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
            .find(|span| span.kind != Lexeme::Space)
            .map_or(self.text.len(), |span| span.start)
    }

    fn cooked(self, at: usize) -> Option<&'s str> {
        let Lexeme::Str { delimiter_end } = self.spans[self.index(at)?].kind else {
            return None;
        };
        self.text[at..delimiter_end]
            .starts_with('"')
            .then(|| &self.text[at..delimiter_end])
    }

    fn contains_cooked(self, literal: &str) -> bool {
        self.text
            .match_indices(literal)
            .any(|(at, _)| self.cooked(at) == Some(literal))
    }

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
    let tests = test_ranges(Code {
        path,
        text: uncommented,
        spans: &spans,
    });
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

fn blank_comments(text: &str) -> String {
    String::from_utf8(comment_blanked(text, &spans("<fixture>", text))).unwrap()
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

fn test_ranges(code: Code<'_>) -> Vec<std::ops::RangeInclusive<usize>> {
    let text = code.text;
    let mut ranges = Vec::new();
    let mut next = 0;
    for at in code.matches(0..text.len(), "#[test]") {
        if at < next {
            continue;
        }
        let previous = text[..at]
            .chars()
            .rev()
            .find(|&c| c == '\n' || !c.is_whitespace());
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

fn blank_tests(text: &str) -> String {
    let mut bytes = text.as_bytes().to_vec();
    let spans = spans("<fixture>", text);
    for range in test_ranges(Code {
        path: "<fixture>",
        text,
        spans: &spans,
    }) {
        blank(&mut bytes, range);
    }
    String::from_utf8(bytes).unwrap()
}

/// Each source path's module, as a `/`-separated path with a trailing
/// `/`: empty for the crate root, `src/mod.rs` included; a `#[path]` file
/// under the module its declaration names; else the file's own path, a
/// `mod.rs` file its directory's.
fn modules(sources: &[Source]) -> std::collections::HashMap<String, String> {
    let mut declared = std::collections::HashMap::new();
    for source in sources {
        let dir = source.path.rsplit_once('/').map_or("", |(dir, _)| dir);
        let code = source.code();
        const ATTRIBUTE: &str = "#[path = ";
        for at in code.matches(0..code.text.len(), ATTRIBUTE) {
            let value = at + ATTRIBUTE.len();
            let Some(literal) = code.cooked(value) else {
                continue;
            };
            let Some(item) = code.find(value + literal.len(), "mod ") else {
                continue;
            };
            let path = unescape(literal);
            let target = match dir {
                "" => path,
                dir => format!("{dir}/{path}"),
            };
            let name: String = code.text[item + 4..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            declared.insert(target, (source.path.clone(), name));
        }
    }
    fn of(path: &str, declared: &std::collections::HashMap<String, (String, String)>) -> String {
        if matches!(path, "lib.rs" | "main.rs" | "mod.rs") {
            return String::new();
        }
        if let Some((parent, name)) = declared.get(path) {
            return format!("{}{name}/", of(parent, declared));
        }
        let module = path
            .strip_suffix("/mod.rs")
            .unwrap_or(path.trim_end_matches(".rs"));
        format!("{module}/")
    }
    let paths = sources.iter().map(|source| &source.path);
    paths
        .map(|path| (path.clone(), of(path, &declared)))
        .collect()
}

/// Each private `fn`, `static` or `const` item `text` declares at its top
/// level or inside an inline `mod` block: its name and byte range. Items
/// inside `impl`, `trait` and function bodies are left out, so a trait
/// method a caller reaches through its trait stays.
fn items(code: Code<'_>) -> Vec<(String, std::ops::RangeInclusive<usize>)> {
    let text = code.text;
    let bytes = text.as_bytes();
    let (mut out, mut blocks, mut start) = (Vec::new(), vec![true], 0_usize);
    for span in code.spans {
        let at = span.start;
        match bytes[at] {
            b'{' => {
                let module = code.matches(start..at, "mod").next().is_some();
                blocks.push(module && blocks.last() == Some(&true));
                start = at + 1;
            }
            b'}' => {
                blocks.pop();
                start = at + 1;
            }
            b';' => start = at + 1,
            _ if blocks.last() == Some(&true) && (at == 0 || bytes[at - 1] == b'\n') => {
                let line = text[at..].trim_start_matches([' ', '\t']);
                let item = text.len() - line.len();
                let kind = ["fn ", "static ", "const "]
                    .into_iter()
                    .find(|kind| line.starts_with(kind));
                if let Some(kind) = kind {
                    let name: String = line[kind.len()..]
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect();
                    let end = if kind == "fn " {
                        let open = code.punctuation(item, b"{").unwrap_or_else(|| {
                            panic!("{}: no function body at byte {item}", code.path)
                        });
                        code.close(open)
                    } else {
                        item + item_end_at(text, item, b';')
                    };
                    out.push((name, item..=end));
                }
            }
            _ => {}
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
        let words = source
            .text
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_');
        for word in words.filter(|word| !word.is_empty()) {
            *uses.entry(word.to_owned()).or_default() += 1;
        }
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

/// Returns the kind of the lexeme at `at` and its inclusive end. `at` must
/// point to the first byte of a lexeme in `text`; advance to `end + 1` to
/// visit each lexeme once.
///
/// # Panics
///
/// `lexed` panics if a string literal remains open at the end of `text`,
/// so the scan fails closed where it cannot tell content from code.
fn lexed(text: &str, at: usize) -> (Lexeme, usize) {
    let (kind, end) = lexeme(text, at);
    assert!(kind != Lexeme::Unclosed, "a string stays open from {at}");
    (kind, end - 1)
}

fn skip(text: &str, at: usize) -> usize {
    lexed(text, at).1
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

/// `text` split at its top-level commas, each part trimmed; with `angles`,
/// a comma inside `<..>` is not top level.
fn split(text: &str, angles: bool) -> Vec<&str> {
    let bytes = text.as_bytes();
    let (mut parts, mut start, mut depth, mut at) = (Vec::new(), 0, 0i32, 0);
    while at < bytes.len() {
        let end = skip(text, at);
        match bytes[at] {
            b'(' | b'[' | b'{' => depth += 1,
            b'<' if angles => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b'>' if angles && bytes[at - 1] != b'-' => depth -= 1,
            b',' if depth == 0 => {
                parts.push(text[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
        at = end + 1;
    }
    parts.push(text[start..].trim());
    parts.retain(|part| !part.is_empty());
    parts
}

fn unescape(literal: &str) -> String {
    let mut out = String::new();
    let mut rest = &literal[1..literal.len() - 1];
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        let next = rest[at + 1..].chars().next().unwrap();
        rest = &rest[at + 1 + next.len_utf8()..];
        match next {
            '\n' => rest = rest.trim_start(),
            'n' => out.push('\n'),
            other => out.push(other),
        }
    }
    out.push_str(rest);
    out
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
    /// declares, else the only one any source declares.
    fn constant(&mut self, sources: &[Source], path: &str, name: &str, site: &str) {
        let declared = format!("const {name}: &");
        let mut found = Vec::new();
        for source in sources {
            let code = source.code();
            for at in code.matches(0..code.text.len(), &declared) {
                if let Some(eq) = code.punctuation(at + declared.len(), b"=;")
                    && code.text.as_bytes()[eq] == b'='
                    && let Some(literal) = code.cooked(code.past_space(eq + 1))
                {
                    found.push((source.path == path, unescape(literal)));
                }
            }
        }
        let own: Vec<_> = found.iter().filter(|(own, _)| *own).collect();
        match (own.as_slice(), found.as_slice()) {
            ([(_, text)], _) | ([], [(_, text)]) => {
                self.rules.insert(text.clone());
            }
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
        let arg = arg.trim();
        if arg.starts_with('"')
            && let (Lexeme::Str { delimiter_end }, end) = lexeme(arg, 0)
            && end == arg.len()
        {
            self.rules.insert(unescape(&arg[..delimiter_end]));
            return;
        }
        if constant(arg) {
            return self.constant(sources, &source.path, arg, &site);
        }
        if let Some(condition) = arg.strip_prefix("if ") {
            return self.branches(sources, source, pos, condition, &site);
        }
        if !identifier(arg) {
            return self
                .failures
                .push(format!("{site}: unsupported expression"));
        }
        let text = &source.text;
        let code = source.code();
        let group = self.modules[&source.path].clone();
        let Some((name, params, method, at, body)) = enclosing(code, pos) else {
            return self
                .failures
                .push(format!("{site}: outside every function"));
        };
        if let Some((bound, init, index)) = binding(code, body, pos, arg) {
            return self.bound(sources, source, bound, (init, index), &site);
        }
        if let Some((name, params)) = closure(code, body, pos)
            && let Some(index) = params.iter().position(|param| param == arg)
        {
            self.helpers.insert((group, name, index, false));
            return;
        }
        if let Some(index) = params.iter().position(|param| param == arg) {
            let line = text[..at].rsplit('\n').next().unwrap();
            if line.trim_start().starts_with("pub") {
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
        for wrapper in ["Some(", "then_some("] {
            for at in code.matches(open..open + body.len(), wrapper) {
                let paren = at + wrapper.len() - 1;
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
        if init.starts_with("if ") && index.is_none() {
            return self.argument(sources, source, at, init);
        }
        let Some(arms) = init.strip_prefix("match ").and_then(|_| arms(init)) else {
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
        let Some(open) = code.punctuation(0, b"{") else {
            return self
                .failures
                .push(format!("{site}: unsupported expression"));
        };
        let end = code.close(open);
        self.argument(sources, source, pos, &text[open + 1..end]);
        let rest = text[end + 1..].trim_start();
        match rest.strip_prefix("else") {
            Some(other) => {
                let other = other.trim();
                let other = other
                    .strip_prefix('{')
                    .and_then(|inner| inner.strip_suffix('}'))
                    .unwrap_or(other);
                self.argument(sources, source, pos, other);
            }
            None => self.failures.push(format!("{site}: an if without else")),
        }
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
        at = end + 1;
    }
    true
}

/// The name and parameter names of the innermost closure bound by
/// `let NAME = |..|` after `body` whose body holds `pos` in `text`.
fn closure(code: Code<'_>, body: usize, pos: usize) -> Option<(String, Vec<String>)> {
    let text = code.text;
    let candidates: Vec<_> = code.matches(body..pos, "= |").collect();
    for at in candidates.into_iter().rev() {
        let name = text[..at].trim_end().rsplit(' ').next()?.to_owned();
        let bar = code.punctuation(at + 3, b"|")?;
        let rest = text[bar + 1..].trim_start();
        let start = text.len() - rest.len();
        let close = match code.punctuation(start, b"{") {
            Some(open) if rest.starts_with('{') || rest.starts_with("->") => code.close(open),
            _ => start + item_end_at(rest, 0, b';'),
        };
        if close < pos || !in_scope(text, at, pos) {
            continue;
        }
        let names = text[at + 3..bar]
            .split(',')
            .map(|param| param.split(':').next().unwrap().trim().to_owned())
            .collect();
        return Some((name, names));
    }
    None
}

/// The innermost function definition whose body holds `pos` in `text`:
/// its name, parameter names, whether it takes `self`, the offset of its
/// `fn` and that of its body's opening brace.
fn enclosing(code: Code<'_>, pos: usize) -> Option<(String, Vec<String>, bool, usize, usize)> {
    let text = code.text;
    let bytes = text.as_bytes();
    let candidates: Vec<_> = code.matches(0..pos, "fn ").collect();
    for at in candidates.into_iter().rev() {
        let rest = &text[at + 3..];
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if name.is_empty() {
            continue;
        }
        let Some(open) = code.punctuation(at + 3, b"(;") else {
            continue;
        };
        if bytes[open] != b'(' {
            continue;
        }
        let params = code.close(open);
        let Some(body) = code.punctuation(params + 1, b"{;") else {
            continue;
        };
        if bytes[body] != b'{' || body >= pos || code.close(body) < pos {
            continue;
        }
        let mut names: Vec<String> = split(&text[open + 1..params], true)
            .into_iter()
            .map(|param| {
                let name = param.split(':').next().unwrap().trim();
                name.trim_start_matches("mut ").to_owned()
            })
            .collect();
        let method = names.first().is_some_and(|first| first.ends_with("self"));
        if method {
            names.remove(0);
        }
        return Some((name, names, method, at, body));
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
    let candidates: Vec<_> = code.matches(body..pos, "let ").collect();
    for at in candidates.into_iter().rev() {
        let eq = code.matches(at + 4..pos, "= ").next()?;
        let pattern = text[at + 4..eq].trim_end();
        let index = match pattern.strip_prefix('(').and_then(|p| p.strip_suffix(')')) {
            Some(tuple) => split(tuple, false).iter().position(|part| *part == name),
            None => (pattern == name).then_some(0),
        };
        let Some(index) = index else {
            continue;
        };
        if !in_scope(text, at, pos) {
            continue;
        }
        let start = eq + 2;
        let init = &text[start..start + item_end_at(text, start, b';')];
        let tuple = pattern.starts_with('(');
        return Some((at, init, tuple.then_some(index)));
    }
    None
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
    let open = code.punctuation(0, b"{")?;
    let inner = &text[open + 1..code.close(open)];
    let bytes = inner.as_bytes();
    let (mut out, mut at) = (Vec::new(), 0);
    while !inner[at..].trim().is_empty() {
        let arrow = at + arrow(&inner[at..])?;
        let rest = inner[arrow + 2..].trim_start();
        let start = inner.len() - rest.len();
        let end = if rest.starts_with('{') {
            let end = code.close(open + 1 + start) - (open + 1);
            let block = inner[start + 1..end].trim();
            let tail = split_statements(block).pop().unwrap_or_default();
            out.push(tail);
            end + 1
        } else {
            let end = start + item_end_at(inner, start, b',');
            out.push(inner[start..end].trim());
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
        at = end + 1;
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
        at = end + 1;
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
        let part = text[at..end].trim();
        if !part.is_empty() {
            out.push(part);
        }
        at = end + 1;
    }
    out
}

/// The offset and body of the function `name` in `text`.
fn body_of<'s>(code: Code<'s>, name: &str) -> Option<(usize, &'s str)> {
    let at = code.find(0, &format!("fn {name}("))?;
    let open = code.punctuation(at, b"{;")?;
    if code.text.as_bytes()[open] == b';' {
        return None;
    }
    Some((open, &code.text[open..=code.close(open)]))
}

/// Whether the parenthesis closing at `end` ends a pattern: a match arm,
/// an alternative or a `let` pattern, rather than an expression.
fn pattern(text: &str, end: usize) -> bool {
    let rest = text[end + 1..].trim_start_matches([')', ' ', '\n']);
    let alternative = rest.starts_with('|') && !rest.starts_with("||");
    rest.starts_with("=>") || alternative || rest.starts_with("= ")
}

/// Scans `sources` for the violations they can raise. A sink is
/// `Failure::Violation(..)` or a `Violation { .. }` literal, whitespace
/// before the bracket allowed. The scan fails on a `Failure::Violation` it
/// does not see called, a `use` that imports `Failure`'s variants or renames
/// `Failure`, a `type` alias of it, and a helper passed as a value or called
/// by path. It reads no macro expansion and no other alias of the type.
fn scan(sources: &[Source]) -> Scan {
    let mut scan = Scan {
        modules: modules(sources),
        ..Scan::default()
    };
    for source in sources {
        let text = &source.text;
        let line = |at: usize| text[..at].matches('\n').count() + 1;
        let code = source.code();
        for spelling in ["Failure::{", "Failure::*", "Failure as ", "= Failure;"] {
            for at in code.matches(0..text.len(), spelling) {
                let site = format!("{}:{}", source.path, line(at));
                scan.failures
                    .push(format!("{site}: imports or renames Failure's variants"));
            }
        }
        const TUPLE: &str = "Failure::Violation";
        for at in code.matches(0..text.len(), TUPLE) {
            let open = code.past_space(at + TUPLE.len());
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
        for at in code.matches(0..text.len(), "Violation") {
            let open = code.past_space(at + "Violation".len());
            if text.as_bytes().get(open) != Some(&b'{') {
                continue;
            }
            let named = ["struct ", "enum "]
                .iter()
                .any(|item| text[..at].ends_with(item));
            let end = code.close(open);
            if named || pattern(text, end) {
                continue;
            }
            for field in split(&text[open + 1..end], false) {
                match field.split_once(':') {
                    _ if field == "rule" => scan.argument(sources, source, open, "rule"),
                    Some(("rule", value)) => scan.argument(sources, source, open, value),
                    _ => {}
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
            for at in code.matches(0..text.len(), &name) {
                let before = text[..at].trim_end();
                let open = code.past_space(at + name.len());
                let called = bytes.get(open) == Some(&b'(');
                let site = format!("{}:{}", source.path, text[..at].matches('\n').count() + 1);
                if text[..at].ends_with("fn ") || called && before.ends_with('.') != method {
                    continue;
                }
                if !called || method && before.ends_with("::") {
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
            "no string constant RAW",
        ),
    ] {
        let source = Source::new("net/world_tests/added.rs", blank_comments(text));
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
        blank_tests(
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
        let blanked = blank_tests(text);
        let kept = text.find("fn harness").unwrap();
        assert_eq!(&blanked[kept..], &text[kept..]);
        assert!(blanked[..kept].trim().is_empty(), "{blanked}");
    }
}

/// `blank_tests` treats a raw string with an odd number of inner quotes as
/// one literal, so a test function's body closes at its own brace. It
/// blanks the whole multiline call that holds a second such string and
/// keeps the next item. `blank_comments` blanks a block comment that holds
/// a raw string opener, so `blank_tests` keeps `fn harness` and `const K`.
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
        blank_comments(text),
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
        (r#"(b"\"", x)"#, vec![(2, 5)], 9),
        (r#"(c"\"", x)"#, vec![(2, 5)], 9),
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
        assert!(std::panic::catch_unwind(|| passed(open)).is_err(), "{open}");
    }
    assert!(std::panic::catch_unwind(|| close("{ /* }", 0)).is_err());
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
    assert_eq!(source.code().find(candidate, "r\""), None);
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
record("decoy caller")"#;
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
fn a_raw_identifier_fails_the_scan_where_lexemes_are_indexed() {
    const PATH: &str = "net/world_tests/added.rs";
    fn refusal(read: impl FnOnce()) -> String {
        let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(read))
            .expect_err("the source was read");
        failed.downcast_ref::<String>().unwrap().clone()
    }
    let named = |line: usize| format!("{PATH}:{line}: a raw identifier");
    const HELPER: &str = "fn raise(first: &FirstFailure, rule: &'static str) {\n    first.record(\
        Failure::Violation(Obligation::Bytes, rule));\n}\n";
    for (text, line) in [
        (
            "fn f(first: &FirstFailure) {\n    first.record(r#Failure::Violation(\
                Obligation::Bytes, \"new rule\"));\n}\n"
                .to_owned(),
            2,
        ),
        (
            "fn f(first: &FirstFailure) {\n    first.record(Failure::r#Violation(\
                Obligation::Bytes, \"new rule\"));\n}\n"
                .to_owned(),
            2,
        ),
        (
            "fn judge() -> Violation {\n    r#Violation { op, rule: \"new rule\" }\n}\n".to_owned(),
            2,
        ),
        (
            format!("{HELPER}fn g(first: &FirstFailure) {{\n    r#raise(first, \"new rule\");\n}}\n"),
            5,
        ),
        (
            format!(
                "{}fn g(first: &FirstFailure) {{\n    raise(first, \"new rule\");\n}}\n",
                HELPER.replace("fn raise", "fn r#raise")
            ),
            1,
        ),
        (
            format!(
                "{}fn g(first: &FirstFailure) {{\n    r#match(first, \"new rule\");\n}}\n",
                HELPER.replace("fn raise", "fn r#match")
            ),
            1,
        ),
        ("use super::r#Failure as F;\nfn f() {}\n".to_owned(), 1),
        ("use r#Failure::*;\nfn f() {}\n".to_owned(), 1),
        (
            "use super::r#Failure::{Violation};\nfn f() {}\n".to_owned(),
            1,
        ),
        ("fn f() {}\ntype F = r#Failure;\n".to_owned(), 2),
        (
            "fn f(first: &FirstFailure) {\n    first.record(Failure::Violation(\
                Obligation::Bytes, r#K));\n}\n"
                .to_owned(),
            2,
        ),
        (
            "fn f(first: &FirstFailure, k: u8) {\n    let rule = match k {\n        0 => \"x\",\n        \
                _ => r#break,\n    };\n    first.record(Failure::Violation(Obligation::Bytes, \
                rule));\n}\n"
                .to_owned(),
            4,
        ),
        (
            "fn f() {\n    m!(r#r\"\\\"\", Failure::Violation(Obligation::Bytes, \"new rule\"), \
                \"\\\"\");\n}\n"
                .to_owned(),
            2,
        ),
    ] {
        let source = Source::new(PATH, text.clone());
        assert_eq!(refusal(|| drop(scan(&[source]))), named(line), "{text}");
    }
    for text in [
        "check(r#K_RULE);",
        "use super::r#K_RULE as RENAMED;",
        "use super::r#K_RULE;",
        "Expect::Violation(obligation, r#K_RULE)",
    ] {
        let source = Source::new(PATH, text.into());
        let read = || {
            let _ = raises_by_name(source.code(), "K_RULE");
        };
        assert_eq!(refusal(read), named(1), "{text}");
    }
    let mut unnamed = [Source::new(
        PATH,
        "fn r#raise(first: &FirstFailure) {\n    first.record(Failure::Violation(\
            Obligation::Bytes, \"new rule\"));\n}\npub(crate) fn run(first: &FirstFailure) {\n    \
            raise(first);\n}\n"
            .into(),
    )];
    assert_eq!(refusal(|| blank_unnamed(&mut unnamed)), named(1));
    let blanked = blank_source(
        PATH,
        "// r#note\nfn f() {}\n#[test]\nfn t() {\n    let r#type = 1;\n}\n",
    );
    for text in [
        "const NOTE: &str = r#\"r#Failure::Violation\"#;\n",
        "const NOTE: &str = \"r#raise\";\n",
        "fn f<'r#a>(note: &'r#a str) {}\n",
        blanked.as_str(),
    ] {
        let scan = scan(&[Source::new(PATH, text.into())]);
        assert_eq!(scan.failures, Vec::<String>::new(), "{text}");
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
fn unclosed_literals_name_the_source_and_absolute_offset() {
    let text = "fn earlier() {}\nlet label = r##\"open";
    let failed = std::panic::catch_unwind(|| blank_source("fixture.rs", text)).unwrap_err();
    let message = failed.downcast_ref::<String>().unwrap();
    assert_eq!(message, "fixture.rs: unclosed string at byte 28");
}

#[test]
fn a_raw_strings_content_is_no_code_to_a_walker() {
    let text = "fn a() {\n    r#\"\"}\"\"#;\n}\nfn b() {}\n";
    let source = Source::new("fixture.rs", text.into());
    let names: Vec<String> = items(source.code())
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(names, ["a", "b"]);
    assert_eq!(
        split(r##"a, r#"",""#, b"##, false),
        ["a", r##"r#"",""#"##, "b"]
    );
    assert!(in_scope(r##"r#""}""#; x"##, 0, 11));
    assert_eq!(arrow(r##"r#""=>""# => x"##), Some(10));
    assert_eq!(item_end_at(r##"r#"";""#; x"##, 0, b';'), 8);
    let source = Source::new("fixture.rs", r##"mark(r#""K_RULE""#)"##.into());
    assert!(!raises_by_name(source.code(), "K_RULE"));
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
        blank_tests(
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
    b.then_some("y")"##,
    )]);
    assert!(scanned.failures.is_empty(), "{:?}", scanned.failures);
    assert_eq!(scanned.rules, BTreeSet::from(["x".into(), "y".into()]));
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

fn catalog_constants_in(code: Code<'_>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for at in code.matches(0..code.text.len(), "const ") {
        let start = at + "const ".len();
        let Some(index) = code.index(start) else {
            continue;
        };
        let span = code.spans[index];
        if span.kind != Lexeme::Word || !code.text[span.end..].starts_with(": &str =") {
            continue;
        }
        let value = code.past_space(span.end + ": &str =".len());
        if let Some(literal) = code.cooked(value) {
            out.push((code.text[start..span.end].to_owned(), unescape(literal)));
        }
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
    const EXPECT: &str = "Expect::Violation";
    for at in code.matches(0..text.len(), EXPECT) {
        let open = code.past_space(at + EXPECT.len());
        if text.as_bytes().get(open) == Some(&b'(') {
            endings.push(open..code.close(open));
        }
    }
    let mut imports = Vec::new();
    for at in code.matches(0..text.len(), "use ") {
        let line = text[..at].rfind('\n').map_or(0, |start| start + 1);
        let before = text[line..at].trim();
        let visibility = before == "pub" || before.starts_with("pub(") && before.ends_with(')');
        if before.is_empty() || visibility {
            imports.push(at..at + item_end_at(text, at, b';'));
        }
    }
    code.spans
        .iter()
        .filter(|span| span.kind == Lexeme::Word)
        .any(|span| {
            text[span.start..span.end] == *name
                && !endings.iter().any(|range| range.contains(&span.start))
                && (!imports.iter().any(|range| range.contains(&span.start))
                    || text[span.end..].trim_start().starts_with("as "))
        })
}

/// The texts of `texts`, in their order, that a source of `sources` under
/// `net/world_tests/histories` writes: the source holds the quoted text,
/// or it names a catalog constant of that text as [`raises_by_name`]
/// reads it.
fn history_written<'t>(sources: &[Source], texts: &[&'t str]) -> Vec<&'t str> {
    let constants = catalog_constants();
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
    let source = |path: &str, text: &str| Source::new(path, blank_comments(text));
    let history = |text: &str| source("net/world_tests/histories/added.rs", text);
    let written = |source: Source| history_written(&[source], ORACLE);
    let forwarding = format!(
        "//! The control fails through COMPLETE_MISREAD.\n{USE}fn judge(world: &mut Mixed, outcome: \
        Outcome, bytes: &[u8]) -> u64 {{\n    if handout_misread(world, outcome, bytes) {{\n        \
        return 0;\n    }}\n    let count = COMPLETE_MISREAD_COUNT;\n    mark(world, \
        \"COMPLETE_MISREAD\")\n}}\n{ENDING}"
    );
    assert!(written(history(&forwarding)).is_empty());
    let quoted_decoy = format!(r##"fn judge() {{ let note = r#"{COMPLETE_MISREAD:?}"#; }}"##);
    assert!(written(history(&quoted_decoy)).is_empty());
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
    let histories: BTreeSet<&str> = history_written(sources(), ORACLE).into_iter().collect();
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
    let clustered = history_written(sources(), CLUSTER);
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
