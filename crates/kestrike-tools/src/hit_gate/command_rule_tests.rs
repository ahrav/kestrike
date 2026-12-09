//! These cases test admission, sample binding, and cell statistics at the command entry.

use super::{REQUESTS, arranged_cells};
use crate::hit_gate::command::tests::{
    Value, as_object_mut, at_mut, depth_refusal, integer, json, judge_sha256, members,
    nested_arrays, python, ran_at_tool_entry, text, utf8,
};
use crate::hit_gate::run_support::at as node;
use crate::hit_gate::test_support::replay_support::used;

const CASES: &[&str] = &[
    "build-environment",
    "no-instance",
    "malformed-volume",
    "mappings-end",
    "no-address",
    "no-volume",
    "shared-host",
    "shared-address",
    "client-route",
    "owner-peers",
    "nontext-peer",
    "receipt-missing",
    "receipt-json",
    "no-cell-case",
    "no-sample-line",
    "two-sample-lines",
    "sample-line-format",
    "samples-missing",
    "printed-count",
    "file-count",
    "last-line-feed",
    "header-json",
    "header-keys",
    "header-field",
    "header-workload",
    "sample-json",
    "sample-shape",
    "p99-only",
    "nearest-rank",
    "wait",
    "other-owner",
    "no-routed-samples",
    "same-cell-identity",
    "cross-cell-host",
    "publish-blocked",
];

pub(super) fn receipt_change(variant: &str, role: &str, source: String) -> String {
    if role == "owner" {
        match variant {
            "receipt-json" => return "!".to_owned(),
            "receipt-depth-syntax" => return format!("!{}", nested_arrays(901)),
            "receipt-depth" => return nested_arrays(901),
            _ => (),
        }
    }
    let mut receipt = json::parse_unique(&source).expect("lane receipt is JSON");
    let hardware = at_mut(&mut receipt, "hardware");
    match (variant, role) {
        ("build-environment", _) => {
            as_object_mut(at_mut(hardware, "build_environment"))
                .insert("CARGO_PROFILE_DEV_OPT_LEVEL", text("2"));
            return json::text(&receipt);
        }
        ("no-instance", "owner") => {
            as_object_mut(at_mut(hardware, "host")).remove("instance");
            return json::text(&receipt);
        }
        ("shared-host", "owner") | ("cross-cell-host", "owner") => {
            let name = if variant == "shared-host" {
                "i-client"
            } else {
                "i-owner-2"
            };
            as_object_mut(at_mut(hardware, "host")).insert("instance", text(name));
            return json::text(&receipt);
        }
        _ => (),
    }
    let Value::Array(cases) = at_mut(hardware, "cases") else {
        panic!("expected cases")
    };
    if variant == "no-cell-case" && role == "client" {
        cases.clear();
        return json::text(&receipt);
    }
    let case = &mut cases[0];
    match (variant, role) {
        ("malformed-volume", "owner") | ("no-volume", "owner") => {
            let value = if variant == "malformed-volume" {
                integer(17)
            } else {
                Value::Null
            };
            as_object_mut(at_mut(case, "mappings")).insert("volume", value);
        }
        ("no-address", "owner") | ("shared-address", "owner") => {
            let mappings = as_object_mut(at_mut(case, "mappings"));
            if variant == "no-address" {
                mappings.remove("address");
            } else {
                mappings.insert("address", text("10.0.1.7"));
            }
        }
        ("mappings-end", "owner") => {
            as_object_mut(case).insert("mappings_after", text(&"a".repeat(64)));
        }
        ("client-route", "client") | ("owner-peers" | "nontext-peer", "owner") => {
            let peer = match variant {
                "client-route" => text("10.0.1.6"),
                "owner-peers" => text("10.0.1.7,10.0.1.8"),
                _ => integer(17),
            };
            as_object_mut(at_mut(case, "inputs")).insert("KESTRIKE_PEER", peer);
        }
        (
            "no-sample-line" | "two-sample-lines" | "sample-line-format" | "printed-count",
            "client",
        ) => {
            let Value::Array(events) = at_mut(case, "observed") else {
                panic!("expected events")
            };
            match variant {
                "no-sample-line" => events.clear(),
                "two-sample-lines" => {
                    let mut second = events[0].clone();
                    as_object_mut(&mut second).insert("ordinal", integer(6));
                    events.push(second);
                }
                _ => {
                    let first = as_object_mut(&mut events[0]);
                    let detail = if variant == "sample-line-format" {
                        "invalid observation".to_owned()
                    } else {
                        utf8(first.get("detail").expect("the event carries detail")).replacen(
                            &format!("samples {REQUESTS}"),
                            "samples 1",
                            1,
                        )
                    };
                    first.insert("detail", text(&detail));
                }
            }
        }
        _ => return source,
    }
    json::text(&receipt)
}

