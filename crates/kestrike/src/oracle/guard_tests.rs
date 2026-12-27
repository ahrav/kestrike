//! The import guard holds these tests to the standard library, the oracle's
//! own submodules and `unicode_ident`.

use unicode_ident::{is_xid_continue, is_xid_start};

use std::fs;
use std::path::Path;
use std::sync::OnceLock;

/// The crate roots this crate's `Cargo.toml` dependencies bind;
/// `external_crates_list_every_manifest_dependency` holds the list equal
/// to the manifest's dependency keys.
pub(crate) const EXTERNAL_CRATES: [&str; 18] = [
    "libc",
    "memchr",
    "polyval",
    "sha2",
    "spdk_sys",
    "subtle",
    "loom",
    "libfuzzer_sys",
    "itf",
    "kept_threads",
    "quint_connect",
    "serde",
    "serde_json",
    "unicode_ident",
    "proc_macro2",
    "syn",
    "unit_test_attribute",
    "campaign_supervisor",
];
const CHILD_ROOTS: [&str; 4] = ["std", "core", "alloc", "super"];
const MOD_ROOTS: [&str; 4] = ["std", "core", "alloc", "self"];
const ORACLE_ROOT: &str = "oracle";
pub(crate) const UNTERMINATED: &str = "<unterminated string>";
const KEYWORDS: [&str; 22] = [
    "as", "break", "const", "dyn", "else", "for", "if", "impl", "in", "let", "match", "move",
    "mut", "pub", "ref", "return", "static", "type", "unsafe", "use", "where", "while",
];
pub(crate) const FORBIDDEN_TOKENS: [&str; 4] =
    ["macro_rules", "include", "include_str", "include_bytes"];

fn is_pattern_space(c: char) -> bool {
    matches!(
        c,
        '\t'..='\r' | ' ' | '\u{85}' | '\u{200e}' | '\u{200f}' | '\u{2028}' | '\u{2029}'
    )
}

/// A closed literal span starts at its prefix or opening delimiter and
/// ends after its suffix. String prefixes are `b`, `c`, `r`, `br` and `cr`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lexeme {
    Space,
    /// A line comment up to its newline, or a block comment with the
    /// comments nested in it. A block comment that stays open ends at the
    /// source's end.
    Comment,
    Str,
    /// A character literal spans its `b` prefix when present.
    Char,
    /// A string that stays open at the source's end.
    Unclosed,
    /// A run of identifier characters: an identifier, a keyword or a
    /// number. A raw identifier holds its `r#`.
    Word,
    /// A lifetime lexeme includes the leading tick and any `r#` prefix.
    Lifetime,
    /// `::`, or one character of any other kind.
    Punct,
}

/// Returns the lexeme kind and the byte offset immediately after the
/// lexeme. `at` is offset 0 or an offset an earlier call returned, so the
/// walk reads each prefix, suffix and name inside its own lexeme: the `r`
/// of a literal's suffix or of a lifetime's name belongs to that lexeme,
/// and a double quote immediately following that lexeme starts a cooked
/// string.
///
/// # Panics
///
/// `lexeme` panics if `at >= source.len()` or `at` falls inside a UTF-8
/// code point. Each returned end is a UTF-8 boundary after `at`.
fn lexeme(source: &str, at: usize) -> (Lexeme, usize) {
    let first = char_at(source, at).expect("a lexeme starts inside the source");
    let second = || source.as_bytes().get(at + 1);
    let (kind, end) = match first {
        c if is_pattern_space(c) => (Lexeme::Space, space_end(source, at)),
        c if c.is_ascii_digit() || identifier_start(c) => word(source, at),
        '"' => cooked(source, at),
        '\'' => ticked(source, at),
        '/' if second() == Some(&b'/') => {
            let line = source[at..].find('\n');
            (Lexeme::Comment, line.map_or(source.len(), |len| at + len))
        }
        '/' if second() == Some(&b'*') => (Lexeme::Comment, block_comment_end(source, at)),
        ':' if second() == Some(&b':') => (Lexeme::Punct, at + 2),
        c => (Lexeme::Punct, at + c.len_utf8()),
    };
    assert!(
        at < end && source.is_char_boundary(end),
        "lexeme at byte {at} ends at byte {end}"
    );
    (kind, end)
}

fn char_at(source: &str, at: usize) -> Option<char> {
    match source.as_bytes().get(at) {
        Some(&byte) if byte.is_ascii() => Some(char::from(byte)),
        Some(_) => source[at..].chars().next(),
        None => None,
    }
}

fn space_end(source: &str, mut at: usize) -> usize {
    loop {
        match char_at(source, at) {
            Some(c) if is_pattern_space(c) => at += c.len_utf8(),
            _ => return at,
        }
    }
}

fn identifier_start(c: char) -> bool {
    c == '_' || is_xid_start(c)
}

pub(crate) fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(identifier_start) && chars.all(is_xid_continue)
}

pub(crate) fn ends_in_name(tokens: &[&str]) -> bool {
    tokens.split_last().is_some_and(|(&last, before)| {
        before.last() != Some(&"'") && !KEYWORDS.contains(&last) && is_identifier(last)
    })
}

fn ident_end(source: &str, mut at: usize) -> usize {
    loop {
        match char_at(source, at) {
            Some(c) if is_xid_continue(c) => at += c.len_utf8(),
            _ => return at,
        }
    }
}

fn suffix_end(source: &str, at: usize) -> usize {
    match char_at(source, at) {
        Some(c) if identifier_start(c) => ident_end(source, at + c.len_utf8()),
        _ => at,
    }
}

/// Returns the end of the name at `at`: a run of identifier characters, or
/// the raw form `r#name`.
fn name_end(source: &str, at: usize) -> usize {
    let (bytes, end) = (source.as_bytes(), ident_end(source, at));
    if bytes[at..end] == *b"r" && bytes.get(end) == Some(&b'#') {
        let name = suffix_end(source, end + 1);
        if name > end + 1 {
            return name;
        }
    }
    end
}

