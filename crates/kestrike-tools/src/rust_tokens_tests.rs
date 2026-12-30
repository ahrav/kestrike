use std::fs::{self, OpenOptions};
use std::io::Read;
use std::ops::Range;
use std::os::unix::fs::{OpenOptionsExt, symlink};
use std::path::Path;
use std::process::Command;
use std::sync::mpsc;
use std::time::Duration;

use proc_macro2::{LineColumn, TokenStream, TokenTree};
use ra_ap_rustc_lexer::{self as lexer, FrontmatterAllowed, TokenKind};

use crate::paths::tests::Scratch;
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
        if range.is_empty() {
            return fault("holds no byte");
        }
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

fn git(top: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let mut command = Command::new("git");
    command.args(args).current_dir(top);
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            command.env_remove(name);
        }
    }
    let output = command
        .output()
        .map_err(|error| format!("git starts: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "{}: git {args:?}: {}",
            top.display(),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(output.stdout)
}

fn tracked_rust_files(top: &Path) -> Result<Vec<String>, String> {
    let place = git(
        top,
        &["rev-parse", "--is-inside-work-tree", "--show-prefix"],
    )?;
    if place != b"true\n\n" {
        return Err(format!(
            "{}: no top of a work tree, rev-parse gives {:?}",
            top.display(),
            String::from_utf8_lossy(&place)
        ));
    }
    tracked_names(&git(top, &["ls-files", "-z", "*.rs"])?)
}

fn tracked_names(listed: &[u8]) -> Result<Vec<String>, String> {
    let listed = std::str::from_utf8(listed).map_err(|_| "the tracked paths are no UTF-8")?;
    let Some(paths) = listed.strip_suffix('\0') else {
        return Err(format!(
            "the listing {listed:?} holds no path, or ends inside one"
        ));
    };
    paths
        .split('\0')
        .map(|name| {
            let plain = name.ends_with(".rs")
                && name
                    .split('/')
                    .all(|component| !matches!(component, "" | "." | ".."));
            if plain {
                Ok(name.to_owned())
            } else {
                Err(format!("{name:?}: no plain relative path of a .rs file"))
            }
        })
        .collect()
}

fn tracked_text(top: &Path, name: &str) -> Result<String, String> {
    let failed = |error: std::io::Error| format!("{name}: {error}");
    let mut parent = top.to_path_buf();
    let components: Vec<&str> = name.split('/').collect();
    for component in &components[..components.len() - 1] {
        parent.push(component);
        if !std::fs::symlink_metadata(&parent).map_err(failed)?.is_dir() {
            return Err(format!("{name}: {component} is no directory"));
        }
    }
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_CLOEXEC)
        .open(top.join(name))
        .map_err(failed)?;
    if !file.metadata().map_err(failed)?.is_file() {
        return Err(format!("{name}: no regular file"));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(failed)?;
    String::from_utf8(bytes).map_err(|_| format!("{name}: no UTF-8"))
}

#[test]
fn every_tracked_rust_file_reads_as_the_lexer_reads_it() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let names = tracked_rust_files(&top).unwrap_or_else(|error| panic!("{error}"));
    let mut compared = 0;
    for name in &names {
        let text = tracked_text(&top, name).unwrap_or_else(|error| panic!("{error}"));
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

#[test]
fn the_listing_refuses_a_directory_below_the_top_or_outside_the_work_tree() {
    let below = Path::new(env!("CARGO_MANIFEST_DIR"));
    let error = tracked_rust_files(below).expect_err("a directory below the top is refused");
    assert!(
        error.starts_with(&format!("{}: no top of a work tree", below.display())),
        "{error}"
    );
    let scratch = Scratch::new("rust-tokens-work-tree");
    let repo = scratch.0.join("repo");
    let elsewhere = scratch.0.join("elsewhere");
    fs::create_dir(&elsewhere).expect("the other work tree is made");
    git(&scratch.0, &["init", "-q", "repo"]).expect("git init");
    fs::write(repo.join("x.rs"), "fn f() {}\n").expect("x.rs is written");
    git(&repo, &["add", "x.rs"]).expect("git add");
    assert_eq!(tracked_rust_files(&repo), Ok(vec!["x.rs".to_owned()]));
    let elsewhere = elsewhere.to_str().expect("the scratch path is UTF-8");
    git(&repo, &["config", "core.worktree", elsewhere]).expect("git config");
    let listed = git(&repo, &["ls-files", "-z", "*.rs"]).expect("git ls-files");
    assert_eq!(tracked_names(&listed), Ok(vec!["x.rs".to_owned()]));
    let error =
        tracked_rust_files(&repo).expect_err("a directory outside the work tree is refused");
    assert!(
        error.starts_with(&format!("{}: no top of a work tree", repo.display())),
        "{error}"
    );
}

#[test]
fn the_listing_refuses_a_name_that_is_no_plain_relative_rust_path() {
    assert_eq!(
        tracked_names(b"a.rs\0b/.rs\0c d\ne.rs\0"),
        Ok(vec![
            "a.rs".to_owned(),
            "b/.rs".to_owned(),
            "c d\ne.rs".to_owned()
        ])
    );
    for name in ["a/../b.rs", "/a.rs", "a//b.rs", "./a.rs", "a.txt"] {
        let error =
            tracked_names(format!("a.rs\0{name}\0").as_bytes()).expect_err("the name is refused");
        assert!(error.starts_with(&format!("{name:?}:")), "{error}");
    }
    assert!(tracked_names(b"").is_err());
    assert!(tracked_names(b"a.rs").is_err());
}

#[test]
fn a_tracked_name_through_a_link_or_at_a_fifo_is_refused_with_its_name() {
    let scratch = Scratch::new("rust-tokens-links");
    let top = scratch.0.clone();
    fs::create_dir(top.join("real")).expect("the directory is made");
    fs::write(top.join("real/x.rs"), "fn f() {}\n").expect("x.rs is written");
    symlink("real", top.join("link")).expect("the directory link is made");
    symlink("real/x.rs", top.join("y.rs")).expect("the file link is made");
    assert_eq!(
        tracked_text(&top, "real/x.rs"),
        Ok("fn f() {}\n".to_owned())
    );
    assert_eq!(
        tracked_text(&top, "link/x.rs"),
        Err("link/x.rs: link is no directory".to_owned())
    );
    let error = tracked_text(&top, "y.rs").expect_err("a linked file is refused");
    assert!(error.starts_with("y.rs: "), "{error}");
    let made = Command::new("/usr/bin/mkfifo")
        .arg(top.join("f.rs"))
        .output()
        .expect("mkfifo starts");
    assert!(made.status.success(), "{made:?}");
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || send.send(tracked_text(&top, "f.rs")));
    let read = receive
        .recv_timeout(Duration::from_secs(10))
        .expect("the read of a FIFO with no writer returns");
    assert_eq!(read, Err("f.rs: no regular file".to_owned()));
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
    ("\u{a0}\nab\"s\"", Refused(1, Gap)),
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
    ("\"a\\\n\t\r\r b\"", Same),
    ("r\"a\\\n\r\nb\"", Same),
    ("r\"a\\\n\rb\"", Class(Member::LoneReturn, 1, Lex)),
    ("br\"a\\\n\rb\"", Class(Member::LoneReturn, 1, Lex)),
    ("cr\"a\\\n\rb\"", Class(Member::LoneReturn, 1, Lex)),
    ("/** a\\\n\rb */\nfn f() {}", Class(Member::LoneReturn, 1, Lex)),
    ("/*! a\\\n\rb */\nfn f() {}", Class(Member::LoneReturn, 1, Lex)),
    ("fn f() {}\n\n/** a\\\n\rb */\nfn g() {}", Class(Member::LoneReturn, 3, Lex)),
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
    ("let \u{e9} = \"\u{df}\"; x", Same),
    ("/* \u{65e5}\u{672c} */ x '\u{e9}' y", Same),
    ("\"\u{1f600}\" x \"\u{e9}\" y", Same),
    ("a\tb\t\"\u{e9}\"\tc", Same),
    ("a\r\nb \"\u{e9}\"\r\nc \"\u{fc}\" d", Same),
    ("/** \u{e9}\n \u{fc} */ x\ny", Same),
    ("/* \u{e9}\n \u{fc} */ x /* \u{df} */ y\n", Same),
    ("r#\"\u{e9}\n\u{fc}\"# x\n'\u{df}' y", Same),
    ("\"\u{e9}\\\n  \u{fc}\" x", Same),
    ("\u{feff}\u{e9} = \"\u{fc}\";\n\u{df}", Same),
    ("#!/bin/sh \u{e9}\nx \"\u{e9}\" y", Same),
    ("\u{feff}#!/bin/sh \u{e9}\n\"\u{e9}\" y\n", Same),
    ("\u{e9}\n\"\u{fc}\" (", Refused(2, Lex)),
    ("\"\u{e9}\" )", Refused(1, Lex)),
    ("\u{e9}\n\"\u{fc}\" \u{a0}x", Refused(2, Gap)),
    ("(\u{e9}\n", Refused(1, Lex)),
    ("\u{feff}#!/bin/sh \u{e9}\n)", Refused(2, Lex)),
    ("a\u{b}\nb", Same),
    ("a\u{85}\nb", Same),
    ("a\u{2029}\nb", Same),
    ("a\u{2028}\nb \"\u{e9}\" c", Same),
    ("a\u{c}\nb \"\u{e9}\" c", Same),
    ("a\rb\nc \"\u{e9}\" d", Same),
    ("\"a\u{85}b\u{2028}c\u{2029}d\"\nx \"\u{e9}\" y", Same),
    ("/* \u{85} \u{2028} \u{2029} */\nx /* \u{e9} */ y\n", Same),
    ("// \u{85}\u{2028}\u{2029}\nx", Same),
    ("\"a\\\n\r b\" x\ny \"\u{e9}\" z", Same),
    ("\u{20000}\u{20001}", Same),
    (") \u{e9}\n\u{fc}", Refused(1, Lex)),
    ("\u{200e}\n---\n---\n", Refused(2, Frontmatter)),
    ("\u{a0}\n---", Refused(1, Gap)),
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

const KINDS: &str = "r#a b 'c 'r#d \"s\"x r##\"t\"##y b\"u\" br#\"v\"# c\"w\" cr\"x\" 'y' b'z' 1u8 2.0e1 + ::\n/// doc\n";

#[test]
fn each_kind_has_its_range_and_content() {
    let text = KINDS;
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

const NESTED: &str = "a(b[c{d}e])f";
const EMPTY_GROUPS: &str = "a()b(/*ERROR*/)[]";
const PAIRED_GROUPS: &str = "((x)(y{}))z";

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
    assert_eq!(rows(NESTED), expected);
}

#[test]
fn direct_entries_gives_each_groups_own_entries_three_deep() {
    let direct = |tokens: &Tokens, group| {
        tokens.direct_entries(group).map(|entries| {
            entries
                .map(|(index, entry)| {
                    assert_eq!(entry, &tokens.entries()[index]);
                    index
                })
                .collect::<Vec<_>>()
        })
    };
    for text in [NESTED, EMPTY_GROUPS, PAIRED_GROUPS, ""] {
        let tokens = read(text).unwrap_or_else(|refusal| panic!("{text:?}: {refusal:?}"));
        let groups = tokens
            .entries()
            .iter()
            .enumerate()
            .filter(|(_, entry)| matches!(entry.kind(), Kind::Group { .. }))
            .map(|(index, _)| Some(index));
        for group in std::iter::once(None).chain(groups) {
            let scanned: Vec<usize> = (0..tokens.entries().len())
                .filter(|&index| tokens.entries()[index].group() == group)
                .collect();
            assert_eq!(direct(&tokens, group), Some(scanned), "{text:?} {group:?}");
        }
    }
    let tokens = read(NESTED).expect(NESTED);
    assert_eq!(direct(&tokens, None), Some(vec![0, 1, 8]));
    assert_eq!(direct(&tokens, Some(1)), Some(vec![2, 3]));
    assert_eq!(direct(&tokens, Some(3)), Some(vec![4, 5, 7]));
    assert_eq!(direct(&tokens, Some(5)), Some(vec![6]));
    assert_eq!(direct(&tokens, Some(0)), None);
    assert_eq!(direct(&tokens, Some(9)), None);
    let tokens = read(EMPTY_GROUPS).expect(EMPTY_GROUPS);
    assert_eq!(direct(&tokens, None), Some(vec![0, 1, 2, 3, 4]));
    for empty in [1, 3, 4] {
        assert_eq!(direct(&tokens, Some(empty)), Some(vec![]), "{empty}");
    }
    let tokens = read("").expect("the empty text is read");
    assert_eq!(direct(&tokens, None), Some(vec![]));
    assert_eq!(direct(&tokens, Some(0)), None);
}

const MARKED: &str = "\u{feff}#!/bin/sh\r\na\r\n\r\nb";

#[test]
fn lines_count_line_feeds_behind_a_mark_a_dropped_line_and_carriage_returns() {
    let expected: Vec<Row> = vec![(IDENT, 14..15, 2, None, 0), (IDENT, 19..20, 4, None, 1)];
    assert_eq!(rows(MARKED), expected);
}

const SIGNS: [(&str, &[(usize, usize)]); 28] = [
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

#[test]
fn a_run_of_signs_glues_four_operators_and_splits_the_rest() {
    for (text, signs) in SIGNS {
        let found: Vec<(usize, usize)> = rows(text)
            .into_iter()
            .filter(|(kind, ..)| *kind == Kind::Punct)
            .map(|(_, range, ..)| (range.start, range.end))
            .collect();
        assert_eq!(found, signs, "{text:?}");
    }
}

const QUOTED: &str = "&'a'&'a";

#[test]
fn a_sign_before_a_char_literal_stays_one_sign() {
    let expected: Vec<Row> = vec![
        (Kind::Punct, 0..1, 1, None, 0),
        (literal(LiteralKind::Char, 2..3), 1..4, 1, None, 1),
        (Kind::Punct, 4..5, 1, None, 2),
        (Kind::Lifetime, 5..7, 1, None, 3),
    ];
    assert_eq!(rows(QUOTED), expected);
}

#[test]
fn a_refusal_inside_a_run_of_signs_ends_the_table_there() {
    let walked = |text: &str| {
        let stream: TokenStream = text.parse().expect("the text lexes");
        let mut walk = super::Walk {
            text,
            lines: super::Lines::new(text, 0),
            entries: Vec::new(),
            end: 0,
            refused: None,
        };
        walk.run(stream);
        proc_macro2::extra::invalidate_current_thread_spans();
        (walk.entries.len(), walk.refused)
    };
    let [plain, guarded] = sign_runs();
    assert_eq!(walked(&plain), (67, None));
    assert_eq!(walked(&guarded), (2, Some((2, GuardedPrefix))));
}

fn sign_runs() -> [String; 2] {
    let signs = "-".repeat(64);
    [format!("x #!{signs}"), format!("x ##{signs}")]
}

fn following(reason: Option<Reason>) -> Option<Reason> {
    match reason {
        None => Some(Lex),
        Some(Lex) => Some(Frontmatter),
        Some(Frontmatter) => Some(Gap),
        Some(Gap) => Some(Prefix),
        Some(Prefix) => Some(GuardedPrefix),
        Some(GuardedPrefix) => Some(EmptyExponent),
        Some(EmptyExponent) => Some(BasedFloat),
        Some(BasedFloat) => Some(Reason::TooLong),
        Some(Reason::TooLong) => None,
    }
}

fn reasons() -> Vec<Reason> {
    std::iter::successors(following(None), |&reason| following(Some(reason))).collect()
}

fn pair(reason: Reason) -> Option<(&'static str, &'static str)> {
    match reason {
        Lex => Some(("x\n)", "x\n;")),
        Frontmatter => Some(("\n---\n", "\n--;\n")),
        Gap => Some(("a\n\u{a0}b", "a\n\u{2028}b")),
        Prefix => Some(("x\nab\"s\"", "x\na \"s\"")),
        GuardedPrefix => Some(("x\n#\"s\"", "x\n!\"s\"")),
        EmptyExponent => Some(("x\n1e;", "x\n1e3")),
        BasedFloat => Some(("x\n0x1.5", "x\n0x1_5")),
        Reason::TooLong => None,
    }
}

#[test]
fn each_refusal_names_its_line_beside_an_accepted_text_one_character_apart() {
    for reason in reasons() {
        let Some((refused, accepted)) = pair(reason) else {
            assert_eq!(reason, Reason::TooLong);
            continue;
        };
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

const WORD: &str = "abc";
const UNCLOSED: &str = "(abc";
const POUNDS: &str = "a ## b";
const FRONTMATTER: &str = "---\n---\n";

#[test]
fn read_clears_the_threads_source_map_on_each_return() {
    let parsed = first_span_after(|| {
        let _held: TokenStream = "abc".parse().expect("abc lexes");
    });
    assert_eq!(parsed, "bytes(5..6)");
    assert_eq!(
        first_span_after(|| assert!(read(WORD).is_ok())),
        "bytes(1..2)"
    );
    assert_eq!(
        first_span_after(|| assert!(read(UNCLOSED).is_err())),
        "bytes(1..2)"
    );
    assert_eq!(
        first_span_after(|| assert!(read(POUNDS).is_err())),
        "bytes(1..2)"
    );
    assert_eq!(
        first_span_after(|| {
            let _held: TokenStream = "abc".parse().expect("abc lexes");
            let refusal = read(FRONTMATTER).expect_err("a frontmatter is refused");
            assert_eq!(refusal.reason(), Frontmatter);
        }),
        "bytes(1..2)"
    );
}

const DOUBLED: &str = "((x a))";

#[test]
fn the_shape_check_fails_an_entry_that_names_another_group() {
    let text = DOUBLED;
    let group = |open, close, group| Entry {
        kind: Kind::Group {
            bracket: Bracket::Parenthesis,
            open,
            close,
        },
        range: open..close + 1,
        line: 1,
        group,
        place: 0,
    };
    let ident = |at, group, place| Entry {
        kind: IDENT,
        range: at..at + 1,
        line: 1,
        group,
        place,
    };
    for wrong in [None, Some(0)] {
        let table = Tokens {
            entries: vec![
                group(0, 6, None),
                group(1, 5, Some(0)),
                ident(2, Some(1), 0),
                ident(4, wrong, 1),
            ],
        };
        assert_eq!(leaves(&table), lexed(text).expect(text), "{wrong:?}");
        let fault = shape(text, &table).expect_err("the table names another group");
        assert!(fault.contains("names another group"), "{fault}");
    }
    assert_eq!(shape(text, &read(text).expect(text)), Ok(()));
}

const SPACED: &str = "a b";
const EMPTY_PAIRS: &str = "()()";

#[test]
fn the_shape_check_fails_an_entry_of_no_byte() {
    let entry = |kind, range: Range<usize>, group, place| Entry {
        kind,
        range,
        line: 1,
        group,
        place,
    };
    let group = |open, close| Kind::Group {
        bracket: Bracket::Parenthesis,
        open,
        close,
    };
    let sign = Tokens {
        entries: vec![
            entry(IDENT, 0..1, None, 0),
            entry(Kind::Punct, 1..1, None, 1),
            entry(IDENT, 2..3, None, 2),
        ],
    };
    let reversed = Tokens {
        entries: vec![
            entry(group(0, 3), 0..4, None, 0),
            entry(group(2, 1), 2..2, Some(0), 0),
        ],
    };
    for (text, table) in [(SPACED, sign), (EMPTY_PAIRS, reversed)] {
        assert_eq!(leaves(&table), lexed(text).expect(text), "{text:?}");
        let fault = shape(text, &table).expect_err("an entry holds no byte");
        assert!(fault.ends_with("holds no byte"), "{text:?}: {fault}");
        assert_eq!(shape(text, &read(text).expect(text)), Ok(()), "{text:?}");
    }
}

const PATH: &str = "x::y";
const SHIFT_ARROW: &str = "x<<=>y";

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
    for (text, table) in [(PATH, split), (SHIFT_ARROW, misplaced)] {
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

fn sentence(reason: Reason) -> &'static str {
    match reason {
        Lex => {
            "a token does not lex: an unpaired or mismatched bracket, an unclosed comment, a doc comment or a literal that is unclosed or malformed, a malformed identifier or lifetime, a number that ends elsewhere than the compiler's lexer ends it, or a character that starts no token"
        }
        Frontmatter => "a frontmatter block opens the text",
        Gap => "a character outside every token is neither white space nor inside a comment",
        Prefix => "an identifier stands directly before `#`, `\"` or `'`",
        GuardedPrefix => "a `#` stands directly before `#` or `\"`",
        EmptyExponent => "a number's exponent holds no digit",
        BasedFloat => {
            "a number with a base prefix stands directly before a fraction's `.` or an exponent's `e` or `E`"
        }
        Reason::TooLong => "the text holds 2^32 - 1 bytes or more",
    }
}

#[test]
fn each_reason_has_its_own_sentence() {
    let reasons = reasons();
    assert_eq!(reasons.len(), 8);
    let sentences: Vec<String> = reasons.iter().map(Reason::to_string).collect();
    for (at, sentence) in sentences.iter().enumerate() {
        assert_eq!(sentence, self::sentence(reasons[at]), "{:?}", reasons[at]);
        assert!(!sentences[..at].contains(sentence), "{:?}", reasons[at]);
    }
}

const MARKER: &str = "f(/*ERROR*/)x";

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
    assert_eq!(rows(MARKER), expected);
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
                        excused(&text, &refusal),
                        "{text:?}: the lexer accepts and the reader refuses, {refusal:?}"
                    ),
                    Err(difference) => panic!("{text:?}: {difference}"),
                }
            }
        }
    }
    assert!(same > 0);
}

