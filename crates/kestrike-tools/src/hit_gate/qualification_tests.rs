use std::sync::LazyLock;

use super::super::statistics::tests::case;
use super::{check, declared_cells, revisions, undeclared};
use crate::hit_gate::test_support::{CANDIDATE, MAIN, RATE, REQUESTS, document, filled, ids};
use crate::hit_gate::{Kind, Refusal};
use crate::json::{self, Object, Value};
use crate::text::Text;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse(include_str!("qualification_recorded.json")).expect("the recorded file is JSON")
});

const Q: &[&str] = &["qualification"];
const PROTOCOL: &[&str] = &["qualification", "protocol"];
const NOMINAL: &[&str] = &["qualification", "workloads", "request-weighted"];
const LARGE: &[&str] = &["qualification", "workloads", "large-object"];
const RECOVERY: &[&str] = &["qualification", "recovery"];
const PRESERVATION: &[&str] = &["qualification", "preservation"];
const INTERFACE: &[&str] = &["qualification", "interface"];
const OWNER: &[&str] = &["profiles", "hit-gate", "roles", "owner"];
const ENV: &[&str] = &["profiles", "hit-gate", "roles", "owner", "env"];
const OWNER_CASE: &[&str] = &["profiles", "hit-gate", "roles", "owner", "cases", "0"];
const CLIENT_CASE: &[&str] = &["profiles", "hit-gate", "roles", "client", "cases", "0"];

fn json(text: &str) -> Value {
    json::parse(text).expect("the value is JSON")
}

fn witnesses(document: &mut Value, members: impl FnOnce(Value) -> Value) {
    let witness = node(document, &["qualification", "interface", "witness"]).clone();
    put(document, CLIENT_CASE, "witnesses", members(witness));
}

fn recorded(name: &str) -> &'static Value {
    case(&RECORDED, name)
}

fn entry<'a>(value: &'a Value, key: &str) -> &'a Value {
    match value {
        Value::Object(object) => object
            .get(key)
            .unwrap_or_else(|| panic!("the recorded object holds {key}")),
        other => panic!("{key} is read from an object, not {other:?}"),
    }
}

fn node<'a>(value: &'a mut Value, path: &[&str]) -> &'a mut Value {
    path.iter().fold(value, |value, key| match value {
        Value::Object(object) => object
            .get_mut(key)
            .unwrap_or_else(|| panic!("the document holds {key}")),
        Value::Array(items) => &mut items[key.parse::<usize>().expect("an index")],
        other => panic!("{key} is read from an object or a list, not {other:?}"),
    })
}

fn put(document: &mut Value, path: &[&str], key: &str, value: Value) {
    match node(document, path) {
        Value::Object(object) => object.insert(key, value),
        Value::Array(items) => items[key.parse::<usize>().expect("an index")] = value,
        other => panic!("{key} is set in an object or a list, not {other:?}"),
    }
}

fn set(document: &mut Value, path: &[&str], key: &str, value: &str) {
    put(
        document,
        path,
        key,
        json::parse(value).expect("the value is JSON"),
    );
}

fn remove(document: &mut Value, path: &[&str], key: &str) {
    match node(document, path) {
        Value::Object(object) => {
            object
                .remove(key)
                .unwrap_or_else(|| panic!("the document holds {key}"));
        }
        other => panic!("{key} is removed from an object, not {other:?}"),
    }
}

fn edited(edit: impl FnOnce(&mut Value)) -> Value {
    let mut document = filled();
    edit(&mut document);
    document
}

fn texts(value: &Value) -> Vec<Text> {
    match value {
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::String(text) => text.clone(),
                other => panic!("a recorded open item is a text, not {other:?}"),
            })
            .collect(),
        other => panic!("recorded open items are a list, not {other:?}"),
    }
}

fn sentence(refusal: &Refusal) -> &str {
    refusal
        .sentence()
        .to_str()
        .expect("a refusal's sentence is UTF-8")
}

/// `agrees` returns `result` unchanged if it matches the gate's recorded `outcome`; a mismatch panics.
fn agrees(
    result: Result<Vec<Text>, Refusal>,
    outcome: &Value,
    name: &str,
) -> Result<Vec<Text>, Refusal> {
    let Value::Object(outcome) = outcome else {
        panic!("{name}: an outcome is an object");
    };
    match (&result, outcome.iter().next()) {
        (Ok(found), Some((kind, open))) if *kind == "open" => {
            assert_eq!(*found, texts(open), "{name}");
        }
        (Err(refusal), Some((kind, Value::String(expected)))) if *kind == "refused" => {
            assert_eq!(refusal.kind(), Kind::Refused, "{name}: {refusal}");
            assert_eq!(refusal.sentence(), expected, "{name}");
        }
        (Err(refusal), Some((kind, _))) if *kind == "raises" => {
            assert_eq!(refusal.kind(), Kind::Fault, "{name}: {refusal}");
        }
        (other, recorded) => panic!("{name}: {other:?} where the gate gives {recorded:?}"),
    }
    result
}

fn agreed(name: &str, document: &Value) -> Result<Vec<Text>, Refusal> {
    agrees(check(document, &ids()), recorded(name), name)
}

fn refused(name: &str, edit: impl FnOnce(&mut Value)) -> String {
    let refusal = agreed(name, &edited(edit)).expect_err(name);
    assert_eq!(refusal.kind(), Kind::Refused, "{name}");
    sentence(&refusal).to_owned()
}

fn faulted(name: &str, edit: impl FnOnce(&mut Value)) -> String {
    let refusal = agreed(name, &edited(edit)).expect_err(name);
    assert_eq!(refusal.kind(), Kind::Fault, "{name}");
    sentence(&refusal).to_owned()
}

fn passes(name: &str, edit: impl FnOnce(&mut Value)) -> Vec<Text> {
    agreed(name, &edited(edit)).unwrap_or_else(|refusal| panic!("{name}: {refusal}"))
}