fn word(source: &str, at: usize) -> (Lexeme, usize) {
    let (bytes, end) = (source.as_bytes(), ident_end(source, at));
    match (&bytes[at..end], bytes.get(end)) {
        (b"b" | b"c", Some(b'"')) => return cooked(source, end),
        (b"b", Some(b'\'')) => {
            let (kind, after) = ticked(source, end);
            if kind == Lexeme::Char {
                return (kind, after);
            }
        }
        _ => {}
    }
    if !matches!(&bytes[at..end], b"r" | b"br" | b"cr") {
        return (Lexeme::Word, end);
    }
    let mut open = end;
    while bytes.get(open) == Some(&b'#') {
        open += 1;
    }
    if bytes.get(open) == Some(&b'"') {
        raw(source, open + 1, open - end)
    } else {
        (Lexeme::Word, name_end(source, at))
    }
}

/// A raw string's content starts at `from` and ends at the first quote
/// followed by `marks` consecutive `#` bytes. Backslashes are literal
/// throughout the content. Identifier characters after the close are the
/// literal's suffix.
fn raw(source: &str, from: usize, marks: usize) -> (Lexeme, usize) {
    let closes = |end: &[u8]| end[0] == b'"' && end[1..].iter().all(|&byte| byte == b'#');
    match source.as_bytes()[from..]
        .windows(marks + 1)
        .position(closes)
    {
        Some(quote) => string(source, from + quote + marks + 1),
        None => (Lexeme::Unclosed, source.len()),
    }
}

/// A backslash escapes the byte after it, so an escaped quote stays
/// inside the string.
fn cooked(source: &str, at: usize) -> (Lexeme, usize) {
    let bytes = source.as_bytes();
    let mut end = at + 1;
    while end < bytes.len() && bytes[end] != b'"' {
        end += if bytes[end] == b'\\' { 2 } else { 1 };
    }
    if end < bytes.len() {
        string(source, end + 1)
    } else {
        (Lexeme::Unclosed, bytes.len())
    }
}

fn string(source: &str, delimiter_end: usize) -> (Lexeme, usize) {
    (Lexeme::Str, suffix_end(source, delimiter_end))
}

/// A character literal holds one character, or a backslash escape that
/// ends at the first tick after the escaped character. Character literals
/// take precedence over lifetimes. Otherwise, a tick followed by a name
/// starts a lifetime.
fn ticked(source: &str, at: usize) -> (Lexeme, usize) {
    let mut chars = source[at + 1..].chars();
    let close = match (chars.next(), chars.next()) {
        (Some('\\'), Some(escaped)) => {
            let from = at + 2 + escaped.len_utf8();
            source[from..].find('\'').map(|tick| from + tick + 1)
        }
        (Some(only), Some('\'')) => Some(at + only.len_utf8() + 2),
        _ => None,
    };
    match close {
        Some(end) => (Lexeme::Char, suffix_end(source, end)),
        None => match name_end(source, at + 1) {
            end if end == at + 1 => (Lexeme::Punct, end),
            end => (Lexeme::Lifetime, end),
        },
    }
}

/// Block comments nest. An open comment runs to the end of `source`.
fn block_comment_end(source: &str, mut at: usize) -> usize {
    let bytes = source.as_bytes();
    let mut depth = 0usize;
    while let Some(pair) = bytes.get(at..at + 2) {
        match pair {
            b"/*" => (depth, at) = (depth + 1, at + 2),
            b"*/" if depth == 1 => return at + 2,
            b"*/" => (depth, at) = (depth - 1, at + 2),
            _ => at += 1,
        }
    }
    bytes.len()
}

const RAW_HASHES: usize = 255;

/// `token` must be a subslice of `source`. `raw_identifier` returns whether `r#` stands
/// immediately before `token` in `source`.
pub(crate) fn raw_identifier(source: &str, token: &str) -> bool {
    let start = token.as_ptr().addr().checked_sub(source.as_ptr().addr());
    start
        .and_then(|start| source.get(..start))
        .is_some_and(|ahead| ahead.ends_with("r#"))
}

/// `token` must be a subslice of `source`. After `token`, `string_value` expects `=` followed by a
/// string literal, past white space and comments, and decodes a plain literal with its escapes or a
/// raw literal. `string_value` returns `None` if either expected lexeme is missing or decoding fails.
pub(crate) fn string_value(source: &str, token: &str) -> Option<String> {
    let start = token.as_ptr().addr().checked_sub(source.as_ptr().addr())?;
    let mut at = start.checked_add(token.len())?;
    let mut next = || {
        while at < source.len() {
            let (kind, end) = lexeme(source, at);
            let text = &source[at..end];
            at = end;
            if !matches!(kind, Lexeme::Space | Lexeme::Comment) {
                return Some((kind, text));
            }
        }
        None
    };
    match next()? {
        (Lexeme::Punct, "=") => {}
        _ => return None,
    }
    match next()? {
        (Lexeme::Str, literal) => decoded(literal),
        _ => None,
    }
}

fn decoded(literal: &str) -> Option<String> {
    if let Some(raw) = literal.strip_prefix('r') {
        let hashes = raw.len() - raw.trim_start_matches('#').len();
        if hashes > RAW_HASHES {
            return None;
        }
        let body = raw.get(hashes..)?.strip_prefix('"')?;
        let body = body.strip_suffix("#".repeat(hashes).as_str())?;
        return body.strip_suffix('"').map(str::to_owned);
    }
    let body = literal.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::new();
    let mut chars = body.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next()? {
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            '0' => out.push('\0'),
            quoted @ ('\\' | '\'' | '"') => out.push(quoted),
            'x' => {
                let (high, low) = (chars.next()?.to_digit(16)?, chars.next()?.to_digit(16)?);
                let value = u8::try_from(high * 16 + low).ok().filter(u8::is_ascii)?;
                out.push(char::from(value));
            }
            'u' => {
                (chars.next()? == '{').then_some(())?;
                let mut digits = String::new();
                loop {
                    match chars.next()? {
                        '}' => break,
                        '_' if !digits.is_empty() => {}
                        digit if digit.is_ascii_hexdigit() => digits.push(digit),
                        _ => return None,
                    }
                }
                (1..=6).contains(&digits.len()).then_some(())?;
                out.push(char::from_u32(u32::from_str_radix(&digits, 16).ok()?)?);
            }
            '\r' if chars.next_if_eq(&'\n').is_none() => return None,
            '\n' | '\r' => {
                while chars
                    .next_if(|c| matches!(c, ' ' | '\t' | '\n' | '\r'))
                    .is_some()
                {}
            }
            _ => return None,
        }
    }
    Some(out)
}

