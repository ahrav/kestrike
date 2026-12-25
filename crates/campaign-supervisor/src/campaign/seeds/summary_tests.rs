//! These tests exercise `lines` with status values that `status` builds
//! from stored sweep totals.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::super::{Error, EventReach, Totals, carries_verdict, status};
use super::{VERDICTS, lines};
use crate::store::fixture::Case;

const NO_EFFECT: &str = "unsuccessful: the control's plant took no effect";

fn printed(case: &Case, counts: Value, profiles: &[(&str, Totals)]) -> Value {
    let profiles: BTreeMap<&str, &Totals> = profiles
        .iter()
        .map(|(name, totals)| (*name, totals))
        .collect();
    let progress = json!({
        "build": "b".repeat(64),
        "campaign": "host",
        "counts": counts,
        "archive": "kept",
        "profiles": profiles,
        "elapsed_ms": 7000,
    });
    let bytes = serde_json::to_vec(&progress).unwrap();
    crate::store::replace_host(&case.root.join("sweep.json"), &bytes).unwrap();
    status(&case.root).unwrap().unwrap()
}

fn live(runs: u64, pass: u64) -> Totals {
    Totals {
        next: runs,
        runs,
        pass,
        history: Some(false),
        ..Totals::default()
    }
}

fn history(runs: u64, pass: u64) -> Totals {
    Totals {
        history: Some(true),
        ..live(runs, pass)
    }
}

fn control(runs: u64, caught: u64) -> Totals {
    let mut totals = Totals {
        control: true,
        caught,
        ..live(runs, 0)
    };
    if runs > caught {
        totals.uncredited.insert(NO_EFFECT.into(), runs - caught);
    }
    totals
}

fn summary(status: &Value) -> Vec<String> {
    lines(status).unwrap().lines().map(str::to_owned).collect()
}

#[track_caller]
fn assert_line(summary: &[String], line: &str) {
    assert!(summary.iter().any(|found| found == line), "{summary:#?}");
}

#[test]
fn unrun_histories_are_counted_and_the_first_eight_named() {
    let case = Case::new();
    let names: Vec<String> = (0..10).map(|n| format!("h{n:02}")).collect();
    let mut profiles = vec![("upload", live(5, 5)), ("ran", history(3, 3))];
    profiles.extend(names.iter().map(|name| (name.as_str(), history(0, 0))));
    let summary = summary(&printed(&case, json!({}), &profiles));
    assert_line(
        &summary,
        "histories: 1 of 11 ran, 3 runs: 3 pass, 0 caught, 0 missed, 0 uncredited, 0 suspects",
    );
    assert_line(
        &summary,
        "histories with no run: 10: h00, h01, h02, h03, h04, h05, h06, h07 and 2 more",
    );
    assert_line(
        &summary,
        "histories with runs and none under pass or caught: 0",
    );
    assert_line(
        &summary,
        "unlisted uncaught texts: not judged, 10 histories have no run under pass or caught and 0 profiles carry no history mark",
    );
}

#[test]
fn a_control_with_runs_and_none_caught_is_named_with_its_runs() {
    let case = Case::new();
    let profiles = [
        ("upload", live(5, 5)),
        ("planted", control(5, 5)),
        ("leaked", control(7, 0)),
        ("acked", control(0, 0)),
    ];
    let summary = summary(&printed(&case, json!({}), &profiles));
    assert_line(
        &summary,
        "controls: 2 of 3 ran, 12 runs: 5 caught, 0 missed, 7 with no effect, 0 other uncredited",
    );
    assert_line(
        &summary,
        "controls with runs and none caught: 1: leaked (runs 7)",
    );
    assert_line(&summary, "controls with no run: 1: acked");
}

#[test]
fn a_root_without_a_verdict_key_says_none() {
    let case = Case::new();
    let summary = summary(&printed(&case, json!({}), &[("upload", live(5, 5))]));
    assert_eq!(
        summary[0],
        "root: campaign \"host\", counts none, 5 runs in 7 s, 0 replays"
    );
    assert_eq!(summary[1], "verdict keys: none");
    assert_line(&summary, "suspects: 0, 0 new, 0 under known rows");
    assert_line(
        &summary,
        "rule texts caught by scope: no rule catalog recorded",
    );
    assert_line(
        &summary,
        "unlisted uncaught texts: not judged, the root records no rule catalog",
    );
}

