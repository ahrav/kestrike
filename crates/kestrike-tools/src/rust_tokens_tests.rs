use std::fs::OpenOptions;
use std::io::Read;
use std::ops::Range;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::Command;

use proc_macro2::TokenStream;
use ra_ap_rustc_lexer::{self as lexer, FrontmatterAllowed, TokenKind};

use crate::rust_tokens::{Bracket, Entry, Kind, LiteralKind, Reason, Refusal, Tokens, read};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Leaf {
    Ident { raw: bool },
    Lifetime,
    Literal(LiteralKind, Option<Range<usize>>),
    Sign,
    Open,
    Close,
    Doc,
}

type Leaves = Vec<(Range<usize>, Leaf)>;

fn lexed(text: &str) -> Result<Leaves, String> {
    let bom = if text.starts_with('\u{feff}') { 3 } else { 0 };
    let mut at = bom + lexer::strip_shebang(&text[bom..]).unwrap_or(0);
    let mut brackets = Vec::new();
    let mut leaves = Vec::new();
    for token in lexer::tokenize(&text[at..], FrontmatterAllowed::Yes) {
        let range = at..at + token.len as usize;
        at = range.end;
        let flag = |what: &str| Err(format!("{what} at byte {}", range.start));
        let leaf = match token.kind {
            TokenKind::Whitespace
            | TokenKind::LineComment { doc_style: None }
            | TokenKind::BlockComment {
                doc_style: None,
                terminated: true,
            } => continue,
            TokenKind::LineComment { doc_style: Some(_) }
            | TokenKind::BlockComment {
                doc_style: Some(_),
                terminated: true,
            } => Leaf::Doc,
            TokenKind::Ident => Leaf::Ident { raw: false },
            TokenKind::RawIdent => Leaf::Ident { raw: true },
            TokenKind::Lifetime {
                starts_with_number: false,
            }
            | TokenKind::RawLifetime => Leaf::Lifetime,
            TokenKind::Lifetime {
                starts_with_number: true,
            } if lexer::is_ident(&text[range.start + 1..range.end]) => Leaf::Lifetime,
            TokenKind::Literal { kind, suffix_start } => {
                match lexed_literal(range.start, kind, range.start + suffix_start as usize) {
                    Some(leaf) => leaf,
                    None => return flag(&format!("{kind:?}")),
                }
            }
            TokenKind::OpenParen | TokenKind::OpenBracket | TokenKind::OpenBrace => {
                brackets.push(token.kind);
                Leaf::Open
            }
            TokenKind::CloseParen | TokenKind::CloseBracket | TokenKind::CloseBrace => {
                let partner = match token.kind {
                    TokenKind::CloseParen => TokenKind::OpenParen,
                    TokenKind::CloseBracket => TokenKind::OpenBracket,
                    _ => TokenKind::OpenBrace,
                };
                if brackets.pop() != Some(partner) {
                    return flag("a bracket without its partner");
                }
                Leaf::Close
            }
            TokenKind::Semi
            | TokenKind::Comma
            | TokenKind::Dot
            | TokenKind::At
            | TokenKind::Pound
            | TokenKind::Tilde
            | TokenKind::Question
            | TokenKind::Colon
            | TokenKind::Dollar
            | TokenKind::Eq
            | TokenKind::Bang
            | TokenKind::Lt
            | TokenKind::Gt
            | TokenKind::Minus
            | TokenKind::And
            | TokenKind::Or
            | TokenKind::Plus
            | TokenKind::Star
            | TokenKind::Slash
            | TokenKind::Caret
            | TokenKind::Percent => Leaf::Sign,
            other => return flag(&format!("{other:?}")),
        };
        leaves.push((range, leaf));
    }
    if !brackets.is_empty() {
        return Err("a bracket without its partner at the end".to_owned());
    }
    Ok(leaves)
}

fn lexed_literal(start: usize, kind: lexer::LiteralKind, suffix: usize) -> Option<Leaf> {
    use lexer::LiteralKind as Lexed;
    let (kind, open, close) = match kind {
        Lexed::Int {
            empty_int: false, ..
        } => return Some(Leaf::Literal(LiteralKind::Integer, None)),
        Lexed::Float {
            empty_exponent: false,
            ..
        } => return Some(Leaf::Literal(LiteralKind::Float, None)),
        Lexed::Str { terminated: true } => (LiteralKind::Str, 1, 1),
        Lexed::ByteStr { terminated: true } => (LiteralKind::ByteStr, 2, 1),
        Lexed::CStr { terminated: true } => (LiteralKind::CStr, 2, 1),
        Lexed::Char { terminated: true } => (LiteralKind::Char, 1, 1),
        Lexed::Byte { terminated: true } => (LiteralKind::Byte, 2, 1),
        Lexed::RawStr { n_hashes: Some(n) } => {
            (LiteralKind::RawStr, 2 + usize::from(n), 1 + usize::from(n))
        }
        Lexed::RawByteStr { n_hashes: Some(n) } => (
            LiteralKind::RawByteStr,
            3 + usize::from(n),
            1 + usize::from(n),
        ),
        Lexed::RawCStr { n_hashes: Some(n) } => {
            (LiteralKind::RawCStr, 3 + usize::from(n), 1 + usize::from(n))
        }
        _ => return None,
    };
    Some(Leaf::Literal(kind, Some(start + open..suffix - close)))
}