#[test]
fn the_committed_manifest_validates_and_lists_what_blocks_a_pass() {
    let outcomes = recorded("the_committed_manifest_validates_and_lists_what_blocks_a_pass");
    let found = agrees(
        check(&document(), &ids()),
        entry(outcomes, "committed"),
        "committed",
    )
    .expect("the committed manifest passes the check");
    for item in [
        "platform row x86_64-nitro-ebs is unsupported",
        "the workload manifest declares no offered_rate",
        "the protocol declares no null_blocks",
        "the protocol declares no position_hits",
        "the protocol declares no max_non_hits",
        "the recovery manifest declares no n_max",
        "the qualification declares no build_environment, so no build profile is pinned",
    ] {
        assert!(found.iter().any(|open| *open == item), "{item}");
    }
    for prefix in [
        "phase publish is blocked",
        "workload request-weighted is blocked",
        "recovery is blocked",
        "preservation takeover-history-suffix-damage-qualification-failure is unqualified",
    ] {
        assert!(
            found
                .iter()
                .any(|open| open.starts_with(&Text::from(prefix))),
            "{prefix}"
        );
    }
    let filled = agrees(
        check(&filled(), &ids()),
        entry(outcomes, "filled"),
        "filled",
    )
    .expect("the filled manifest passes the check");
    let mut heads: Vec<String> = filled
        .iter()
        .map(|open| {
            let open = open.to_str().expect("an open item is UTF-8");
            open.split(':').next().unwrap_or(open).to_owned()
        })
        .collect();
    heads.sort();
    assert_eq!(
        heads,
        [
            "phase publish is blocked",
            "phase scan is blocked",
            "phase takeover is blocked",
            "recovery is blocked"
        ]
    );
}

type Edit = fn(&mut Value);

const PHASES: &[&str] = &["qualification", "phases"];
const PACING: &[&str] = &["qualification", "pacing"];

