//! A second top-level definition makes the table comparison ambiguous.

use super::policy::{ADVISORY_JOBS, EVENT_HEAVY, FAST_JOBS, HEAVY_JOBS, PENDING_JOBS};
use crate::json::{self, Object, Value};

const SOURCE: &str = include_str!("../../../../scripts/verify-receipts.py");
const PAIR: &str =
    "scripts/verify-receipts.py and crates/kestrike-tools/src/verify_receipts/policy.rs";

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

fn definition<'a>(src: &'a str, name: &str) -> Option<&'a str> {
    let mask = masked(src)?;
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
        let indent = line[..line.len() - stmt.len()]
            .bytes()
            .fold(0, |n, c| if c == b'\t' { n + 8 - n % 8 } else { n + 1 });
        if stmt.split([';', ':']).any(|part| {
            let mut words = part
                .trim()
                .split(|c: char| !unicode_ident::is_xid_continue(c))
                .filter(|s| !s.is_empty());
            words.next() == Some("global") && words.any(|word| word == name)
        }) {
            return None;
        }
        if local.is_some_and(|n| indent > n) {
            continue;
        }
        let mut words = stmt.split_whitespace();
        local = match words.next() {
            Some("def" | "class") => Some(indent),
            Some("async") if words.next() == Some("def") => Some(indent),
            _ => None,
        };
        if local.is_some() {
            continue;
        }
        let mut suite = matches!(
            stmt.split(|c: char| !unicode_ident::is_xid_continue(c))
                .next(),
            Some(
                "if" | "elif"
                    | "else"
                    | "while"
                    | "for"
                    | "try"
                    | "except"
                    | "finally"
                    | "with"
                    | "match"
                    | "case"
            )
        );
        let (mut target, mut grouped) = (0, 0);
        for (at, c) in line.char_indices() {
            if !outer(c, &mut grouped) {
                continue;
            }
            if c == ';' || (suite && c == ':' && !line[at + 1..].starts_with('=')) {
                target = at + 1;
                suite = false;
            }
            if c != '='
                || line[at + 1..].starts_with('=')
                || line[..at].ends_with(['!', '='])
                || (line[..at].ends_with(['<', '>'])
                    && !(line[..at].ends_with("<<") || line[..at].ends_with(">>")))
            {
                continue;
            }
            let left = &line[target..at];
            if left
                .split(|c: char| !unicode_ident::is_xid_continue(c))
                .any(|word| word == name)
            {
                if rhs.is_some() || target != 0 || left.trim_end() != name {
                    return None;
                }
                rhs = Some(src[start + at + 1..].trim_start_matches([' ', '\t']));
            }
            target = at + 1;
        }
    }
    rhs
}

fn take(src: &mut &str, token: char) -> bool {
    if let Some(rest) = src.trim_start().strip_prefix(token) {
        *src = rest;
        true
    } else {
        false
    }
}
fn literal_text(src: &mut &str) -> Option<String> {
    let text = src.trim_start();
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
            let value = if let Some(rest) = src.trim_start().strip_prefix("True") {
                src = rest;
                Value::Bool(true)
            } else if let Some(rest) = src.trim_start().strip_prefix("False") {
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
    for src in [
        "",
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
