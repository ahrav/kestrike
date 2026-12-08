//! A policy table has one top-level literal. Unclassified module statements that mention
//! the name make its binding ambiguous; function and class bodies have local scope.

use super::policy::{ADVISORY_JOBS, EVENT_HEAVY, FAST_JOBS, HEAVY_JOBS, PENDING_JOBS};
use crate::json::{self, Object, Value};

const SOURCE: &str = include_str!("../../../../scripts/verify-receipts.py");
const PAIR: &str =
    "scripts/verify-receipts.py and crates/kestrike-tools/src/verify_receipts/policy.rs";

/// Masked offsets index the original source. A literal retains a nonblank first byte
/// so a leading string still establishes the indentation of its statement.
fn masked(src: &str) -> Option<String> {
    let bytes = src.as_bytes();
    let mut mask = bytes.to_vec();
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        let start = i;
        match b {
            b'#' => {
                i += bytes[i..]
                    .iter()
                    .position(|&c| c == b'\n')
                    .unwrap_or(bytes.len() - i);
                mask[start..i].fill(b' ');
            }
            b'\'' | b'"' => {
                let width = if bytes[i..].starts_with(&[b; 3]) {
                    3
                } else {
                    1
                };
                let end = &bytes[i..i + width];
                i += width;
                while !bytes.get(i..)?.starts_with(end) {
                    i += if *bytes.get(i)? == b'\\' { 2 } else { 1 };
                }
                i += width;
                mask[start..i].fill(b' ');
                mask[start] = b'~';
            }
            _ => i += 1,
        }
    }
    String::from_utf8(mask).ok()
}

fn outer(c: char, depth: &mut usize) -> bool {
    match c {
        '(' | '[' | '{' => *depth += 1,
        ')' | ']' | '}' => *depth = depth.saturating_sub(1),
        _ => return *depth == 0,
    }
    false
}

fn simple_read(tokens: &[&str], name: &str) -> bool {
    if tokens.iter().filter(|&&t| t == name).count() != 1 {
        return false;
    }
    let head = tokens.split(|&t| t == ":").next().unwrap_or_default();
    match head {
        ["if", read]
        | ["if", read, "==", _]
        | ["for", _, "in", read]
        | ["def", _, "(", _, "=", read, ")"] => *read == name,
        [_, "(", keyword, "=", _, ")"] => *keyword == name,
        [_, "[", index, "]", "=", _] => *index == name,
        _ => false,
    }
}

/// Only an unindented assignment supplies literal bytes. Grouped lines form one statement;
/// a global declaration makes a local body's writes relevant to the module binding.
fn definition<'a>(src: &'a str, name: &str) -> Option<&'a str> {
    use std::sync::LazyLock;
    static TOKENS: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"[a-zA-Z0-9_]+|==|[^\s]").unwrap());
    let mask = masked(src)?;
    if !mask.is_ascii() {
        return None;
    }
    let (mut offset, mut depth, mut local, mut rhs) = (0, 0, None, None);
    let mut continuation = false;
    for line in mask.split_inclusive(|c| {
        let split = outer(c, &mut depth) && c == '\n' && !continuation;
        continuation = c == '\\';
        split
    }) {
        let start = offset;
        offset += line.len();
        let stmt = line.trim_start();
        if stmt.is_empty() {
            continue;
        }
        let indent = line.len() - stmt.len();
        if line[..indent].contains('\t') {
            return None;
        }
        let tokens: Vec<_> = TOKENS.find_iter(stmt).map(|m| m.as_str()).collect();
        let mentions = tokens.contains(&name);
        if mentions && tokens.contains(&"global") {
            return None;
        }
        if local.is_some_and(|n| indent > n) {
            continue;
        }
        local = matches!(
            tokens.as_slice(),
            ["def" | "class", ..] | ["async", "def", ..]
        )
        .then_some(indent);
        if !mentions || simple_read(&tokens, name) {
            continue;
        }
        let left = line.strip_prefix(name)?.trim_start_matches(' ');
        let value = left.strip_prefix('=')?;
        if rhs.is_some() {
            return None;
        }
        rhs = Some(src[start + line.len() - value.len()..].trim_start_matches([' ', '\t']));
    }
    rhs
}

fn trivia(mut src: &str) -> &str {
    loop {
        src = src.trim_start();
        if !src.starts_with('#') {
            return src;
        }
        src = src.split_once('\n').map_or("", |(_, tail)| tail);
    }
}

fn take(src: &mut &str, token: char) -> bool {
    if let Some(rest) = trivia(src).strip_prefix(token) {
        *src = rest;
        true
    } else {
        false
    }
}
fn literal_text(src: &mut &str) -> Option<String> {
    let text = trivia(src);
    let quote = text.chars().next().filter(|c| "\"'".contains(*c))?;
    let (s, rest) = text[1..].split_once(quote)?;
    if s.contains(['\\', '\n', '\r']) {
        return None;
    }
    *src = rest;
    Some(s.into())
}
fn literal(mut src: &str) -> Option<Value> {
    let tuple = src.starts_with('(');
    let (open, close) = if tuple { ('(', ')') } else { ('{', '}') };
    if !take(&mut src, open) {
        return None;
    }
    let mut vals = vec![];
    let mut fields = Object::new();
    while !take(&mut src, close) {
        let key = literal_text(&mut src)?;
        if tuple {
            vals.push(Value::String(key.into()));
        } else {
            if fields.get(&key).is_some() || !take(&mut src, ':') {
                return None;
            }
            let value = if let Some(rest) = trivia(src).strip_prefix("True") {
                src = rest;
                Value::Bool(true)
            } else if let Some(rest) = trivia(src).strip_prefix("False") {
                src = rest;
                Value::Bool(false)
            } else {
                Value::String(literal_text(&mut src)?.into())
            };
            fields.insert(key, value);
        }
        if !take(&mut src, ',') {
            if (tuple && vals.len() == 1) || !take(&mut src, close) {
                return None;
            }
            break;
        }
    }
    let tail = src.lines().next().unwrap_or("").trim();
    if !tail.is_empty() && !tail.starts_with('#') {
        return None;
    }
    Some(if tuple {
        Value::Array(vals)
    } else {
        Value::Object(fields)
    })
}

