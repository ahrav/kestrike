//! Overlap family: the cases of the former-owner window model `overlap.qnt` in its four
//! configurations, and the scan that admits the model against the family's tables.
//!
//! Case construction requires the model text to pass both the scan and the table checks.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use regex::Regex;

use super::dispatch::{Family, Module, WitnessModel};
use super::{Case, CaseFields, Depth, Expected, Refusal, Settings, Traces, forms};
use crate::fixtures::case::{grouped, turned};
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
        witness_model: Some(WitnessModel {
            file: "overlap.qnt",
            bare_names: false,
        }),
        cases,
    },
    inputs: |case, source| {
        let bindings = forms::bindings(CONSTANTS, case);
        forms::framed(case, source, "overlap", &bindings, turned)
    },
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, "overlap")
    },
    binds_traces: Traces::None,
};

const REOPEN_NAME: &str = "reopen";
const REOPEN_BOUND: &str = "30";
const REOPEN_WITNESSES: &[&str] = &[
    "witnessClean",
    "witnessQuiet",
    "witnessReset",
    "witnessOldLanding",
    "witnessLateReply",
    "witnessUnknownCommitted",
    "witnessUnknownUncommitted",
];

fn reopen_cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = forms::checked(REOPEN_NAME, REOPEN_WITNESSES.iter().copied(), &[])?;
    for case in &mut cases {
        let mut fields = case.fields().clone();
        if fields.expected == Expected::Violation {
            fields.after = Some(Integer::from(1u64));
        } else if fields.invariant.as_deref() == Some("safety") {
            fields.depth = Some(Depth::from(Integer::from(22u64)));
        } else {
            continue;
        }
        *case = Case::try_from(fields)?;
    }
    let reset = (
        "next: \"connected\", oldWork: settled(s.oldWork)",
        "next: \"connected\"",
    );
    for (name, invariant, (anchor, replacement)) in [
        (
            "reopen-mutant-reset-leaves-admission",
            "afterCustody",
            reset,
        ),
        (
            "reopen-mutant-reset-leaves-medium",
            "mediumAfterCustody",
            reset,
        ),
        (
            "reopen-mutant-cross-without-ack",
            "ownWindow",
            (
                "action crossNew = all {s.next == \"acknowledged\",",
                "action crossNew = all {Set(\"acknowledged\", \"unknown\").contains(s.next),",
            ),
        ),
    ] {
        let mut fields = forms::declaration(REOPEN_NAME, name.into());
        fields.invariant = Some(invariant.into());
        fields.expected = Expected::Violation;
        fields.after = Some(Integer::from(1u64));
        fields.mutations = vec![(anchor.into(), replacement.into())];
        cases.push(Case::try_from(fields)?);
    }
    Ok(cases)
}

pub(super) const REOPEN: Family = Family {
    constants: &[("BOUND", REOPEN_BOUND)],
    module: &Module {
        witness_model: None,
        cases: reopen_cases,
    },
    inputs: |case, source| forms::instance(case, source, REOPEN_NAME, REOPEN_BOUND, grouped),
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, REOPEN_NAME)
    },
    binds_traces: Traces::None,
};

/// Model validation and case construction share these declarations.
pub(super) struct Tables<'a> {
    /// The configurations, in case order; each one has a row in `targets` and in `owed`.
    pub(super) configs: &'a [&'a str],
    /// Each configuration's targets with the outcome its search declares.
    pub(super) targets: &'a [(&'a str, &'a [(&'a str, Expected)])],
    /// The length of the shortest trace to each reached target, keyed `<config>-<target>`.
    pub(super) shortest: &'a [(&'a str, u64)],
    /// The witnesses every configuration owes.
    pub(super) controls: &'a [&'a str],
    /// The further witnesses each configuration owes.
    pub(super) owed: &'a [(&'a str, &'a [&'a str])],
}

const PASS: Expected = Expected::Ok;
const HIT: Expected = Expected::Violation;
const BOTH: &[(&str, Expected)] = &[("H1", PASS), ("H2", PASS), ("H3", HIT), ("H4", HIT)];