fn excused(text: &str, refusal: &Refusal) -> bool {
    ruled(text) == Some(refusal.reason())
}

fn ruled(text: &str) -> Option<Reason> {
    let leaves = lexed(text).expect("the lexer leaves the text unflagged");
    let mut ruled = None;
    for (at, (range, leaf)) in leaves.iter().enumerate() {
        let token = &text[range.clone()];
        let next = leaves.get(at + 1).map(|(next, _)| &text[next.clone()]);
        let lex = match leaf {
            Leaf::Literal(LiteralKind::Char | LiteralKind::Byte, Some(content)) => {
                let content = &text[content.clone()];
                content.chars().count() != 1 && !content.starts_with('\\')
            }
            Leaf::Literal(LiteralKind::Float, None) => {
                if ["0b", "0o", "0x"]
                    .iter()
                    .any(|base| token.starts_with(base))
                {
                    ruled = Some(BasedFloat);
                }
                false
            }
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
        };
        if lex {
            return Some(Lex);
        }
    }
    let parsed = text.parse::<TokenStream>().is_ok();
    proc_macro2::extra::invalidate_current_thread_spans();
    if parsed { ruled } else { ruled.and(Some(Lex)) }
}

#[test]
fn the_fragment_excuse_names_the_reason_it_excuses() {
    let refusal = |reason| Refusal { line: 1, reason };
    assert!(excused("0x1.", &refusal(BasedFloat)));
    assert!(!excused("0x1.", &refusal(Lex)));
    assert!(excused("'ab'", &refusal(Lex)));
    assert!(!excused("'ab'", &refusal(BasedFloat)));
    assert_eq!(ruled("'ab' 0x1."), Some(Lex));
    assert_eq!(ruled("0x11.0b"), Some(Lex));
    assert_eq!(ruled("a b"), None);
    for accepted in [
        "\"a\\\n\r b\"",
        "b\"a\\\r\n\r\n\r b\"",
        "c\"a\\\n \r\tb\"",
        "\"a\\\n\t\r\r b\"",
    ] {
        assert_eq!(ruled(accepted), None, "{accepted:?}");
    }
    for refused in ["\"a\\\\\n\rb\"", "\"a\rb\"", "r\"a\\\n\rb\""] {
        assert_eq!(ruled(refused), Some(Lex), "{refused:?}");
    }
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

/// `both_ways` parses `text` as `read` does and returns the comparison count on success. For a
/// slice that opens with `---` after optional leading white space, `read` must report `Frontmatter`
/// on that line. For each token tree at any depth, the range the line table gives must equal the
/// span's byte range moved by the parsed slice's start. If parsing fails, `both_ways` returns
/// `Ok(0)` for such a fenced slice, and `Ok(1)` for any other slice if `read` reports `Lex` on the
/// line containing the error span's start byte. Any other `read` result or token range mismatch
/// yields `Err`. `both_ways` calls `read` only for a fenced slice and for a slice that fails to
/// parse; for any other slice it compares the token ranges directly.
fn both_ways(text: &str) -> Result<usize, String> {
    let start = super::shebang_end(text);
    let code = text[start..].trim_start_matches(super::is_white);
    let fenced = code.starts_with("---");
    if fenced {
        let line = 1 + text[..text.len() - code.len()].matches('\n').count();
        match read(text) {
            Err(refusal) if (refusal.line(), refusal.reason()) == (line, Frontmatter) => {}
            found => {
                return Err(format!(
                    "the reader gives {found:?} for a fence on line {line}"
                ));
            }
        }
    }
    proc_macro2::extra::invalidate_current_thread_spans();
    let outcome = match super::parsed(text, start, super::Lines::new) {
        Ok((stream, lines)) => {
            let mut compared = 0;
            let mut difference = None;
            let mut open = vec![stream.into_iter()];
            while difference.is_none()
                && let Some(trees) = open.last_mut()
            {
                let Some(tree) = trees.next() else {
                    open.pop();
                    continue;
                };
                compared += 1;
                let table = lines.range(tree.span());
                let lookup = tree.span().byte_range();
                let lookup = start + lookup.start..start + lookup.end;
                if table != lookup {
                    difference = Some(format!(
                        "span {compared}: the table gives {table:?} and the span's lookup {lookup:?}"
                    ));
                }
                if let TokenTree::Group(group) = tree {
                    open.push(group.stream().into_iter());
                }
            }
            difference.map_or(Ok(compared), Err)
        }
        Err(_) if fenced => Ok(0),
        Err(error) => {
            let at = start + error.span().byte_range().start;
            let line = 1 + text[..at].matches('\n').count();
            match read(text) {
                Err(refusal) if (refusal.line(), refusal.reason()) == (line, Lex) => Ok(1),
                found => Err(format!(
                    "the reader gives {found:?} and the error's lookup line {line}"
                )),
            }
        }
    };
    proc_macro2::extra::invalidate_current_thread_spans();
    outcome
}

fn case_texts() -> Vec<String> {
    let pairs = reasons().into_iter().filter_map(pair);
    [
        KINDS,
        NESTED,
        EMPTY_GROUPS,
        PAIRED_GROUPS,
        MARKED,
        QUOTED,
        WORD,
        UNCLOSED,
        POUNDS,
        FRONTMATTER,
        DOUBLED,
        SPACED,
        EMPTY_PAIRS,
        PATH,
        SHIFT_ARROW,
        MARKER,
    ]
    .into_iter()
    .chain(ROWS.iter().map(|&(text, _)| text))
    .chain(SIGNS.iter().map(|&(text, _)| text))
    .chain(pairs.flat_map(|(refused, accepted)| [refused, accepted]))
    .map(str::to_owned)
    .chain(sign_runs())
    .collect()
}

const KERNEL_PACKAGE: &str = "verification/genmc/packages/kernels/";
const KERNEL_CRATE: &str = "crates/kestrike/src/";

#[test]
fn each_span_of_a_tracked_source_has_its_lookup_s_range_and_each_parse_error_its_line() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let names = tracked_rust_files(&top).unwrap_or_else(|error| panic!("{error}"));
    let (mut package, mut kernel, mut spans) = (0, 0, 0);
    for name in &names {
        let text = tracked_text(&top, name).unwrap_or_else(|error| panic!("{error}"));
        spans += both_ways(&text).unwrap_or_else(|difference| panic!("{name}: {difference}"));
        package += usize::from(name.starts_with(KERNEL_PACKAGE));
        kernel += usize::from(name.starts_with(KERNEL_CRATE));
    }
    assert!(package > 0, "no source under {KERNEL_PACKAGE}");
    assert!(kernel > 0, "no source under {KERNEL_CRATE}");
    println!(
        "{} sources, {package} under {KERNEL_PACKAGE} and {kernel} under {KERNEL_CRATE}, \
         {spans} comparisons",
        names.len()
    );
}