/// Splits `source` into identifier, `::` and single-character tokens,
/// dropping whitespace and comments. Each closed string literal, including
/// its suffix, yields `""` and each closed char literal `''`. A cooked byte
/// or C string yields its `b` or `c` ahead of the `""`, and a byte char its
/// `b` ahead of the `''`. An unclosed string becomes `UNTERMINATED`. A
/// lifetime yields its tick and its name. Raw identifiers and raw lifetimes
/// lose their `r#` prefix.
pub(crate) fn tokens(source: &str) -> Vec<&str> {
    projected(source, false)
}

/// Splits `source` as [`tokens`] does, except that each closed string or char literal, with its prefix and
/// suffix, yields one token of its source text and each raw identifier keeps its `r#`.
pub(crate) fn literal_tokens(source: &str) -> Vec<&str> {
    projected(source, true)
}

fn projected(source: &str, literals: bool) -> Vec<&str> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < source.len() {
        let (kind, end) = lexeme(source, at);
        let text = &source[at..end];
        match kind {
            Lexeme::Space | Lexeme::Comment => {}
            Lexeme::Str | Lexeme::Char | Lexeme::Word if literals => out.push(text),
            Lexeme::Str => {
                if text.starts_with("b\"") || text.starts_with("c\"") {
                    out.push(&text[..1]);
                }
                out.push("\"\"");
            }
            Lexeme::Char => {
                if text.starts_with('b') {
                    out.push(&text[..1]);
                }
                out.push("''");
            }
            Lexeme::Unclosed => out.push(UNTERMINATED),
            Lexeme::Word => out.push(text.strip_prefix("r#").unwrap_or(text)),
            Lexeme::Lifetime => {
                let name = &text[1..];
                out.extend([&text[..1], name.strip_prefix("r#").unwrap_or(name)]);
            }
            Lexeme::Punct => out.push(text),
        }
        at = end;
    }
    out
}

/// Whether the attribute starting at `rest`, the tokens after a `#`,
/// contains a `path` token inside its outermost brackets.
pub(crate) fn attribute_names_path(rest: &[&str]) -> bool {
    let mut level = 0;
    for &token in rest.iter().skip_while(|&&t| t == "!") {
        match token {
            "[" => level += 1,
            "]" => {
                level -= 1;
                if level == 0 {
                    return false;
                }
            }
            "path" if level > 0 => return true,
            _ if level == 0 => return false,
            _ => {}
        }
    }
    false
}

/// How many `super` segments lead from `file`, a `/`-separated path
/// relative to the guarded root, back to that root's module: one per
/// directory, plus one unless the file is a `mod.rs`.
pub(crate) fn depth(file: &str) -> usize {
    let parts: Vec<&str> = file.split('/').collect();
    let dirs = parts.len() - 1;
    dirs + usize::from(parts.last() != Some(&"mod.rs"))
}

fn violations(file: &str, source: &str) -> Vec<String> {
    let mut tokens = tokens(source);
    if file == "guard_tests.rs" {
        let lexer_import = [
            "use",
            "unicode_ident",
            "::",
            "{",
            "is_xid_continue",
            ",",
            "is_xid_start",
            "}",
            ";",
        ];
        if tokens.starts_with(&lexer_import) {
            tokens.drain(..lexer_import.len());
        }
    }
    let depth = depth(file);
    let roots: &[&str] = if depth == 0 { &MOD_ROOTS } else { &CHILD_ROOTS };
    let at = |i: usize| tokens.get(i).copied().unwrap_or("");
    let mut found = Vec::new();
    if tokens.contains(&UNTERMINATED) {
        found.push(format!("{file}: {UNTERMINATED}"));
    }
    let mut run = 0;
    for i in 0..tokens.len() {
        let (token, next, after) = (at(i), at(i + 1), at(i + 2));
        if token == "crate" && next == "::" && after != ORACLE_ROOT {
            found.push(format!("{file}: crate path `crate::{after}`"));
        }
        if (token == "extern" && next == "crate") || FORBIDDEN_TOKENS.contains(&token) {
            found.push(format!("{file}: `{token}`"));
        }
        if token == "#" && attribute_names_path(&tokens[i + 1..]) {
            found.push(format!("{file}: `path` attribute"));
        }
        if token == "::" && !matches!(next, "std" | "core" | "alloc") {
            let previous = at(i.wrapping_sub(1));
            let continues = previous == ">" || ends_in_name(&tokens[..i]);
            if !continues {
                found.push(format!("{file}: absolute path `::{next}`"));
            }
        }
        if next == "::" && EXTERNAL_CRATES.contains(&token) && ends_in_name(&tokens[..=i]) {
            found.push(format!("{file}: external crate `{token}`"));
        }
        if token == "super" {
            run += 1;
            if run > depth {
                found.push(format!("{file}: path above the oracle"));
            }
        } else if token != "::" {
            run = 0;
        }
        if token == "use" {
            use_tree_violations(file, &tokens[i + 1..], roots, &[ORACLE_ROOT], &mut found);
        }
    }
    found
}

/// A root starts the statement or a branch of a brace group that itself sits
/// at a root position; a group after `::` holds suffixes of the path before
/// it. Each root must be one of `roots` or be `crate` followed by `::` and
/// the `home` tokens, the guarded module's path below the crate root. Past a
/// root, `super` is valid only in that root's leading `self`/`super` chain,
/// and a suffix group rejects both `super` and `crate`.
pub(crate) fn use_tree_violations(
    file: &str,
    after_use: &[&str],
    roots: &[&str],
    home: &[&str],
    found: &mut Vec<String>,
) {
    let end = after_use
        .iter()
        .position(|&t| t == ";")
        .unwrap_or(after_use.len());
    let statement = &after_use[..end];
    let mut groups: Vec<bool> = Vec::new();
    let mut at_root = true;
    let mut chain = false;
    for (j, &token) in statement.iter().enumerate() {
        match token {
            "{" => {
                groups.push(at_root);
                chain = false;
            }
            "," => {
                at_root = groups.last() == Some(&true);
                chain = false;
            }
            "}" => {
                groups.pop();
                at_root = false;
                chain = false;
            }
            _ if at_root => {
                let into_home = token == "crate"
                    && statement.get(j + 1) == Some(&"::")
                    && statement
                        .get(j + 2..)
                        .is_some_and(|rest| rest.starts_with(home));
                if !roots.contains(&token) && !into_home {
                    found.push(format!("{file}: use root `{token}`"));
                }
                at_root = false;
                chain = matches!(token, "self" | "super");
            }
            "::" => {}
            "super" if chain => {}
            "super" | "crate" => {
                found.push(format!(
                    "{file}: nested path in `use {}`",
                    statement.join("")
                ));
                chain = false;
            }
            _ => chain = false,
        }
    }
}