fn leaves(tokens: &Tokens) -> Leaves {
    let mut leaves = Vec::new();
    for entry in tokens.entries() {
        let range = entry.range();
        match entry.kind() {
            Kind::Ident { raw } => leaves.push((range, Leaf::Ident { raw: *raw })),
            Kind::Lifetime => leaves.push((range, Leaf::Lifetime)),
            Kind::Literal { kind, content } => {
                leaves.push((range, Leaf::Literal(*kind, content.clone())))
            }
            Kind::Punct => leaves.extend(range.map(|at| (at..at + 1, Leaf::Sign))),
            Kind::Group { open, close, .. } => {
                leaves.push((*open..*open + 1, Leaf::Open));
                leaves.push((*close..*close + 1, Leaf::Close));
            }
            Kind::DocComment => leaves.push((range, Leaf::Doc)),
        }
    }
    leaves.sort_by_key(|(range, _)| range.start);
    leaves
}

#[derive(Debug)]
enum Outcome {
    Same,
    BothRefuse(Refusal),
    ReaderRefuses(Refusal),
}

fn shape(text: &str, tokens: &Tokens) -> Result<(), String> {
    let entries = tokens.entries();
    let mut places = vec![0; entries.len() + 1];
    let mut open: Vec<(usize, usize)> = Vec::new();
    let (mut line, mut counted) = (1, 0);
    for (index, entry) in entries.iter().enumerate() {
        let range = entry.range();
        let fault = |what: &str| Err(format!("entry {index} at {range:?}: {what}"));
        if index > 0 && entries[index - 1].range().start >= range.start {
            return fault("starts at or before the entry ahead of it");
        }
        line += text[counted..range.start].matches('\n').count();
        counted = range.start;
        if entry.line() != line {
            return fault("names another line");
        }
        while open.last().is_some_and(|&(_, close)| close < range.start) {
            open.pop();
        }
        let holder = open.last().map(|&(group, _)| group);
        if entry.group() != holder {
            return fault("names another group than the innermost one that holds it");
        }
        if let Some(&(_, close)) = open.last()
            && range.end > close
        {
            return fault("stands outside its group's brackets");
        }
        let parent = holder.unwrap_or(entries.len());
        if entry.place() != places[parent] {
            return fault("holds another place");
        }
        places[parent] += 1;
        if let Kind::Group {
            bracket,
            open: first,
            close,
        } = entry.kind()
        {
            let pair = match bracket {
                Bracket::Parenthesis => "()",
                Bracket::Square => "[]",
                Bracket::Brace => "{}",
            };
            let found = (&text[*first..*first + 1], &text[*close..*close + 1]);
            if (*first, *close + 1) != (range.start, range.end) || found != (&pair[..1], &pair[1..])
            {
                return fault("holds other brackets");
            }
            open.push((index, *close));
        }
    }
    Ok(())
}

const OPERATORS: [&str; 25] = [
    "<<=", ">>=", "...", "..=", "&&", "||", "<<", ">>", "+=", "-=", "*=", "/=", "%=", "^=", "&=",
    "|=", "==", "!=", ">=", "<=", "..", "::", "->", "=>", "<-",
];

fn joined(text: &str, expected: &Leaves) -> Vec<Range<usize>> {
    let mut joined = Vec::new();
    let mut at = 0;
    while at < expected.len() {
        let mut end = at + 1;
        if expected[at].1 == Leaf::Sign {
            while expected.get(end).is_some_and(|(range, leaf)| {
                *leaf == Leaf::Sign && range.start == expected[end - 1].0.end
            }) {
                end += 1;
            }
            let run_end = expected[end - 1].0.end;
            let mut from = expected[at].0.start;
            while from < run_end {
                let rest = &text[from..run_end];
                let width = OPERATORS
                    .iter()
                    .filter(|operator| rest.starts_with(*operator))
                    .map(|operator| operator.len())
                    .max()
                    .unwrap_or(1);
                if ["::", "=>", "->", ".."].contains(&&rest[..width]) {
                    joined.push(from..from + width);
                }
                from += width;
            }
        }
        at = end;
    }
    joined
}

fn glue(text: &str, expected: &Leaves, tokens: &Tokens) -> Result<(), String> {
    let wanted = joined(text, expected);
    let found: Vec<Range<usize>> = tokens
        .entries()
        .iter()
        .filter(|entry| *entry.kind() == Kind::Punct && entry.range().len() > 1)
        .map(Entry::range)
        .collect();
    if wanted == found {
        return Ok(());
    }
    let at = wanted
        .iter()
        .zip(&found)
        .take_while(|(a, b)| a == b)
        .count();
    Err(format!(
        "joined signs differ at {at}: the rule gives {:?} and the reader {:?}",
        wanted.get(at),
        found.get(at)
    ))
}

fn lexed_texts(text: &str) -> Vec<&str> {
    lexed(text)
        .expect("the lexer leaves the row unflagged")
        .into_iter()
        .map(|(range, _)| &text[range])
        .collect()
}