#[rustfmt::skip]
pub(super) const TABLES: Tables<'static> = Tables {
    configs: &["L", "D", "U", "W"],
    targets: &[("L", &[("H1", PASS)]), ("D", BOTH), ("U", BOTH), ("W", &[("H3", PASS), ("H4", PASS)])],
    shortest: &[("D-H3", 8), ("D-H4", 9), ("U-H3", 6), ("U-H4", 7)],
    controls: &["witnessHitInWindow", "witnessClosedByFailedRead", "witnessAnswerAfterCommit", "witnessLandedAfterEnd",
                "witnessLateDelivery", "witnessPastNaming", "witnessPastCommit"],
    owed: &[("L", &["witnessAckAfterRelease", "witnessLockBarsN"]),
            ("D", &["witnessAckAfterRelease", "witnessLockBarsN", "witnessNamingAfterCommit"]),
            ("U", &["witnessAck", "witnessLiveStall", "witnessNamingAfterCommit"]),
            ("W", &["witnessAckBesideF", "witnessLiveStall", "witnessNamingAfterCommit"])],
};

const RENEWAL: &str = r#"val stepped = if (r.result == "naming") refresh(m, r.sentAt)"#;
const CLOSED: (&str, &str) = ("start: 0, end: DELTA,", "start: 0, end: 0,");
const HELD: &str = r#"closed: if (CONFIG == "W") s.clock + HOLD else NONE"#;
const LAST_CLOSE: &str = "closed: if (m.closed == NONE) now else later(m.closed, now),";
#[rustfmt::skip]
const MUTANTS: &[(&str, &[(&str, &str)])] = &[
    ("anyRecord", &[(RENEWAL, r#"val stepped = if (r.result == "naming" or r.result == "other") refresh(m, r.sentAt)"#)]),
    ("answerTime", &[(RENEWAL, r#"val stepped = if (r.result == "naming") refresh(m, st.clock)"#)]),
    ("lateEnd", &[("at + DELTA else later(m.end, at + DELTA)}", "at + DELTA + 1 else later(m.end, at + DELTA + 1)}")]),
    ("lapsed", &[("sent: 1, lastSend: 0,", "sent: F_READS, lastSend: 0,"), CLOSED]),
    ("unrenewed", &[(r#"if (res == "naming") r.pre else true"#, r#"res != "naming""#), CLOSED]),
    ("noHold", &[(HELD, "closed: NONE")]),
    ("shortHold", &[("pure val HOLD = DELTA\n", "pure val HOLD = DELTA - 2\n")]),
    ("failedReadReplaces", &[(LAST_CLOSE, "closed: now,")]),
];
#[rustfmt::skip]
const MUTANT_CASES: &[(&str, &str, &str, Expected)] = &[
    ("L", "answerTime", "H1", HIT), ("L", "answerTime", "end", HIT), ("D", "answerTime", "H1", HIT),
    ("D", "anyRecord", "H2", HIT), ("D", "anyRecord", "end", HIT), ("U", "answerTime", "H1", HIT),
    ("U", "answerTime", "end", HIT), ("U", "anyRecord", "H2", HIT), ("L", "lateEnd", "H1", HIT),
    ("D", "lateEnd", "H2", HIT), ("U", "lateEnd", "end", HIT),
    ("D", "lapsed", "H3", PASS), ("U", "lapsed", "H3", PASS), ("D", "unrenewed", "H3", PASS),
    ("U", "unrenewed", "H3", PASS), ("W", "noHold", "H3", HIT), ("W", "noHold", "H4", HIT),
    ("W", "shortHold", "H3", HIT), ("W", "failedReadReplaces", "H3", HIT), ("W", "anyRecord", "H3", HIT),
];
const LOCK_OUTCOME: &[(&str, Expected)] = &[("L", PASS), ("D", PASS), ("U", HIT), ("W", HIT)];
const LONGEST: &[(&str, u64)] = &[("L", 26), ("D", 26), ("U", 23), ("W", 23)];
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

fn get<T: Copy>(table: &[(&str, T)], key: &str) -> Option<T> {
    table
        .iter()
        .find(|(name, _)| *name == key)
        .map(|&(_, value)| value)
}

fn row<T: Copy>(table: &[(&str, T)], key: &str) -> Result<T, Refusal> {
    get(table, key).ok_or_else(|| Refusal(format!("overlap: the tables hold no row {key}")))
}

fn owed<'a>(t: &Tables<'a>, config: &str) -> Result<impl Iterator<Item = &'a str>, Refusal> {
    Ok(t.controls.iter().chain(row(t.owed, config)?).copied())
}

fn listed<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    python::repr(&Value::Array(
        names
            .into_iter()
            .map(|name| Value::String(Text::from(name)))
            .collect(),
    ))
}

/// Returns the targets the model's `rec` calls record, then the witness names it defines, from one
/// pass over its code tokens.
///
/// The pass skips a hashbang at the text's start, each `//` comment and each `/* */` comment, and
/// takes the text from an opening double quote through the next double quote as one token. A
/// recorder is `rec("H1")`, with or without a comma behind the string, or `"H1".rec()`; it records
/// a target where its string is `H` and one decimal digit. A witness is each name that begins
/// `witness` behind a definition keyword, alone or inside a `(...)` or `{...}` pattern up to its
/// closer or the next keyword. The scan refuses any other use of `rec`, a second definition of
/// `rec`, and an unclosed string or comment, each with the line of its token: one plus the count
/// of line feeds ahead of it.
fn recorded(text: &str) -> Result<(BTreeSet<String>, BTreeSet<String>), Refusal> {
    let refusal = |at: usize, what: &str| {
        Refusal(format!(
            "overlap: line {}: {what}",
            text[..at].matches('\n').count() + 1
        ))
    };
    let mut tokens: Vec<(&str, usize)> = Vec::new();
    for found in TOKEN.captures_iter(text).filter_map(|c| c.get(1)) {
        let (token, at) = (found.as_str(), found.start());
        if token == "\"" || (token == "/" && text[at..].starts_with("/*")) {
            return Err(refusal(at, "an unclosed string or comment"));
        }
        tokens.push((token, at));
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

/// Admits the model `text` against the tables `t`, or refuses it with the first failed check.
///
/// The checks run in this order: a missing row of `owed`, the scan's own refusals, the model's
/// witnesses against the union of `controls` and the `owed` rows of `configs`, a missing row of
/// `targets`, a declared target that no recorder records, and the keys of `shortest` against the
/// targets whose searches declare a violation.
pub(super) fn check_model(text: &str, t: &Tables<'_>) -> Result<(), Refusal> {
    let mut declared = BTreeSet::new();
    for config in t.configs {
        declared.extend(owed(t, config)?);
    }
    let (names, witnesses) = recorded(text)?;
    if declared != witnesses.iter().map(String::as_str).collect() {
        return Err(Refusal(format!(
            "overlap: the controls {} of the model differ from the declared ones",
            listed(witnesses.iter().map(String::as_str))
        )));
    }
    let mut targets = Vec::new();
    for &config in t.configs {
        targets.push((config, row(t.targets, config)?));
    }
    let missing: BTreeSet<&str> = targets
        .iter()
        .flat_map(|(_, declared)| declared.iter().map(|&(target, _)| target))
        .filter(|target| !names.contains(*target))
        .collect();
    if !missing.is_empty() {
        return Err(Refusal(format!(
            "overlap: the model records no {}",
            listed(missing)
        )));
    }
    let reached: BTreeSet<String> = targets
        .iter()
        .flat_map(|&(config, declared)| {
            declared
                .iter()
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
        for &(target, expected) in row(t.targets, config)? {
            let mut f = declared(
                format!("overlap-{config}-{target}"),
                &format!("no{target}"),
                expected,
                settings(config, target, BOUND),
            );
            f.after = get(t.shortest, &format!("{config}-{target}"))
                .map(|shortest| Integer::from(shortest - 1));
            cases.push(Case::try_from(f)?);
        }
        cases.push(Case::try_from(declared(
            format!("overlap-{config}-end"),
            "endBounded",
            Expected::Ok,
            settings(config, END_WATCH, BOUND),
        ))?);
        for witness in owed(t, config)? {
            let mut f = forms::reach("overlap", witness)?.fields().clone();
            f.name = format!("overlap-{config}-reach-{witness}");
            f.settings = settings(config, witness, BOUND);
            f.after = once(Expected::Violation);
            cases.push(Case::try_from(f)?);
        }
        let lock = row(LOCK_OUTCOME, config)?;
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
        f.depth = Some(Depth::after(&Integer::from(row(LONGEST, config)?)));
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
        f.mutations = row(MUTANTS, mutant)?
            .iter()
            .map(|&(old, new)| (old.into(), new.into()))
            .collect();
        f.after = once(expected);
        cases.push(Case::try_from(f)?);
    }
    Ok(cases)
}
