//! A second top-level definition makes the table comparison ambiguous.

use super::policy::{ADVISORY_JOBS, EVENT_HEAVY, FAST_JOBS, HEAVY_JOBS, PENDING_JOBS};
use crate::json::{self, Object, Value};

const SOURCE: &str = include_str!("../../../../scripts/verify-receipts.py");
const PAIR: &str =
    "scripts/verify-receipts.py and crates/kestrike-tools/src/verify_receipts/policy.rs";

fn definition<'a>(src: &'a str, name: &str) -> Option<&'a str> {
    let bytes = src.as_bytes();
    let (mut i, mut depth, mut rhs) = (0, 0usize, None);
    while let Some(&b) = bytes.get(i) {
        match b {
            b'#' => {
                i += bytes[i..]
                    .iter()
                    .position(|&c| c == b'\n')
                    .unwrap_or(bytes.len() - i)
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
            }
            b'(' | b'[' | b'{' => {
                depth += 1;
                i += 1;
            }
            b')' | b']' | b'}' => {
                depth = depth.checked_sub(1)?;
                i += 1;
            }
            _ if b.is_ascii_alphanumeric() || b == b'_' || !b.is_ascii() => {
                let start = i;
                while bytes
                    .get(i)
                    .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_' || !c.is_ascii())
                {
                    i += 1;
                }
                if depth != 0 || &src[start..i] != name {
                    continue;
                }
                let rest = src[i..].trim_start_matches([' ', '\t']);
                if let Some(value) = rest.strip_prefix('=').filter(|s| !s.starts_with('=')) {
                    if (start != 0 && bytes[start - 1] != b'\n') || rhs.is_some() {
                        return None;
                    }
                    rhs = Some(value.trim_start_matches([' ', '\t']));
                } else if [
                    "+=", "-=", "*=", "/=", "//=", "%=", "**=", "@=", "&=", "|=", "^=", "<<=",
                    ">>=", ":=",
                ]
                .iter()
                .any(|op| rest.starts_with(op))
                    || (rest.starts_with([':', ','])
                        && rest.lines().next().is_some_and(|line| line.contains('=')))
                {
                    return None;
                }
            }
            _ => i += 1,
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
    for src in [
        "",
        "JOBS = ('x',)\nflag=0; JOBS = ()",
        "JOBS = ('x',)\nflag = JOBS = ()",
        "JOBS = ('x',)\nJOBS: tuple = ()",
        "JOBS = ('x',)\nJOBS += ('y',)",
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