/// The bound of one source's length in bytes. The walk below holds each
/// file under a source root to it, and the rule scan's reader holds each
/// file it reads outside that root to the same bound.
pub(crate) const SOURCE_MAX: u64 = 4 << 20;

/// Appends every `.rs` file under `dir`, recursively, to `found` as its
/// path relative to `root` and its text.
///
/// # Panics
///
/// - If a directory or file under `dir` cannot be read.
/// - If a file path lies outside `root`.
/// - If a `.rs` file under `dir` is longer than `SOURCE_MAX` bytes.
/// - If `sources` encounters a symbolic link under `dir` or a `.rs` entry there whose type is special (such as a
///   FIFO, socket, or device).
pub(crate) fn sources(root: &Path, dir: &Path, found: &mut Vec<(String, String)>) {
    sources_within(root, dir, SOURCE_MAX, found);
}

pub(crate) fn sources_within(
    root: &Path,
    dir: &Path,
    limit: u64,
    found: &mut Vec<(String, String)>,
) {
    use std::io::Read;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let same = |seen: &fs::Metadata, entered: &fs::Metadata| {
        (seen.dev(), seen.ino()) == (entered.dev(), entered.ino())
    };
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let seen = fs::symlink_metadata(&path).unwrap();
        let kind = seen.file_type();
        assert!(!kind.is_symlink(), "{name}: a symbolic link");
        let source = path.extension().is_some_and(|ext| ext == "rs");
        if !kind.is_dir() && !source {
            continue;
        }
        if let Some(between) = TYPED.take() {
            between(&path);
        }
        if kind.is_dir() {
            let entered = fs::metadata(&path).unwrap();
            assert!(same(&seen, &entered), "{name}: replaced behind its type");
            sources_within(root, &path, limit, found);
            // A directory moved out from under its name while the scan
            // read its entries leaves the read entries' parent unknown.
            let left = fs::symlink_metadata(&path).unwrap();
            assert!(same(&seen, &left), "{name}: replaced during its listing");
            continue;
        }
        assert!(kind.is_file(), "{name}: no regular file");
        let mut opened = fs::OpenOptions::new();
        let file = opened
            .read(true)
            .custom_flags(NONBLOCK)
            .open(&path)
            .unwrap();
        let meta = file.metadata().unwrap();
        assert!(meta.is_file(), "{name}: no regular file");
        assert!(same(&seen, &meta), "{name}: replaced behind its type");
        let len = meta.len();
        assert!(len <= limit, "{name}: {len} bytes, above {limit}");
        let mut text = String::with_capacity(usize::try_from(len).unwrap());
        let read = file.take(limit.saturating_add(1)).read_to_string(&mut text);
        let len = read.unwrap() as u64;
        assert!(len <= limit, "{name}: {len} bytes, above {limit}");
        found.push((name, text));
    }
}

/// Linux's `O_NONBLOCK`, so an open of a FIFO that took a source's name returns at once. The oracle's import guard
/// holds this file to the standard library, which names no open flag.
const NONBLOCK: i32 = if cfg!(target_os = "linux") { 0o4000 } else { 0 };

thread_local! {
    /// `sources_within` takes and runs this callback with an entry's path between its read of the entry's type
    /// and its open of the entry.
    pub(crate) static TYPED: std::cell::RefCell<Option<Between>> =
        const { std::cell::RefCell::new(None) };
}

type Between = Box<dyn FnOnce(&Path)>;

/// Every `.rs` file under each `crates/*/src` directory as its path relative to the workspace root and its text, in
/// path order. The first call of a test process reads the files, and every call returns that one read.
///
/// # Panics
///
/// If a directory scan or file read fails.
pub(crate) fn workspace() -> &'static [(String, String)] {
    static FILES: OnceLock<Vec<(String, String)>> = OnceLock::new();
    FILES.get_or_init(|| {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        workspace_within(&root)
    })
}

/// Every `.rs` file under each `crates/*/src` directory of `root` as its path relative to `root` and its text, in
/// path order.
///
/// # Panics
///
/// - If an entry of `crates`, or an entry named `src` in a directory of `crates`, is a symbolic link.
/// - The scan requires a `src` directory in every `crates/*` directory containing a `Cargo.toml` entry and panics
///   if that requirement fails.
/// - The scan panics when the `src` directory of such a `crates/*` directory holds no `.rs` file at any depth.
/// - If a listing or the read of an entry's type fails.
/// - If [`sources`] panics under a `src` directory.
pub(crate) fn workspace_within(root: &Path) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let unlinked = |entry: &fs::DirEntry| {
        let kind = entry.file_type().unwrap();
        let path = entry.path();
        let name = path.strip_prefix(root).unwrap().to_string_lossy();
        assert!(!kind.is_symlink(), "{name}: a symbolic link");
        kind.is_dir()
    };
    for member in fs::read_dir(root.join("crates")).unwrap() {
        let member = member.unwrap();
        if !unlinked(&member) {
            continue;
        }
        let (mut manifest, mut scanned) = (false, false);
        let held = found.len();
        for entry in fs::read_dir(member.path()).unwrap() {
            let entry = entry.unwrap();
            manifest |= entry.file_name() == "Cargo.toml";
            if entry.file_name() == "src" && unlinked(&entry) {
                sources(root, &entry.path(), &mut found);
                scanned = true;
            }
        }
        let path = member.path();
        let name = path.strip_prefix(root).unwrap().to_string_lossy();
        assert!(
            scanned || !manifest,
            "{name}: a manifest and no src directory"
        );
        assert!(
            found.len() > held || !manifest,
            "{name}: a src directory with no Rust source"
        );
    }
    found.sort();
    found
}