fn compare(text: &str) -> Result<Outcome, String> {
    match (lexed(text), read(text)) {
        (Ok(expected), Ok(tokens)) => {
            shape(text, &tokens)?;
            let actual = leaves(&tokens);
            if expected == actual {
                glue(text, &expected, &tokens)?;
                return Ok(Outcome::Same);
            }
            let at = expected
                .iter()
                .zip(&actual)
                .take_while(|(a, b)| a == b)
                .count();
            Err(format!(
                "token {at} differs: the lexer gives {:?} and the reader {:?}",
                expected.get(at),
                actual.get(at)
            ))
        }
        (Err(_), Err(refusal)) => Ok(Outcome::BothRefuse(refusal)),
        (Ok(_), Err(refusal)) => Ok(Outcome::ReaderRefuses(refusal)),
        (Err(flag), Ok(_)) => Err(format!(
            "the lexer flags {flag} and the reader accepts the text"
        )),
    }
}

fn tracked_rust_files(top: &Path) -> Vec<String> {
    let git = |args: &[&str]| {
        let mut command = Command::new("git");
        command.args(args).current_dir(top);
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("GIT_") {
                command.env_remove(name);
            }
        }
        let output = command.output().expect("git starts");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let prefix = git(&["rev-parse", "--show-prefix"]);
    assert!(
        prefix == b"\n",
        "{}: no top of a work tree, prefix {:?}",
        top.display(),
        String::from_utf8_lossy(&prefix)
    );
    let listed = git(&["ls-files", "-z", "*.rs"]);
    let listed = String::from_utf8(listed).expect("the tracked paths are UTF-8");
    let Some(paths) = listed.strip_suffix('\0') else {
        panic!("the listing {listed:?} holds no path, or ends inside one");
    };
    paths.split('\0').map(str::to_owned).collect()
}

fn tracked_text(top: &Path, name: &str) -> String {
    let mut parent = top.to_path_buf();
    let components: Vec<&str> = name.split('/').collect();
    for component in &components[..components.len() - 1] {
        parent.push(component);
        let metadata =
            std::fs::symlink_metadata(&parent).unwrap_or_else(|error| panic!("{name}: {error}"));
        assert!(metadata.is_dir(), "{name}: {component} is no directory");
    }
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_CLOEXEC)
        .open(top.join(name))
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    let metadata = file
        .metadata()
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    assert!(metadata.is_file(), "{name}: no regular file");
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    String::from_utf8(bytes).unwrap_or_else(|_| panic!("{name}: no UTF-8"))
}

#[test]
fn every_tracked_rust_file_reads_as_the_lexer_reads_it() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let names = tracked_rust_files(&top);
    let mut compared = 0;
    for name in &names {
        let text = tracked_text(&top, name);
        match compare(&text) {
            Ok(Outcome::Same | Outcome::BothRefuse(_)) => compared += 1,
            Ok(Outcome::ReaderRefuses(refusal)) => {
                panic!("{name}:{}: {}", refusal.line(), refusal.reason())
            }
            Err(difference) => panic!("{name}: {difference}"),
        }
    }
    assert!(compared > 0);
    assert_eq!(compared, names.len());
}

macro_rules! members {
    ($($member:ident),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum Member {
            $($member),*
        }

        const MEMBERS: &[Member] = &[$(Member::$member),*];
    };
}

members!(
    ReservedRaw,
    UnknownEscape,
    LoneReturn,
    WideByte,
    NulInC,
    LongChar,
    DigitPastBase,
    BasedFraction,
    BasedExponent,
);

#[derive(Clone, Copy, Debug)]
enum Expect {
    Same,
    Refused(usize, Reason),
    Class(Member, usize, Reason),
    Compiled(&'static [&'static str]),
}

use Expect::{Class, Compiled, Refused, Same};
use Reason::{BasedFloat, EmptyExponent, Frontmatter, Gap, GuardedPrefix, Lex, Prefix};