pub(super) fn header_change(variant: &str, header: String) -> String {
    match variant {
        "header-json" => "!\n".into(),
        "header-depth" => format!("{}\n", nested_arrays(901)),
        "header-keys" => header.replace("\"started_unix_ms\":0", "\"extra\":0"),
        "header-field" => header.replace("\"slots\":2", "\"slots\":false"),
        "header-workload" => header.replace(
            "\"workload\":\"request-weighted\"",
            "\"workload\":\"other\"",
        ),
        _ => header,
    }
}

pub(super) fn timing(variant: &str, candidate: bool, i: u64) -> (u64, u64, u64) {
    if !candidate {
        return (0, 0, 0);
    }
    match variant {
        "p99-only" if i < 504 => (0, 300, 0),
        "nearest-rank" if i < 252 => (0, 300, 0),
        "wait" if i < 504 => (300, 0, 0),
        "other-owner" if i < 150 => (2000, 1200, 1),
        "no-routed-samples" => (0, 0, 1),
        _ => (0, 0, 0),
    }
}

fn arrangements(
    variant: &str,
    manifest: &Value,
    digest: &str,
    idle: &str,
    alternate: &str,
) -> super::Arranged {
    let mut cells = vec![("request-weighted", idle)];
    if matches!(variant, "same-cell-identity" | "cross-cell-host") {
        cells.push(("large-object", alternate));
    }
    arranged_cells(manifest, digest, &cells, variant)
}
fn judge_to_file(mut case: super::Arranged) -> Value {
    case.args.push("--output=receipt.json".into());
    let output = case.scratch.0.join("receipt.json");
    let before = case.after();
    super::file(&output, b"earlier receipt");
    let found = ran_at_tool_entry(&case);
    assert_eq!(
        (found.exit, found.out.as_str(), found.err.as_str()),
        (1, "", "")
    );
    let receipt = std::fs::read_to_string(&output).expect("the output reads");
    let receipt = json::parse_unique(&receipt).expect("the earlier output was replaced");
    std::fs::remove_file(output).expect("the output was removed");
    assert_eq!(case.after(), before, "only the output was changed");
    receipt
}

#[test]
fn syntax_errors_before_deep_run_evidence_publish_an_inconclusive_cell() {
    let fixture =
        json::parse_unique(include_str!("command_credit_recorded.json")).expect("credit corpus");
    let idle = utf8(node(&fixture, "schedule"));
    let manifest = super::manifest();
    let digest = python::hexdigest(json::text(&manifest).as_bytes());
    for (name, reason) in [
        (
            "receipt-depth-syntax",
            "Refusal: receipt 0.owner.json is not JSON: expected a value at byte 0",
        ),
        (
            "sample-depth-syntax",
            "Refusal: a sample is not JSON: text after the value at byte 2",
        ),
    ] {
        let receipt = judge_to_file(super::arranged(&manifest, &digest, &idle, name));
        let cell = node(node(&receipt, "cells"), "request-weighted/idle/0");
        assert_eq!(node(cell, "verdict"), &text("inconclusive"), "{name}");
        assert_eq!(
            node(cell, "reasons"),
            &Value::Array(vec![text(reason)]),
            "{name}"
        );
    }
}