#[test]
fn each_span_of_a_case_text_has_its_lookup_s_range_and_each_parse_error_its_line() {
    assert_eq!(both_ways(NESTED), Ok(9));
    let mut spans = 0;
    let texts = case_texts();
    for text in &texts {
        spans += both_ways(text).unwrap_or_else(|difference| panic!("{text:?}: {difference}"));
    }
    let mut text = String::new();
    for first in FRAGMENTS {
        for second in FRAGMENTS {
            for third in FRAGMENTS {
                text.clear();
                text.extend([first, second, third]);
                spans +=
                    both_ways(&text).unwrap_or_else(|difference| panic!("{text:?}: {difference}"));
            }
        }
    }
    println!(
        "{} texts of the cases, {} texts of three fragments and {spans} comparisons",
        texts.len(),
        FRAGMENTS.len().pow(3)
    );
}

#[test]
fn a_span_without_a_place_in_the_text_gives_the_empty_range_at_the_base() {
    let lines = super::Lines::new("\u{e9}\nx", 3);
    let unsourced = proc_macro2::Span::call_site();
    assert_eq!(unsourced.byte_range(), 0..0);
    assert_eq!(lines.range(unsourced), 3..3);
    let unlocated = LineColumn { line: 0, column: 0 };
    assert_eq!(lines.byte(unlocated), 3);
    let end = LineColumn { line: 2, column: 1 };
    assert_eq!(lines.byte(end), 7);
}