pub(crate) fn test_source(path: &str) -> bool {
    let mut parts = path.rsplit('/');
    let name = parts.next().unwrap_or_default();
    name == "tests.rs" || name.ends_with("_tests.rs") || parts.any(|dir| dir.ends_with("_tests"))
}

/// Cargo binds each dependency key as a crate root, replacing `-` with `_`,
/// even when `package` names a different source package.
fn manifest_crates(manifest: &str) -> Vec<String> {
    let mut found: Vec<String> = manifest_dependencies(manifest)
        .into_iter()
        .map(|(_, key)| key.replace('-', "_"))
        .collect();
    found.sort();
    found
}

/// `manifest_dependencies` returns `(kind, key)` pairs in file order: one
/// for each key line under a dependency table header and one for each
/// dotted `[<kind>.<key>]` header. A dependency table header is a header
/// whose text ends in `dependencies`, target-specific tables included.
/// The kind is the header's `.`-separated segment that ends in
/// `dependencies`, such as `dev-dependencies`, with `_` read as `-`. For a
/// key line, the key is the text before `=` with whitespace and then `"`
/// trimmed from its ends, up to its first `.`. For a dotted header, the key
/// is the text after the last `dependencies.`. Lines starting with `#` are
/// skipped.
pub(crate) fn manifest_dependencies(manifest: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut kind = None;
    for line in manifest.lines().map(str::trim) {
        if let Some(header) = line.strip_prefix('[') {
            let header = header.split(']').next().unwrap_or("");
            kind = header.strip_suffix("dependencies").map(table_kind);
            if let Some((table, name)) = header.rsplit_once("dependencies.") {
                found.push((table_kind(table), name.to_owned()));
            }
        } else if let Some(kind) = &kind
            && !line.starts_with('#')
            && let Some((key, _)) = line.split_once('=')
        {
            let key = key.trim().trim_matches('"');
            let name = key.split('.').next().unwrap_or(key);
            found.push((kind.clone(), name.to_owned()));
        }
    }
    found
}

/// `prefix` is the header text before `dependencies`. Its last
/// `.`-separated segment supplies the kind's prefix, with `_` read as `-`.
fn table_kind(prefix: &str) -> String {
    let segment = prefix.rsplit('.').next().unwrap_or("");
    format!("{}dependencies", segment.replace('_', "-"))
}

#[test]
fn oracle_sources_import_only_std_and_oracle_submodules() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/oracle");
    let mut files = Vec::new();
    sources(&dir, &dir, &mut files);
    for expected in ["mod.rs", "row.rs", "history.rs", "guard_tests.rs"] {
        assert!(
            files.iter().any(|(name, _)| name == expected),
            "{expected} missing"
        );
    }
    let found: Vec<String> = files
        .iter()
        .flat_map(|(name, source)| violations(name, source))
        .collect();
    assert!(found.is_empty(), "{found:#?}");
}

/// All but three crates in `EXTERNAL_CRATES` appear in exactly one manifest
/// dependency table; `kept_threads`, `serde` and `serde_json` each appear in
/// two.
#[test]
fn external_crates_list_every_manifest_dependency() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let manifest = fs::read_to_string(path).unwrap();
    let mut expected = EXTERNAL_CRATES.map(str::to_string).to_vec();
    expected.extend(["kept_threads", "serde", "serde_json"].map(str::to_owned));
    expected.sort();
    assert_eq!(manifest_crates(&manifest), expected);
}

/// The supervisor's parser is a dependency of the worker crate only in
/// the `cfg(protocol_contract)` dev-dependency table, so a build without
/// that cfg links none of it; `external_crates_list_every_manifest_dependency`
/// refuses a second declaration.
#[test]
fn the_parser_is_a_dependency_only_under_the_contract_cfg() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let manifest = fs::read_to_string(path).unwrap();
    assert_eq!(contract_table(&manifest), ["campaign_supervisor"]);
    // A commented header names no table.
    let commented =
        "# [target.'cfg(protocol_contract)'.dev-dependencies]\n[dev-dependencies]\nplain = \"1\"\n";
    assert!(contract_table(commented).is_empty());
}

/// The crates the `cfg(protocol_contract)` dev-dependency table of
/// `manifest` names: the lines after its header line up to the next table
/// header.
fn contract_table(manifest: &str) -> Vec<String> {
    let header = "[target.'cfg(protocol_contract)'.dev-dependencies]";
    let mut lines = manifest.lines().skip_while(|line| line.trim() != header);
    let Some(first) = lines.next() else {
        return Vec::new();
    };
    let table: Vec<&str> = lines
        .take_while(|line| !line.trim_start().starts_with('['))
        .collect();
    manifest_crates(&format!("{first}\n{}", table.join("\n")))
}

#[test]
fn manifest_crates_reads_every_dependency_table_form() {
    let manifest = r#"
[package]
name = "not-a-dependency"

[dependencies]
plain = "1"
dashed-name = { version = "1" }
renamed = { package = "original", version = "1" }
inherited.workspace = true
# commented = "1"

[dev-dependencies]
dev-only = "1"

[build-dependencies]
build_only = "1"

[target.'cfg(all(target_os = "linux", target_pointer_width = "64"))'.dependencies]
linux-only = "1"

[target.'cfg(loom)'.dev-dependencies] # model checking
model = "1"

[dependencies.table-form]
version = "1"

[features]
extra = ["dep:plain"]
"#;
    assert_eq!(
        manifest_crates(manifest),
        [
            "build_only",
            "dashed_name",
            "dev_only",
            "inherited",
            "linux_only",
            "model",
            "plain",
            "renamed",
            "table_form",
        ]
    );
}

/// `literal_spans` returns the inclusive byte offsets of each comment,
/// string and character lexeme in `text`.
fn literal_spans(text: &str) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let (kind, end) = lexeme(text, at);
        if matches!(kind, Lexeme::Comment | Lexeme::Str | Lexeme::Char) {
            found.push((at, end - 1));
        }
        at = end;
    }
    found
}

