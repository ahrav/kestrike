//! Overlap family.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::dispatch::{Family, InputTexts, Module};
use super::mint::{argv_of, model_inputs};
use super::{Case, CaseFields, Depth, Expected, Refusal, Settings, forms};
use crate::json::{Integer, Value};
use crate::text::Text;
use crate::{classes, python};

#[cfg(test)]
#[path = "overlap_tests.rs"]
mod tests;

const BOUND: &str = "32";
const CONSTANTS: &[(&str, &str)] = &[("BOUND", BOUND), ("CONFIG", "\"L\""), ("WATCH", "\"none\"")];

pub(super) const FAMILY: Family = Family {
    constants: CONSTANTS,
    module: &Module {
        witness_model: Some("overlap.qnt"),
        cases,
    },
    inputs,
    argv: |case, quint, directory, port, _| argv_of(case, quint, directory, port, "overlap", None),
    binds_traces: false,
};

pub(super) struct Tables<'a> {
    pub(super) configs: &'a [&'a str],
    pub(super) targets: &'a [(&'a str, &'a [(&'a str, Expected)])],
    pub(super) shortest: &'a [(&'a str, u64)],
    pub(super) controls: &'a [&'a str],
    pub(super) owed: &'a [(&'a str, &'a [&'a str])],
}

const PASS: Expected = Expected::Ok;
const HIT: Expected = Expected::Violation;
const BOTH: &[(&str, Expected)] = &[("H1", PASS), ("H2", PASS), ("H3", HIT), ("H4", HIT)];

#[rustfmt::skip]
pub(super) const TABLES: Tables<'static> = Tables {
    configs: &["L", "D", "U"],
    targets: &[("L", &[("H1", PASS)]), ("D", BOTH), ("U", BOTH)],
    shortest: &[("D-H3", 8), ("D-H4", 9), ("U-H3", 6), ("U-H4", 7)],
    controls: &["witnessHitInWindow", "witnessClosedByFailedRead", "witnessAnswerAfterCommit", "witnessLandedAfterEnd",
                "witnessLateDelivery", "witnessPastNaming", "witnessPastCommit"],
    owed: &[("L", &["witnessAckAfterRelease", "witnessLockBarsN"]),
            ("D", &["witnessAckAfterRelease", "witnessLockBarsN", "witnessNamingAfterCommit"]),
            ("U", &["witnessAck", "witnessLiveStall", "witnessNamingAfterCommit"])],
};