#[rustfmt::skip]
const ROWS: &[(&str, Expect)] = &[
    ("#!/usr/bin/env run\nfn main() {}\n", Same),
    ("#![allow(unused)]\n", Same),
    ("#! [allow(unused)]\n", Same),
    ("#!/*c*/[allow(unused)]\n", Same),
    ("#!/*\nmod m;\n", Same),
    ("#!\n[allow(unused)]\n", Same),
    ("\u{feff}#!/usr/bin/env run\nfn main() {}\n", Same),
    ("\u{feff}#![allow(unused)]\n", Same),
    ("\u{feff}#! [allow(unused)]\n", Same),
    ("\u{feff}#!/*c*/[allow(unused)]\n", Same),
    ("\u{feff}#!/*\nmod m;\n", Same),
    ("\u{feff}#!\n[allow(unused)]\n", Same),
    ("#!\u{a0}[x]", Same),
    ("#!\u{200e}[x]", Same),
    ("---\n---\nfn main() {}\n", Refused(1, Frontmatter)),
    ("\u{feff}---\n---\n", Refused(1, Frontmatter)),
    ("#!/usr/bin/env cargo\n---\n---\n", Refused(2, Frontmatter)),
    ("\n\n---\n---\n", Refused(3, Frontmatter)),
    ("  ---\n---\n", Refused(1, Frontmatter)),
    ("---\n(", Refused(1, Frontmatter)),
    ("a\u{a0}b\n)", Refused(2, Lex)),
    ("ab\"s\"\na\u{a0}b", Refused(1, Prefix)),
    ("a\u{a0}b\nab\"s\"", Refused(1, Gap)),
    ("fn f(/*ERROR*/) {}", Same),
    ("\u{feff}\u{feff}fn f() {}", Refused(1, Gap)),
    ("#!/bin/sh\n\u{feff}fn main() {}\n", Refused(2, Lex)),
    ("a\u{200e}b", Same),
    ("a\u{200f}b", Same),
    ("a\u{2028}b", Same),
    ("a\u{c}b", Same),
    ("a\tb", Same),
    ("a\u{b}b", Same),
    ("a\u{85}b", Same),
    ("a\u{2029}b", Same),
    ("///d\r\nx", Same),
    ("//!d\r\nx", Same),
    ("//c\r\nx", Same),
    ("/** d\r\ne */x", Same),
    ("\"a\r\nb\" x", Same),
    ("a\u{a0}b", Refused(1, Gap)),
    ("a\u{2003}b", Refused(1, Gap)),
    ("a\u{202f}b", Refused(1, Gap)),
    ("a\u{3000}b", Refused(1, Gap)),
    ("a\u{1f}b", Refused(1, Lex)),
    ("a\u{b2}b", Refused(1, Lex)),
    ("a\u{200b}b", Refused(1, Lex)),
    ("a\u{0}b", Refused(1, Lex)),
    ("a\u{203f}b", Same),
    ("a\u{b7}b", Same),
    ("x\u{301}", Same),
    ("\u{301}x", Refused(1, Lex)),
    ("r#fence(1)", Same),
    ("$r#return", Same),
    ("\"a\"r\"\\\" /* \"", Same),
    ("r#x\u{301}r\"\\\" /* \"", Same),
    ("\"x\"check!()", Same),
    ("check!(a, cr\"x\")", Same),
    ("r#foo\"x\"", Same),
    ("break 'check !(ready);", Same),
    ("'r#a", Same),
    ("'a'b", Same),
    ("'a\"x\"", Same),
    ("k#x", Refused(1, Prefix)),
    ("foo\"x\"", Refused(1, Prefix)),
    ("foo#\"x\"#", Refused(1, Prefix)),
    ("foo'a'", Refused(1, Prefix)),
    ("_\"x\"", Refused(1, Prefix)),
    ("#\"x\"#", Refused(1, GuardedPrefix)),
    ("a ## b", Refused(1, GuardedPrefix)),
    ("'a#", Refused(1, Lex)),
    ("'1x", Refused(1, Lex)),
    ("/* open", Refused(1, Lex)),
    ("\"open", Refused(1, Lex)),
    ("r#\"open\"", Refused(1, Lex)),
    ("(open", Refused(1, Lex)),
    ("check!([x), c\"m\");", Refused(1, Lex)),
    ("a\rb", Same),
    ("// a\rb\nx", Same),
    ("a\r\nb", Same),
    ("\"a\\\n\r b\"", Same),
    ("b\"a\\\r\n\r\n\r b\"", Same),
    ("c\"a\\\n \r\tb\"", Same),
    ("\"a\\\\\n\rb\"", Class(Member::LoneReturn, 1, Lex)),
    ("x.\u{c}\nexpect(\"m\")", Same),
    ("1.0e", Refused(1, EmptyExponent)),
    ("1e+", Refused(1, EmptyExponent)),
    ("1else", Refused(1, EmptyExponent)),
    ("1e_+5", Refused(1, EmptyExponent)),
    ("0x", Refused(1, Lex)),
    ("0b", Refused(1, Lex)),
    ("0x1.;", Class(Member::BasedFraction, 1, BasedFloat)),
    ("(0o7.)", Class(Member::BasedFraction, 1, BasedFloat)),
    ("0b1. ", Class(Member::BasedFraction, 1, BasedFloat)),
    ("1e3", Same),
    ("1e-3", Same),
    ("1e+_5", Same),
    ("1f32", Same),
    ("1..2", Same),
    ("x.0.1", Same),
    ("0xE+1", Same),
    ("0x1..2", Same),
    ("0x1.foo()", Same),
    ("0b1e", Refused(1, BasedFloat)),
    ("0o7E+", Refused(1, BasedFloat)),
    ("0x1e", Same),
    ("0b1f32", Same),
    ("r#_", Class(Member::ReservedRaw, 1, Lex)),
    ("r#crate", Class(Member::ReservedRaw, 1, Lex)),
    ("r#self", Class(Member::ReservedRaw, 1, Lex)),
    ("r#super", Class(Member::ReservedRaw, 1, Lex)),
    ("r#Self", Class(Member::ReservedRaw, 1, Lex)),
    ("\"\\q\"", Class(Member::UnknownEscape, 1, Lex)),
    ("\"a\rb\"", Class(Member::LoneReturn, 1, Lex)),
    ("/// a\rb\nfn f() {}", Class(Member::LoneReturn, 1, Lex)),
    ("b\"\u{e9}\"", Class(Member::WideByte, 1, Lex)),
    ("c\"a\\0b\"", Class(Member::NulInC, 1, Lex)),
    ("'ab'", Class(Member::LongChar, 1, Lex)),
    ("0b12", Class(Member::DigitPastBase, 1, Lex)),
    ("0o8", Class(Member::DigitPastBase, 1, Lex)),
    ("0b1e5", Class(Member::BasedExponent, 1, BasedFloat)),
    ("0o7e-2", Class(Member::BasedExponent, 1, BasedFloat)),
    ("0b1.", Class(Member::BasedFraction, 1, BasedFloat)),
    ("", Same),
    ("\u{feff}", Same),
    (" // c\n/* d */\n", Same),
    ("cr#\"x\"#s", Same),
    ("br##\"v\"##s", Same),
    ("b'z'u8", Same),
    ("1e1\u{301}", Refused(1, Lex)),
    ("1.5e1\u{b7}", Refused(1, Lex)),
    ("1e5_\u{200c}", Refused(1, Lex)),
    ("'\u{2139}", Compiled(&["'\u{2139}"])),
    ("'a\u{1f600}", Refused(1, Lex)),
    (
        "pub fn f<'\u{2139}>(x: &'\u{2139} u8) -> &'\u{2139} u8 { x }",
        Compiled(&["pub", "fn", "f", "<", "'\u{2139}", ">", "(", "x", ":", "&", "'\u{2139}", "u8", ")", "-", ">", "&", "'\u{2139}", "u8", "{", "x", "}"]),
    ),
    ("'b\"x\"", Compiled(&["'b", "\"x\""])),
    ("'r\"x\"", Compiled(&["'r", "\"x\""])),
    ("'c\"x\"", Compiled(&["'c", "\"x\""])),
    ("'br\"x\"", Compiled(&["'br", "\"x\""])),
    ("'cr\"x\"", Compiled(&["'cr", "\"x\""])),
    ("'b\"\u{e9}\"", Compiled(&["'b", "\"\u{e9}\""])),
    ("'r\"a\\\"b\"", Compiled(&["'r", "\"a\\\"b\""])),
    ("'a'b\"x\"", Same),
    ("b'x'b\"y\"", Same),
    ("m!('b\"x\" r#\"'c\"\"#)", Same),
    ("m!('r\"a\\\"//\" 'b\"\u{e9}\" b\"tail\"\n)", Same),
    ("r#\"'b\"x\"#", Same),
    ("\"x'b\"", Same),
    ("'x'b\"y\"", Same),
    ("b'x'r\"y\"", Same),
    ("\"a'b\"", Same),
    ("r#\"'r\"#", Same),
    ("// 'b\"\n", Same),
    ("/* 'c\" */", Same),
    ("'r#b\"x\"", Same),
    ("m!('b\"x\", 'r\"a\\\"b\")", Same),
    ("m!('c\"a\\0b\")", Same),
    ("m!('b\"\u{e9}\")", Same),
    ("'r#\"x\"#", Refused(1, Lex)),
    ("'br#\"x\"#", Refused(1, Lex)),
    ("'b\"", Refused(1, Lex)),
];

