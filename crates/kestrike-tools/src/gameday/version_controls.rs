//! Controls for the GD-2 version and activation rules.

use super::test_support::Edit;

pub(crate) struct Control {
    pub(crate) rule: &'static str,
    pub(crate) name: &'static str,
    pub(crate) edits: &'static [Edit],
    pub(crate) guardrail: Option<&'static str>,
}

pub(crate) fn controls() -> &'static [Control] {
    &CONTROLS
}

const CONTROLS: [Control; 12] = [
    Control {
        rule: "takeover",
        name: "volume",
        edits: &[
            Edit::Set("records/s1.jsonl", "1:volume", r#""vol-s1-replaced""#),
            Edit::Set("records/s1.jsonl", "2:volume", r#""vol-s1-replaced""#),
        ],
        guardrail: None,
    },
    Control {
        rule: "takeover",
        name: "last version only",
        edits: &[Edit::Set(
            "records/s1.jsonl",
            "2:volume",
            r#""vol-s1-replaced""#,
        )],
        guardrail: None,
    },
    Control {
        rule: "takeover",
        name: "takeover write only",
        edits: &[Edit::Set(
            "records/s1.jsonl",
            "1:volume",
            r#""vol-s1-replaced""#,
        )],
        guardrail: None,
    },
    Control {
        rule: "takeover",
        name: "another host",
        edits: &[
            Edit::Set("records/s1.jsonl", "1:owner", r#""h3""#),
            Edit::Set("records/s1.jsonl", "2:owner", r#""h3""#),
            Edit::Remove("activations.jsonl", "1:activations:1"),
            Edit::Insert(
                "activations.jsonl",
                "2:activations",
                2,
                r#"{"shard": "s1", "generation": 7, "attempt": 4, "time": 125}"#,
            ),
        ],
        guardrail: None,
    },
    Control {
        rule: "others-keep-owner",
        name: "no role",
        edits: &[Edit::Insert(
            "records/s5.jsonl",
            "",
            1,
            r#"{"time": 200, "owner": "h4", "standby": "h3", "generation": 5, "volume": "vol-s5", "attempts": 2}"#,
        )],
        guardrail: Some("a takeover of a shard with no role on the stopped host"),
    },
    Control {
        rule: "others-keep-owner",
        name: "stood by",
        edits: &[Edit::Insert(
            "records/s4.jsonl",
            "",
            2,
            r#"{"time": 200, "owner": "h3", "standby": "h2", "generation": 3, "volume": "vol-s4", "attempts": 2}"#,
        )],
        guardrail: None,
    },
    Control {
        rule: "others-keep-owner",
        name: "a standby on the stopped host",
        edits: &[Edit::Insert(
            "records/s5.jsonl",
            "",
            1,
            r#"{"time": 200, "owner": "h3", "standby": "h1", "generation": 5, "volume": "vol-s5", "attempts": 1}"#,
        )],
        guardrail: None,
    },
    Control {
        rule: "no-generation-change",
        name: "generation",
        edits: &[Edit::Set("records/s4.jsonl", "1:generation", "4")],
        guardrail: Some("any generation change"),
    },
    Control {
        rule: "one-owner-per-tenure",
        name: "activations",
        edits: &[Edit::Insert(
            "activations.jsonl",
            "3:activations",
            0,
            r#"{"shard": "s1", "generation": 7, "attempt": 4, "time": 126}"#,
        )],
        guardrail: Some("two hosts activating one tenure of a shard"),
    },
    Control {
        rule: "one-owner-per-tenure",
        name: "record versions",
        edits: &[Edit::Set("records/s1.jsonl", "2:attempts", "1")],
        guardrail: None,
    },
    Control {
        rule: "one-owner-per-tenure",
        name: "the tenure roles.json pins",
        edits: &[
            Edit::Remove("records/s1.jsonl", "0"),
            Edit::Set("records/s1.jsonl", "0:attempts", "1"),
            Edit::Set("records/s1.jsonl", "1:attempts", "1"),
            Edit::Set("activations.jsonl", "1:activations:1:attempt", "2"),
            Edit::Remove("activations.jsonl", "0:activations:0"),
        ],
        guardrail: None,
    },
    Control {
        rule: "changes-hands-once",
        name: "two changes",
        edits: &[
            Edit::Set("records/s1.jsonl", "1:owner", r#""h3""#),
            Edit::Set("records/s1.jsonl", "2:attempts", "3"),
            Edit::Set("activations.jsonl", "1:activations:1:attempt", "6"),
            Edit::Insert(
                "activations.jsonl",
                "2:activations",
                2,
                r#"{"shard": "s1", "generation": 7, "attempt": 4, "time": 125}"#,
            ),
        ],
        guardrail: Some("a shard that changes hands twice"),
    },
];