/// The recorder isolates `parsed`'s constructor-call contract from `read`'s choice of constructor.
#[test]
fn the_table_is_built_once_behind_a_parse_that_succeeds() {
    let indexed = |text: &str| {
        let mut slices = Vec::new();
        let parsed = super::parsed(text, 2, |slice, base| slices.push((slice.to_owned(), base)));
        proc_macro2::extra::invalidate_current_thread_spans();
        (parsed.is_ok(), slices)
    };
    let whole = "//\n/* \u{e9}\n */ x";
    assert_eq!(indexed(whole), (true, vec![(whole[2..].to_owned(), 2)]));
    assert_eq!(
        indexed("//\n/* \u{e9}\n */\n"),
        (true, vec![(String::new(), 2)])
    );
    assert_eq!(indexed("//\n) \u{e9}\n"), (false, vec![]));
}

#[test]
fn a_token_behind_or_of_wide_characters_alone_keeps_its_byte_range() {
    let text = format!("/*{}*/ x", "\u{65e5}".repeat(40_000));
    assert_eq!(both_ways(&text), Ok(1));
    assert_eq!(rows(&text), vec![(IDENT, 120_005..120_006, 1, None, 0)]);
    let text = "\u{20000}\u{20001}\u{20002}";
    assert_eq!(both_ways(text), Ok(1));
    assert_eq!(rows(text), vec![(IDENT, 0..12, 1, None, 0)]);
}