fn compare(src: &str, name: &str, expected: &Value) -> Result<(), String> {
    let found = definition(src, name).and_then(literal);
    if found
        .as_ref()
        .is_some_and(|v| json::text_sorted(v) == json::text_sorted(expected))
    {
        Ok(())
    } else {
        Err(format!("{name} must be one matching literal in {PAIR}"))
    }
}

#[test]
fn five_policy_literals_agree_with_the_checkout() {
    let mut heavy = Object::new();
    for &(name, on) in EVENT_HEAVY {
        heavy.insert(name, Value::Bool(on));
    }
    let mut pending = Object::new();
    for &(name, why) in PENDING_JOBS {
        pending.insert(name, Value::String(why.into()));
    }
    let tuple =
        |jobs: &[&str]| Value::Array(jobs.iter().map(|&s| Value::String(s.into())).collect());
    for (name, wanted) in [
        ("EVENT_HEAVY", Value::Object(heavy)),
        ("PENDING_JOBS", Value::Object(pending)),
        ("FAST_JOBS", tuple(FAST_JOBS)),
        ("HEAVY_JOBS", tuple(HEAVY_JOBS)),
        ("ADVISORY_JOBS", tuple(ADVISORY_JOBS)),
    ] {
        compare(SOURCE, name, &wanted).unwrap();
    }
}

#[test]
fn absent_redefined_and_computed_tables_name_both_sources() {
    let expected = json::parse("[\"x\"]").unwrap();
    compare("JOBS = ('x',)", "JOBS", &expected).unwrap();
    compare("# JOBS = 1\nJOBS = ('x',)\nmsg = \"\"\"\nJOBS = 1\n\"\"\"\nf(JOBS=1)\nMY_JOBS = ()\nif JOBS == x: pass", "JOBS", &expected).unwrap();
    compare(
        "def local():\n    JOBS = ()\nclass C:\n    JOBS = ()\nJOBS = ('x',)",
        "JOBS",
        &expected,
    )
    .unwrap();
    compare("JOBS = ('x',)\nif JOBS: enabled = True", "JOBS", &expected).unwrap();
    for read in [
        "for job in JOBS: pass",
        "seen[JOBS] = True",
        "def f(a=JOBS): pass",
        "async def local():\n    JOBS = ()",
    ] {
        compare(&format!("JOBS = ('x',)\n{read}"), "JOBS", &expected).unwrap();
    }
    compare("JOBS = (# comment\n'x', # end\n)", "JOBS", &expected).unwrap();
    compare(
        "JOBS = {# key\n'x#y': # value\nTrue, # next key\n'z':False}",
        "JOBS",
        &json::parse(r#"{"x#y":true,"z":false}"#).unwrap(),
    )
    .unwrap();
    for src in [
        "",
        "JOBS = ('x',)\n(JOBS := ())",
        "JOBS = ('x',)\nfor JOBS in ((),): pass",
        "JOBS = ('x',)\nwith f() as JOBS: pass",
        "JOBS = ('x',)\nimport os as JOBS",
        "JOBS = ('x',)\nfrom m import JOBS",
        "JOBS = ('x',)\ndef JOBS(): pass",
        "JOBS = ('x',)\nclass JOBS: pass",
        "JOBS = ('x',)\ndef f(a=(JOBS := ())): pass",
        "JOBS = ('x',)\ndel JOBS",
        "JOBS = ('x',)\nif flag: JOBS = ()",
        "JOBS = ('x',)\nJOBS.update({})",
        "JOBS = ('x',)\nＪOBS = ()",
        "JOBS = ('x',)\ndef f():\n    global ＪOBS",
        "JOBS = ('x',)\ndef f(): pass\n'x'; JOBS = ()",
        "JOBS = ('x',)\nif True:\n\tJOBS = ()",
        "flag = \\\nJOBS = ('x',)",
        "JOBS = ('x',)\nflag=0; JOBS = ()",
        "JOBS = ('x',)\nflag = JOBS = ()",
        "JOBS = ('x',)\n(\nJOBS\n) = ()",
        "JOBS = ('x',)\nJOBS: tuple = ()",
        "JOBS = ('x',)\nJOBS += ('y',)",
        "JOBS = ('x',)\nJOBS <<= 1",
        "JOBS = ('x',)\nJOBS >>= 1",
        "JOBS = ('x',)\nclass C:\n    global JOBS\n    JOBS = ()",
        "JOBS = ('x',)\nif flag:\n    JOBS = ()",
        "call(\nJOBS = ('x',)\n)",
        "msg = '''\nJOBS = ('x',)\n'''",
        "JOBS = ('x',)\nJOBS = ('x',)",
        "JOBS = ('x')",
        "JOBS = ('x',) + ()",
        "JOBS = ['x']",
        "JOBS = ('y',)",
    ] {
        assert_eq!(
            compare(src, "JOBS", &expected),
            Err(format!("JOBS must be one matching literal in {PAIR}")),
            "{src}"
        );
    }
}