#[test]
fn excessive_nesting_in_run_evidence_refuses_the_command() {
    let fixture =
        json::parse_unique(include_str!("command_credit_recorded.json")).expect("credit corpus");
    let idle = utf8(node(&fixture, "schedule"));
    let manifest = super::manifest();
    let digest = python::hexdigest(json::text(&manifest).as_bytes());
    for (name, what) in [
        ("receipt-depth", "receipt 0.owner.json"),
        ("header-depth", "the samples header"),
        ("sample-depth", "a sample"),
    ] {
        let mut case = super::arranged(&manifest, &digest, &idle, name);
        case.args.push("--output=receipt.json".into());
        super::file(&case.scratch.0.join("receipt.json"), b"earlier receipt");
        let before = case.after();
        assert_eq!(ran_at_tool_entry(&case), depth_refusal(what), "{name}");
        assert_eq!(case.after(), before, "{name}: file effects");
    }
}

#[test]
fn each_recorded_rule_reaches_the_tool_entry() {
    let fixture = json::parse_unique(include_str!("command_rules_recorded.json"))
        .expect("the rule recording has unique keys");
    let alternate = utf8(node(&fixture, "alternate"));
    let existing =
        json::parse_unique(include_str!("command_credit_recorded.json")).expect("credit corpus");
    let idle = utf8(node(&existing, "schedule"));
    let manifest = super::manifest();
    let digest = python::hexdigest(json::text(&manifest).as_bytes());
    assert_eq!(
        digest,
        utf8(node(node(&fixture, "recorded"), "manifest_sha256"))
    );
    let rows = members(node(&fixture, "rows"));
    for name in CASES {
        let expected = super::super::at(rows, name);
        let case = arrangements(name, &manifest, &digest, &idle, &alternate);
        let mut written: Vec<_> = case.written.iter().collect();
        written.sort_unstable_by(|(left, _), (right, _)| left.cmp(right));
        let inputs: String = written
            .iter()
            .map(|(path, bytes)| format!("{}  ./{path}\n", python::hexdigest(bytes)))
            .collect();
        assert_eq!(
            python::hexdigest(inputs.as_bytes()),
            utf8(node(expected, "inputs_sha256")),
            "{name}: input files"
        );
        let found = ran_at_tool_entry(&case);
        assert_eq!(
            integer(u64::from(found.exit)),
            *node(expected, "exit"),
            "{name}"
        );
        assert_eq!(found.err, utf8(node(expected, "stderr")), "{name}");
        let after = json::text(&case.after());
        assert_eq!(
            python::hexdigest(after.as_bytes()),
            utf8(node(expected, "after_sha256")),
            "{name}: file effects"
        );
        let receipt = json::parse_unique(&found.out)
            .unwrap_or_else(|error| panic!("{name}: missing or invalid receipt: {error}"));
        assert_eq!(
            node(&receipt, "judge_sha256"),
            &text(judge_sha256()),
            "{name}"
        );
        assert_eq!(
            node(&receipt, "reasons"),
            node(expected, "campaign_reasons"),
            "{name}"
        );
        assert_eq!(node(&receipt, "pacing"), node(expected, "pacing"), "{name}");
        let reference_idle = node(expected, "idle");
        let reference_stdout = node(expected, "stdout_sha256");
        let matched = if let Some(rust) = members(expected).get("rust") {
            let rust_idle = node(rust, "idle");
            assert_ne!(
                node(rust_idle, "reasons"),
                node(reference_idle, "reasons"),
                "{name}"
            );
            assert_ne!(node(rust, "stdout_sha256"), reference_stdout, "{name}");
            for field in ["verdict", "bound"] {
                assert_eq!(
                    node(rust_idle, field),
                    node(reference_idle, field),
                    "{name}: {field}"
                );
            }
            rust
        } else {
            expected
        };
        let cell = node(node(&receipt, "cells"), "request-weighted/idle/0");
        for field in ["verdict", "reasons", "bound"] {
            assert_eq!(
                node(cell, field),
                node(node(matched, "idle"), field),
                "{name}: {field}"
            );
        }
        let normalized = found.out.replace(
            &format!(r#""judge_sha256": "{}""#, judge_sha256()),
            r#""judge_sha256": "{judge_sha256}""#,
        );
        assert_eq!(
            python::hexdigest(normalized.as_bytes()),
            utf8(node(matched, "stdout_sha256")),
            "{name}: stdout"
        );
        used("rules through command", name);
    }
}
