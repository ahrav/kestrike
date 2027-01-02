//! Expected verdicts use Python's `repr` of `(word, detail, met)`. Each case lists the verdicts that
//! differ from `HELD`.

use std::collections::BTreeSet;

use super::{
    changes_hands_once, no_generation_change, one_owner_per_tenure, others_keep_owner, takeover,
};
use crate::gameday::facts::{Facts, Observed, RuleResult, Word};
use crate::gameday::reading;
use crate::gameday::test_support::{Edit, Fixture, budgets};
use crate::gameday::version_controls::controls;
use crate::json::Value;
use crate::python::repr;
use crate::text::Text;

type Rule = fn(&Observed<'_>, &Facts) -> RuleResult;

const RULES: [(&str, Rule); 5] = [
    ("takeover", takeover),
    ("others-keep-owner", others_keep_owner),
    ("no-generation-change", no_generation_change),
    ("one-owner-per-tenure", one_owner_per_tenure),
    ("changes-hands-once", changes_hands_once),
];

struct State {
    label: &'static str,
    edits: &'static [Edit],
    said: &'static [(&'static str, &'static str)],
}

fn shown((word, detail, met): &RuleResult) -> String {
    let detail = repr(&Value::Array(
        detail.iter().cloned().map(Value::String).collect(),
    ));
    let met = if *met { "True" } else { "False" };
    format!("({}, {detail}, {met})", Text::from(word.as_str()).repr())
}

fn verdicts(label: &str, edits: &[Edit]) -> Vec<RuleResult> {
    let evidence = Fixture::with(edits)
        .load()
        .unwrap_or_else(|refusal| panic!("{label}: the fixture loads: {refusal}"));
    let read = reading(&evidence, &budgets(&[]))
        .unwrap_or_else(|refusal| panic!("{label}: the evidence reads: {refusal}"));
    RULES
        .iter()
        .map(|(_, rule)| rule(read.observed(), read.facts()))
        .collect()
}

fn expected(said: &[(&str, &'static str)]) -> Vec<&'static str> {
    for (name, _) in said {
        assert!(
            RULES.iter().any(|(rule, _)| rule == name),
            "{name} is a rule"
        );
    }
    RULES
        .iter()
        .zip(HELD)
        .map(|((name, _), held)| {
            let found = said.iter().find(|(rule, _)| rule == name);
            found.map_or(held, |(_, verdict)| verdict)
        })
        .collect()
}

fn mismatches(label: &str, got: &[RuleResult], want: &[&str]) -> Vec<String> {
    RULES
        .iter()
        .zip(got.iter().zip(want))
        .filter(|(_, (got, want))| shown(got) != **want)
        .map(|((name, _), (got, want))| {
            format!("{label}: {name} reads {}, the judge {want}", shown(got))
        })
        .collect()
}

#[test]
fn the_held_fixture_holds_each_rule_with_its_sentence() {
    let got = verdicts("the held fixture", &[]);
    let wrong = mismatches("the held fixture", &got, &HELD);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn each_control_reads_disproven_with_the_judges_detail_and_leaves_the_other_rules_held() {
    let ruled: BTreeSet<&str> = controls().iter().map(|control| control.rule).collect();
    let named: BTreeSet<&str> = RULES.iter().map(|(name, _)| *name).collect();
    assert_eq!(ruled, named, "each rule has a control");
    let mut wrong = Vec::new();
    for control in controls() {
        let (_, said) = CONTROL_SAID
            .iter()
            .find(|(name, _)| *name == control.name)
            .unwrap_or_else(|| panic!("{} has a recorded verdict", control.name));
        let got = verdicts(control.name, control.edits);
        for ((name, _), (word, _, met)) in RULES.iter().zip(&got) {
            let (own, held) = (*name == control.rule, *word == Word::Held);
            assert!(own || held, "{}: {name} reads {word:?}", control.name);
            if own {
                assert_eq!(*word, Word::Disproven, "{}: {name}", control.name);
                assert_eq!(
                    *met,
                    control.guardrail.is_some(),
                    "{}: {name}",
                    control.name
                );
            }
        }
        wrong.extend(mismatches(control.name, &got, &expected(said)));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn each_state_reads_as_the_judges_functions_read_it() {
    let mut wrong = Vec::new();
    for state in STATES {
        let got = verdicts(state.label, state.edits);
        wrong.extend(mismatches(state.label, &got, &expected(state.said)));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

const HELD: [&str; 5] = [
    r#"('held', ["each owned shard ['s1', 's2', 's3'] is taken over and ends owned by its standby at its generation and volume"], False)"#,
    "('held', ['every shard the target did not own keeps its owner'], False)",
    r#"('held', ["no shard's generation changes after its reference version"], False)"#,
    "('held', ['each tenure has one owner, and each activation is made once by its owner at twice its attempt counter'], False)",
    "('held', ['no shard changes hands more than once in the versions the rules read'], False)",
];

const CONTROL_SAID: &[(&str, &[(&str, &str)])] = &[
    (
        "volume",
        &[(
            "takeover",
            r#"('disproven', ["s1 ends the run window as {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1-replaced', 'attempts': 2}, not owned by h2 at generation 7 and volume vol-s1", 's1 names generation 7 and volume vol-s1-replaced at 125, from its takeover write on, not 7 and vol-s1', 's1 names generation 7 and volume vol-s1-replaced at 150, from its takeover write on, not 7 and vol-s1'], False)"#,
        )],
    ),
    (
        "last version only",
        &[(
            "takeover",
            r#"('disproven', ["s1 ends the run window as {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1-replaced', 'attempts': 2}, not owned by h2 at generation 7 and volume vol-s1", 's1 names generation 7 and volume vol-s1-replaced at 150, from its takeover write on, not 7 and vol-s1'], False)"#,
        )],
    ),
    (
        "takeover write only",
        &[(
            "takeover",
            "('disproven', ['s1 names generation 7 and volume vol-s1-replaced at 125, from its takeover write on, not 7 and vol-s1'], False)",
        )],
    ),
    (
        "another host",
        &[(
            "takeover",
            r#"('disproven', ["s1 ends the run window as {'time': 150, 'owner': 'h3', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, not owned by h2 at generation 7 and volume vol-s1"], False)"#,
        )],
    ),
    (
        "no role",
        &[(
            "others-keep-owner",
            "('disproven', ['s5 names owner h4 at 200, not h3'], True)",
        )],
    ),
    (
        "stood by",
        &[(
            "others-keep-owner",
            "('disproven', ['s4 names owner h3 at 200, not h2'], False)",
        )],
    ),
    (
        "a standby on the stopped host",
        &[(
            "others-keep-owner",
            "('disproven', ['s5 names standby h1 at 200, the stopped host, not h4'], False)",
        )],
    ),
    (
        "generation",
        &[(
            "no-generation-change",
            "('disproven', ['s4 reads generation 4 at 180, not 3'], True)",
        )],
    ),
    (
        "activations",
        &[(
            "one-owner-per-tenure",
            r#"('disproven', ['h4 activates s1 at generation 7 epoch 4, but no version names it owner at attempts 2', "s1 is activated 2 times at generation 7 epoch 4, by ['h2', 'h4']"], True)"#,
        )],
    ),
    (
        "record versions",
        &[(
            "one-owner-per-tenure",
            r#"('disproven', ["s1 names owners ['h1', 'h2'] at generation 7 attempts 1"], False)"#,
        )],
    ),
    (
        "the tenure roles.json pins",
        &[(
            "one-owner-per-tenure",
            r#"('disproven', ["s1 names owners ['h1', 'h2'] at generation 7 attempts 1"], False)"#,
        )],
    ),
    (
        "two changes",
        &[(
            "changes-hands-once",
            "('disproven', ['s1 changes hands 2 times'], True)",
        )],
    ),
];

const STATES: &[State] = &[
    State {
        label: "a standby on the target that ends ahead of its stop",
        edits: &[
            Edit::Insert(
                "records/s5.jsonl",
                "",
                1,
                r#"{"time": 108, "owner": "h3", "standby": "h1", "generation": 5, "volume": "vol-s5", "attempts": 1}"#,
            ),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                2,
                r#"{"time": 109, "owner": "h3", "standby": "h4", "generation": 5, "volume": "vol-s5", "attempts": 1}"#,
            ),
        ],
        said: &[],
    },
    State {
        label: "a standby on the target whose next version lies within the clock error of its stop",
        edits: &[
            Edit::Set("package.json", "clock_error_seconds", "15"),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                1,
                r#"{"time": 104, "owner": "h3", "standby": "h1", "generation": 5, "volume": "vol-s5", "attempts": 1}"#,
            ),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                2,
                r#"{"time": 109, "owner": "h3", "standby": "h4", "generation": 5, "volume": "vol-s5", "attempts": 1}"#,
            ),
        ],
        said: &[(
            "others-keep-owner",
            "('disproven', ['s5 names standby h1 at 104, the stopped host, not h4'], False)",
        )],
    },
    State {
        label: "a standby on the target that is named ahead of its stop and stays",
        edits: &[Edit::Insert(
            "records/s5.jsonl",
            "",
            1,
            r#"{"time": 108, "owner": "h3", "standby": "h1", "generation": 5, "volume": "vol-s5", "attempts": 1}"#,
        )],
        said: &[(
            "others-keep-owner",
            "('disproven', ['s5 names standby h1 at 108, the stopped host, not h4'], False)",
        )],
    },
    State {
        label: "observation ends on a restoration before any takeover",
        edits: &[Edit::Set("injection/restoration.json", "time", "120")],
        said: &[],
    },
    State {
        label: "observation ends on a restoration after a takeover write on another volume",
        edits: &[
            Edit::Set("injection/restoration.json", "time", "140"),
            Edit::Set("records/s1.jsonl", "1:volume", r#""vol-s1-replaced""#),
        ],
        said: &[(
            "takeover",
            "('disproven', ['s1 names generation 7 and volume vol-s1-replaced at 125, from its takeover write on, not 7 and vol-s1'], False)",
        )],
    },
    State {
        label: "an owned shard with no version",
        edits: &[Edit::Set("records/s1.jsonl", "", "[]")],
        said: &[
            (
                "takeover",
                r#"('disproven', ["s1 ends the run window as {'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}, not owned by h2 at generation 7 and volume vol-s1"], False)"#,
            ),
            (
                "one-owner-per-tenure",
                "('disproven', ['h2 activates s1 at generation 7 epoch 4, but no version names it owner at attempts 2'], False)",
            ),
        ],
    },
    State {
        label: "an owned shard with no version after the roles read",
        edits: &[
            Edit::Remove("records/s1.jsonl", "2"),
            Edit::Remove("records/s1.jsonl", "1"),
        ],
        said: &[
            (
                "takeover",
                r#"('disproven', ["s1 ends the run window as {'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}, not owned by h2 at generation 7 and volume vol-s1"], False)"#,
            ),
            (
                "one-owner-per-tenure",
                "('disproven', ['h2 activates s1 at generation 7 epoch 4, but no version names it owner at attempts 2'], False)",
            ),
        ],
    },
    State {
        label: "an owned shard whose one version is stamped 1e-07",
        edits: &[
            Edit::Remove("records/s1.jsonl", "2"),
            Edit::Remove("records/s1.jsonl", "1"),
            Edit::Set("records/s1.jsonl", "0:time", "1e-07"),
        ],
        said: &[
            (
                "takeover",
                r#"('disproven', ["s1 ends the run window as {'time': 1e-07, 'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}, not owned by h2 at generation 7 and volume vol-s1"], False)"#,
            ),
            (
                "one-owner-per-tenure",
                "('disproven', ['h2 activates s1 at generation 7 epoch 4, but no version names it owner at attempts 2'], False)",
            ),
        ],
    },
    State {
        label: "an owned shard that ends on another owner at a fractional time",
        edits: &[
            Edit::Set("records/s1.jsonl", "2:time", "150.25"),
            Edit::Set("records/s1.jsonl", "2:owner", r#""h4""#),
        ],
        said: &[
            (
                "takeover",
                r#"('disproven', ["s1 ends the run window as {'time': 150.25, 'owner': 'h4', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, not owned by h2 at generation 7 and volume vol-s1"], False)"#,
            ),
            (
                "one-owner-per-tenure",
                r#"('disproven', ["s1 names owners ['h2', 'h4'] at generation 7 attempts 2"], False)"#,
            ),
            (
                "changes-hands-once",
                "('disproven', ['s1 changes hands 2 times'], True)",
            ),
        ],
    },
    State {
        label: "a shard the target did not own with no version",
        edits: &[Edit::Set("records/s5.jsonl", "", "[]")],
        said: &[],
    },
    State {
        label: "a shard with no version under a roles read after the stop",
        edits: &[
            Edit::Set("package.json", "clock_error_seconds", "15"),
            Edit::Set("injection/roles.json", "time", "115"),
            Edit::Set("records/s5.jsonl", "", "[]"),
        ],
        said: &[],
    },
    State {
        label: "a roles read after the stop",
        edits: &[
            Edit::Set("package.json", "clock_error_seconds", "15"),
            Edit::Set("injection/roles.json", "time", "115"),
        ],
        said: &[],
    },
    State {
        label: "a generation change at a fractional time",
        edits: &[
            Edit::Set("records/s4.jsonl", "1:time", "180.5"),
            Edit::Set("records/s4.jsonl", "1:generation", "4"),
        ],
        said: &[(
            "no-generation-change",
            "('disproven', ['s4 reads generation 4 at 180.5, not 3'], True)",
        )],
    },
    State {
        label: "a generation change at a version within the clock error of a stop the roles read follows, kept after it",
        edits: &[
            Edit::Set("package.json", "clock_error_seconds", "15"),
            Edit::Set("injection/roles.json", "time", "115"),
            Edit::Insert(
                "records/s4.jsonl",
                "",
                1,
                r#"{"time": 120, "owner": "h2", "standby": "h1", "generation": 4, "volume": "vol-s4", "attempts": 1}"#,
            ),
            Edit::Set("records/s4.jsonl", "2:generation", "4"),
        ],
        said: &[(
            "no-generation-change",
            "('unobserved', ['s4 reads generation 4 at 120, not 3, if the stop precedes each version of s4 within the clock error of it', 's4 reads generation 4 at 180, not 3, if the stop precedes each version of s4 within the clock error of it'], False)",
        )],
    },
    State {
        label: "a second change of hands after a version within the clock error of a stop the roles read follows",
        edits: &[
            Edit::Set("package.json", "clock_error_seconds", "15"),
            Edit::Set("injection/roles.json", "time", "115"),
            Edit::Set("records/s1.jsonl", "2:owner", r#""h3""#),
        ],
        said: &[
            (
                "takeover",
                r#"('disproven', ["s1 ends the run window as {'time': 150, 'owner': 'h3', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, not owned by h2 at generation 7 and volume vol-s1"], False)"#,
            ),
            (
                "one-owner-per-tenure",
                r#"('disproven', ["s1 names owners ['h2', 'h3'] at generation 7 attempts 2"], False)"#,
            ),
            (
                "changes-hands-once",
                "('unobserved', ['s1 changes hands 2 times, if the stop precedes each version of s1 within the clock error of it'], False)",
            ),
        ],
    },
    State {
        label: "another owner after a version within the clock error of a stop the roles read follows",
        edits: &[
            Edit::Set("package.json", "clock_error_seconds", "15"),
            Edit::Set("injection/roles.json", "time", "115"),
            Edit::Insert(
                "records/s4.jsonl",
                "",
                1,
                r#"{"time": 120, "owner": "h3", "standby": "h1", "generation": 3, "volume": "vol-s4", "attempts": 1}"#,
            ),
        ],
        said: &[
            (
                "others-keep-owner",
                "('disproven', ['s4 names owner h2 at 180, not h3'], False)",
            ),
            (
                "one-owner-per-tenure",
                r#"('disproven', ["s4 names owners ['h2', 'h3'] at generation 3 attempts 1"], False)"#,
            ),
            (
                "changes-hands-once",
                "('unobserved', ['s4 changes hands 2 times, if the stop precedes each version of s4 within the clock error of it'], False)",
            ),
        ],
    },
    State {
        label: "two owners of a tenure that only a version within the clock error of the stop holds",
        edits: &[
            Edit::Set("package.json", "clock_error_seconds", "15"),
            Edit::Set("injection/roles.json", "time", "115"),
            Edit::Set("records/s1.jsonl", "1:attempts", "1"),
        ],
        said: &[(
            "one-owner-per-tenure",
            r#"('unobserved', ["s1 names owners ['h1', 'h2'] at generation 7 attempts 1: within the clock error of the reference or past the versions read"], False)"#,
        )],
    },
    State {
        label: "two owners of a tenure no version after the reference holds",
        edits: &[
            Edit::Insert(
                "records/s5.jsonl",
                "",
                1,
                r#"{"time": 60, "owner": "h4", "standby": "h3", "generation": 5, "volume": "vol-s5", "attempts": 1}"#,
            ),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                2,
                r#"{"time": 70, "owner": "h3", "standby": "h4", "generation": 5, "volume": "vol-s5", "attempts": 1}"#,
            ),
        ],
        said: &[],
    },
    State {
        label: "an odd epoch after the reference",
        edits: &[Edit::Set(
            "activations.jsonl",
            "1:activations:1:attempt",
            "3",
        )],
        said: &[(
            "one-owner-per-tenure",
            "('disproven', ['h2 activates s1 at generation 7 with epoch 3, which no attempt counter doubles to'], False)",
        )],
    },
    State {
        label: "an odd epoch within the clock error of the reference",
        edits: &[
            Edit::Set("package.json", "clock_error_seconds", "15"),
            Edit::Insert(
                "activations.jsonl",
                "3:activations",
                0,
                r#"{"shard": "s5", "generation": 5, "attempt": 1, "time": 110}"#,
            ),
        ],
        said: &[(
            "one-owner-per-tenure",
            "('unobserved', ['h4 activates s5 at generation 5 with epoch 1, which no attempt counter doubles to: within the clock error of the reference or past the versions read'], False)",
        )],
    },
    State {
        label: "an epoch of 0 after the reference",
        edits: &[Edit::Insert(
            "activations.jsonl",
            "3:activations",
            0,
            r#"{"shard": "s5", "generation": 5, "attempt": 0, "time": 200}"#,
        )],
        said: &[(
            "one-owner-per-tenure",
            "('disproven', ['h4 activates s5 at generation 5 with epoch 0, which no attempt counter doubles to'], False)",
        )],
    },
    State {
        label: "an odd epoch before the reference",
        edits: &[Edit::Insert(
            "activations.jsonl",
            "3:activations",
            0,
            r#"{"shard": "s5", "generation": 5, "attempt": 1, "time": 100}"#,
        )],
        said: &[],
    },
    State {
        label: "an activation by a host no version names owner",
        edits: &[Edit::Insert(
            "activations.jsonl",
            "3:activations",
            0,
            r#"{"shard": "s5", "generation": 5, "attempt": 4, "time": 200}"#,
        )],
        said: &[(
            "one-owner-per-tenure",
            "('disproven', ['h4 activates s5 at generation 5 epoch 4, but no version names it owner at attempts 2'], False)",
        )],
    },
    State {
        label: "an activation by a host no version names owner, within the clock error of the reference",
        edits: &[
            Edit::Set("package.json", "clock_error_seconds", "15"),
            Edit::Insert(
                "activations.jsonl",
                "3:activations",
                0,
                r#"{"shard": "s5", "generation": 5, "attempt": 4, "time": 110}"#,
            ),
        ],
        said: &[(
            "one-owner-per-tenure",
            "('unobserved', ['h4 activates s5 at generation 5 epoch 4, but no version names it owner at attempts 2: within the clock error of the reference or past the versions read'], False)",
        )],
    },
    State {
        label: "an activation by a host no version names owner, before the reference",
        edits: &[Edit::Insert(
            "activations.jsonl",
            "3:activations",
            0,
            r#"{"shard": "s5", "generation": 5, "attempt": 4, "time": 100}"#,
        )],
        said: &[],
    },
    State {
        label: "a tenure activated twice, once within the clock error of the reference",
        edits: &[
            Edit::Set("package.json", "clock_error_seconds", "15"),
            Edit::Insert(
                "activations.jsonl",
                "3:activations",
                0,
                r#"{"shard": "s4", "generation": 3, "attempt": 2, "time": 110}"#,
            ),
        ],
        said: &[(
            "one-owner-per-tenure",
            "('unobserved', ['h4 activates s4 at generation 3 epoch 2, but no version names it owner at attempts 1: within the clock error of the reference or past the versions read', 's4 is activated 2 times at generation 3 epoch 2: within the clock error of the reference or past the versions read'], False)",
        )],
    },
    State {
        label: "a tenure activated twice, both before the reference",
        edits: &[Edit::Insert(
            "activations.jsonl",
            "3:activations",
            0,
            r#"{"shard": "s4", "generation": 3, "attempt": 2, "time": 100}"#,
        )],
        said: &[],
    },
    State {
        label: "a package host with no activation line",
        edits: &[Edit::Remove("activations.jsonl", "3")],
        said: &[(
            "one-owner-per-tenure",
            "('unobserved', ['host h4 has no activation records'], False)",
        )],
    },
    State {
        label: "a control with an unknown",
        edits: &[
            Edit::Set("records/s1.jsonl", "2:attempts", "1"),
            Edit::Remove("activations.jsonl", "3"),
        ],
        said: &[(
            "one-owner-per-tenure",
            r#"('disproven', ["s1 names owners ['h1', 'h2'] at generation 7 attempts 1"], False)"#,
        )],
    },
    State {
        label: "the owned shards' versions after 120 removed, with observation to the run window's end",
        edits: &[
            Edit::Remove("records/s1.jsonl", "2"),
            Edit::Remove("records/s1.jsonl", "1"),
            Edit::Remove("records/s2.jsonl", "2"),
            Edit::Remove("records/s2.jsonl", "1"),
            Edit::Remove("records/s3.jsonl", "2"),
            Edit::Remove("records/s3.jsonl", "1"),
        ],
        said: &[
            (
                "takeover",
                r#"('disproven', ["s1 ends the run window as {'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 7, 'volume': 'vol-s1', 'attempts': 1}, not owned by h2 at generation 7 and volume vol-s1", "s2 ends the run window as {'time': 50, 'owner': 'h1', 'standby': 'h3', 'generation': 4, 'volume': 'vol-s2', 'attempts': 2}, not owned by h3 at generation 4 and volume vol-s2", "s3 ends the run window as {'time': 50, 'owner': 'h1', 'standby': 'h2', 'generation': 9, 'volume': 'vol-s3', 'attempts': 1}, not owned by h2 at generation 9 and volume vol-s3"], False)"#,
            ),
            (
                "one-owner-per-tenure",
                "('disproven', ['h2 activates s1 at generation 7 epoch 4, but no version names it owner at attempts 2', 'h2 activates s3 at generation 9 epoch 4, but no version names it owner at attempts 2', 'h3 activates s2 at generation 4 epoch 6, but no version names it owner at attempts 3'], False)",
            ),
        ],
    },
    State {
        label: "an odd epoch of a host after the reference",
        edits: &[Edit::Insert(
            "activations.jsonl",
            "3:activations",
            0,
            r#"{"shard": "s5", "generation": 5, "attempt": 1, "time": 200}"#,
        )],
        said: &[(
            "one-owner-per-tenure",
            "('disproven', ['h4 activates s5 at generation 5 with epoch 1, which no attempt counter doubles to'], False)",
        )],
    },
    State {
        label: "a tenure activated twice, once after the reference",
        edits: &[Edit::Insert(
            "activations.jsonl",
            "3:activations",
            0,
            r#"{"shard": "s4", "generation": 3, "attempt": 2, "time": 200}"#,
        )],
        said: &[(
            "one-owner-per-tenure",
            r#"('disproven', ['h4 activates s4 at generation 3 epoch 2, but no version names it owner at attempts 1', "s4 is activated 2 times at generation 3 epoch 2, by ['h2', 'h4']"], True)"#,
        )],
    },
    State {
        label: "two owners of a tenure that a version after the reference holds",
        edits: &[
            Edit::Insert(
                "records/s5.jsonl",
                "",
                1,
                r#"{"time": 60, "owner": "h4", "standby": "h3", "generation": 5, "volume": "vol-s5", "attempts": 1}"#,
            ),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                2,
                r#"{"time": 70, "owner": "h3", "standby": "h4", "generation": 5, "volume": "vol-s5", "attempts": 1}"#,
            ),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                3,
                r#"{"time": 200, "owner": "h3", "standby": "h4", "generation": 5, "volume": "vol-s5", "attempts": 1}"#,
            ),
        ],
        said: &[(
            "one-owner-per-tenure",
            r#"('disproven', ["s5 names owners ['h3', 'h4'] at generation 5 attempts 1"], False)"#,
        )],
    },
    State {
        label: "a roles read at the run window's end naming a version past it",
        edits: &[
            Edit::Set("injection/roles.json", "time", "400"),
            Edit::Set("package.json", "clock_error_seconds", "15"),
            Edit::Set(
                "injection/roles.json",
                "shards:s1",
                r#"{"owner": "h3", "standby": "h4", "generation": 7, "volume": "vol-s1", "attempts": 3}"#,
            ),
            Edit::Set(
                "injection/roles.json",
                "shards:s2",
                r#"{"owner": "h3", "standby": "h4", "generation": 4, "volume": "vol-s2", "attempts": 3}"#,
            ),
            Edit::Set(
                "injection/roles.json",
                "shards:s3",
                r#"{"owner": "h2", "standby": "h3", "generation": 9, "volume": "vol-s3", "attempts": 2}"#,
            ),
            Edit::Set(
                "injection/roles.json",
                "shards:s4",
                r#"{"owner": "h2", "standby": "h3", "generation": 3, "volume": "vol-s4", "attempts": 1}"#,
            ),
            Edit::Insert(
                "records/s1.jsonl",
                "",
                3,
                r#"{"time": 405, "owner": "h3", "standby": "h4", "generation": 7, "volume": "vol-s1", "attempts": 3}"#,
            ),
            Edit::Set("coverage.json", "records/s1.jsonl:to", "405"),
            Edit::Insert(
                "activations.jsonl",
                "2:activations",
                2,
                r#"{"shard": "s1", "generation": 7, "attempt": 6, "time": 300}"#,
            ),
        ],
        said: &[
            (
                "takeover",
                "('held', ['each owned shard [] is taken over and ends owned by its standby at its generation and volume'], False)",
            ),
            (
                "one-owner-per-tenure",
                "('disproven', ['h3 activates s1 at generation 7 epoch 6, but no version names it owner at attempts 3'], False)",
            ),
        ],
    },
    State {
        label: "a roles read before the run window's end naming a version past it",
        edits: &[
            Edit::Set("injection/roles.json", "time", "399"),
            Edit::Set("package.json", "clock_error_seconds", "15"),
            Edit::Set(
                "injection/roles.json",
                "shards:s1",
                r#"{"owner": "h3", "standby": "h4", "generation": 7, "volume": "vol-s1", "attempts": 3}"#,
            ),
            Edit::Set(
                "injection/roles.json",
                "shards:s2",
                r#"{"owner": "h3", "standby": "h4", "generation": 4, "volume": "vol-s2", "attempts": 3}"#,
            ),
            Edit::Set(
                "injection/roles.json",
                "shards:s3",
                r#"{"owner": "h2", "standby": "h3", "generation": 9, "volume": "vol-s3", "attempts": 2}"#,
            ),
            Edit::Set(
                "injection/roles.json",
                "shards:s4",
                r#"{"owner": "h2", "standby": "h3", "generation": 3, "volume": "vol-s4", "attempts": 1}"#,
            ),
            Edit::Insert(
                "records/s1.jsonl",
                "",
                3,
                r#"{"time": 405, "owner": "h3", "standby": "h4", "generation": 7, "volume": "vol-s1", "attempts": 3}"#,
            ),
            Edit::Set("coverage.json", "records/s1.jsonl:to", "405"),
            Edit::Insert(
                "activations.jsonl",
                "2:activations",
                2,
                r#"{"shard": "s1", "generation": 7, "attempt": 6, "time": 300}"#,
            ),
        ],
        said: &[(
            "takeover",
            "('held', ['each owned shard [] is taken over and ends owned by its standby at its generation and volume'], False)",
        )],
    },
    State {
        label: "two owners of a tenure and an odd epoch",
        edits: &[
            Edit::Set("records/s1.jsonl", "2:attempts", "1"),
            Edit::Set("activations.jsonl", "1:activations:1:attempt", "3"),
        ],
        said: &[(
            "one-owner-per-tenure",
            r#"('disproven', ["s1 names owners ['h1', 'h2'] at generation 7 attempts 1", 'h2 activates s1 at generation 7 with epoch 3, which no attempt counter doubles to'], False)"#,
        )],
    },
    State {
        label: "a package host with no activation line and an odd epoch within the clock error of the reference",
        edits: &[
            Edit::Set("package.json", "clock_error_seconds", "15"),
            Edit::Insert(
                "activations.jsonl",
                "2:activations",
                2,
                r#"{"shard": "s5", "generation": 5, "attempt": 1, "time": 110}"#,
            ),
            Edit::Remove("activations.jsonl", "3"),
        ],
        said: &[(
            "one-owner-per-tenure",
            "('unobserved', ['host h4 has no activation records', 'h3 activates s5 at generation 5 with epoch 1, which no attempt counter doubles to: within the clock error of the reference or past the versions read'], False)",
        )],
    },
    State {
        label: "an owned shard's generation changes after its takeover write",
        edits: &[Edit::Set("records/s1.jsonl", "2:generation", "8")],
        said: &[
            (
                "takeover",
                r#"('disproven', ["s1 ends the run window as {'time': 150, 'owner': 'h2', 'standby': 'h4', 'generation': 8, 'volume': 'vol-s1', 'attempts': 2}, not owned by h2 at generation 7 and volume vol-s1", 's1 names generation 8 and volume vol-s1 at 150, from its takeover write on, not 7 and vol-s1'], False)"#,
            ),
            (
                "no-generation-change",
                "('disproven', ['s1 reads generation 8 at 150, not 7'], True)",
            ),
        ],
    },
    State {
        label: "a shard changes owner at another generation under the same attempts",
        edits: &[
            Edit::Set("records/s4.jsonl", "1:generation", "4"),
            Edit::Set("records/s4.jsonl", "1:owner", r#""h3""#),
        ],
        said: &[
            (
                "others-keep-owner",
                "('disproven', ['s4 names owner h3 at 180, not h2'], False)",
            ),
            (
                "no-generation-change",
                "('disproven', ['s4 reads generation 4 at 180, not 3'], True)",
            ),
        ],
    },
    State {
        label: "an activation at another generation than the versions name",
        edits: &[Edit::Insert(
            "activations.jsonl",
            "1:activations",
            3,
            r#"{"shard": "s1", "generation": 8, "attempt": 4, "time": 200}"#,
        )],
        said: &[(
            "one-owner-per-tenure",
            "('disproven', ['h2 activates s1 at generation 8 epoch 4, but no version names it owner at attempts 2'], False)",
        )],
    },
    State {
        label: "one host activates a tenure twice",
        edits: &[Edit::Insert(
            "activations.jsonl",
            "1:activations",
            3,
            r#"{"shard": "s1", "generation": 7, "attempt": 4, "time": 200}"#,
        )],
        said: &[(
            "one-owner-per-tenure",
            r#"('disproven', ["s1 is activated 2 times at generation 7 epoch 4, by ['h2']"], False)"#,
        )],
    },
    State {
        label: "another owner after two references whose standbys differ, the last naming no target",
        edits: &[
            Edit::Set("package.json", "clock_error_seconds", "15"),
            Edit::Set("injection/roles.json", "time", "115"),
            Edit::Insert(
                "records/s4.jsonl",
                "",
                1,
                r#"{"time": 120, "owner": "h3", "standby": "h4", "generation": 3, "volume": "vol-s4", "attempts": 1}"#,
            ),
        ],
        said: &[
            (
                "others-keep-owner",
                "('disproven', ['s4 names owner h2 at 180, not h3'], False)",
            ),
            (
                "one-owner-per-tenure",
                r#"('disproven', ["s4 names owners ['h2', 'h3'] at generation 3 attempts 1"], False)"#,
            ),
            (
                "changes-hands-once",
                "('unobserved', ['s4 changes hands 2 times, if the stop precedes each version of s4 within the clock error of it'], False)",
            ),
        ],
    },
    State {
        label: "another owner after two references whose standbys differ, the last naming the target",
        edits: &[
            Edit::Set("package.json", "clock_error_seconds", "15"),
            Edit::Set("injection/roles.json", "time", "115"),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                1,
                r#"{"time": 120, "owner": "h4", "standby": "h1", "generation": 5, "volume": "vol-s5", "attempts": 1}"#,
            ),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                2,
                r#"{"time": 200, "owner": "h3", "standby": "h4", "generation": 5, "volume": "vol-s5", "attempts": 1}"#,
            ),
        ],
        said: &[
            (
                "others-keep-owner",
                "('disproven', ['s5 names owner h3 at 200, not h4'], False)",
            ),
            (
                "one-owner-per-tenure",
                r#"('disproven', ["s5 names owners ['h3', 'h4'] at generation 5 attempts 1"], False)"#,
            ),
            (
                "changes-hands-once",
                "('unobserved', ['s5 changes hands 2 times, if the stop precedes each version of s5 within the clock error of it'], False)",
            ),
        ],
    },
    State {
        label: "a roles read after a restoration ends observation, before the run window's end",
        edits: &[
            Edit::Set("injection/roles.json", "time", "395"),
            Edit::Set("package.json", "clock_error_seconds", "15"),
            Edit::Set("injection/restoration.json", "time", "390"),
            Edit::Set(
                "injection/roles.json",
                "shards:s1",
                r#"{"owner": "h3", "standby": "h4", "generation": 7, "volume": "vol-s1", "attempts": 3}"#,
            ),
            Edit::Set(
                "injection/roles.json",
                "shards:s2",
                r#"{"owner": "h3", "standby": "h4", "generation": 4, "volume": "vol-s2", "attempts": 3}"#,
            ),
            Edit::Set(
                "injection/roles.json",
                "shards:s3",
                r#"{"owner": "h2", "standby": "h3", "generation": 9, "volume": "vol-s3", "attempts": 2}"#,
            ),
            Edit::Set(
                "injection/roles.json",
                "shards:s4",
                r#"{"owner": "h2", "standby": "h3", "generation": 3, "volume": "vol-s4", "attempts": 1}"#,
            ),
            Edit::Insert(
                "records/s1.jsonl",
                "",
                3,
                r#"{"time": 405, "owner": "h3", "standby": "h4", "generation": 7, "volume": "vol-s1", "attempts": 3}"#,
            ),
            Edit::Set("coverage.json", "records/s1.jsonl:to", "405"),
            Edit::Insert(
                "activations.jsonl",
                "2:activations",
                2,
                r#"{"shard": "s1", "generation": 7, "attempt": 6, "time": 300}"#,
            ),
        ],
        said: &[(
            "takeover",
            "('held', ['each owned shard [] is taken over and ends owned by its standby at its generation and volume'], False)",
        )],
    },
    State {
        label: "two owners, with observation cut by the restoration",
        edits: &[
            Edit::Set("injection/restoration.json", "time", "390"),
            Edit::Set("records/s1.jsonl", "2:attempts", "1"),
        ],
        said: &[(
            "one-owner-per-tenure",
            r#"('disproven', ["s1 names owners ['h1', 'h2'] at generation 7 attempts 1"], False)"#,
        )],
    },
    State {
        label: "two owners, with records/s1.jsonl collected short",
        edits: &[
            Edit::Set("coverage.json", "records/s1.jsonl:to", "300"),
            Edit::Set("records/s1.jsonl", "2:attempts", "1"),
        ],
        said: &[(
            "one-owner-per-tenure",
            r#"('disproven', ["s1 names owners ['h1', 'h2'] at generation 7 attempts 1"], False)"#,
        )],
    },
    State {
        label: "an odd epoch, with observation cut by the restoration",
        edits: &[
            Edit::Set("injection/restoration.json", "time", "390"),
            Edit::Set("activations.jsonl", "1:activations:1:attempt", "3"),
        ],
        said: &[(
            "one-owner-per-tenure",
            "('disproven', ['h2 activates s1 at generation 7 with epoch 3, which no attempt counter doubles to'], False)",
        )],
    },
    State {
        label: "an odd epoch, with records/s1.jsonl collected short",
        edits: &[
            Edit::Set("coverage.json", "records/s1.jsonl:to", "300"),
            Edit::Set("activations.jsonl", "1:activations:1:attempt", "3"),
        ],
        said: &[(
            "one-owner-per-tenure",
            "('disproven', ['h2 activates s1 at generation 7 with epoch 3, which no attempt counter doubles to'], False)",
        )],
    },
    State {
        label: "an unowned activation, with observation cut by the restoration",
        edits: &[
            Edit::Set("injection/restoration.json", "time", "390"),
            Edit::Insert(
                "activations.jsonl",
                "3:activations",
                0,
                r#"{"shard": "s5", "generation": 5, "attempt": 4, "time": 200}"#,
            ),
        ],
        said: &[(
            "one-owner-per-tenure",
            "('unobserved', ['h4 activates s5 at generation 5 epoch 4, but no version names it owner at attempts 2: within the clock error of the reference or past the versions read'], False)",
        )],
    },
    State {
        label: "an unowned activation, with records/s5.jsonl collected short",
        edits: &[
            Edit::Set("coverage.json", "records/s5.jsonl:to", "300"),
            Edit::Insert(
                "activations.jsonl",
                "3:activations",
                0,
                r#"{"shard": "s5", "generation": 5, "attempt": 4, "time": 200}"#,
            ),
        ],
        said: &[(
            "one-owner-per-tenure",
            "('unobserved', ['h4 activates s5 at generation 5 epoch 4, but no version names it owner at attempts 2: within the clock error of the reference or past the versions read'], False)",
        )],
    },
    State {
        label: "a tenure activated twice, with observation cut by the restoration",
        edits: &[
            Edit::Set("injection/restoration.json", "time", "390"),
            Edit::Insert(
                "activations.jsonl",
                "3:activations",
                0,
                r#"{"shard": "s1", "generation": 7, "attempt": 4, "time": 126}"#,
            ),
        ],
        said: &[(
            "one-owner-per-tenure",
            r#"('disproven', ["s1 is activated 2 times at generation 7 epoch 4, by ['h2', 'h4']"], True)"#,
        )],
    },
    State {
        label: "a tenure activated twice, with records/s1.jsonl collected short",
        edits: &[
            Edit::Set("coverage.json", "records/s1.jsonl:to", "300"),
            Edit::Insert(
                "activations.jsonl",
                "3:activations",
                0,
                r#"{"shard": "s1", "generation": 7, "attempt": 4, "time": 126}"#,
            ),
        ],
        said: &[(
            "one-owner-per-tenure",
            r#"('disproven', ["s1 is activated 2 times at generation 7 epoch 4, by ['h2', 'h4']"], True)"#,
        )],
    },
    State {
        label: "a host with no activation line, with observation cut by the restoration",
        edits: &[
            Edit::Set("injection/restoration.json", "time", "390"),
            Edit::Remove("activations.jsonl", "3"),
        ],
        said: &[(
            "one-owner-per-tenure",
            "('unobserved', ['host h4 has no activation records'], False)",
        )],
    },
    State {
        label: "a host with no activation line, with records/s1.jsonl collected short",
        edits: &[
            Edit::Set("coverage.json", "records/s1.jsonl:to", "300"),
            Edit::Remove("activations.jsonl", "3"),
        ],
        said: &[(
            "one-owner-per-tenure",
            "('unobserved', ['host h4 has no activation records'], False)",
        )],
    },
    State {
        label: "an unowned activation, with another shard's records collected short",
        edits: &[
            Edit::Set("coverage.json", "records/s1.jsonl:to", "300"),
            Edit::Insert(
                "activations.jsonl",
                "3:activations",
                0,
                r#"{"shard": "s5", "generation": 5, "attempt": 4, "time": 200}"#,
            ),
        ],
        said: &[(
            "one-owner-per-tenure",
            "('disproven', ['h4 activates s5 at generation 5 epoch 4, but no version names it owner at attempts 2'], False)",
        )],
    },
    State {
        label: "an activation within the clock error below the run window's end whose owning version is past it",
        edits: &[
            Edit::Set("package.json", "clock_error_seconds", "15"),
            Edit::Insert(
                "records/s1.jsonl",
                "",
                3,
                r#"{"time": 405, "owner": "h3", "standby": "h4", "generation": 7, "volume": "vol-s1", "attempts": 3}"#,
            ),
            Edit::Set("coverage.json", "records/s1.jsonl:to", "405"),
            Edit::Insert(
                "activations.jsonl",
                "2:activations",
                2,
                r#"{"shard": "s1", "generation": 7, "attempt": 6, "time": 395}"#,
            ),
        ],
        said: &[(
            "one-owner-per-tenure",
            "('disproven', ['h3 activates s1 at generation 7 epoch 6, but no version names it owner at attempts 3'], False)",
        )],
    },
    State {
        label: "an activation of one shard by the owner of the same tenure on another shard",
        edits: &[Edit::Insert(
            "activations.jsonl",
            "1:activations",
            3,
            r#"{"shard": "s5", "generation": 3, "attempt": 2, "time": 200}"#,
        )],
        said: &[(
            "one-owner-per-tenure",
            "('disproven', ['h2 activates s5 at generation 3 epoch 2, but no version names it owner at attempts 1'], False)",
        )],
    },
    State {
        label: "two shards at one generation and attempts under different owners, each activated once",
        edits: &[
            Edit::Set("injection/roles.json", "shards:s4:generation", "5"),
            Edit::Set("records/s4.jsonl", "0:generation", "5"),
            Edit::Set("records/s4.jsonl", "1:generation", "5"),
            Edit::Remove("activations.jsonl", "1:activations:0"),
            Edit::Insert(
                "activations.jsonl",
                "1:activations",
                2,
                r#"{"shard": "s4", "generation": 5, "attempt": 2, "time": 200}"#,
            ),
        ],
        said: &[],
    },
    State {
        label: "a two-host tenure with no activation after the reference, beside an odd epoch",
        edits: &[
            Edit::Set("package.json", "clock_error_seconds", "15"),
            Edit::Insert(
                "activations.jsonl",
                "3:activations",
                0,
                r#"{"shard": "s4", "generation": 3, "attempt": 2, "time": 110}"#,
            ),
            Edit::Set("activations.jsonl", "1:activations:1:attempt", "3"),
        ],
        said: &[(
            "one-owner-per-tenure",
            "('disproven', ['h2 activates s1 at generation 7 with epoch 3, which no attempt counter doubles to'], False)",
        )],
    },
    State {
        label: "two tenures activated twice whose keys arrive out of sorted order",
        edits: &[
            Edit::Insert(
                "activations.jsonl",
                "3:activations",
                0,
                r#"{"shard": "s4", "generation": 3, "attempt": 2, "time": 200}"#,
            ),
            Edit::Insert(
                "activations.jsonl",
                "3:activations",
                1,
                r#"{"shard": "s1", "generation": 7, "attempt": 4, "time": 201}"#,
            ),
        ],
        said: &[(
            "one-owner-per-tenure",
            r#"('disproven', ['h4 activates s4 at generation 3 epoch 2, but no version names it owner at attempts 1', 'h4 activates s1 at generation 7 epoch 4, but no version names it owner at attempts 2', "s1 is activated 2 times at generation 7 epoch 4, by ['h2', 'h4']", "s4 is activated 2 times at generation 3 epoch 2, by ['h2', 'h4']"], True)"#,
        )],
    },
    State {
        label: "two tenures activated twice within the clock error, their keys out of sorted order",
        edits: &[
            Edit::Set("package.json", "clock_error_seconds", "15"),
            Edit::Remove("activations.jsonl", "3"),
            Edit::Insert(
                "activations.jsonl",
                "",
                0,
                r#"{"host": "h4", "activations": [{"shard": "s4", "generation": 3, "attempt": 2, "time": 110}, {"shard": "s1", "generation": 7, "attempt": 2, "time": 111}]}"#,
            ),
        ],
        said: &[(
            "one-owner-per-tenure",
            "('unobserved', ['h4 activates s4 at generation 3 epoch 2, but no version names it owner at attempts 1: within the clock error of the reference or past the versions read', 'h4 activates s1 at generation 7 epoch 2, but no version names it owner at attempts 1: within the clock error of the reference or past the versions read', 's1 is activated 2 times at generation 7 epoch 2: within the clock error of the reference or past the versions read', 's4 is activated 2 times at generation 3 epoch 2: within the clock error of the reference or past the versions read'], False)",
        )],
    },
    State {
        label: "a tenure whose owners arrive out of sorted order",
        edits: &[Edit::Insert(
            "records/s5.jsonl",
            "",
            1,
            r#"{"time": 200, "owner": "h2", "standby": "h4", "generation": 5, "volume": "vol-s5", "attempts": 1}"#,
        )],
        said: &[
            (
                "others-keep-owner",
                "('disproven', ['s5 names owner h2 at 200, not h3'], True)",
            ),
            (
                "one-owner-per-tenure",
                r#"('disproven', ["s5 names owners ['h2', 'h3'] at generation 5 attempts 1"], False)"#,
            ),
        ],
    },
    State {
        label: "two-owner tenures of one shard at generations 10 and 9",
        edits: &[
            Edit::Insert(
                "records/s5.jsonl",
                "",
                1,
                r#"{"time": 200, "owner": "h4", "standby": "h3", "generation": 10, "volume": "vol-s5", "attempts": 1}"#,
            ),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                2,
                r#"{"time": 210, "owner": "h3", "standby": "h4", "generation": 10, "volume": "vol-s5", "attempts": 1}"#,
            ),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                3,
                r#"{"time": 220, "owner": "h4", "standby": "h3", "generation": 9, "volume": "vol-s5", "attempts": 1}"#,
            ),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                4,
                r#"{"time": 230, "owner": "h3", "standby": "h4", "generation": 9, "volume": "vol-s5", "attempts": 1}"#,
            ),
        ],
        said: &[
            (
                "others-keep-owner",
                "('disproven', ['s5 names owner h4 at 200, not h3', 's5 names owner h4 at 220, not h3'], True)",
            ),
            (
                "no-generation-change",
                "('disproven', ['s5 reads generation 10 at 200, not 5', 's5 reads generation 10 at 210, not 5', 's5 reads generation 9 at 220, not 5', 's5 reads generation 9 at 230, not 5'], True)",
            ),
            (
                "one-owner-per-tenure",
                r#"('disproven', ["s5 names owners ['h3', 'h4'] at generation 9 attempts 1", "s5 names owners ['h3', 'h4'] at generation 10 attempts 1"], False)"#,
            ),
            (
                "changes-hands-once",
                "('disproven', ['s5 changes hands 4 times'], True)",
            ),
        ],
    },
    State {
        label: "an owned shard with a version of another owner at the run window's end",
        edits: &[Edit::Insert(
            "records/s1.jsonl",
            "",
            3,
            r#"{"time": 400, "owner": "h3", "standby": "h4", "generation": 7, "volume": "vol-s1", "attempts": 2}"#,
        )],
        said: &[],
    },
    State {
        label: "an owned shard that ends on another owner at a fractional time, its standby's version at the end",
        edits: &[
            Edit::Set("records/s1.jsonl", "2:time", "150.25"),
            Edit::Set("records/s1.jsonl", "2:owner", r#""h4""#),
            Edit::Insert(
                "records/s1.jsonl",
                "",
                3,
                r#"{"time": 400, "owner": "h2", "standby": "h4", "generation": 7, "volume": "vol-s1", "attempts": 2}"#,
            ),
        ],
        said: &[
            (
                "takeover",
                r#"('disproven', ["s1 ends the run window as {'time': 150.25, 'owner': 'h4', 'standby': 'h4', 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, not owned by h2 at generation 7 and volume vol-s1"], False)"#,
            ),
            (
                "one-owner-per-tenure",
                r#"('disproven', ["s1 names owners ['h2', 'h4'] at generation 7 attempts 2"], False)"#,
            ),
            (
                "changes-hands-once",
                "('disproven', ['s1 changes hands 2 times'], True)",
            ),
        ],
    },
    State {
        label: "an owned shard whose standby is null, ending on a version whose standby is null",
        edits: &[
            Edit::Set("injection/roles.json", "shards:s1:standby", "null"),
            Edit::Set("records/s1.jsonl", "0:standby", "null"),
            Edit::Remove("records/s1.jsonl", "2"),
        ],
        said: &[(
            "takeover",
            r#"('disproven', ["s1 ends the run window as {'time': 125, 'owner': 'h2', 'standby': None, 'generation': 7, 'volume': 'vol-s1', 'attempts': 2}, not owned by None at generation 7 and volume vol-s1"], False)"#,
        )],
    },
    State {
        label: "an owned shard ending on a version whose members stand out of the schema's order",
        edits: &[Edit::Set(
            "records/s1.jsonl",
            "2",
            r#"{"volume": "vol-s1", "owner": "h4", "time": 150, "standby": "h4", "generation": 7, "attempts": 2}"#,
        )],
        said: &[
            (
                "takeover",
                r#"('disproven', ["s1 ends the run window as {'volume': 'vol-s1', 'owner': 'h4', 'time': 150, 'standby': 'h4', 'generation': 7, 'attempts': 2}, not owned by h2 at generation 7 and volume vol-s1"], False)"#,
            ),
            (
                "one-owner-per-tenure",
                r#"('disproven', ["s1 names owners ['h2', 'h4'] at generation 7 attempts 2"], False)"#,
            ),
            (
                "changes-hands-once",
                "('disproven', ['s1 changes hands 2 times'], True)",
            ),
        ],
    },
    State {
        label: "a later reference naming the target as owner, before a version of the first reference's owner",
        edits: &[
            Edit::Set("package.json", "clock_error_seconds", "15"),
            Edit::Set("injection/roles.json", "time", "115"),
            Edit::Insert(
                "records/s4.jsonl",
                "",
                1,
                r#"{"time": 120, "owner": "h1", "standby": "h2", "generation": 3, "volume": "vol-s4", "attempts": 1}"#,
            ),
        ],
        said: &[
            (
                "one-owner-per-tenure",
                r#"('disproven', ["s4 names owners ['h1', 'h2'] at generation 3 attempts 1"], False)"#,
            ),
            (
                "changes-hands-once",
                "('unobserved', ['s4 changes hands 2 times, if the stop precedes each version of s4 within the clock error of it'], False)",
            ),
        ],
    },
    State {
        label: "an owner change at a reference version within the clock error of the stop, with no later version",
        edits: &[
            Edit::Set("package.json", "clock_error_seconds", "15"),
            Edit::Set("injection/roles.json", "time", "115"),
            Edit::Insert(
                "records/s4.jsonl",
                "",
                1,
                r#"{"time": 120, "owner": "h3", "standby": "h1", "generation": 3, "volume": "vol-s4", "attempts": 1}"#,
            ),
            Edit::Remove("records/s4.jsonl", "2"),
        ],
        said: &[(
            "one-owner-per-tenure",
            r#"('unobserved', ["s4 names owners ['h2', 'h3'] at generation 3 attempts 1: within the clock error of the reference or past the versions read"], False)"#,
        )],
    },
    State {
        label: "both controls of others-keep-owner at once",
        edits: &[
            Edit::Insert(
                "records/s5.jsonl",
                "",
                1,
                r#"{"time": 200, "owner": "h4", "standby": "h3", "generation": 5, "volume": "vol-s5", "attempts": 2}"#,
            ),
            Edit::Insert(
                "records/s4.jsonl",
                "",
                2,
                r#"{"time": 200, "owner": "h3", "standby": "h2", "generation": 3, "volume": "vol-s4", "attempts": 2}"#,
            ),
        ],
        said: &[(
            "others-keep-owner",
            "('disproven', ['s4 names owner h3 at 200, not h2', 's5 names owner h4 at 200, not h3'], True)",
        )],
    },
    State {
        label: "two owners of a tenure no version after the reference holds, beside another shard scoring its generation and attempts",
        edits: &[
            Edit::Set("injection/roles.json", "shards:s4:generation", "5"),
            Edit::Set("records/s4.jsonl", "0:generation", "5"),
            Edit::Set("records/s4.jsonl", "1:generation", "5"),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                1,
                r#"{"time": 60, "owner": "h4", "standby": "h3", "generation": 5, "volume": "vol-s5", "attempts": 1}"#,
            ),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                2,
                r#"{"time": 70, "owner": "h3", "standby": "h4", "generation": 5, "volume": "vol-s5", "attempts": 1}"#,
            ),
        ],
        said: &[],
    },
    State {
        label: "two owners of a tenure no version after the reference holds, beside a later version of the shard at another generation",
        edits: &[
            Edit::Insert(
                "records/s5.jsonl",
                "",
                1,
                r#"{"time": 60, "owner": "h4", "standby": "h3", "generation": 5, "volume": "vol-s5", "attempts": 1}"#,
            ),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                2,
                r#"{"time": 70, "owner": "h3", "standby": "h4", "generation": 5, "volume": "vol-s5", "attempts": 1}"#,
            ),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                3,
                r#"{"time": 200, "owner": "h3", "standby": "h4", "generation": 6, "volume": "vol-s5", "attempts": 1}"#,
            ),
        ],
        said: &[(
            "no-generation-change",
            "('disproven', ['s5 reads generation 6 at 200, not 5'], True)",
        )],
    },
    State {
        label: "two owners of a tenure no version after the reference holds, beside a later version of the shard under other attempts",
        edits: &[
            Edit::Insert(
                "records/s5.jsonl",
                "",
                1,
                r#"{"time": 60, "owner": "h4", "standby": "h3", "generation": 5, "volume": "vol-s5", "attempts": 1}"#,
            ),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                2,
                r#"{"time": 70, "owner": "h3", "standby": "h4", "generation": 5, "volume": "vol-s5", "attempts": 1}"#,
            ),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                3,
                r#"{"time": 200, "owner": "h3", "standby": "h4", "generation": 5, "volume": "vol-s5", "attempts": 2}"#,
            ),
        ],
        said: &[],
    },
    State {
        label: "a tenure activated twice, the later host's line first",
        edits: &[Edit::Set(
            "activations.jsonl",
            "",
            r#"[{"host": "h1", "activations": [{"shard": "s1", "generation": 7, "attempt": 2, "time": 10}, {"shard": "s2", "generation": 4, "attempt": 4, "time": 11}, {"shard": "s3", "generation": 9, "attempt": 2, "time": 12}]}, {"host": "h4", "activations": [{"shard": "s1", "generation": 7, "attempt": 4, "time": 126}]}, {"host": "h2", "activations": [{"shard": "s4", "generation": 3, "attempt": 2, "time": 5}, {"shard": "s1", "generation": 7, "attempt": 4, "time": 125}, {"shard": "s3", "generation": 9, "attempt": 4, "time": 128}]}, {"host": "h3", "activations": [{"shard": "s5", "generation": 5, "attempt": 2, "time": 6}, {"shard": "s2", "generation": 4, "attempt": 6, "time": 130}]}]"#,
        )],
        said: &[(
            "one-owner-per-tenure",
            r#"('disproven', ['h4 activates s1 at generation 7 epoch 4, but no version names it owner at attempts 2', "s1 is activated 2 times at generation 7 epoch 4, by ['h2', 'h4']"], True)"#,
        )],
    },
    State {
        label: "two keys of one shard and generation activated twice, epochs 10 then 8",
        edits: &[
            Edit::Insert(
                "activations.jsonl",
                "3:activations",
                0,
                r#"{"shard": "s1", "generation": 7, "attempt": 10, "time": 200}"#,
            ),
            Edit::Insert(
                "activations.jsonl",
                "3:activations",
                1,
                r#"{"shard": "s1", "generation": 7, "attempt": 8, "time": 201}"#,
            ),
            Edit::Insert(
                "activations.jsonl",
                "2:activations",
                2,
                r#"{"shard": "s1", "generation": 7, "attempt": 10, "time": 202}"#,
            ),
            Edit::Insert(
                "activations.jsonl",
                "2:activations",
                3,
                r#"{"shard": "s1", "generation": 7, "attempt": 8, "time": 203}"#,
            ),
        ],
        said: &[(
            "one-owner-per-tenure",
            r#"('disproven', ['h3 activates s1 at generation 7 epoch 10, but no version names it owner at attempts 5', 'h3 activates s1 at generation 7 epoch 8, but no version names it owner at attempts 4', 'h4 activates s1 at generation 7 epoch 10, but no version names it owner at attempts 5', 'h4 activates s1 at generation 7 epoch 8, but no version names it owner at attempts 4', "s1 is activated 2 times at generation 7 epoch 8, by ['h3', 'h4']", "s1 is activated 2 times at generation 7 epoch 10, by ['h3', 'h4']"], True)"#,
        )],
    },
    State {
        label: "two keys of one shard and generation activated twice within the clock error, epochs 10 then 8",
        edits: &[
            Edit::Set("package.json", "clock_error_seconds", "15"),
            Edit::Insert(
                "activations.jsonl",
                "3:activations",
                0,
                r#"{"shard": "s1", "generation": 7, "attempt": 10, "time": 100}"#,
            ),
            Edit::Insert(
                "activations.jsonl",
                "3:activations",
                1,
                r#"{"shard": "s1", "generation": 7, "attempt": 8, "time": 101}"#,
            ),
            Edit::Insert(
                "activations.jsonl",
                "2:activations",
                2,
                r#"{"shard": "s1", "generation": 7, "attempt": 10, "time": 102}"#,
            ),
            Edit::Insert(
                "activations.jsonl",
                "2:activations",
                3,
                r#"{"shard": "s1", "generation": 7, "attempt": 8, "time": 103}"#,
            ),
        ],
        said: &[(
            "one-owner-per-tenure",
            "('unobserved', ['h3 activates s1 at generation 7 epoch 10, but no version names it owner at attempts 5: within the clock error of the reference or past the versions read', 'h3 activates s1 at generation 7 epoch 8, but no version names it owner at attempts 4: within the clock error of the reference or past the versions read', 'h4 activates s1 at generation 7 epoch 10, but no version names it owner at attempts 5: within the clock error of the reference or past the versions read', 'h4 activates s1 at generation 7 epoch 8, but no version names it owner at attempts 4: within the clock error of the reference or past the versions read', 's1 is activated 2 times at generation 7 epoch 8: within the clock error of the reference or past the versions read', 's1 is activated 2 times at generation 7 epoch 10: within the clock error of the reference or past the versions read'], False)",
        )],
    },
    State {
        label: "two-owner tenures of one shard and generation at attempts 10 and 9",
        edits: &[
            Edit::Insert(
                "records/s5.jsonl",
                "",
                1,
                r#"{"time": 200, "owner": "h4", "standby": "h3", "generation": 5, "volume": "vol-s5", "attempts": 10}"#,
            ),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                2,
                r#"{"time": 210, "owner": "h3", "standby": "h4", "generation": 5, "volume": "vol-s5", "attempts": 10}"#,
            ),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                3,
                r#"{"time": 220, "owner": "h4", "standby": "h3", "generation": 5, "volume": "vol-s5", "attempts": 9}"#,
            ),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                4,
                r#"{"time": 230, "owner": "h3", "standby": "h4", "generation": 5, "volume": "vol-s5", "attempts": 9}"#,
            ),
        ],
        said: &[
            (
                "others-keep-owner",
                "('disproven', ['s5 names owner h4 at 200, not h3', 's5 names owner h4 at 220, not h3'], True)",
            ),
            (
                "one-owner-per-tenure",
                r#"('disproven', ["s5 names owners ['h3', 'h4'] at generation 5 attempts 9", "s5 names owners ['h3', 'h4'] at generation 5 attempts 10"], False)"#,
            ),
            (
                "changes-hands-once",
                "('disproven', ['s5 changes hands 4 times'], True)",
            ),
        ],
    },
    State {
        label: "s5 names the target as owner only at an interior reference",
        edits: &[
            Edit::Set("package.json", "clock_error_seconds", "15"),
            Edit::Set("injection/roles.json", "time", "115"),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                1,
                r#"{"time": 115, "owner": "h1", "standby": "h4", "generation": 5, "volume": "vol-s5", "attempts": 2}"#,
            ),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                2,
                r#"{"time": 118, "owner": "h3", "standby": "h4", "generation": 5, "volume": "vol-s5", "attempts": 2}"#,
            ),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                3,
                r#"{"time": 120, "owner": "h3", "standby": "h4", "generation": 5, "volume": "vol-s5", "attempts": 3}"#,
            ),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                4,
                r#"{"time": 200, "owner": "h4", "standby": "h3", "generation": 5, "volume": "vol-s5", "attempts": 4}"#,
            ),
        ],
        said: &[
            (
                "one-owner-per-tenure",
                r#"('unobserved', ["s5 names owners ['h1', 'h3'] at generation 5 attempts 2: within the clock error of the reference or past the versions read"], False)"#,
            ),
            (
                "changes-hands-once",
                "('unobserved', ['s5 changes hands 3 times, if the stop precedes each version of s5 within the clock error of it'], False)",
            ),
        ],
    },
    State {
        label: "s5 names the target as standby only at an interior reference",
        edits: &[
            Edit::Set("package.json", "clock_error_seconds", "15"),
            Edit::Set("injection/roles.json", "time", "115"),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                1,
                r#"{"time": 115, "owner": "h2", "standby": "h1", "generation": 5, "volume": "vol-s5", "attempts": 2}"#,
            ),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                2,
                r#"{"time": 118, "owner": "h3", "standby": "h4", "generation": 5, "volume": "vol-s5", "attempts": 2}"#,
            ),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                3,
                r#"{"time": 120, "owner": "h3", "standby": "h4", "generation": 5, "volume": "vol-s5", "attempts": 3}"#,
            ),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                4,
                r#"{"time": 200, "owner": "h4", "standby": "h3", "generation": 5, "volume": "vol-s5", "attempts": 4}"#,
            ),
        ],
        said: &[
            (
                "others-keep-owner",
                "('disproven', ['s5 names owner h4 at 200, not h3'], False)",
            ),
            (
                "one-owner-per-tenure",
                r#"('unobserved', ["s5 names owners ['h2', 'h3'] at generation 5 attempts 2: within the clock error of the reference or past the versions read"], False)"#,
            ),
            (
                "changes-hands-once",
                "('unobserved', ['s5 changes hands 3 times, if the stop precedes each version of s5 within the clock error of it'], False)",
            ),
        ],
    },
    State {
        label: "both controls of others-keep-owner at once, the shard with no role first in the package",
        edits: &[
            Edit::Set(
                "package.json",
                "shards",
                r#"["s1", "s2", "s3", "s5", "s4"]"#,
            ),
            Edit::Insert(
                "records/s5.jsonl",
                "",
                1,
                r#"{"time": 200, "owner": "h4", "standby": "h3", "generation": 5, "volume": "vol-s5", "attempts": 2}"#,
            ),
            Edit::Insert(
                "records/s4.jsonl",
                "",
                2,
                r#"{"time": 200, "owner": "h3", "standby": "h2", "generation": 3, "volume": "vol-s4", "attempts": 2}"#,
            ),
        ],
        said: &[(
            "others-keep-owner",
            "('disproven', ['s5 names owner h4 at 200, not h3', 's4 names owner h3 at 200, not h2'], True)",
        )],
    },
    State {
        label: "a tenure activated twice, the activation after the reference before one before it",
        edits: &[Edit::Insert(
            "activations.jsonl",
            "3:activations",
            0,
            r#"{"shard": "s1", "generation": 7, "attempt": 4, "time": 100}"#,
        )],
        said: &[(
            "one-owner-per-tenure",
            r#"('disproven', ["s1 is activated 2 times at generation 7 epoch 4, by ['h2', 'h4']"], True)"#,
        )],
    },
    State {
        label: "a tenure activated twice, the activation within the clock error before one before it",
        edits: &[
            Edit::Set("package.json", "clock_error_seconds", "15"),
            Edit::Insert(
                "activations.jsonl",
                "0:activations",
                0,
                r#"{"shard": "s4", "generation": 3, "attempt": 2, "time": 110}"#,
            ),
        ],
        said: &[(
            "one-owner-per-tenure",
            "('unobserved', ['h1 activates s4 at generation 3 epoch 2, but no version names it owner at attempts 1: within the clock error of the reference or past the versions read', 's4 is activated 2 times at generation 3 epoch 2: within the clock error of the reference or past the versions read', 'h1, the stopped host, activates s4 at generation 3 epoch 2 at 110, within the clock error of its stop'], False)",
        )],
    },
    State {
        label: "a takeover write on another volume at a whole-valued float time",
        edits: &[
            Edit::Set("records/s1.jsonl", "1:time", "125.0"),
            Edit::Set("records/s1.jsonl", "1:volume", r#""vol-s1-replaced""#),
        ],
        said: &[(
            "takeover",
            "('disproven', ['s1 names generation 7 and volume vol-s1-replaced at 125.0, from its takeover write on, not 7 and vol-s1'], False)",
        )],
    },
    State {
        label: "an owner change at a whole-valued float time on a shard with no role",
        edits: &[Edit::Insert(
            "records/s5.jsonl",
            "",
            1,
            r#"{"time": 200.0, "owner": "h4", "standby": "h3", "generation": 5, "volume": "vol-s5", "attempts": 2}"#,
        )],
        said: &[(
            "others-keep-owner",
            "('disproven', ['s5 names owner h4 at 200.0, not h3'], True)",
        )],
    },
    State {
        label: "a generation change at a whole-valued float time",
        edits: &[
            Edit::Set("records/s4.jsonl", "1:time", "180.0"),
            Edit::Set("records/s4.jsonl", "1:generation", "4"),
        ],
        said: &[(
            "no-generation-change",
            "('disproven', ['s4 reads generation 4 at 180.0, not 3'], True)",
        )],
    },
];