/// Whether `scan` reads `text`, with the walk's table where it does. A table of another text's entries,
/// and a table for a text the walk refuses, are differences.
fn scanned(text: &str) -> Result<bool, String> {
    let walked = super::walked(text);
    proc_macro2::extra::invalidate_current_thread_spans();
    match (super::scan::scan(text), walked) {
        (None, _) => Ok(false),
        (Some(table), Ok(walked)) if table == walked => Ok(true),
        (Some(table), Ok(walked)) => {
            let (table, walked) = (table.entries(), walked.entries());
            let at = table.iter().zip(walked).take_while(|(a, b)| a == b).count();
            Err(format!(
                "entry {at}: the scan gives {:?} and the walk {:?}, of {} and {} entries",
                table.get(at),
                walked.get(at),
                table.len(),
                walked.len()
            ))
        }
        (Some(_), Err(refusal)) => Err(format!(
            "the scan reads a text the walk refuses, {refusal:?}"
        )),
    }
}

/// `every_tracked_rust_file_reads_as_the_lexer_reads_it` holds each table `read` gives to the lexer, from
/// either reading. A scan that left the tracked sources to the walk would pass it at the walk's cost.
#[test]
fn the_scan_reads_nine_in_ten_of_the_tracked_sources() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let names = tracked_rust_files(&top).unwrap_or_else(|error| panic!("{error}"));
    let mut read = 0;
    for name in &names {
        let text = tracked_text(&top, name).unwrap_or_else(|error| panic!("{error}"));
        read += usize::from(super::scan::scan(&text).is_some());
    }
    println!("the scan reads {read} of {} sources", names.len());
    assert!(read * 10 >= names.len() * 9);
}