#[test]
fn each_verdict_key_the_status_carries_is_named_with_its_entries() {
    let case = Case::new();
    let mut missed = control(3, 2);
    missed.uncredited.clear();
    missed.missed = 1;
    missed.suspects = 1;
    let mut windowed = live(64, 64);
    windowed.windows = [("a".to_owned(), 0), ("b".to_owned(), 2)].into();
    let profiles = [
        ("planted", missed),
        ("upload", live(64, 0)),
        ("recovery-512", windowed),
    ];
    let mut status = printed(&case, json!({"restarts": 20}), &profiles);
    status["unreached"] = json!({"cluster-swarm": ["cancelled", "cross"]});
    let summary = summary(&status);
    assert_eq!(
        summary[0],
        "root: campaign \"host\", counts restarts=20, 131 runs in 7 s, 0 replays"
    );
    assert_eq!(
        summary[1],
        "verdict keys: alarm, no_pass, unreached, no_window"
    );
    assert_line(&summary, "alarm: 1 control runs were missed");
    assert_line(&summary, "no_pass: upload");
    assert_line(
        &summary,
        "unreached: profile cluster-swarm: cancelled, cross",
    );
    assert_line(&summary, "no_window: profile recovery-512: a");
    assert_line(
        &summary,
        "profile recovery-512: 64 runs, 64 pass, 0 uncredited, 0 suspects; 2 crash windows, 1 at zero: a",
    );
    assert_line(&summary, "suspects: 1, 1 new, 0 under known rows");
}

/// A swept profile's line names each required event the status lists
/// under `rare` with its count of reaching passes, behind the count of the
/// events no pass reached, and the root's verdict keys stay none.
#[test]
fn a_profile_s_line_names_each_rare_required_event_with_its_reaching_passes() {
    let case = Case::new();
    let reach = |runs| EventReach {
        runs,
        total: 2 * runs,
    };
    let mut swarm = live(640, 640);
    swarm.covered = 640;
    swarm.reached = crate::protocol::COVERAGE
        .into_iter()
        .map(|event| (event.into(), reach(640)))
        .collect();
    swarm.reached.insert("invalidated".into(), reach(47));
    swarm.reached.insert("cross".into(), reach(3));
    let summary = summary(&printed(&case, json!({}), &[("cluster-swarm", swarm)]));
    assert_eq!(summary[1], "verdict keys: none");
    assert_line(
        &summary,
        "profile cluster-swarm: 640 runs, 640 pass, 0 uncredited, 0 suspects; 640 covered passes, \
         0 events unreached, 2 required events rare: cross in 3, invalidated in 47; no crash \
         window counted",
    );
}

#[test]
fn uncredited_rules_are_summed_over_profiles_and_ordered_by_runs() {
    let case = Case::new();
    let limited = |runs: u64, rule: &str| {
        let mut totals = live(runs, 0);
        totals.uncredited.insert(rule.into(), runs);
        totals
    };
    let profiles = [
        ("cluster-swarm", limited(4, "inconclusive: limit turns")),
        ("cluster-broad", limited(5, "inconclusive: limit same_time")),
        ("cluster-long", limited(3, "inconclusive: limit turns")),
    ];
    let summary = summary(&printed(&case, json!({}), &profiles));
    let at = summary
        .iter()
        .position(|line| line == "uncredited: 12 runs under 2 rules")
        .expect("the uncredited line");
    assert_eq!(
        summary[at + 1],
        "uncredited rule: runs 7, profiles 2: inconclusive: limit turns"
    );
    assert_eq!(
        summary[at + 2],
        "uncredited rule: runs 5, profiles 1: inconclusive: limit same_time"
    );
}

#[test]
fn a_listed_unlisted_text_is_counted_by_scope() {
    let case = Case::new();
    let mut status = printed(&case, json!({}), &[("upload", live(5, 5))]);
    status["unlisted_uncaught"] = json!({"boundary": ["one", "two"], "world": ["three"]});
    assert_line(
        &summary(&status),
        "unlisted uncaught texts: boundary 2, world 1",
    );
}

