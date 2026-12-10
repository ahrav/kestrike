use std::fs;
use std::sync::LazyLock;

use super::super::statistics::tests::{case, member};
use super::{check, declared_cells, revisions, undeclared};
use crate::hit_gate::run_support::client_named;
use crate::hit_gate::test_support::{CANDIDATE, MAIN, RATE, REQUESTS, document, filled, ids};
use crate::hit_gate::{Form, Kind, ObligationIds, Refusal, obligation_ids};
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::text::Text;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse(include_str!("qualification_recorded.json")).expect("the recorded file is JSON")
});

static IDS: LazyLock<ObligationIds> = LazyLock::new(ids);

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
    put(document, path, key, json(value));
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
    agrees(check(document, &IDS), recorded(name), name)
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
        check(&document(), &IDS),
        member(outcomes, "committed"),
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
    let filled = agrees(check(&filled(), &IDS), member(outcomes, "filled"), "filled")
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
            check(&edited(edit), &IDS),
            member(member(outcomes, "refused"), name),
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
            check(&edited(edit), &IDS),
            member(member(outcomes, "passing"), name),
            name,
        )
        .unwrap_or_else(|refusal| panic!("{name}: {refusal}"));
    }
    let refusal = agrees(
        check(&edited(|d| remove(d, OWNER, "env")), &IDS),
        member(outcomes, "the owner without env"),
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

fn records_name(role: &str) -> String {
    format!("role {role} has the name of the gate's own record in a cell's identity")
}

const DECLARED: &[&str] = &["profiles", "hit-gate", "roles"];
const INTERFACE_ROLES: &[&str] = &["qualification", "interface", "roles"];

#[test]
fn a_client_role_named_toolchain_or_dependencies_is_refused_and_another_name_passes() {
    for name in ["toolchain", "dependencies"] {
        let refusal = check(&edited(|d| client_named(d, name)), &IDS).expect_err(name);
        assert_eq!(refusal.kind(), Kind::Refused, "{name}");
        assert_eq!(message(sentence(&refusal)), records_name(name));
    }
    let open = check(&filled(), &IDS).expect("the filled manifest passes");
    for name in ["driver", "toolchains", "Dependencies"] {
        let found = check(&edited(|d| client_named(d, name)), &IDS);
        assert_eq!(found.as_ref(), Ok(&open), "{name}");
    }
}

fn first_member(document: &mut Value, path: &[&str], key: &str, value: &str) {
    let Value::Object(object) = node(document, path) else {
        panic!("{path:?} is an object");
    };
    let mut led = Object::new();
    led.insert(key, json(value));
    for (key, value) in object.iter() {
        led.insert(key.clone(), value.clone());
    }
    *object = led;
}

#[test]
fn a_role_of_either_name_that_holds_no_case_is_refused_first_or_last_and_another_name_passes() {
    let third = |name: &'static str, first: bool| {
        let place = if first { first_member } else { set };
        edited(|d| {
            place(d, DECLARED, name, r#"{"cases": []}"#);
            place(d, INTERFACE_ROLES, name, "[]");
        })
    };
    let open = check(&filled(), &IDS).expect("the filled manifest passes");
    for first in [true, false] {
        for name in ["toolchain", "dependencies"] {
            let refusal = check(&third(name, first), &IDS).expect_err(name);
            assert_eq!(refusal.kind(), Kind::Refused, "{name}, {first}");
            assert_eq!(message(sentence(&refusal)), records_name(name), "{first}");
        }
        assert_eq!(check(&third("reader", first), &IDS).as_ref(), Ok(&open));
    }
}

#[test]
fn a_roles_name_is_refused_ahead_of_a_role_that_is_malformed() {
    let no_id: Edit = |d| remove(d, OWNER_CASE, "id");
    let no_object: Edit = |d| {
        let name = match node(d, DECLARED) {
            Value::Object(roles) => roles.iter().nth(1).expect("two roles").0.clone(),
            other => panic!("the roles are an object, not {other:?}"),
        };
        put(
            d,
            DECLARED,
            name.to_str().expect("a UTF-8 name"),
            json("[]"),
        );
    };
    let rows: [(&str, Edit, &str); 2] = [
        (
            "a sibling without a case id",
            no_id,
            "profile.roles[0].cases[0].id is missing",
        ),
        (
            "the role itself a list",
            no_object,
            "profile.roles[1] is no object: list",
        ),
    ];
    for (row, malformed, fault) in rows {
        for name in ["toolchain", "dependencies"] {
            let document = edited(|d| {
                client_named(d, name);
                malformed(d);
            });
            let refusal = check(&document, &IDS).expect_err(name);
            assert_eq!(refusal.kind(), Kind::Refused, "{row}, {name}");
            assert_eq!(message(sentence(&refusal)), records_name(name), "{row}");
        }
        let document = edited(|d| {
            client_named(d, "driver");
            malformed(d);
        });
        let refusal = check(&document, &IDS).expect_err(row);
        assert_eq!(refusal.kind(), Kind::Fault, "{row}");
        assert_eq!(sentence(&refusal), fault, "{row}");
    }
}

#[test]
fn a_role_of_either_name_in_a_profile_the_qualification_does_not_name_passes() {
    let open = check(&filled(), &IDS).expect("the filled manifest passes");
    for name in ["toolchain", "dependencies"] {
        let document = edited(|d| {
            let other: &[&str] = &["profiles", "host-pair", "roles"];
            let client = node(d, &["profiles", "host-pair", "roles", "client"]).clone();
            remove(d, other, "client");
            put(d, other, name, client);
        });
        assert_eq!(check(&document, &IDS).as_ref(), Ok(&open), "{name}");
    }
}

#[test]
fn a_roles_name_is_read_from_the_profile_ahead_of_the_cell_and_the_interface() {
    let refusal = check(
        &edited(|d| {
            let interface = node(d, INTERFACE_ROLES).clone();
            client_named(d, "toolchain");
            put(d, INTERFACE, "roles", interface);
            set(d, Q, "cell", r#""absent""#);
        }),
        &IDS,
    )
    .expect_err("a role of the profile named toolchain");
    assert_eq!(message(sentence(&refusal)), records_name("toolchain"));
    let refusal = check(
        &edited(|d| {
            let declared = node(d, DECLARED).clone();
            client_named(d, "toolchain");
            put(d, &["profiles", "hit-gate"], "roles", declared);
        }),
        &IDS,
    )
    .expect_err("an interface that names another role than the profile");
    assert_eq!(
        message(sentence(&refusal)),
        "interface roles differ from the profile's roles and cases"
    );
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
    for (kind, value, shown) in [("array", "[]", "list"), ("object", "{}", "dict")] {
        let name = format!("a_profile_name_that_is_an_array_or_an_object_is_a_fault/{kind}");
        let found = faulted(&name, |d| set(d, Q, "profile", value));
        assert_eq!(
            found,
            format!("qualification.profile is no profile name: {shown}")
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
    assert_eq!(found, "profile.roles[1].cases[0].deadline is missing");
    let name = "a_deadline_that_is_no_number_is_a_fault";
    let found = faulted(name, |d| set(d, CLIENT_CASE, "deadline", r#""1800""#));
    assert_eq!(
        found,
        "profile.roles[1].cases[0].deadline is no number: str"
    );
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
    check(&edited(edit), &IDS).expect_err(name)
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
        assert_eq!(found, texts(member(outcomes, name)), "{name}");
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
        assert_eq!(found, cells(member(outcomes, name)), "{name}");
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
            matches!(member(outcomes, name), Value::Object(o) if o.get("raises").is_some()),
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
        .map(|&(name, edit)| agrees(check(&edited(edit), &IDS), member(outcomes, name), name))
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

fn nines(document: &mut Value) {
    set(
        document,
        ENV,
        "KESTRIKE_SERVE_SECONDS",
        &format!("\"{}\"", "9".repeat(4300)),
    );
}

#[test]
fn a_serve_text_of_4300_nines_outlasts_every_finite_deadline() {
    let name = "a_serve_text_of_4300_nines_outlasts_every_finite_deadline";
    let found = refused(name, nines);
    assert_eq!(
        message(&found),
        "the owner's serving window and the close tail outlast the cell's deadline"
    );
    let name = "a_serve_text_of_4300_nines_ends_before_an_infinite_deadline";
    passes(name, |d| {
        nines(d);
        put(d, CLIENT_CASE, "deadline", Value::Float(f64::INFINITY));
    });
    let found = grouped(
        "a_serve_text_of_4300_nines_outlasts_each_deadline_of_another_kind",
        &[
            ("NaN", |d| {
                nines(d);
                put(d, CLIENT_CASE, "deadline", Value::Float(f64::NAN));
            }),
            ("1e308", |d| {
                nines(d);
                set(d, CLIENT_CASE, "deadline", "1e308");
            }),
            ("true", |d| {
                nines(d);
                set(d, CLIENT_CASE, "deadline", "true");
            }),
            ("a text", |d| {
                nines(d);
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
    let text = found[3].as_ref().expect_err("a text deadline is a fault");
    assert_eq!(
        sentence(text),
        "profile.roles[1].cases[0].deadline is no number: str"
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
    assert!(
        !found
            .iter()
            .any(|open| open.starts_with(&Text::from("platform row")))
    );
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

#[test]
fn each_clause_decides_alone() {
    let found = grouped(
        "each_clause_decides_alone",
        &[
            ("a pacing phase other than publish", |d| {
                set(d, PACING, "phase", r#""scan""#);
            }),
            ("a phase whose blocked is a number", |d| {
                set(d, PHASES, "publish", r#"{"blocked": 5}"#);
            }),
            ("a band coverage of 1", |d| {
                set(d, PROTOCOL, "null_blocks", "null");
                set(d, PROTOCOL, "band_coverage", "1");
            }),
            ("a band coverage of 1.0", |d| {
                set(d, PROTOCOL, "null_blocks", "null");
                set(d, PROTOCOL, "band_coverage", "1.0");
            }),
            ("a serve text of 120", |d| {
                set(d, PROTOCOL, "requests", "null");
                set(d, ENV, "KESTRIKE_SERVE_SECONDS", r#""120""#);
            }),
            ("a serve text of 121", |d| {
                set(d, PROTOCOL, "requests", "null");
                set(d, ENV, "KESTRIKE_SERVE_SECONDS", r#""121""#);
            }),
            ("an offered rate of 0", |d| {
                set(d, PROTOCOL, "requests", "null");
                set(d, Q, "offered_rate", "0");
            }),
            ("an offered rate of 1", |d| {
                set(d, PROTOCOL, "requests", "null");
                set(d, Q, "offered_rate", "1");
            }),
            ("a max_lag_us of 0", |d| set(d, PROTOCOL, "max_lag_us", "0")),
            ("a max_lag_us past 2^25", |d| {
                set(d, PROTOCOL, "max_lag_us", &((1_u64 << 25) + 1).to_string());
            }),
            ("a max_lag_us of 2^25", |d| {
                set(d, PROTOCOL, "max_lag_us", &(1_u64 << 25).to_string());
            }),
            ("a non-hit bound past 2^25", |d| {
                set(
                    d,
                    PROTOCOL,
                    "max_non_hits",
                    &((1_u64 << 25) + 1).to_string(),
                );
            }),
            ("a non-hit bound of 2^25", |d| {
                set(d, PROTOCOL, "max_non_hits", &(1_u64 << 25).to_string());
            }),
            ("a qualified of 0", |d| {
                set(d, PRESERVATION, "qualified", "0")
            }),
            ("a large_object of 1", |d| {
                set(d, LARGE, "large_object", "1")
            }),
            ("a large_object of null", |d| {
                set(d, LARGE, "large_object", "null");
            }),
            ("a large_object of false on the nominal workload", |d| {
                set(d, NOMINAL, "large_object", "false");
            }),
            ("a target between the first hit and 15 s", |d| {
                set(d, RECOVERY, "first_hit_s", "10");
                set(d, RECOVERY, "target_s", "10.5");
            }),
            ("a run identity without its repeat placeholder", |d| {
                let Value::String(identity) =
                    node(d, &["qualification", "interface", "run_identity"])
                else {
                    panic!("the run identity is a text");
                };
                let without = identity
                    .to_str()
                    .expect("the run identity is UTF-8")
                    .replace("{repeat}", "");
                put(
                    d,
                    INTERFACE,
                    "run_identity",
                    Value::String(Text::from(without)),
                );
            }),
            ("two repeats at both floors", |d| {
                two_repeats(d, "25000");
            }),
            ("two repeats past the position floor", |d| {
                two_repeats(d, "25001");
            }),
            ("two repeats past the hit floor", |d| {
                two_repeats(d, "25000");
                set(d, Q, "min_hits", "100001");
            }),
        ],
    );
    let passed: Vec<bool> = found.iter().map(Result::is_ok).collect();
    let mut expected = vec![false; found.len()];
    for at in [5, 7, 10, 12, 16, 19] {
        expected[at] = true;
    }
    assert_eq!(passed, expected);
}

fn two_repeats(document: &mut Value, position_hits: &str) {
    set(document, PROTOCOL, "repeats", "2");
    set(document, PROTOCOL, "requests", "12500");
    set(document, PROTOCOL, "position_hits", position_hits);
}

#[test]
fn the_earlier_of_two_failing_conditions_is_refused() {
    let found = grouped(
        "the_earlier_of_two_failing_conditions_is_refused",
        &[
            ("both ceilings of one workload", |d| {
                set(d, NOMINAL, "p90_ms", "1.2");
                set(d, NOMINAL, "p99_ms", "4.0");
            }),
            ("two broken workloads", two_broken_workloads),
            ("two broken workloads reversed", |d| {
                two_broken_workloads(d);
                reverse(d, &["qualification", "workloads"]);
            }),
            ("a workload and the offered rate", |d| {
                set(d, NOMINAL, "p90_ms", "1.2");
                set(d, Q, "offered_rate", "0");
            }),
            ("the offered rate and min_hits", |d| {
                set(d, Q, "offered_rate", "0");
                set(d, Q, "min_hits", "99999");
            }),
            ("min_hits and the build environment", |d| {
                set(d, Q, "min_hits", "99999");
                set(d, Q, "build_environment", "{}");
            }),
            ("the build environment and the phases", |d| {
                set(d, Q, "build_environment", "{}");
                remove(d, PHASES, "scan");
            }),
            ("the phases and the protocol", |d| {
                remove(d, PHASES, "scan");
                set(d, PROTOCOL, "null_blocks", "1");
            }),
            ("the protocol and the serve text", |d| {
                set(d, PROTOCOL, "null_blocks", "1");
                set(d, ENV, "KESTRIKE_SERVE_SECONDS", r#""100""#);
            }),
            ("the serve text and the pacing", |d| {
                set(d, ENV, "KESTRIKE_SERVE_SECONDS", r#""100""#);
                set(d, PACING, "ladder_permille", "[50, 100]");
            }),
            ("the deadline and the request window", |d| {
                set(d, CLIENT_CASE, "deadline", "719");
                set(d, PROTOCOL, "requests", &(RATE * 481).to_string());
            }),
            ("the pacing and the recovery", |d| {
                set(d, PACING, "ladder_permille", "[50, 100]");
                set(d, RECOVERY, "first_hit_s", "20");
            }),
            ("the recovery bounds and n_max", |d| {
                set(d, RECOVERY, "first_hit_s", "20");
                set(d, RECOVERY, "n_max", "0");
            }),
            ("the recovery and the preservation", |d| {
                set(d, RECOVERY, "first_hit_s", "20");
                set(d, PRESERVATION, "handoff", r#""""#);
            }),
            ("the obligation and the handoff", |d| {
                set(d, PRESERVATION, "obligation", r#""absent""#);
                set(d, PRESERVATION, "handoff", r#""""#);
            }),
            ("the preservation and the interface", |d| {
                set(d, PRESERVATION, "handoff", r#""""#);
                set(d, INTERFACE, "run_identity", r#""{campaign}""#);
            }),
            ("the interface roles and the run identity", |d| {
                set(
                    d,
                    &["qualification", "interface", "roles"],
                    "client",
                    r#"["other"]"#,
                );
                set(d, INTERFACE, "run_identity", r#""{campaign}""#);
            }),
        ],
    );
    assert!(
        found
            .iter()
            .all(|result| result.as_ref().is_err_and(|r| r.kind() == Kind::Refused))
    );
}

fn two_broken_workloads(document: &mut Value) {
    set(document, NOMINAL, "p90_ms", "1.2");
    set(document, LARGE, "p99_ms", "5.5");
}

#[test]
fn numbers_compare_exactly_past_a_double() {
    let found = grouped(
        "numbers_compare_exactly_past_a_double",
        &[
            (
                "a coverage of 0.8333333333333334 under five null blocks",
                |d| {
                    set(d, PROTOCOL, "null_blocks", "5");
                    set(d, PROTOCOL, "band_coverage", "0.8333333333333334");
                },
            ),
            ("a serving end one past 2^53", |d| {
                set(d, ENV, "KESTRIKE_SERVE_SECONDS", r#""9007199254740873""#);
                set(d, CLIENT_CASE, "deadline", "9007199254740992.0");
            }),
            ("a serving end at 2^53", |d| {
                set(d, ENV, "KESTRIKE_SERVE_SECONDS", r#""9007199254740872""#);
                set(d, CLIENT_CASE, "deadline", "9007199254740992.0");
            }),
        ],
    );
    assert!(found[0].is_err() && found[1].is_err() && found[2].is_ok());
}

#[test]
fn the_first_case_of_the_cell_holds_where_a_later_one_would_not() {
    passes(
        "the_first_case_of_the_cell_holds_where_a_later_one_would_not",
        |d| {
            owner_case_of_the_cell(d);
            set(d, CLIENT_CASE, "deadline", "719");
        },
    );
}

#[test]
fn ids_of_three_kinds_that_compare_equal_match() {
    passes("ids_of_three_kinds_that_compare_equal_match", |d| {
        set(d, Q, "cell", "true");
        set(d, CLIENT_CASE, "id", "1.0");
        set(d, &["qualification", "interface", "roles"], "client", "[1]");
    });
}

#[test]
fn a_witness_inside_a_longer_text_of_the_first_case_of_the_cell_passes() {
    passes(
        "a_witness_inside_a_longer_text_of_the_first_case_of_the_cell_passes",
        |d| {
            owner_case_of_the_cell(d);
            let Value::String(witness) =
                node(d, &["qualification", "interface", "witness"]).clone()
            else {
                panic!("the interface's witness is a text");
            };
            let longer = format!("x{}y", witness.to_str().expect("the witness is UTF-8"));
            put(
                d,
                OWNER_CASE,
                "witnesses",
                Value::Array(vec![Value::String(Text::from(longer))]),
            );
            set(d, CLIENT_CASE, "witnesses", r#"["nothing"]"#);
        },
    );
    let found = refused(
        "witnesses_that_hold_only_parts_of_the_witness_are_refused",
        |d| {
            witnesses(d, |w| {
                let Value::String(w) = w else {
                    panic!("the interface's witness is a text");
                };
                let w = w.to_str().expect("the witness is UTF-8");
                let part = &w[..w.len() - 1];
                Value::Array(vec![json(r#""""#), Value::String(Text::from(part))])
            });
        },
    );
    assert_eq!(message(&found), "the cell declares no interface witness");
}

#[test]
fn an_empty_blocked_text_adds_no_item() {
    let found = grouped(
        "an_empty_blocked_text_adds_no_item",
        &[
            ("an empty blocked workload", |d| {
                set(d, LARGE, "blocked", r#""""#);
            }),
            ("an empty blocked idle phase", |d| {
                set(d, PHASES, "idle", r#"{"blocked": ""}"#);
            }),
        ],
    );
    assert!(found.iter().all(Result::is_ok));
}

#[test]
fn obligations_match_the_catalog_by_value() {
    let scratch = Scratch::new("hit-gate-qualification");
    let path = scratch.0.join("catalog.json");
    fs::write(&path, r#"{"records": [{"id": 1}, {"id": null}]}"#).expect("the catalog is written");
    let scalar_ids = obligation_ids(&path, Form::Text).expect("the catalog gives its ids");
    let outcomes = recorded("obligations_match_the_catalog_by_value");
    let unqualified = |obligation: &str| {
        edited(|d| {
            set(d, PRESERVATION, "obligation", obligation);
            set(d, PRESERVATION, "qualified", "false");
        })
    };
    let mut absent = unqualified("null");
    remove(&mut absent, PRESERVATION, "obligation");
    let documents = [
        ("1.0 unqualified", unqualified("1.0")),
        ("true unqualified", unqualified("true")),
        ("null unqualified", unqualified("null")),
        ("absent unqualified", absent),
        (
            "absent qualified",
            edited(|d| remove(d, PRESERVATION, "obligation")),
        ),
    ];
    let found: Vec<_> = documents
        .iter()
        .map(|(name, document)| agrees(check(document, &scalar_ids), member(outcomes, name), name))
        .collect();
    let last = |result: &Result<Vec<Text>, Refusal>| {
        result
            .as_ref()
            .expect("the document passes")
            .last()
            .and_then(|item| item.to_str().map(str::to_owned))
            .expect("an open item")
    };
    assert!(last(&found[0]).starts_with("preservation 1.0 is unqualified: "));
    assert!(last(&found[1]).starts_with("preservation True is unqualified: "));
    assert!(last(&found[2]).starts_with("preservation None is unqualified: "));
    let refusal = found[3]
        .as_ref()
        .expect_err("an absent obligation is a fault");
    assert_eq!(
        sentence(refusal),
        "qualification.preservation.obligation is missing"
    );
    assert!(found[4].is_ok());
}

#[test]
fn each_open_item_has_its_own_source() {
    let outcomes = recorded("each_open_item_has_its_own_source");
    let nulled = |path: &[&str], key: &str| edited(|d| set(d, path, key, "null"));
    let mut documents = vec![
        ("offered_rate null".to_owned(), nulled(Q, "offered_rate")),
        (
            "build_environment null".to_owned(),
            nulled(Q, "build_environment"),
        ),
    ];
    for key in crate::hit_gate::PROTOCOL_COUNTS {
        documents.push((format!("{key} null"), nulled(PROTOCOL, key)));
    }
    documents.extend([
        (
            "max_non_hits null".to_owned(),
            nulled(PROTOCOL, "max_non_hits"),
        ),
        (
            "band_coverage null".to_owned(),
            nulled(PROTOCOL, "band_coverage"),
        ),
        (
            "p90 tolerance null".to_owned(),
            nulled(&["qualification", "protocol", "tolerance_ms"], "p90"),
        ),
        ("n_max null".to_owned(), nulled(RECOVERY, "n_max")),
        (
            "qualified false".to_owned(),
            edited(|d| set(d, PRESERVATION, "qualified", "false")),
        ),
        (
            "supported 0".to_owned(),
            edited(|d| set(d, &["platforms", "x86_64-nitro-ebs"], "supported", "0")),
        ),
        (
            "a blocked workload".to_owned(),
            edited(|d| set(d, NOMINAL, "blocked", r#""the nominal workload waits""#)),
        ),
    ]);
    assert_eq!(documents.len(), 15);
    for (name, document) in &documents {
        let found = agrees(check(document, &IDS), member(outcomes, name), name)
            .unwrap_or_else(|refusal| panic!("{name}: {refusal}"));
        assert_eq!(found.len(), 5, "{name}");
    }
    let mut q = qualification_of(filled());
    set(&mut q, &["pacing"], "ladder_permille", "[80, 40]");
    assert_eq!(
        declared_cells(&q).expect("another ladder gives its cells"),
        cells(recorded("declared_cells_of_another_ladder"))
    );
}

#[test]
fn the_committed_manifest_lists_rows_and_tolerances_in_document_order() {
    let outcomes = recorded("the_committed_manifest_lists_rows_and_tolerances_in_document_order");
    let mut ordered = document();
    reverse(&mut ordered, &["qualification", "protocol", "tolerance_ms"]);
    set(
        &mut ordered,
        &["profiles", "hit-gate"],
        "platforms",
        r#"{"aarch64-r8gb-8xlarge-ebs": "runs", "x86_64-nitro-ebs": "runs",
            "aarch64-r8gb-4xlarge-ebs": "runs"}"#,
    );
    for row in [
        "x86_64-nitro-ebs",
        "aarch64-r8gb-4xlarge-ebs",
        "aarch64-r8gb-8xlarge-ebs",
    ] {
        set(&mut ordered, &["platforms", row], "supported", "false");
    }
    let found = agrees(check(&ordered, &IDS), member(outcomes, "check"), "check")
        .expect("the reordered manifest passes");
    assert_eq!(
        found[..3],
        [
            "platform row aarch64-r8gb-8xlarge-ebs is unsupported",
            "platform row x86_64-nitro-ebs is unsupported",
            "platform row aarch64-r8gb-4xlarge-ebs is unsupported",
        ]
        .map(Text::from)
    );
    let undeclared_items = undeclared(member(&ordered, "qualification")).expect("undeclared");
    assert_eq!(undeclared_items, texts(member(outcomes, "undeclared")));
    assert_eq!(
        undeclared_items[undeclared_items.len() - 2..],
        [
            "the protocol declares no p99 tolerance",
            "the protocol declares no p90 tolerance",
        ]
        .map(Text::from)
    );
}

#[test]
fn fault_arms_name_the_field() {
    let found = grouped(
        "fault_arms_name_the_field",
        &[
            ("a role that is no object", |d| {
                set(d, &["profiles", "hit-gate", "roles"], "owner", "[]");
            }),
            ("a role without cases", |d| remove(d, OWNER, "cases")),
            ("a case that is no object", |d| {
                set(d, OWNER, "cases", "[5]")
            }),
            ("a platform row that is no object", |d| {
                set(d, &["platforms"], "x86_64-nitro-ebs", "[]");
            }),
            ("a deadline missing from the first case of the cell", |d| {
                owner_case_of_the_cell(d);
                remove(d, OWNER_CASE, "deadline");
            }),
        ],
    );
    let sentences: Vec<&str> = found
        .iter()
        .map(|result| sentence(result.as_ref().expect_err("each arm is a fault")))
        .collect();
    assert_eq!(
        sentences,
        [
            "profile.roles[0] is no object: list",
            "profile.roles[0].cases is missing",
            "profile.roles[0].cases[0] is no object: 5",
            "the row of platforms that profile.platforms names at 0 is no object: list",
            "profile.roles[0].cases[0].deadline is missing",
        ]
    );
}

#[test]
fn the_readers_fault_where_a_member_is_missing_or_of_another_kind() {
    let outcomes = recorded("the_readers_fault_where_a_member_is_missing_or_of_another_kind");
    let q = |edit: fn(&mut Value)| {
        let mut q = qualification_of(filled());
        edit(&mut q);
        q
    };
    let share = "qualification.pacing.ladder_permille holds a share that is no integer from 0 to \
                 18446744073709551615";
    let rows: [(&str, Result<(), Refusal>, String); 14] = [
        (
            "undeclared without offered_rate",
            undeclared(&q(|q| remove(q, &[], "offered_rate"))).map(drop),
            "qualification.offered_rate is missing".to_owned(),
        ),
        (
            "undeclared without build_environment",
            undeclared(&q(|q| remove(q, &[], "build_environment"))).map(drop),
            "qualification.build_environment is missing".to_owned(),
        ),
        (
            "undeclared of a protocol without requests",
            undeclared(&q(|q| remove(q, &["protocol"], "requests"))).map(drop),
            "qualification.protocol.requests is missing".to_owned(),
        ),
        (
            "undeclared of a protocol without tolerance_ms",
            undeclared(&q(|q| remove(q, &["protocol"], "tolerance_ms"))).map(drop),
            "qualification.protocol.tolerance_ms is missing".to_owned(),
        ),
        (
            "undeclared of a protocol that is a list",
            undeclared(&q(|q| set(q, &[], "protocol", "[]"))).map(drop),
            "qualification.protocol is no object: list".to_owned(),
        ),
        (
            "declared_cells without a ladder",
            declared_cells(&q(|q| remove(q, &["pacing"], "ladder_permille"))).map(drop),
            "qualification.pacing.ladder_permille is missing".to_owned(),
        ),
        (
            "declared_cells without a phase",
            declared_cells(&q(|q| remove(q, &["pacing"], "phase"))).map(drop),
            "qualification.pacing.phase is missing".to_owned(),
        ),
        (
            "declared_cells without workloads",
            declared_cells(&q(|q| remove(q, &[], "workloads"))).map(drop),
            "qualification.workloads is missing".to_owned(),
        ),
        (
            "declared_cells of a phase that is a number",
            declared_cells(&q(|q| set(q, &["pacing"], "phase", "5"))).map(drop),
            "qualification.pacing.phase is no text: 5".to_owned(),
        ),
        (
            "declared_cells of a ladder that is a text",
            declared_cells(&q(|q| set(q, &["pacing"], "ladder_permille", r#""12""#))).map(drop),
            "qualification.pacing.ladder_permille is no list: str".to_owned(),
        ),
        (
            "declared_cells of a negative share",
            declared_cells(&q(|q| set(q, &["pacing"], "ladder_permille", "[-1]"))).map(drop),
            format!("{share}: -1"),
        ),
        (
            "declared_cells of a share of 2^64",
            declared_cells(&q(|q| {
                set(q, &["pacing"], "ladder_permille", "[18446744073709551616]");
            }))
            .map(drop),
            format!("{share}: 18446744073709551616"),
        ),
        (
            "declared_cells of workloads that are a list",
            declared_cells(&q(|q| set(q, &[], "workloads", r#"["a"]"#))).map(drop),
            "qualification.workloads is no object: list".to_owned(),
        ),
        (
            "declared_cells of workloads that are a text",
            declared_cells(&q(|q| set(q, &[], "workloads", r#""ab""#))).map(drop),
            "qualification.workloads is no object: str".to_owned(),
        ),
    ];
    for (at, (name, result, expected)) in rows.into_iter().enumerate() {
        let gate = if at < 8 { "raises" } else { "value" };
        assert!(
            matches!(member(outcomes, name), Value::Object(o) if o.get(gate).is_some()),
            "{name}"
        );
        let refusal = result.expect_err(name);
        assert_eq!(refusal.kind(), Kind::Fault, "{name}");
        assert_eq!(sentence(&refusal), expected, "{name}");
    }
}