const MALFORMED: [(&str, Edit); 30] = [
    ("p90 over the 1 ms ceiling", |d| {
        set(d, NOMINAL, "p90_ms", "1.2")
    }),
    ("a 400-digit p90", |d| {
        set(d, NOMINAL, "p90_ms", &format!("1{}", "0".repeat(400)));
    }),
    ("p99 over 3 ms without a large-object declaration", |d| {
        set(d, NOMINAL, "p99_ms", "4.0");
    }),
    ("large-object p99 over 5 ms", |d| {
        set(d, LARGE, "p99_ms", "5.5")
    }),
    (
        "the nominal workload claims the large-object ceiling",
        |d| {
            set(d, NOMINAL, "large_object", "true");
            set(d, NOMINAL, "p99_ms", "5.0");
        },
    ),
    ("no nominal workload", |d| {
        remove(d, &["qualification", "workloads"], "request-weighted");
    }),
    ("fewer than 100,000 hits", |d| {
        set(d, Q, "min_hits", "99999")
    }),
    ("a build environment without an optimization level", |d| {
        set(d, Q, "build_environment", "{}");
    }),
    ("a pacing ladder that rises", |d| {
        set(d, PACING, "ladder_permille", "[50, 100]");
    }),
    ("a pacing share over 10%", |d| {
        set(d, PACING, "ladder_permille", "[150, 50]");
    }),
    ("a recovery bound past 15 s", |d| {
        set(d, RECOVERY, "first_hit_s", "20")
    }),
    ("a target past the bound", |d| {
        set(d, RECOVERY, "target_s", "16")
    }),
    ("another E_max", |d| {
        set(d, RECOVERY, "e_max", &(1_u64 << 27).to_string())
    }),
    ("an unblocked recovery", |d| remove(d, RECOVERY, "blocked")),
    ("a phase set without scan", |d| remove(d, PHASES, "scan")),
    ("an unblocked publish phase", |d| {
        remove(d, &["qualification", "phases", "publish"], "blocked");
    }),
    ("one null block", |d| set(d, PROTOCOL, "null_blocks", "1")),
    ("a null block count past 2^63", |d| {
        set(d, PROTOCOL, "null_blocks", &(1_u64 << 63).to_string());
    }),
    ("a cell of more than 4,096 runs", |d| {
        set(d, PROTOCOL, "blocks", "600");
        set(d, PROTOCOL, "repeats", "2");
        set(d, PROTOCOL, "requests", "10000");
    }),
    ("a cell of more samples than the judge holds", |d| {
        set(d, PROTOCOL, "blocks", "300");
        set(d, PROTOCOL, "requests", &(1_u64 << 20).to_string());
    }),
    ("candidate blocks that cannot reach min_hits", |d| {
        set(d, PROTOCOL, "requests", "24999");
    }),
    ("a position hit floor past a position's requests", |d| {
        set(d, PROTOCOL, "position_hits", &(REQUESTS + 1).to_string());
    }),
    ("a band coverage the null blocks cannot give", |d| {
        set(d, PROTOCOL, "band_coverage", "0.9");
    }),
    ("requests that leave less than the margin", |d| {
        set(d, PROTOCOL, "requests", &(RATE * 481).to_string());
    }),
    ("a boolean count", |d| set(d, PROTOCOL, "repeats", "true")),
    ("a negative non-hit bound", |d| {
        set(d, PROTOCOL, "max_non_hits", "-1")
    }),
    ("a boolean non-hit bound", |d| {
        set(d, PROTOCOL, "max_non_hits", "false");
    }),
    ("no catalog obligation", |d| {
        set(d, PRESERVATION, "obligation", r#""absent""#);
    }),
    ("interface roles off the profile", |d| {
        set(
            d,
            &["qualification", "interface", "roles"],
            "client",
            r#"["other"]"#,
        );
    }),
    ("a run identity without its repeat", |d| {
        set(d, INTERFACE, "run_identity", r#""{campaign}""#);
    }),
];

/// The filled manifest's protocol holds one repeat, so a position holds [`REQUESTS`] requests.
#[test]
fn each_malformed_field_is_refused() {
    let outcomes = recorded("each_malformed_field_is_refused");
    for (name, edit) in MALFORMED {
        let refusal = agrees(
            check(&edited(edit), &ids()),
            entry(entry(outcomes, "refused"), name),
            name,
        )
        .expect_err(name);
        assert_eq!(refusal.kind(), Kind::Refused, "{name}");
    }
    let passing: [(&str, Edit); 3] = [
        ("requests that leave exactly the margin", |d| {
            set(d, PROTOCOL, "requests", &(RATE * 480).to_string());
        }),
        ("no non-hit allowed", |d| {
            set(d, PROTOCOL, "max_non_hits", "0")
        }),
        ("a position hit floor at a position's requests", |d| {
            set(d, PROTOCOL, "position_hits", &REQUESTS.to_string());
        }),
    ];
    for (name, edit) in passing {
        agrees(
            check(&edited(edit), &ids()),
            entry(entry(outcomes, "passing"), name),
            name,
        )
        .unwrap_or_else(|refusal| panic!("{name}: {refusal}"));
    }
    let refusal = agrees(
        check(&edited(|d| remove(d, OWNER, "env")), &ids()),
        entry(outcomes, "the owner without env"),
        "the owner without env",
    )
    .expect_err("the owner without env is refused");
    assert!(sentence(&refusal).contains("KESTRIKE_SERVE_SECONDS"));
}

const MALFORMED_PREFIX: &str = "malformed qualification: ";

fn message(sentence: &str) -> &str {
    sentence
        .strip_prefix(MALFORMED_PREFIX)
        .unwrap_or_else(|| panic!("{sentence} is the check's refusal"))
}

#[test]
fn qualification_keys_beyond_the_declared_set_are_refused() {
    let name = "qualification_keys_beyond_the_declared_set_are_refused";
    assert_eq!(message(&refused(name, |d| set(d, Q, "extra", "1"))), "keys");
    let name = "a_missing_qualification_is_refused_at_its_keys";
    assert_eq!(
        message(&refused(name, |d| remove(d, &[], "qualification"))),
        "keys"
    );
}

#[test]
fn a_section_that_is_no_object_is_refused() {
    let name = "a_section_that_is_no_object_is_refused";
    let found = refused(name, |d| set(d, Q, "workloads", "[]"));
    assert_eq!(message(&found), "sections are objects");
}

#[test]
fn a_profile_the_manifest_does_not_declare_is_refused_with_its_repr() {
    let name = "a_profile_the_manifest_does_not_declare_is_refused_with_its_repr";
    let found = refused(name, |d| set(d, Q, "profile", r#""absent""#));
    assert_eq!(message(&found), "profile 'absent' is not declared");
    for (value, written) in [("1", "1"), ("null", "None"), ("true", "True")] {
        let name = format!("a_profile_name_of_another_kind_is_refused_with_its_repr/{value}");
        let found = refused(&name, |d| set(d, Q, "profile", value));
        assert_eq!(
            message(&found),
            format!("profile {written} is not declared")
        );
    }
}

#[test]
fn a_cell_that_is_no_case_of_the_profile_is_refused() {
    let name = "a_cell_that_is_no_case_of_the_profile_is_refused";
    let found = refused(name, |d| set(d, Q, "cell", r#""absent""#));
    assert_eq!(message(&found), "the cell is no case of the profile");
}

#[test]
fn a_workload_that_is_no_object_is_refused() {
    let name = "a_workload_that_is_no_object_is_refused";
    let found = refused(name, |d| {
        set(d, &["qualification", "workloads"], "large-object", "[]");
    });
    assert_eq!(message(&found), "workload large-object");
}

#[test]
fn a_record_size_that_is_a_float_is_refused() {
    let name = "a_record_size_that_is_a_float_is_refused";
    let records = &["qualification", "workloads", "large-object", "records"];
    let found = refused(name, |d| set(d, records, "0", "[8192, 48.0]"));
    assert_eq!(message(&found), "workload large-object records");
}

#[test]
fn weights_that_sum_to_zero_are_refused() {
    let name = "weights_that_sum_to_zero_are_refused";
    let found = refused(name, |d| set(d, LARGE, "weights", "[0, 0, 0, 0]"));
    assert_eq!(message(&found), "workload large-object weights");
}

#[test]
fn a_workload_key_outside_the_declared_set_is_refused() {
    let name = "a_workload_key_outside_the_declared_set_is_refused";
    let found = refused(name, |d| set(d, LARGE, "extra", "1"));
    assert_eq!(message(&found), "workload large-object keys");
}

#[test]
fn an_offered_rate_past_a_million_is_refused() {
    let name = "an_offered_rate_past_a_million_is_refused";
    let found = refused(name, |d| set(d, Q, "offered_rate", "1000001"));
    assert_eq!(message(&found), "offered_rate");
}

#[test]
fn a_phase_key_other_than_blocked_is_refused() {
    let name = "a_phase_key_other_than_blocked_is_refused";
    let found = refused(name, |d| set(d, PHASES, "idle", r#"{"note": "x"}"#));
    assert_eq!(message(&found), "phase idle");
}

#[test]
fn protocol_keys_beyond_the_declared_set_are_refused() {
    let name = "protocol_keys_beyond_the_declared_set_are_refused";
    let found = refused(name, |d| set(d, PROTOCOL, "extra", "null"));
    assert_eq!(message(&found), "protocol keys");
}

#[test]
fn requests_past_the_cells_bound_are_refused() {
    let name = "requests_past_the_cells_bound_are_refused";
    let found = refused(name, |d| {
        set(d, PROTOCOL, "null_blocks", "null");
        set(d, PROTOCOL, "requests", &((1_u64 << 22) + 1).to_string());
        set(d, Q, "offered_rate", "10000");
    });
    assert_eq!(message(&found), "protocol requests over the cell's bound");
}

#[test]
fn runs_past_the_cells_bound_alone_are_refused() {
    let name = "runs_past_the_cells_bound_alone_are_refused";
    let found = refused(name, |d| {
        set(d, PROTOCOL, "blocks", "1023");
        set(d, PROTOCOL, "requests", "null");
    });
    assert_eq!(message(&found), "a cell of 4100 runs exceeds 4096");
}

#[test]
fn samples_past_the_cells_bound_alone_are_refused() {
    let name = "samples_past_the_cells_bound_alone_are_refused";
    let found = refused(name, |d| {
        set(d, PROTOCOL, "requests", &((1_u64 << 21) + 1).to_string());
        set(d, Q, "offered_rate", "5000");
    });
    assert_eq!(message(&found), "a cell's samples exceed 33554432");
}

#[test]
fn a_band_coverage_of_zero_is_refused() {
    let name = "a_band_coverage_of_zero_is_refused";
    let found = refused(name, |d| set(d, PROTOCOL, "band_coverage", "0"));
    assert_eq!(message(&found), "protocol band_coverage");
}

#[test]
fn a_tolerance_outside_the_gated_quantiles_is_refused() {
    let name = "a_tolerance_outside_the_gated_quantiles_is_refused";
    let tolerances = &["qualification", "protocol", "tolerance_ms"];
    let found = refused(name, |d| set(d, tolerances, "p50", "0.1"));
    assert_eq!(message(&found), "protocol tolerance_ms");
}

#[test]
fn a_deadline_inside_the_serving_window_and_close_tail_is_refused() {
    let name = "a_deadline_inside_the_serving_window_and_close_tail_is_refused";
    let found = refused(name, |d| set(d, CLIENT_CASE, "deadline", "719"));
    assert_eq!(
        message(&found),
        "the owner's serving window and the close tail outlast the cell's deadline"
    );
}

#[test]
fn an_n_max_of_zero_is_refused() {
    let name = "an_n_max_of_zero_is_refused";
    let found = refused(name, |d| set(d, RECOVERY, "n_max", "0"));
    assert_eq!(message(&found), "recovery n_max");
}

#[test]
fn an_empty_loss_cause_is_refused() {
    let name = "an_empty_loss_cause_is_refused";
    let found = refused(name, |d| {
        set(d, RECOVERY, "loss_causes", r#"["damaged row unit", ""]"#);
    });
    assert_eq!(message(&found), "recovery loss_causes");
}

#[test]
fn an_empty_handoff_is_refused() {
    let name = "an_empty_handoff_is_refused";
    let found = refused(name, |d| set(d, PRESERVATION, "handoff", r#""""#));
    assert_eq!(message(&found), "preservation");
}

#[test]
fn interface_keys_beyond_the_declared_set_are_refused() {
    let name = "interface_keys_beyond_the_declared_set_are_refused";
    let found = refused(name, |d| set(d, INTERFACE, "extra", r#""x""#));
    assert_eq!(message(&found), "interface keys");
}

#[test]
fn a_witness_no_case_of_the_cell_declares_is_refused() {
    let name = "a_witness_no_case_of_the_cell_declares_is_refused";
    let found = refused(name, |d| {
        set(d, INTERFACE, "witness", r#""absent witness""#)
    });
    assert_eq!(message(&found), "the cell declares no interface witness");
}

#[test]
fn a_p90_of_the_integer_one_passes() {
    passes("a_p90_of_the_integer_one_passes", |d| {
        set(d, NOMINAL, "p90_ms", "1");
    });
}

#[test]
fn a_blocked_idle_phase_passes_and_is_listed() {
    let found = passes("a_blocked_idle_phase_passes_and_is_listed", |d| {
        set(
            d,
            PHASES,
            "idle",
            r#"{"blocked": "the idle phase waits for its host"}"#,
        );
    });
    assert!(found.contains(&Text::from(
        "phase idle is blocked: the idle phase waits for its host"
    )));
}

#[test]
fn a_p99_tolerance_of_ten_to_the_four_hundredth_passes() {
    let tolerances = &["qualification", "protocol", "tolerance_ms"];
    passes("a_p99_tolerance_of_ten_to_the_four_hundredth_passes", |d| {
        set(d, tolerances, "p99", &format!("1{}", "0".repeat(400)));
    });
}

#[test]
fn an_e_max_written_as_a_float_passes() {
    passes("an_e_max_written_as_a_float_passes", |d| {
        set(d, RECOVERY, "e_max", "268435456.0");
    });
}

#[test]
fn a_serve_text_in_devanagari_digits_passes() {
    passes("a_serve_text_in_devanagari_digits_passes", |d| {
        set(d, ENV, "KESTRIKE_SERVE_SECONDS", r#""६००""#);
    });
}

#[test]
fn a_deadline_of_721_0_passes() {
    passes("a_deadline_of_721_0_passes", |d| {
        set(d, CLIENT_CASE, "deadline", "721.0");
    });
}

/// Two null blocks bound the coverage at 2/3, which lies between the two doubles nearest it.
#[test]
fn the_band_coverage_is_compared_exactly_with_the_null_blocks_share() {
    let name = "a_band_coverage_just_below_two_thirds_passes_under_two_null_blocks";
    passes(name, |d| {
        set(d, PROTOCOL, "band_coverage", "0.6666666666666666")
    });
    let name = "a_band_coverage_just_above_two_thirds_is_refused_under_two_null_blocks";
    let found = refused(name, |d| {
        set(d, PROTOCOL, "band_coverage", "0.6666666666666667");
    });
    assert_eq!(
        message(&found),
        "protocol null_blocks too few for band_coverage"
    );
}

/// U+11F50 is a Kawi digit, which Unicode assigned after 13.0.
#[test]
fn a_serve_text_with_a_digit_unicode_assigned_after_13_0_is_refused() {
    let name = "a_serve_text_with_a_digit_unicode_assigned_after_13_0_is_refused";
    let found = refused(name, |d| {
        set(d, ENV, "KESTRIKE_SERVE_SECONDS", "\"6\u{11f50}0\"");
    });
    assert_eq!(
        message(&found),
        "the owner role declares no KESTRIKE_SERVE_SECONDS above 120"
    );
}

#[test]
fn an_empty_object_of_cases_is_no_case() {
    let found = refused("an_empty_object_of_cases_is_no_case", |d| {
        set(d, OWNER, "cases", "{}");
    });
    assert_eq!(
        message(&found),
        "interface roles differ from the profile's roles and cases"
    );
}

#[test]
fn a_witness_that_is_no_text_behind_a_hit_is_not_read() {
    passes("a_witness_that_is_no_text_behind_a_hit_is_not_read", |d| {
        witnesses(d, |w| Value::Array(vec![w, json("5")]));
    });
}

#[test]
fn the_witnesses_of_a_case_with_another_id_are_not_read() {
    passes(
        "the_witnesses_of_a_case_with_another_id_are_not_read",
        |d| {
            set(d, OWNER_CASE, "witnesses", "5");
        },
    );
}

#[test]
fn a_manifest_outside_the_lanes_shape_is_a_fault_that_names_the_field() {
    let name = "a_manifest_that_is_no_object_is_a_fault";
    let refusal = agreed(name, &Value::Array(Vec::new())).expect_err(name);
    assert_eq!(sentence(&refusal), "the manifest is no object: list");
    let cases: [(&str, Edit, &str); 9] = [
        (
            "a_manifest_without_profiles_is_a_fault",
            |d| remove(d, &[], "profiles"),
            "profiles is missing",
        ),
        (
            "profiles_that_are_no_object_are_a_fault",
            |d| set(d, &[], "profiles", "[]"),
            "profiles is no object: list",
        ),
        (
            "a_profile_without_roles_is_a_fault",
            |d| remove(d, &["profiles", "hit-gate"], "roles"),
            "profile.roles is missing",
        ),
        (
            "a_case_without_an_id_is_a_fault",
            |d| remove(d, OWNER_CASE, "id"),
            "profile.roles[0].cases[0].id is missing",
        ),
        (
            "cases_that_are_no_list_are_a_fault",
            |d| set(d, OWNER, "cases", "3"),
            "profile.roles[0].cases holds no members: 3",
        ),
        (
            "an_owner_env_that_is_no_object_is_a_fault",
            |d| set(d, OWNER, "env", "[]"),
            "profile.roles.owner.env is no object: list",
        ),
        (
            "a_profile_without_platforms_is_a_fault",
            |d| remove(d, &["profiles", "hit-gate"], "platforms"),
            "profile.platforms is missing",
        ),
        (
            "a_manifest_without_a_row_the_profile_runs_on_is_a_fault",
            |d| remove(d, &["platforms"], "x86_64-nitro-ebs"),
            "the row of platforms that profile.platforms names at 0 is missing",
        ),
        (
            "a_platform_row_without_supported_is_a_fault",
            |d| remove(d, &["platforms", "x86_64-nitro-ebs"], "supported"),
            "the row of platforms that profile.platforms names at 0 holds no supported",
        ),
    ];
    for (name, edit, expected) in cases {
        assert_eq!(faulted(name, edit), expected, "{name}");
    }
}

#[test]
fn a_profile_name_that_is_an_array_or_an_object_is_a_fault() {
    for (kind, value) in [("array", "[]"), ("object", "{}")] {
        let name = format!("a_profile_name_that_is_an_array_or_an_object_is_a_fault/{kind}");
        let found = faulted(&name, |d| set(d, Q, "profile", value));
        assert!(
            found.starts_with("qualification.profile is no profile name: "),
            "{found}"
        );
    }
}

/// `isdigit` accepts superscript digits; `int` requires decimal digits.
#[test]
fn a_serve_text_that_int_cannot_read_is_a_fault() {
    let name = "a_serve_text_of_superscript_digits_is_a_fault";
    let found = faulted(name, |d| {
        set(
            d,
            ENV,
            "KESTRIKE_SERVE_SECONDS",
            "\"\u{2076}\u{2070}\u{2070}\"",
        );
    });
    assert_eq!(
        found,
        "profile.roles.owner.env.KESTRIKE_SERVE_SECONDS holds a digit that is no decimal digit"
    );
    let name = "a_serve_text_of_more_than_4300_digits_is_a_fault";
    let found = faulted(name, |d| {
        set(
            d,
            ENV,
            "KESTRIKE_SERVE_SECONDS",
            &format!("\"{}\"", "6".repeat(4301)),
        );
    });
    assert_eq!(
        found,
        "profile.roles.owner.env.KESTRIKE_SERVE_SECONDS holds 4301 digits, past the limit of 4300"
    );
}

#[test]
fn a_nan_cell_beside_a_nan_case_id_is_a_fault() {
    let found = faulted("a_nan_cell_beside_a_nan_case_id_is_a_fault", |d| {
        put(d, Q, "cell", Value::Float(f64::NAN));
        put(d, CLIENT_CASE, "id", Value::Float(f64::NAN));
    });
    assert_eq!(
        found,
        "no case of profile.roles has an id equal to qualification.cell"
    );
}

#[test]
fn a_deadline_the_check_cannot_order_is_a_fault() {
    let name = "a_cell_case_without_a_deadline_is_a_fault";
    let found = faulted(name, |d| remove(d, CLIENT_CASE, "deadline"));
    assert_eq!(found, "the deadline of the cell's case is missing");
    let name = "a_deadline_that_is_no_number_is_a_fault";
    let found = faulted(name, |d| set(d, CLIENT_CASE, "deadline", r#""1800""#));
    assert_eq!(found, "the deadline of the cell's case is no number: str");
}

const WITNESSES: &str = "profile.roles[1].cases[0].witnesses";

#[test]
fn a_witness_that_is_a_number_before_a_hit_is_a_fault() {
    let name = "a_witness_that_is_a_number_before_a_hit_is_a_fault";
    let found = faulted(name, |d| {
        witnesses(d, |w| Value::Array(vec![json("5"), w]));
    });
    assert_eq!(found, format!("{WITNESSES}[0] is no text: 5"));
    let name = "a_case_of_the_cell_without_witnesses_is_a_fault";
    let found = faulted(name, |d| remove(d, CLIENT_CASE, "witnesses"));
    assert_eq!(found, format!("{WITNESSES} is missing"));
}

fn stated(name: &str, edit: Edit, gate: &str) -> Refusal {
    let Value::Object(outcome) = recorded(name) else {
        panic!("{name}: an outcome is an object");
    };
    assert_eq!(
        outcome.iter().next().map(|(kind, _)| kind.clone()),
        Some(Text::from(gate)),
        "{name}"
    );
    check(&edited(edit), &ids()).expect_err(name)
}

#[test]
fn witnesses_that_are_no_list_are_a_fault() {
    let name = "witnesses_that_are_a_text_are_a_fault";
    let edit: Edit = |d| witnesses(d, |w| w);
    let refusal = stated(name, edit, "refused");
    assert_eq!(refusal.kind(), Kind::Fault);
    assert_eq!(sentence(&refusal), format!("{WITNESSES} is no list: str"));
    let name = "witnesses_that_are_an_object_are_a_fault";
    let edit: Edit = |d| {
        witnesses(d, |w| {
            let Value::String(w) = w else {
                panic!("the interface's witness is a text");
            };
            let mut object = Object::new();
            object.insert(w, json("1"));
            Value::Object(object)
        });
    };
    let refusal = stated(name, edit, "open");
    assert_eq!(refusal.kind(), Kind::Fault);
    assert_eq!(sentence(&refusal), format!("{WITNESSES} is no list: dict"));
}

#[test]
fn a_witness_that_is_an_array_before_a_hit_is_a_fault() {
    let name = "a_witness_that_is_an_array_before_a_hit_is_a_fault";
    let edit: Edit = |d| {
        witnesses(d, |w| Value::Array(vec![Value::Array(vec![w.clone()]), w]));
    };
    let refusal = stated(name, edit, "open");
    assert_eq!(refusal.kind(), Kind::Fault);
    assert_eq!(
        sentence(&refusal),
        format!("{WITNESSES}[0] is no text: list")
    );
    let name = "a_witness_that_is_an_object_before_a_hit_is_a_fault";
    let edit: Edit = |d| witnesses(d, |w| Value::Array(vec![json("{}"), w]));
    let refusal = stated(name, edit, "open");
    assert_eq!(refusal.kind(), Kind::Fault);
    assert_eq!(
        sentence(&refusal),
        format!("{WITNESSES}[0] is no text: dict")
    );
}

#[test]
fn an_obligation_that_is_an_array_or_an_object_is_refused() {
    let edits: [(&str, Edit); 2] = [
        ("array", |d| set(d, PRESERVATION, "obligation", "[]")),
        ("object", |d| set(d, PRESERVATION, "obligation", "{}")),
    ];
    for (kind, edit) in edits {
        let name = format!("an_obligation_that_is_an_array_or_an_object_is_refused/{kind}");
        let refusal = stated(&name, edit, "raises");
        assert_eq!(refusal.kind(), Kind::Refused, "{kind}");
        assert_eq!(
            message(sentence(&refusal)),
            "preservation names no catalog obligation"
        );
    }
}

#[test]
fn a_recovery_without_n_max_is_a_fault() {
    let found = faulted("a_recovery_without_n_max_is_a_fault", |d| {
        remove(d, RECOVERY, "n_max");
    });
    assert_eq!(found, "qualification.recovery.n_max is missing");
}

fn qualification_of(document: Value) -> Value {
    match document {
        Value::Object(mut top) => top
            .remove("qualification")
            .expect("the manifest holds a qualification"),
        other => panic!("the manifest is an object, not {other:?}"),
    }
}

#[test]
fn undeclared_lists_each_value_the_qualification_leaves_undeclared() {
    let outcomes = recorded("undeclared_lists_each_value_the_qualification_leaves_undeclared");
    for (name, document) in [("committed", document()), ("filled", filled())] {
        let found = undeclared(&qualification_of(document)).expect(name);
        assert_eq!(found, texts(entry(outcomes, name)), "{name}");
    }
}

fn cells(value: &Value) -> Vec<(Text, Text, u64)> {
    let Value::Array(cells) = value else {
        panic!("the recorded cells are a list");
    };
    cells
        .iter()
        .map(|cell| match cell {
            Value::Array(cell) => match cell.as_slice() {
                [
                    Value::String(workload),
                    Value::String(phase),
                    Value::Integer(share),
                ] => (
                    workload.clone(),
                    phase.clone(),
                    share.to_string().parse().expect("a share fits a u64"),
                ),
                other => {
                    panic!("a recorded cell is a workload, a phase and a share, not {other:?}")
                }
            },
            other => panic!("a recorded cell is a list, not {other:?}"),
        })
        .collect()
}

#[test]
fn declared_cells_lists_each_cell_in_order() {
    let outcomes = recorded("declared_cells_lists_each_cell_in_order");
    for (name, document) in [("committed", document()), ("filled", filled())] {
        let found = declared_cells(&qualification_of(document)).expect(name);
        assert_eq!(found, cells(entry(outcomes, name)), "{name}");
    }
}

#[test]
fn undeclared_and_declared_cells_of_another_shape_are_a_fault() {
    let outcomes = recorded("undeclared_and_declared_cells_of_another_shape_are_a_fault");
    let without = |key: &str| {
        let mut q = qualification_of(filled());
        remove(&mut q, &[], key);
        q
    };
    let mut listed = qualification_of(filled());
    set(&mut listed, &["protocol"], "tolerance_ms", "[]");
    let list = Value::Array(Vec::new());
    let found = [
        ("undeclared of a list", undeclared(&list).map(|_| ())),
        (
            "undeclared without a protocol",
            undeclared(&without("protocol")).map(|_| ()),
        ),
        (
            "undeclared of listed tolerances",
            undeclared(&listed).map(|_| ()),
        ),
        (
            "declared_cells of a list",
            declared_cells(&list).map(|_| ()),
        ),
        (
            "declared_cells without pacing",
            declared_cells(&without("pacing")).map(|_| ()),
        ),
    ];
    let sentences = [
        "qualification is no object: list",
        "qualification.protocol is missing",
        "qualification.protocol.tolerance_ms is no object: list",
        "qualification is no object: list",
        "qualification.pacing is missing",
    ];
    for ((name, result), expected) in found.into_iter().zip(sentences) {
        assert!(
            matches!(entry(outcomes, name), Value::Object(o) if o.get("raises").is_some()),
            "{name}"
        );
        let refusal = result.expect_err(name);
        assert_eq!(refusal.kind(), Kind::Fault, "{name}");
        assert_eq!(sentence(&refusal), expected, "{name}");
    }
}

#[test]
fn revisions_are_two_distinct_non_empty_texts() {
    let Value::Array(rows) = recorded("revisions_are_two_distinct_non_empty_texts") else {
        panic!("the recorded revisions are a list");
    };
    assert_eq!(rows.len(), 7);
    for row in rows {
        let Value::Array(row) = row else {
            panic!("a recorded row is a list");
        };
        let [main, candidate, Value::Bool(expected)] = row.as_slice() else {
            panic!("a recorded row is two revisions and a boolean");
        };
        assert_eq!(
            revisions(main, candidate),
            *expected,
            "{main:?} {candidate:?}"
        );
    }
    let text = |value: &str| Value::String(Text::from(value));
    assert!(revisions(&text(MAIN), &text(CANDIDATE)));
    assert!(!revisions(&text(MAIN), &text(MAIN)));
}

#[test]
fn a_band_coverage_of_0_8_passes_under_four_null_blocks() {
    passes(
        "a_band_coverage_of_0_8_passes_under_four_null_blocks",
        |d| {
            set(d, PROTOCOL, "null_blocks", "4");
            set(d, PROTOCOL, "band_coverage", "0.8");
        },
    );
}

fn reverse(document: &mut Value, path: &[&str]) {
    let Value::Object(object) = node(document, path) else {
        panic!("{path:?} is an object");
    };
    let mut reversed = Object::new();
    let members: Vec<_> = object.iter().cloned().collect();
    for (key, value) in members.into_iter().rev() {
        reversed.insert(key, value);
    }
    *object = reversed;
}

fn grouped(group: &str, edits: &[(&str, Edit)]) -> Vec<Result<Vec<Text>, Refusal>> {
    let outcomes = recorded(group);
    edits
        .iter()
        .map(|&(name, edit)| agrees(check(&edited(edit), &ids()), entry(outcomes, name), name))
        .collect()
}

#[test]
fn key_sets_compare_as_sets_and_the_phases_in_order() {
    let found = grouped(
        "key_sets_compare_as_sets_and_the_phases_in_order",
        &[
            ("the phases reordered", |d| reverse(d, PHASES)),
            ("the interface's roles reordered", |d| {
                reverse(d, &["qualification", "interface", "roles"]);
            }),
            ("the qualification's keys reordered", |d| reverse(d, Q)),
            ("the protocol's keys reordered", |d| reverse(d, PROTOCOL)),
            ("the tolerances reordered", |d| {
                reverse(d, &["qualification", "protocol", "tolerance_ms"]);
            }),
            ("the interface's keys reordered", |d| reverse(d, INTERFACE)),
        ],
    );
    assert!(found[0].is_err());
    assert!(found[1..].iter().all(Result::is_ok));
}

fn owner_case_of_the_cell(document: &mut Value) {
    let cell = node(document, &["qualification", "cell"]).clone();
    put(document, OWNER_CASE, "id", cell.clone());
    put(
        document,
        &["qualification", "interface", "roles"],
        "owner",
        Value::Array(vec![cell]),
    );
}

#[test]
fn the_deadline_is_the_first_case_of_the_cell_in_role_order() {
    let found = refused(
        "the_deadline_is_the_first_case_of_the_cell_in_role_order",
        |d| {
            owner_case_of_the_cell(d);
            set(d, OWNER_CASE, "deadline", "719");
        },
    );
    assert_eq!(
        message(&found),
        "the owner's serving window and the close tail outlast the cell's deadline"
    );
}

#[test]
fn the_witness_may_stand_in_any_case_of_the_cell() {
    passes("the_witness_may_stand_in_any_case_of_the_cell", |d| {
        owner_case_of_the_cell(d);
        set(d, OWNER_CASE, "witnesses", r#"["nothing"]"#);
    });
}

#[test]
fn each_bound_holds_at_equality() {
    let found = grouped(
        "each_bound_holds_at_equality",
        &[
            ("requests of 2^22", |d| {
                set(d, PROTOCOL, "null_blocks", "null");
                set(d, PROTOCOL, "requests", &(1_u64 << 22).to_string());
                set(d, Q, "offered_rate", "10000");
            }),
            ("a cell of 4096 runs", |d| {
                set(d, PROTOCOL, "blocks", "1022");
                set(d, PROTOCOL, "requests", "null");
            }),
            ("a cell of 2^25 samples", |d| {
                set(d, PROTOCOL, "requests", &(1_u64 << 21).to_string());
                set(d, Q, "offered_rate", "5000");
            }),
            ("a deadline of 720", |d| {
                set(d, CLIENT_CASE, "deadline", "720")
            }),
            ("a ladder that repeats a share", |d| {
                set(d, PACING, "ladder_permille", "[50, 50]");
            }),
            ("a ladder that ends at 0", |d| {
                set(d, PACING, "ladder_permille", "[50, 0]");
            }),
            ("a target at the bound", |d| {
                set(d, RECOVERY, "target_s", "15.0")
            }),
            ("a rate of a million", |d| {
                set(d, Q, "offered_rate", "1000000")
            }),
        ],
    );
    assert!(found[..4].iter().all(Result::is_ok));
    assert!(found[4..6].iter().all(Result::is_err));
    assert!(found[6..].iter().all(Result::is_ok));
}

#[test]
fn a_serve_text_of_4300_nines_outlasts_every_finite_deadline() {
    let nines = format!("\"{}\"", "9".repeat(4300));
    let name = "a_serve_text_of_4300_nines_outlasts_every_finite_deadline";
    let found = refused(name, |d| set(d, ENV, "KESTRIKE_SERVE_SECONDS", &nines));
    assert_eq!(
        message(&found),
        "the owner's serving window and the close tail outlast the cell's deadline"
    );
    let name = "a_serve_text_of_4300_nines_ends_before_an_infinite_deadline";
    passes(name, |d| {
        set(d, ENV, "KESTRIKE_SERVE_SECONDS", &nines);
        put(d, CLIENT_CASE, "deadline", Value::Float(f64::INFINITY));
    });
    let found = grouped(
        "a_serve_text_of_4300_nines_outlasts_each_deadline_of_another_kind",
        &[
            ("NaN", |d| {
                set(
                    d,
                    ENV,
                    "KESTRIKE_SERVE_SECONDS",
                    &format!("\"{}\"", "9".repeat(4300)),
                );
                put(d, CLIENT_CASE, "deadline", Value::Float(f64::NAN));
            }),
            ("1e308", |d| {
                set(
                    d,
                    ENV,
                    "KESTRIKE_SERVE_SECONDS",
                    &format!("\"{}\"", "9".repeat(4300)),
                );
                set(d, CLIENT_CASE, "deadline", "1e308");
            }),
            ("true", |d| {
                set(
                    d,
                    ENV,
                    "KESTRIKE_SERVE_SECONDS",
                    &format!("\"{}\"", "9".repeat(4300)),
                );
                set(d, CLIENT_CASE, "deadline", "true");
            }),
            ("a text", |d| {
                set(
                    d,
                    ENV,
                    "KESTRIKE_SERVE_SECONDS",
                    &format!("\"{}\"", "9".repeat(4300)),
                );
                set(d, CLIENT_CASE, "deadline", r#""1800""#);
            }),
        ],
    );
    let kinds: Vec<Kind> = found
        .iter()
        .map(|result| result.as_ref().expect_err("no such deadline passes").kind())
        .collect();
    assert_eq!(
        kinds,
        [Kind::Refused, Kind::Refused, Kind::Refused, Kind::Fault]
    );
}

#[test]
fn a_serving_window_past_u128_holds_every_request() {
    passes("a_serving_window_past_u128_holds_every_request", |d| {
        set(
            d,
            ENV,
            "KESTRIKE_SERVE_SECONDS",
            &format!("\"1{}\"", "0".repeat(40)),
        );
        set(d, CLIENT_CASE, "deadline", &format!("1{}", "0".repeat(50)));
    });
}

#[test]
fn roles_platforms_and_cases_of_another_kind_are_a_fault() {
    let cases: [(&str, Edit, &str); 3] = [
        (
            "cases_that_are_a_non_empty_object_are_a_fault",
            |d| set(d, OWNER, "cases", r#"{"a": 1}"#),
            "profile.roles[0].cases[0] is no object: str",
        ),
        (
            "roles_that_are_no_object_are_a_fault",
            |d| set(d, &["profiles", "hit-gate"], "roles", "[]"),
            "profile.roles is no object: list",
        ),
        (
            "platforms_of_the_profile_that_are_no_object_are_a_fault",
            |d| set(d, &["profiles", "hit-gate"], "platforms", "[]"),
            "profile.platforms is no object: list",
        ),
    ];
    for (name, edit, expected) in cases {
        assert_eq!(faulted(name, edit), expected, "{name}");
    }
}

#[test]
fn the_platforms_are_read_only_for_a_row_that_runs() {
    let found = passes("the_platforms_are_read_only_for_a_row_that_runs", |d| {
        set(
            d,
            &["profiles", "hit-gate", "platforms"],
            "x86_64-nitro-ebs",
            r#""pending""#,
        );
        remove(d, &[], "platforms");
    });
    assert_eq!(found.len(), recorded_open_count());
    let controls: [(&str, Edit, &str); 2] = [
        (
            "a_manifest_without_platforms_is_a_fault_where_a_row_runs",
            |d| remove(d, &[], "platforms"),
            "platforms is missing",
        ),
        (
            "platforms_that_are_no_object_are_a_fault_where_a_row_runs",
            |d| set(d, &[], "platforms", "[]"),
            "platforms is no object: list",
        ),
    ];
    for (name, edit, expected) in controls {
        assert_eq!(faulted(name, edit), expected, "{name}");
    }
}

fn recorded_open_count() -> usize {
    let outcome = entry(
        recorded("the_committed_manifest_validates_and_lists_what_blocks_a_pass"),
        "filled",
    );
    texts(entry(outcome, "open")).len()
}

#[test]
fn a_profile_name_with_a_code_point_unicode_13_0_leaves_unassigned_is_written_as_it_is() {
    let name =
        "a_profile_name_with_a_code_point_unicode_13_0_leaves_unassigned_is_written_as_it_is";
    let edit: Edit = |d| set(d, Q, "profile", "\"\u{378}\"");
    let refusal = stated(name, edit, "refused");
    assert_eq!(refusal.kind(), Kind::Refused);
    assert_eq!(
        sentence(&refusal),
        "malformed qualification: profile '\u{378}' is not declared"
    );
    let Value::Object(outcome) = recorded(name) else {
        panic!("{name}: an outcome is an object");
    };
    assert_eq!(
        outcome.get("refused"),
        Some(&Value::String(Text::from(
            r"malformed qualification: profile '\u0378' is not declared"
        )))
    );
}

#[test]
fn a_share_that_is_no_integer_is_a_fault_of_declared_cells() {
    assert!(matches!(
        recorded("a_share_that_is_no_integer_is_a_fault_of_declared_cells"),
        Value::Object(outcome) if outcome.get("value").is_some()
    ));
    let mut q = qualification_of(filled());
    set(&mut q, &["pacing"], "ladder_permille", "[100, 50.0]");
    let refusal = declared_cells(&q).expect_err("a float share is a fault");
    assert_eq!(refusal.kind(), Kind::Fault);
    assert_eq!(
        sentence(&refusal),
        "qualification.pacing.ladder_permille holds a share that is no integer from 0 to \
         18446744073709551615: 50.0"
    );
}

fn nested(mut value: Value, depth: usize) -> Value {
    for _ in 0..depth {
        value = Value::Array(vec![value]);
    }
    value
}

/// Cell comparisons recurse once per nesting level, so the test sets the thread's stack size to
/// accommodate that depth.
#[test]
fn values_nested_two_hundred_levels_compare_by_value() {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(|| {
            passes("values_nested_two_hundred_levels_compare_by_value", |d| {
                let cell = nested(node(d, &["qualification", "cell"]).clone(), 200);
                put(d, Q, "cell", cell.clone());
                put(d, CLIENT_CASE, "id", cell.clone());
                put(
                    d,
                    &["qualification", "interface", "roles"],
                    "client",
                    Value::Array(vec![cell]),
                );
            });
        })
        .expect("the thread starts")
        .join()
        .expect("the case passes");
}