#[test]
fn every_row_reads_as_it_expects() {
    for &(text, expect) in ROWS {
        let outcome = compare(text).unwrap_or_else(|difference| panic!("{text:?}: {difference}"));
        let matched = match (&outcome, expect) {
            (Outcome::Same, Same) => true,
            (Outcome::BothRefuse(refusal), Refused(line, reason))
            | (Outcome::ReaderRefuses(refusal), Class(_, line, reason)) => {
                refusal.line() == line && refusal.reason() == reason
            }
            (Outcome::Same, Compiled(compiled)) => lexed_texts(text) == compiled,
            _ => false,
        };
        assert!(
            matched,
            "{text:?}: {outcome:?} where the row expects {expect:?}"
        );
    }
}

#[test]
fn every_member_of_the_class_has_a_row() {
    for &member in MEMBERS {
        assert!(
            ROWS.iter()
                .any(|&(_, expect)| matches!(expect, Class(found, ..) if found == member)),
            "{member:?}"
        );
    }
}

type Row = (Kind, Range<usize>, usize, Option<usize>, usize);

fn rows(text: &str) -> Vec<Row> {
    let tokens = read(text).unwrap_or_else(|refusal| panic!("{text:?}: {refusal:?}"));
    tokens
        .entries()
        .iter()
        .map(|entry: &Entry| {
            (
                entry.kind().clone(),
                entry.range(),
                entry.line(),
                entry.group(),
                entry.place(),
            )
        })
        .collect()
}

fn literal(kind: LiteralKind, content: Range<usize>) -> Kind {
    Kind::Literal {
        kind,
        content: Some(content),
    }
}

fn number(kind: LiteralKind) -> Kind {
    Kind::Literal {
        kind,
        content: None,
    }
}

const IDENT: Kind = Kind::Ident { raw: false };

#[test]
fn each_kind_has_its_range_and_content() {
    let text = "r#a b 'c 'r#d \"s\"x r##\"t\"##y b\"u\" br#\"v\"# c\"w\" cr\"x\" 'y' b'z' 1u8 2.0e1 + ::\n/// doc\n";
    let expected: Vec<Row> = vec![
        (Kind::Ident { raw: true }, 0..3, 1, None, 0),
        (IDENT, 4..5, 1, None, 1),
        (Kind::Lifetime, 6..8, 1, None, 2),
        (Kind::Lifetime, 9..13, 1, None, 3),
        (literal(LiteralKind::Str, 15..16), 14..18, 1, None, 4),
        (literal(LiteralKind::RawStr, 23..24), 19..28, 1, None, 5),
        (literal(LiteralKind::ByteStr, 31..32), 29..33, 1, None, 6),
        (literal(LiteralKind::RawByteStr, 38..39), 34..41, 1, None, 7),
        (literal(LiteralKind::CStr, 44..45), 42..46, 1, None, 8),
        (literal(LiteralKind::RawCStr, 50..51), 47..52, 1, None, 9),
        (literal(LiteralKind::Char, 54..55), 53..56, 1, None, 10),
        (literal(LiteralKind::Byte, 59..60), 57..61, 1, None, 11),
        (number(LiteralKind::Integer), 62..65, 1, None, 12),
        (number(LiteralKind::Float), 66..71, 1, None, 13),
        (Kind::Punct, 72..73, 1, None, 14),
        (Kind::Punct, 74..76, 1, None, 15),
        (Kind::DocComment, 77..84, 2, None, 16),
    ];
    assert_eq!(rows(text), expected);
}