#[test]
fn a_string_value_joins_a_continued_line_and_has_no_value_behind_a_backslash_and_a_lone_carriage_return()
 {
    let value = |literal: &str| {
        let source = format!("feature = {literal}");
        string_value(&source, &source[.."feature".len()])
    };
    for continued in [
        "\"meas\\\nure\"",
        "\"meas\\\n    ure\"",
        "\"meas\\\r\n\t ure\"",
        "\"meas\\\n\n \r\n\rure\"",
        "\"measure\\\n  \"",
        "\"\\\n measure\"",
    ] {
        assert_eq!(
            value(continued).as_deref(),
            Some("measure"),
            "{continued:?}"
        );
    }
    assert_eq!(value("\"a \\\n b\\\n  \\n c\"").as_deref(), Some("a b\n c"));
    for lone in ["\"meas\\\rure\"", "\"measure\\\r\"", "\"meas\\\r ure\""] {
        assert_eq!(value(lone), None, "{lone:?}");
    }
    assert_eq!(value("\"meas\\ ure\""), None);
}

#[test]
fn a_raw_string_is_one_literal() {
    for (text, literals) in [
        (r#"(r"a\", "b")"#, vec![(1, 5), (8, 10)]),
        (r##"f(r#"a ")" b"#, c)"##, vec![(2, 13)]),
        (r##"[br#"a"b"#, 0]"##, vec![(1, 9)]),
        (r#"(bar"\"", "z")"#, vec![(4, 7), (10, 12)]),
        (r###"f(r##"a "#)" b"##, c)"###, vec![(2, 16)]),
        (r##"(r#gen, r#"x"#)"##, vec![(8, 13)]),
        (r##"(r#"a \"#)"##, vec![(1, 8)]),
        (r#"r"a\" (x)"#, vec![(0, 4)]),
        (r#"(r"", x)"#, vec![(1, 3)]),
        (r#"(b"\"", x)"#, vec![(1, 5)]),
        (r#"(c"\"", x)"#, vec![(1, 5)]),
        (r##"(cr#"a"b"#, 0)"##, vec![(1, 9)]),
        (r#"(_r"\"", x)"#, vec![(3, 6)]),
        (r#"(0r"\"", x)"#, vec![(3, 6)]),
        (r#"(ér"\"", x)"#, vec![(4, 7)]),
        (r#"(abr"\"", x)"#, vec![(4, 7)]),
        (r#"('r"a\"b")"#, vec![(3, 8)]),
        (r##"(r#r"\"")"##, vec![(4, 7)]),
        (r#"("a"r"\"")"#, vec![(1, 4), (5, 8)]),
        (r#"("a"br"\"")"#, vec![(1, 5), (6, 9)]),
        (r##"(r#"a"#r"\"")"##, vec![(1, 7), (8, 11)]),
        (r#"(#r"\")"#, vec![(2, 5)]),
        (r##"("a"#r"\")"##, vec![(1, 3), (5, 8)]),
        (r##"("a"r#r"\")"##, vec![(1, 4), (6, 9)]),
        (r##"(cr#"a"r"b"#, 0)"##, vec![(1, 11)]),
        (r##"(/* r#" */ r#"x"#, y)"##, vec![(1, 9), (11, 16)]),
        (r#"(/* a /* b */ " */ x)"#, vec![(1, 17)]),
        (r#"("/*", x)"#, vec![(1, 4)]),
        (r##"("a"r"\""#r"\")"##, vec![(1, 4), (5, 8), (10, 13)]),
        (r###"(r##"a"##r"\"")"###, vec![(1, 9), (10, 13)]),
        (r##"(/* r#" */"a"#r"\")"##, vec![(1, 9), (10, 12), (14, 17)]),
        (r##"(ar#r"\")"##, vec![(4, 7)]),
        (r#"(cr"a\", x)"#, vec![(1, 6)]),
        (r#"(/*/ x */)"#, vec![(1, 8)]),
        (r#"(/* /*/ */ */)"#, vec![(1, 12)]),
        (r###"f(r##"a "x# "b"##, c)"###, vec![(2, 16)]),
        (r#"('\"', '"', "x")"#, vec![(1, 4), (7, 9), (12, 14)]),
        (
            r##"(r#"a"#r#"b"#r"\" "c", '"')"##,
            vec![(1, 7), (9, 11), (13, 16), (18, 20), (23, 25)],
        ),
        (r##"(br#"a"#r"\"" '"')"##, vec![(1, 8), (9, 12), (14, 16)]),
        (r##"('r#r"\" '"')"##, vec![(5, 10)]),
        (r#"(/* /* /* */ */ */)"#, vec![(1, 17)]),
        (r#"("", x)"#, vec![(1, 2)]),
        (r##"f("#bigint")"##, vec![(2, 10)]),
        ("(\u{2028}r\"a\\\", \"b\")", vec![(4, 8), (11, 13)]),
        (r#"('\'','"')"#, vec![(1, 4), (6, 8)]),
        (r#"('é','"')"#, vec![(1, 4), (6, 8)]),
        (r##"(r#r#r"\", x)"##, vec![(5, 8)]),
        (r###"(r##"a "#r"\") b"##, tail)"###, vec![(1, 18)]),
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
        assert_eq!(literal_spans(text), literals, "{text}");
    }
    for marks in 1..=8 {
        let (full, short) = ("#".repeat(marks), "#".repeat(marks - 1));
        let text = format!("r{full}\"a \"{short} \"b\"{full}");
        assert_eq!(literal_spans(&text), [(0, text.len() - 1)], "{text}");
        let suffixed = format!("{text}r\"\\\"\" '\"'");
        let (string, character) = (text.len() + 1, text.len() + 6);
        assert_eq!(
            literal_spans(&suffixed),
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
            _ if ahead.is_ascii_digit() || is_xid_start(ahead) => (at + 1, at + 2),
            _ => (at, at + 2),
        };
        assert_eq!(literal_spans(&text), [literal], "{ahead:?}");
    }
    for open in [r##"(r#"a", "b")"##, r#"("a)"#] {
        assert_eq!(lexeme(open, 1), (Lexeme::Unclosed, open.len()), "{open}");
    }
    let groups = "\"a\"#r\"x\" ".repeat(64);
    let literals: Vec<_> = (0..64)
        .flat_map(|group| [(group * 9, group * 9 + 2), (group * 9 + 4, group * 9 + 7)])
        .collect();
    assert_eq!(literal_spans(&groups), literals);
}

/// `tokens` consumes a literal's suffix with the literal and a lifetime's
/// name with its tick. An `r`, `br` or `cr` in either position belongs to
/// that token, and the quote behind it starts an ordinary string.
#[test]
fn a_quote_behind_a_suffix_or_a_lifetimes_name_starts_an_ordinary_string() {
    for (source, expected) in [
        (r##"r#"a"#r"\"" x"##, vec!["\"\"", "\"\"", "x"]),
        (r#""a"br"\"" x"#, vec!["\"\"", "\"\"", "x"]),
        (r#"'a'r"\"" x"#, vec!["''", "\"\"", "x"]),
        (
            r##"r#"a"#tag "b"é 'c'x z"##,
            vec!["\"\"", "\"\"", "''", "z"],
        ),
        (r#"'r"a\"b" x"#, vec!["'", "r", "\"\"", "x"]),
        (r##"r#r#r"\" x"##, vec!["r", "#", "\"\"", "x"]),
        (
            "'r#x: &'static r#type",
            vec!["'", "x", ":", "&", "'", "static", "type"],
        ),
        (
            r#"b"a" b'"' c"x" 1u8"#,
            vec!["b", "\"\"", "b", "''", "c", "\"\"", "1u8"],
        ),
    ] {
        assert_eq!(tokens(source), expected, "{source}");
    }
}

#[test]
fn cooked_prefixes_share_a_lexeme_and_project_a_separate_token() {
    for (text, kind, mark, placeholder) in [
        ("b\"word\"suffix", Lexeme::Str, "b", "\"\""),
        ("c\"x\"tag", Lexeme::Str, "c", "\"\""),
        ("b'x'tag", Lexeme::Char, "b", "''"),
    ] {
        assert_eq!(lexeme(text, 0), (kind, text.len()), "{text}");
        assert_eq!(tokens(text), [mark, placeholder], "{text}");
        assert_eq!(literal_tokens(text), [text], "{text}");
    }
}

#[test]
fn literal_tokens_differ_from_tokens_only_at_closed_literals_and_raw_identifiers() {
    let source = "f(b\"a\"x, 'c', r#\"d\"#, b'e', r#type, 'r#g, \"h";
    let kept = ["b\"a\"x", "'c'", "r#\"d\"#", "b'e'", "r#type"];
    let open = ["'", "g", ",", UNTERMINATED];
    let head = [
        "f", "(", kept[0], ",", kept[1], ",", kept[2], ",", kept[3], ",", kept[4], ",",
    ];
    assert_eq!(literal_tokens(source), [&head[..], &open[..]].concat());
    let erased = [
        "f", "(", "b", "\"\"", ",", "''", ",", "\"\"", ",", "b", "''", ",", "type", ",",
    ];
    assert_eq!(tokens(source), [&erased[..], &open[..]].concat());
}

#[test]
fn pattern_whitespace_separates_source_tokens() {
    assert_eq!(
        tokens("use\u{200e}std::mem;\u{200f}next"),
        ["use", "std", "::", "mem", ";", "next"]
    );
}

#[test]
fn an_unclosed_string_produces_only_the_unterminated_finding() {
    assert_eq!(
        violations("row.rs", "let _ = ::fixture::Thing;"),
        ["row.rs: absolute path `::fixture`"]
    );
    for text in [
        r##"let _ = r#"::fixture::Thing"##,
        r#"let _ = "::fixture::Thing"#,
    ] {
        assert_eq!(
            violations("row.rs", text),
            [format!("row.rs: {UNTERMINATED}")]
        );
    }
}

#[test]
fn a_label_or_number_supplies_no_path_prefix() {
    assert!(violations("row.rs", "let _ = a\u{301}::Thing;").is_empty());
    assert!(violations("row.rs", "break 'libc ::std::mem::drop(value);").is_empty());
    assert_eq!(
        violations("row.rs", "let _ = libc::Thing;"),
        ["row.rs: external crate `libc`"]
    );
    for text in [
        "marker!(1 ::fixture::Thing);",
        "break 'a\u{301} ::fixture::Thing;",
    ] {
        assert_eq!(
            violations("row.rs", text),
            ["row.rs: absolute path `::fixture`"],
            "{text}"
        );
    }
}

#[test]
fn identifier_continuation_keeps_raw_prefixes_in_their_own_lexeme() {
    assert_eq!(
        tokens("a\u{301}r\"\\\"\" tail"),
        ["a\u{301}r", "\"\"", "tail"]
    );
    assert_eq!(
        tokens("\"a\"s\u{301}r\"\\\"\" tail"),
        ["\"\"", "\"\"", "tail"]
    );
    assert_eq!(tokens("\"a\"4"), ["\"\"", "4"]);
    assert_eq!(
        tokens("r#4 'a'4\u{a0}\u{0661}word"),
        ["r", "#", "4", "''", "4", "\u{a0}", "\u{0661}", "word"]
    );
}

#[test]
fn the_identifier_table_import_is_scoped_to_the_test_lexer() {
    let import = "use unicode_ident::{is_xid_continue, is_xid_start};";
    assert!(violations("guard_tests.rs", import).is_empty());
    assert!(!violations("row.rs", import).is_empty());
    for prefix in ["pub ", "pub(crate) ", "#[cfg(test)] ", import] {
        let findings = violations("guard_tests.rs", &format!("{prefix}{import}"));
        assert!(
            findings
                .iter()
                .any(|finding| finding.contains("external crate `unicode_ident`")),
            "{findings:?}"
        );
    }
    assert!(!violations("guard_tests.rs", "use unicode_ident::UnicodeVersion;").is_empty());
    assert!(
        !violations(
            "guard_tests.rs",
            &format!("{import} use unicode_ident::UnicodeVersion;")
        )
        .is_empty()
    );
}

#[test]
fn the_guard_flags_production_and_external_imports() {
    let krate = "crate::";
    let flagged = [
        ("row.rs", format!("use {krate}storage::record::crc32c;")),
        ("row.rs", format!("use {krate}index::{{Key, Identity}};")),
        (
            "row.rs",
            "use super::super::storage::ledger::EngineBudget;".to_string(),
        ),
        ("mod.rs", "use super::net::frame::parse;".to_string()),
        (
            "row.rs",
            format!("let crc = {krate}storage::record::checksum(bytes);"),
        ),
        ("row.rs", "use sha2::Sha256;".to_string()),
        ("row.rs", "use libfuzzer_sys::fuzz_target;".to_string()),
        (
            "row.rs",
            "let mac = subtle::ConstantTimeEq::ct_eq(a, b);".to_string(),
        ),
        (
            "row.rs",
            "include!(\"../storage/allocation.rs\");".to_string(),
        ),
        (
            "row.rs",
            "use super::{super::storage::Storage};".to_string(),
        ),
        (
            "row.rs",
            "use super::{self as o, super::index::Key};".to_string(),
        ),
        (
            "row.rs",
            "fn f() { use proptest::prelude::any; }".to_string(),
        ),
        ("row.rs", "pub use foo::Bar;".to_string()),
        ("row.rs", "#[cfg(x)] use foo::Bar;".to_string()),
        ("row.rs", format!("use {krate}oracle_extra::Table;")),
        (
            "row.rs",
            format!("let s = r#\"a\"b\"#; use {krate}storage::Storage;"),
        ),
        (
            "row.rs",
            format!("/* \" */ use {krate}storage::Secret; /* \" */"),
        ),
        (
            "row.rs",
            format!("let q = '\\\"'; let v = {krate}storage::Secret::X; let p = '\"';"),
        ),
        ("row.rs", "let v = crate ::storage::Secret::X;".to_string()),
        ("row.rs", "extern  crate self as ic;".to_string()),
        ("row.rs", "include !(\"../storage/mod.rs\");".to_string()),
        (
            "row.rs",
            "# [path = \"../storage/mod.rs\"] mod s;".to_string(),
        ),
        ("row.rs", "use{tokio::x};".to_string()),
        ("row.rs", "let v = ::sha2::Sha256::new();".to_string()),
        ("row.rs", "::sha2::Sha256::new();".to_string()),
        (
            "row.rs",
            "let r#x = 1; let y = r#x + crate::storage::SECRET;".to_string(),
        ),
        ("row.rs", "let s = r#\"open; crate::storage::X".to_string()),
        (
            "row.rs",
            "macro_rules! p { ($a:tt) => { $a::storage::SECRET } } p!(crate);".to_string(),
        ),
        (
            "row.rs",
            "use core::include as inc; super::inc!(\"../storage/mod.rs\");".to_string(),
        ),
        (
            "row.rs",
            "#[cfg_attr(all(), path = \"../storage/mod.rs\")] mod loaded;".to_string(),
        ),
        (
            "row.rs",
            "#![path = \"../storage\"] mod loaded;".to_string(),
        ),
        ("row.rs", "let s = \"unterminated;".to_string()),
        (
            "row.rs",
            "impl ::subtle::ConstantTimeEq for Row {}".to_string(),
        ),
        (
            "row.rs",
            "for _ in ::memchr::memchr_iter(1, b) {}".to_string(),
        ),
        ("row.rs", "if ::libc::getpid() > 0 {}".to_string()),
        (
            "row.rs",
            "let d: &dyn ::subtle::ConstantTimeEq = x;".to_string(),
        ),
        (
            "row.rs",
            "#[cfg_attr(all(), rustfmt::skip[x], path = \"../storage/mod.rs\")] mod loaded;"
                .to_string(),
        ),
        (
            "checker/search.rs",
            "use super::super::super::storage::Storage;".to_string(),
        ),
        (
            "row.rs",
            "use {std::mem, sha2 as hash}; let h = hash::Sha256::default();".to_string(),
        ),
        (
            "row.rs",
            "use {std::fmt, {core::mem, tokio as t}};".to_string(),
        ),
        (
            "row.rs",
            "use crate as oracle; let s = oracle::storage::Secret;".to_string(),
        ),
    ];
    for (file, source) in &flagged {
        assert!(!violations(file, source).is_empty(), "{file}: {source}");
    }
    let admitted = [
        (
            "row.rs",
            "use std::collections::HashSet;\nuse super::ids::KeyId;".to_string(),
        ),
        ("mod.rs", "mod row;\nuse self::row::Row;".to_string()),
        ("row.rs", format!("use {krate}oracle::row::Row;")),
        ("row.rs", "// use sha2::Sha256;\nuse std::fmt;".to_string()),
        (
            "row.rs",
            "let text = \"use sha2::Sha256; crate::index\";".to_string(),
        ),
        (
            "row.rs",
            "let hashed = my_sha2::digest(b);\nuse core::mem;".to_string(),
        ),
        (
            "checker/search.rs",
            "use super::super::row::Row;".to_string(),
        ),
        ("checker/mod.rs", "use super::row::Row;".to_string()),
        ("row.rs", "let reuse = 1; let user = reuse;".to_string()),
        (
            "row.rs",
            "use std::path::Path; #[derive(Debug)] struct S; let r#type = 1;".to_string(),
        ),
        (
            "row.rs",
            "let s = r#\"use sha2::X\"#; use super::row::Row;".to_string(),
        ),
        (
            "row.rs",
            "let c = '\"'; let l: &'static str = \"crate::index\";".to_string(),
        ),
        (
            "row.rs",
            "pub(crate) struct S; let v = Vec::<u8>::new();".to_string(),
        ),
        (
            "row.rs",
            "/* use sha2::X; /* nested */ crate::index */ use std::fmt;".to_string(),
        ),
        ("row.rs", "use {std::fmt, super::row::Row};".to_string()),
        (
            "row.rs",
            format!("use {{{krate}oracle::row::Row, std::fmt}};"),
        ),
        (
            "row.rs",
            "use std::{fmt, collections::{HashMap, HashSet}};".to_string(),
        ),
    ];
    for (file, source) in &admitted {
        assert!(violations(file, source).is_empty(), "{file}: {source}");
    }
}

#[test]
fn a_byte_escape_takes_exactly_two_hexadecimal_digits() {
    assert_eq!(decoded(r#""\x6deasure""#).as_deref(), Some("measure"));
    assert_eq!(decoded(r#""\x6Deasure""#).as_deref(), Some("measure"));
    for refused in [r#""\x+6""#, r#""\x6""#, r#""\x6g""#, r#""\x80""#, r#""\x""#] {
        assert_eq!(decoded(refused), None, "{refused}");
    }
}