#[test]
fn a_status_without_a_member_a_line_reads_is_held() {
    let case = Case::new();
    let status = printed(&case, json!({}), &[("upload", live(5, 5))]);
    for path in [
        &["histories"][..],
        &["controls", "caught"],
        &["profiles"],
        &["new_suspects"],
        &["rules", "scopes"],
        &["campaign"],
    ] {
        let mut cut = status.clone();
        let (last, parents) = path.split_last().unwrap();
        let mut holder = &mut cut;
        for key in parents {
            holder = &mut holder[*key];
        }
        holder.as_object_mut().unwrap().remove(*last);
        let held = lines(&cut);
        assert!(
            matches!(&held, Err(Error::Held(reason)) if reason.contains(&path.join("."))),
            "{path:?}: {held:?}"
        );
    }
    let mut misshapen = status.clone();
    misshapen["profiles"]["upload"]["runs"] = json!("five");
    assert!(matches!(lines(&misshapen), Err(Error::Held(_))));
    let mut scalar = status;
    scalar["unlisted_uncaught"] = json!(3);
    assert!(matches!(lines(&scalar), Err(Error::Held(_))));
}

#[test]
fn the_verdict_keys_are_the_keys_carries_verdict_tests() {
    let source = include_str!("../seeds.rs");
    let head = "fn carries_verdict(status: &Value) -> bool {";
    let at = source.find(head).expect("the function stands") + head.len();
    let body = &source[at..];
    let open = body.find('[').expect("an array opens");
    let close = body.find(']').expect("the array closes");
    let quoted: Vec<&str> = body[open + 1..close]
        .split('"')
        .skip(1)
        .step_by(2)
        .collect();
    assert_eq!(quoted, VERDICTS);
    for key in VERDICTS {
        assert!(carries_verdict(&json!({ key: true })), "{key}");
    }
    assert!(!carries_verdict(&json!({"profiles": {}})));
}

#[test]
fn a_control_character_in_a_name_or_a_rule_text_stays_on_its_line() {
    let case = Case::new();
    let mut limited = live(4, 0);
    limited
        .uncredited
        .insert("inconclusive: one\nverdict keys: none\u{1b}[2J".into(), 4);
    let status = printed(&case, json!({}), &[("up\rload", limited)]);
    let summary = summary(&status);
    assert_line(
        &summary,
        "uncredited rule: runs 4, profiles 1: inconclusive: one\\nverdict keys: none\\u{1b}[2J",
    );
    assert_eq!(
        summary
            .iter()
            .filter(|line| line.starts_with("verdict keys:"))
            .count(),
        1,
        "{summary:#?}"
    );
    assert!(
        summary
            .iter()
            .any(|line| line.starts_with("profile up\\rload: 4 runs")),
        "{summary:#?}"
    );
    assert!(!summary.concat().contains(char::is_control), "{summary:#?}");
}

#[test]
fn a_recorded_catalog_with_no_gap_reads_zero_and_a_root_with_none_reads_not_judged() {
    let case = Case::new();
    let progress = json!({
        "build": "b".repeat(64),
        "campaign": "host",
        "counts": {},
        "archive": "kept",
        "profiles": {"upload": live(5, 5)},
        "elapsed_ms": 7000,
        "rules": [["boundary", "a slot word is malformed"]],
    });
    let bytes = serde_json::to_vec(&progress).unwrap();
    crate::store::replace_host(&case.root.join("sweep.json"), &bytes).unwrap();
    let recorded = summary(&status(&case.root).unwrap().unwrap());
    assert_line(&recorded, "rule texts caught by scope: boundary 0 of 1");
    assert_line(&recorded, "unlisted uncaught texts: 0");

    let bare = summary(&printed(&case, json!({}), &[("upload", live(5, 5))]));
    assert_line(
        &bare,
        "rule texts caught by scope: no rule catalog recorded",
    );
    assert_line(
        &bare,
        "unlisted uncaught texts: not judged, the root records no rule catalog",
    );
    let waiting = [("upload", live(5, 5)), ("h", history(0, 0))];
    assert_line(
        &summary(&printed(&case, json!({}), &waiting)),
        "unlisted uncaught texts: not judged, 1 histories have no run under pass or caught and 0 profiles carry no history mark",
    );
}