#[test]
fn groups_hold_their_entries_three_deep() {
    let group = |bracket, open, close| Kind::Group {
        bracket,
        open,
        close,
    };
    let expected: Vec<Row> = vec![
        (IDENT, 0..1, 1, None, 0),
        (group(Bracket::Parenthesis, 1, 10), 1..11, 1, None, 1),
        (IDENT, 2..3, 1, Some(1), 0),
        (group(Bracket::Square, 3, 9), 3..10, 1, Some(1), 1),
        (IDENT, 4..5, 1, Some(3), 0),
        (group(Bracket::Brace, 5, 7), 5..8, 1, Some(3), 1),
        (IDENT, 6..7, 1, Some(5), 0),
        (IDENT, 8..9, 1, Some(3), 2),
        (IDENT, 11..12, 1, None, 2),
    ];
    assert_eq!(rows("a(b[c{d}e])f"), expected);
}

#[test]
fn direct_entries_gives_each_groups_own_entries_three_deep() {
    let Ok(tokens) = read("a(b[c{d}e])f") else {
        panic!("a(b[c{{d}}e])f is refused");
    };
    let direct = |group| {
        tokens.direct_entries(group).map(|entries| {
            entries
                .map(|(index, entry)| {
                    assert_eq!(entry, &tokens.entries()[index]);
                    index
                })
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(direct(None), Some(vec![0, 1, 8]));
    assert_eq!(direct(Some(1)), Some(vec![2, 3]));
    assert_eq!(direct(Some(3)), Some(vec![4, 5, 7]));
    assert_eq!(direct(Some(5)), Some(vec![6]));
    assert_eq!(direct(Some(0)), None);
    assert_eq!(direct(Some(9)), None);
}

#[test]
fn lines_count_line_feeds_behind_a_mark_a_dropped_line_and_carriage_returns() {
    let expected: Vec<Row> = vec![(IDENT, 14..15, 2, None, 0), (IDENT, 19..20, 4, None, 1)];
    assert_eq!(rows("\u{feff}#!/bin/sh\r\na\r\n\r\nb"), expected);
}

#[test]
fn a_run_of_signs_glues_four_operators_and_splits_the_rest() {
    let cases: [(&str, &[(usize, usize)]); 28] = [
        ("x==>y", &[(1, 2), (2, 3), (3, 4)]),
        ("x<=>y", &[(1, 2), (2, 3), (3, 4)]),
        ("x>=>y", &[(1, 2), (2, 3), (3, 4)]),
        ("x..=y", &[(1, 2), (2, 3), (3, 4)]),
        ("x...y", &[(1, 2), (2, 3), (3, 4)]),
        ("x:::y", &[(1, 3), (3, 4)]),
        ("x=>>y", &[(1, 3), (3, 4)]),
        ("x<->y", &[(1, 2), (2, 3), (3, 4)]),
        ("x->y", &[(1, 3)]),
        ("x..y", &[(1, 3)]),
        ("x: :y", &[(1, 2), (3, 4)]),
        ("x-->y", &[(1, 2), (2, 4)]),
        ("x<-y", &[(1, 2), (2, 3)]),
        ("x!=>y", &[(1, 2), (2, 3), (3, 4)]),
        ("x..::y", &[(1, 3), (3, 5)]),
        ("x+=>y", &[(1, 2), (2, 3), (3, 4)]),
        ("x-=>y", &[(1, 2), (2, 3), (3, 4)]),
        ("x*=>y", &[(1, 2), (2, 3), (3, 4)]),
        ("x/=>y", &[(1, 2), (2, 3), (3, 4)]),
        ("x%=>y", &[(1, 2), (2, 3), (3, 4)]),
        ("x^=>y", &[(1, 2), (2, 3), (3, 4)]),
        ("x&=>y", &[(1, 2), (2, 3), (3, 4)]),
        ("x|=>y", &[(1, 2), (2, 3), (3, 4)]),
        ("x&&=>y", &[(1, 2), (2, 3), (3, 5)]),
        ("x||=>y", &[(1, 2), (2, 3), (3, 5)]),
        ("x<<->y", &[(1, 2), (2, 3), (3, 5)]),
        ("x<<=>y", &[(1, 2), (2, 3), (3, 4), (4, 5)]),
        ("x>>=>y", &[(1, 2), (2, 3), (3, 4), (4, 5)]),
    ];
    for (text, signs) in cases {
        let found: Vec<(usize, usize)> = rows(text)
            .into_iter()
            .filter(|(kind, ..)| *kind == Kind::Punct)
            .map(|(_, range, ..)| (range.start, range.end))
            .collect();
        assert_eq!(found, signs, "{text:?}");
    }
}

#[test]
fn a_sign_before_a_char_literal_stays_one_sign() {
    let expected: Vec<Row> = vec![
        (Kind::Punct, 0..1, 1, None, 0),
        (literal(LiteralKind::Char, 2..3), 1..4, 1, None, 1),
        (Kind::Punct, 4..5, 1, None, 2),
        (Kind::Lifetime, 5..7, 1, None, 3),
    ];
    assert_eq!(rows("&'a'&'a"), expected);
}

#[test]
fn each_refusal_names_its_line_beside_an_accepted_text_one_character_apart() {
    let pairs = [
        ("x\n)", "x\n;", Lex),
        ("\n---\n", "\n--;\n", Frontmatter),
        ("a\n\u{a0}b", "a\n\u{2028}b", Gap),
        ("x\nab\"s\"", "x\na \"s\"", Prefix),
        ("x\n#\"s\"", "x\n!\"s\"", GuardedPrefix),
        ("x\n1e;", "x\n1e3", EmptyExponent),
        ("x\n0x1.5", "x\n0x1_5", BasedFloat),
    ];
    for (refused, accepted, reason) in pairs {
        let refusal = read(refused).expect_err(refused);
        let lexer_flags = reason != BasedFloat;
        assert_eq!(lexed(refused).is_err(), lexer_flags, "{refused:?}");
        assert_eq!(
            (refusal.line(), refusal.reason()),
            (2, reason),
            "{refused:?}"
        );
        assert!(
            matches!(compare(accepted), Ok(Outcome::Same)),
            "{accepted:?}: {:?}",
            compare(accepted)
        );
    }
}

fn first_span_after(step: fn()) -> String {
    std::thread::spawn(move || {
        step();
        let probe: TokenStream = "x".parse().expect("x lexes");
        let first = probe.into_iter().next().expect("x is one token");
        format!("{:?}", first.span())
    })
    .join()
    .expect("the probe thread returns")
}

#[test]
fn read_clears_the_threads_source_map_on_each_return() {
    let parsed = first_span_after(|| {
        let _held: TokenStream = "abc".parse().expect("abc lexes");
    });
    assert_eq!(parsed, "bytes(5..6)");
    assert_eq!(
        first_span_after(|| assert!(read("abc").is_ok())),
        "bytes(1..2)"
    );
    assert_eq!(
        first_span_after(|| assert!(read("(abc").is_err())),
        "bytes(1..2)"
    );
    assert_eq!(
        first_span_after(|| assert!(read("a ## b").is_err())),
        "bytes(1..2)"
    );
    assert_eq!(
        first_span_after(|| {
            let _held: TokenStream = "abc".parse().expect("abc lexes");
            let refusal = read("---\n---\n").expect_err("a frontmatter is refused");
            assert_eq!(refusal.reason(), Frontmatter);
        }),
        "bytes(1..2)"
    );
}

#[test]
fn the_shape_check_fails_an_entry_that_names_another_group() {
    let group = |open, close, group, place| Entry {
        kind: Kind::Group {
            bracket: Bracket::Parenthesis,
            open,
            close,
        },
        range: open..close + 1,
        line: 1,
        group,
        place,
    };
    let ident = |at, group, place| Entry {
        kind: IDENT,
        range: at..at + 1,
        line: 1,
        group,
        place,
    };
    let top = Tokens {
        entries: vec![group(0, 2, None, 0), ident(1, None, 1)],
    };
    let ancestor = Tokens {
        entries: vec![
            group(0, 4, None, 0),
            group(1, 3, Some(0), 0),
            ident(2, Some(0), 1),
        ],
    };
    for (text, table) in [("(a)", top), ("((a))", ancestor)] {
        assert_eq!(leaves(&table), lexed(text).expect(text), "{text:?}");
        assert!(shape(text, &table).is_err(), "{text:?}");
        assert_eq!(shape(text, &read(text).expect(text)), Ok(()), "{text:?}");
    }
}

#[test]
fn the_join_check_fails_a_split_or_misplaced_join() {
    let entry = |kind, range: Range<usize>, place| Entry {
        kind,
        range,
        line: 1,
        group: None,
        place,
    };
    let split = Tokens {
        entries: vec![
            entry(IDENT, 0..1, 0),
            entry(Kind::Punct, 1..2, 1),
            entry(Kind::Punct, 2..3, 2),
            entry(IDENT, 3..4, 3),
        ],
    };
    let misplaced = Tokens {
        entries: vec![
            entry(IDENT, 0..1, 0),
            entry(Kind::Punct, 1..2, 1),
            entry(Kind::Punct, 2..3, 2),
            entry(Kind::Punct, 3..5, 3),
            entry(IDENT, 5..6, 4),
        ],
    };
    for (text, table) in [("x::y", split), ("x<<=>y", misplaced)] {
        let expected = lexed(text).expect(text);
        assert_eq!(shape(text, &table), Ok(()), "{text:?}");
        assert_eq!(leaves(&table), expected, "{text:?}");
        assert!(glue(text, &expected, &table).is_err(), "{text:?}");
        let tokens = read(text).expect(text);
        assert_eq!(glue(text, &expected, &tokens), Ok(()), "{text:?}");
    }
}

#[test]
fn white_space_is_the_lexers() {
    for c in (0..=u32::from(char::MAX)).filter_map(char::from_u32) {
        assert_eq!(super::is_white(c), lexer::is_whitespace(c), "{c:?}");
    }
}

#[test]
fn each_reason_has_its_own_sentence() {
    let reasons = [
        Lex,
        Frontmatter,
        Gap,
        Prefix,
        GuardedPrefix,
        EmptyExponent,
        BasedFloat,
        Reason::TooLong,
    ];
    let sentences: Vec<String> = reasons.iter().map(Reason::to_string).collect();
    for (at, sentence) in sentences.iter().enumerate() {
        assert!(!sentence.is_empty(), "{:?}", reasons[at]);
        assert!(!sentences[..at].contains(sentence), "{:?}", reasons[at]);
    }
}

#[test]
fn the_error_marker_is_an_empty_parenthesis_group() {
    let expected: Vec<Row> = vec![
        (IDENT, 0..1, 1, None, 0),
        (
            Kind::Group {
                bracket: Bracket::Parenthesis,
                open: 1,
                close: 11,
            },
            1..12,
            1,
            None,
            1,
        ),
        (IDENT, 12..13, 1, None, 2),
    ];
    assert_eq!(rows("f(/*ERROR*/)x"), expected);
}

const FRAGMENTS: [&str; 66] = [
    "a",
    "r",
    "b",
    "c",
    "k",
    "_",
    "br",
    "r#a",
    "é",
    "\u{301}",
    "'",
    "\"",
    "\"x\"",
    "'x'",
    "b'x'",
    "r\"x\"",
    "r#\"x\"#",
    "c\"x\"",
    "#",
    "0",
    "1",
    "0x1",
    "0b1",
    "0o7",
    "1.0",
    "e",
    "E",
    "e5",
    "f32",
    ".",
    "..",
    "+",
    "-",
    "=",
    ">",
    "<",
    ":",
    "!",
    "&",
    "|",
    "*",
    "/",
    "$",
    ";",
    "(",
    ")",
    "[",
    "]",
    "{",
    "}",
    "//c\n",
    "/*c*/",
    "///d\n",
    "//!d\n",
    "/**d*/",
    "/*",
    "*/",
    "\r",
    "\u{c}",
    "\n",
    " ",
    "\u{a0}",
    "\u{2028}",
    "(/*ERROR*/)",
    "#!",
    "---",
];

#[test]
fn every_text_of_three_fragments_reads_as_the_lexer_reads_it() {
    let mut text = String::new();
    let mut same = 0;
    for first in FRAGMENTS {
        for second in FRAGMENTS {
            for third in FRAGMENTS {
                text.clear();
                text.extend([first, second, third]);
                match compare(&text) {
                    Ok(Outcome::Same) => same += 1,
                    Ok(Outcome::BothRefuse(_)) => {}
                    Ok(Outcome::ReaderRefuses(refusal)) => assert!(
                        compiler_rejects_or_ruled(&text),
                        "{text:?}: the lexer accepts and the reader refuses, {refusal:?}"
                    ),
                    Err(difference) => panic!("{text:?}: {difference}"),
                }
            }
        }
    }
    assert!(same > 0);
}

fn compiler_rejects_or_ruled(text: &str) -> bool {
    let leaves = lexed(text).expect("the lexer leaves the text unflagged");
    leaves.iter().enumerate().any(|(at, (range, leaf))| {
        let token = &text[range.clone()];
        let next = leaves.get(at + 1).map(|(next, _)| &text[next.clone()]);
        match leaf {
            Leaf::Literal(LiteralKind::Char | LiteralKind::Byte, Some(content)) => {
                let content = &text[content.clone()];
                content.chars().count() != 1 && !content.starts_with('\\')
            }
            Leaf::Literal(LiteralKind::Float, None) => ["0b", "0o", "0x"]
                .iter()
                .any(|base| token.starts_with(base)),
            Leaf::Literal(kind, Some(content)) => {
                let content = &text[content.clone()];
                let cooked = matches!(
                    kind,
                    LiteralKind::Str | LiteralKind::ByteStr | LiteralKind::CStr
                );
                let content = if cooked {
                    without_continuations(content)
                } else {
                    content.to_owned()
                };
                content.replace("\r\n", "").contains('\r')
            }
            Leaf::Ident { raw: true } => {
                ["r#_", "r#crate", "r#self", "r#super", "r#Self"].contains(&token)
            }
            Leaf::Lifetime => {
                token.starts_with("'r#")
                    && next.is_some_and(|next| {
                        next.starts_with('\'') && range.end == leaves[at + 1].0.start
                    })
            }
            _ => false,
        }
    })
}

fn without_continuations(content: &str) -> String {
    let mut kept = String::new();
    let mut chars = content.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            kept.push(c);
            continue;
        }
        match chars.next() {
            Some('\n') => {}
            Some('\r') if chars.peek() == Some(&'\n') => {
                chars.next();
            }
            Some(escaped) => {
                kept.push(c);
                kept.push(escaped);
                continue;
            }
            None => {
                kept.push(c);
                continue;
            }
        }
        while chars
            .next_if(|c| matches!(c, ' ' | '\t' | '\n' | '\r'))
            .is_some()
        {}
    }
    kept
}