/// The lexer accepts some texts that the walk refuses, so a scan that read one of them would pass the
/// comparison with the lexer and turn a refusal of `read` into a table.
#[test]
fn the_scan_gives_the_walk_s_table_for_each_text_of_the_cases_and_of_three_fragments_it_reads() {
    let mut read = 0;
    let texts = case_texts();
    for text in &texts {
        match scanned(text) {
            Ok(scanned) => read += usize::from(scanned),
            Err(difference) => panic!("{text:?}: {difference}"),
        }
    }
    let mut text = String::new();
    for first in FRAGMENTS {
        for second in FRAGMENTS {
            for third in FRAGMENTS {
                text.clear();
                text.extend([first, second, third]);
                match scanned(&text) {
                    Ok(scanned) => read += usize::from(scanned),
                    Err(difference) => panic!("{text:?}: {difference}"),
                }
            }
        }
    }
    println!(
        "the scan reads {read} of {} texts",
        texts.len() + FRAGMENTS.len().pow(3)
    );
    assert!(read > 0);
}

/// Each pair is a text `scan` declines and a text one or two characters apart that it reads, named
/// by the form of the module's list that the first holds.
const DECLINED: [(&str, &str, &str); 24] = [
    ("a carriage return", "a\r\nb", "a\nb"),
    ("a byte order mark", "\u{feff}a", "a"),
    ("an interpreter line", "#!a\nb", "#![a]\nb"),
    ("a frontmatter fence", "---\na", "--\na"),
    ("a character outside ASCII", "\u{e9}", "e"),
    (
        "a character outside ASCII behind a name",
        "a\u{e9}",
        "a/*\u{e9}*/",
    ),
    ("an exponent with no digit behind its sign", "1e+a", "1e+5"),
    ("a fraction behind a base prefix", "0b1.0", "0b1.a"),
    ("an exponent behind a base prefix", "0b1e5", "0b1f5"),
    ("a digit its base does not hold", "0b12", "0b11"),
    ("a base prefix with no digit", "0x_", "0x_0"),
    ("a suffix behind a close quote", "\"a\"b", "\"a\" b"),
    ("an escape no string takes", "\"\\q\"", "\"\\n\""),
    ("an escape no C string takes", "c\"\\0\"", "c\"\\n\""),
    ("a NUL in a C string", "c\"\0\"", "c\"0\""),
    (
        "an escape no byte string takes",
        "b\"\\u{61}\"",
        "\"\\u{61}\"",
    ),
    (
        "a character outside ASCII in a byte string",
        "b\"\u{e9}\"",
        "\"\u{e9}\"",
    ),
    ("an identifier before a quote", "a\"b\"", "a \"b\""),
    ("an identifier before a pound", "a#", "a #"),
    ("a lifetime before a quote", "'ab'", "'ab "),
    ("a pound before a pound", "##", "# #"),
    ("a comment that does not close", "/* a", "/* a */"),
    ("a string that does not close", "\"a", "\"a\""),
    ("a close bracket without its partner", "(a]", "(a)"),
];

#[test]
fn the_scan_declines_each_form_it_names_beside_a_text_it_reads() {
    for (form, declined, read) in DECLINED {
        assert_eq!(scanned(declined), Ok(false), "{form}: {declined:?}");
        assert_eq!(scanned(read), Ok(true), "{form}: {read:?}");
    }
}