const RENEWAL: &str = r#"val stepped = if (r.result == "naming") refresh(m, r.sentAt)"#;
const CLOSED: (&str, &str) = ("start: 0, end: DELTA,", "start: 0, end: 0,");
#[rustfmt::skip]
const MUTANTS: &[(&str, &[(&str, &str)])] = &[
    ("anyRecord", &[(RENEWAL, r#"val stepped = if (r.result == "naming" or r.result == "other") refresh(m, r.sentAt)"#)]),
    ("answerTime", &[(RENEWAL, r#"val stepped = if (r.result == "naming") refresh(m, st.clock)"#)]),
    ("lateEnd", &[("at + DELTA else later(m.end, at + DELTA)}", "at + DELTA + 1 else later(m.end, at + DELTA + 1)}")]),
    ("lapsed", &[("sent: 1, lastSend: 0,", "sent: F_READS, lastSend: 0,"), CLOSED]),
    ("unrenewed", &[(r#"if (res == "naming") r.pre else true"#, r#"res != "naming""#), CLOSED]),
];
#[rustfmt::skip]
const MUTANT_CASES: &[(&str, &str, &str, Expected)] = &[
    ("L", "answerTime", "H1", HIT), ("L", "answerTime", "end", HIT), ("D", "answerTime", "H1", HIT),
    ("D", "anyRecord", "H2", HIT), ("D", "anyRecord", "end", HIT), ("U", "answerTime", "H1", HIT),
    ("U", "anyRecord", "H2", HIT), ("L", "lateEnd", "H1", HIT), ("D", "lateEnd", "H2", HIT),
    ("D", "lapsed", "H3", PASS), ("U", "lapsed", "H3", PASS), ("D", "unrenewed", "H3", PASS),
    ("U", "unrenewed", "H3", PASS),
];
const LOCK_OUTCOME: &[(&str, Expected)] = &[("L", PASS), ("D", PASS), ("U", HIT)];
const LONGEST: &[(&str, u64)] = &[("L", 26), ("D", 26), ("U", 23)];
const END_WATCH: &str = "H1";
const KEYWORDS: &[&str] = &[
    "val", "def", "action", "temporal", "run", "nondet", "var", "const",
];

static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    classes::compiled(&format!(
        r#"\A#![^\n]*|//[^\n]*|(?s:/\*.*?\*/)|("[^"]*"|::|{}+|{})"#,
        *python::WORD,
        classes::NONSPACE
    ))
});
static TARGET: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(&format!(r#"\A"H{}"\z"#, *python::DIGIT)));

fn row<T: Copy>(table: &[(&str, T)], key: &str) -> Option<T> {
    table
        .iter()
        .find(|(name, _)| *name == key)
        .map(|&(_, value)| value)
}

fn owed<'a>(t: &Tables<'a>, config: &str) -> impl Iterator<Item = &'a str> {
    t.controls
        .iter()
        .chain(row(t.owed, config).unwrap_or_default())
        .copied()
}

fn listed<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    python::repr(&Value::Array(
        names
            .into_iter()
            .map(|name| Value::String(Text::from(name)))
            .collect(),
    ))
}

fn recorded(text: &str) -> Result<(BTreeSet<String>, BTreeSet<String>), Refusal> {
    let refusal = |at: usize, what: &str| {
        Refusal(format!(
            "overlap: line {}: {what}",
            text[..at].matches('\n').count() + 1
        ))
    };
    let mut tokens: Vec<(&str, usize)> = Vec::new();
    for found in TOKEN.captures_iter(text) {
        let at = found.get(0).map_or(0, |m| m.start());
        let token = found.get(1).map(|m| m.as_str());
        if token == Some("\"") || (token == Some("/") && text[at..].starts_with("/*")) {
            return Err(refusal(at, "an unclosed string or comment"));
        }
        if let Some(token) = token {
            tokens.push((token, at));
        }
    }
    let token = |index: usize| tokens.get(index).map_or("", |&(found, _)| found);
    let (mut names, mut witnesses, mut defined) = (BTreeSet::new(), BTreeSet::new(), 0);
    for (index, &(found, at)) in tokens.iter().enumerate() {
        let keyword = KEYWORDS.contains(&found);
        if found != "rec" && !keyword {
            continue;
        }
        let before = |back: usize| index.checked_sub(back).map_or("", token);
        let after = |ahead: usize| token(index + 1 + ahead);
        if keyword {
            let mut stop = index + 2;
            while matches!(after(0), "(" | "{")
                && stop < tokens.len()
                && !matches!(tokens[stop].0, ")" | "}")
                && !KEYWORDS.contains(&tokens[stop].0)
            {
                stop += 1;
            }
            witnesses.extend(
                tokens[index + 1..stop.min(tokens.len())]
                    .iter()
                    .filter(|(name, _)| name.starts_with("witness"))
                    .map(|&(name, _)| name.to_owned()),
            );
        } else if before(1) == "def" {
            defined += 1;
            if defined > 1 {
                return Err(refusal(at, "a second definition of rec"));
            }
        } else {
            let method = before(1) == "." && after(0) == "(" && after(1) == ")";
            let argument = if method { before(2) } else { after(1) };
            let closed = method
                || (after(0) == "(" && (after(2) == ")" || (after(2) == "," && after(3) == ")")));
            if !closed
                || !argument.starts_with('"')
                || before(1) == "::"
                || (before(1) == "." && !method)
            {
                return Err(refusal(
                    at,
                    "a use of rec other than a call with one string literal",
                ));
            }
            if TARGET.is_match(argument) {
                names.insert(argument[1..argument.len() - 1].to_owned());
            }
        }
    }
    Ok((names, witnesses))
}

pub(super) fn check_model(text: &str, t: &Tables<'_>) -> Result<(), Refusal> {
    let (names, witnesses) = recorded(text)?;
    let declared: BTreeSet<&str> = t
        .configs
        .iter()
        .flat_map(|config| owed(t, config))
        .collect();
    if declared != witnesses.iter().map(String::as_str).collect() {
        return Err(Refusal(format!(
            "overlap: the controls {} of the model differ from the declared ones",
            listed(witnesses.iter().map(String::as_str))
        )));
    }
    let targets = |config: &str| row(t.targets, config).unwrap_or_default().iter();
    let missing: BTreeSet<&str> = t
        .configs
        .iter()
        .flat_map(|config| targets(config).map(|&(target, _)| target))
        .filter(|target| !names.contains(*target))
        .collect();
    if !missing.is_empty() {
        return Err(Refusal(format!(
            "overlap: the model records no {}",
            listed(missing)
        )));
    }
    let reached: BTreeSet<String> = t
        .configs
        .iter()
        .flat_map(|config| {
            targets(config)
                .filter(|(_, expected)| *expected == Expected::Violation)
                .map(move |(target, _)| format!("{config}-{target}"))
        })
        .collect();
    let shortest: BTreeSet<&str> = t.shortest.iter().map(|&(key, _)| key).collect();
    if shortest != reached.iter().map(String::as_str).collect() {
        return Err(Refusal(format!(
            "overlap: the shortest traces {} differ from the reached targets",
            listed(shortest)
        )));
    }
    Ok(())
}

fn settings(config: &str, watch: &str, bound: &str) -> Settings {
    let mut settings = Settings::default();
    settings.insert("BOUND".into(), bound.into());
    settings.insert("CONFIG".into(), format!("\"{config}\""));
    settings.insert("WATCH".into(), format!("\"{watch}\""));
    settings
}

fn declared(name: String, invariant: &str, expected: Expected, settings: Settings) -> CaseFields {
    CaseFields {
        invariant: Some(invariant.into()),
        expected,
        settings,
        family: "overlap".into(),
        ..CaseFields::new(name)
    }
}

fn once(expected: Expected) -> Option<Integer> {
    (expected == Expected::Violation).then(|| Integer::from(1u64))
}

fn cases(model: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let model = model
        .ok_or_else(|| Refusal("overlap: the cases read the witnesses of overlap.qnt".into()))?;
    let t = &TABLES;
    check_model(model, t)?;
    let bound: u64 = BOUND.parse().expect("BOUND is a decimal literal");
    let mut cases = vec![forms::typecheck("overlap")?];
    for &config in t.configs {
        for &(target, expected) in row(t.targets, config).unwrap_or_default() {
            let mut f = declared(
                format!("overlap-{config}-{target}"),
                &format!("no{target}"),
                expected,
                settings(config, target, BOUND),
            );
            f.after = row(t.shortest, &format!("{config}-{target}"))
                .map(|shortest| Integer::from(shortest - 1));
            cases.push(Case::try_from(f)?);
        }
        cases.push(Case::try_from(declared(
            format!("overlap-{config}-end"),
            "endBounded",
            Expected::Ok,
            settings(config, END_WATCH, BOUND),
        ))?);
        for witness in owed(t, config) {
            let mut f = declared(
                format!("overlap-{config}-reach-{witness}"),
                "unreached",
                Expected::Violation,
                settings(config, witness, BOUND),
            );
            f.extra = format!("  val unreached = not({witness})\n");
            f.after = once(Expected::Violation);
            cases.push(Case::try_from(f)?);
        }
        let lock = row(LOCK_OUTCOME, config).unwrap_or_default();
        let mut f = declared(
            format!("overlap-{config}-lock"),
            "lockExcludes",
            lock,
            settings(config, "none", BOUND),
        );
        f.after = once(lock);
        cases.push(Case::try_from(f)?);
        let mut f = declared(
            format!("overlap-{config}-bound"),
            "withinBound",
            Expected::Ok,
            settings(config, "every", &(bound + 1).to_string()),
        );
        f.depth = row(LONGEST, config).map(|longest| Depth::after(&Integer::from(longest)));
        cases.push(Case::try_from(f)?);
    }
    for &(config, mutant, target, expected) in MUTANT_CASES {
        let end = target == "end";
        let mut f = declared(
            format!("overlap-{config}-mutant-{mutant}-{target}"),
            &if end {
                "endBounded".into()
            } else {
                format!("no{target}")
            },
            expected,
            settings(config, if end { END_WATCH } else { target }, BOUND),
        );
        f.mutations = row(MUTANTS, mutant)
            .unwrap_or_default()
            .iter()
            .map(|&(old, new)| (old.into(), new.into()))
            .collect();
        f.after = once(expected);
        cases.push(Case::try_from(f)?);
    }
    Ok(cases)
}

fn inputs(case: &Case, source: &Path) -> Result<InputTexts, Refusal> {
    let f = case.fields();
    let mut bindings = Settings::default();
    for &(name, default) in CONSTANTS {
        let value = f
            .settings
            .entries()
            .iter()
            .find(|(key, _)| key == name)
            .map_or(default, |(_, value)| value);
        bindings.insert(name.into(), value.into());
    }
    model_inputs(case, source, "overlap", &bindings, &f.extra)
}
