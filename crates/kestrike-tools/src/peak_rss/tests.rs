//! Fixture metadata binds the expected answers to a specific recorder and interpreter.

use super::verdict;
use crate::json::{self as crate_json, Value};
use std::ffi::OsStr;
#[path = "../../tests/peak_rss/fixture.rs"]
mod fixture;

#[test]
fn every_record_has_its_observed_code_and_line() {
    let rows = fixture::rows();
    assert_eq!(rows.len(), 119);
    for r in rows {
        let (code, line) = verdict(
            &r.data,
            r.record.as_ref(),
            r.pattern.as_ref(),
            &r.bound,
            r.what.as_deref().map(OsStr::new),
        );
        assert_eq!(code, r.code, "{}: {}", r.group, r.line);
        fixture::assert_line(&r.data, line.to_str().unwrap(), &r.line);
    }
}

#[test]
fn a_recording_identifies_its_source_interpreter_and_recorder() {
    let Value::Object(doc) = crate_json::parse_unique(fixture::DOCUMENT).unwrap() else {
        panic!()
    };
    let Some(Value::Object(meta)) = doc.get("recorded") else {
        panic!()
    };
    let valid = |m: &crate_json::Object| {
        [
            ("blob", "2996a86f52d5a633f18d922d0fe9296f51184f4c"),
            ("commit", "ce1525816b1444e46e8c76aa7956bfd395aad89d"),
            ("python", "3.9.25"),
            ("start", "python3 -I -B"),
            (
                "sha256",
                "858297f9562a09b52c00fc70a6ae3b9491d4c5a2be6084f68ebe9d6bd577349c",
            ),
        ]
        .iter()
        .all(|(key, value)| matches!(m.get(key), Some(Value::String(s)) if s == value))
    };
    assert!(valid(meta));
    for key in ["blob", "commit", "python", "start", "sha256"] {
        let mut partial = meta.clone();
        partial.remove(key);
        assert!(!valid(&partial), "{key}");
    }
}

#[test]
fn only_literal_atoms_and_greedy_repetitions_of_them_are_admitted() {
    for accepted in ["cargo", "kestrike-[0-9a-f]+", "é?字*", "[a-]", "[a-z]?"] {
        assert!(
            super::pattern::compile(accepted.as_ref()).is_ok(),
            "{accepted}"
        );
    }
    for refused in [
        "",
        "a|b",
        "[",
        ".",
        "(a)",
        "^a",
        "a{2}",
        "a+?",
        "a**",
        "[-a]",
        "[]a]",
        "[^a]",
        "[a&&b]",
        "[[:alpha:]]",
        r"\x61",
        r"[\w]",
        r"[a-\x7A]",
    ] {
        assert!(
            super::pattern::compile(refused.as_ref()).is_err(),
            "{refused}"
        );
    }
}
