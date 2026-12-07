//! A second top-level definition makes the table comparison ambiguous.

use super::policy::*;
use crate::json::{self, Object, Value};

const SOURCE: &str = include_str!("../../../../scripts/verify-receipts.py");
const PAIR: &str =
    "scripts/verify-receipts.py and crates/kestrike-tools/src/verify_receipts/policy.rs";

fn definition<'a>(src: &'a str, name: &str) -> Option<&'a str> {
    let mut starts = src
        .match_indices(name)
        .filter(|(at, _)| src[..*at].ends_with('\n') || *at == 0)
        .filter_map(|(at, _)| {
            let rest = &src[at + name.len()..];
            (!rest.starts_with(|c: char| c.is_alphanumeric() || c == '_')).then_some(rest)
        });
    let rhs = starts
        .next()?
        .trim_start_matches([' ', '\t'])
        .strip_prefix('=')?
        .trim_start_matches([' ', '\t']);
    starts.next().is_none().then_some(rhs)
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
    for src in [
        "",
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
