//! The comparison cases report campaigns with a contrast through the support's [`Comparison`] and
//! [`run_report`], and check the receipt's comparison section, its bounds, its pilot floor and its
//! two derived controls.

use std::collections::BTreeSet;

use crate::json::{Object, Value};
use crate::measurement_frame::binding::tests::COMMIT;
use crate::measurement_frame::edits_support::string as text;
use crate::measurement_frame::measure_support::{noise, regressing, scored};
use crate::measurement_frame::numbers_support::fewest;
use crate::measurement_frame::power_support::brute_floor;
use crate::measurement_frame::records::{RecordKind, Records};
use crate::measurement_frame::records_support::{build, committed, object};
use crate::measurement_frame::report::comparison_support::{
    AA_DERIVED, BASE, Comparison, DRIFT_DERIVED, HORIZON, IDLE, PATCH, READ, TARGET, WARM,
    assert_withheld, campaign_id_of, deciding, entry, parsed, passing_gate, run_report,
    scored_campaign, words_of,
};
use crate::measurement_frame::report_support::{
    Seams, at, at_mut, integer as whole, manifest, supported, word,
};
use crate::measurement_frame::test_support::{items, members};
use crate::measurement_frame::verdict::bound_verdict_by;
use crate::measurement_frame::vocabulary::{
    COLD, F, H, MAX_CELLS, PASS, REGRESSION, RETAINED, TAIL, UNDECIDED, WARM_ONLY,
};
use crate::measurement_frame::{
    DECLARED, RESERVATION, block_contrast, bound_verdict, level, member_keys, outcome, stdev,
    tolerance_of,
};
use crate::python::{equal, repr, round};
use crate::text::Text;

type BoundsEdit<'a> = &'a dyn Fn(&mut Value);

fn string(value: &Value) -> String {
    text(value).to_string()
}

fn strings(value: &Value) -> Vec<String> {
    items(value).iter().map(string).collect()
}

fn holds(found: &[String], sentence: &str) {
    assert!(
        found.iter().any(|reason| reason == sentence),
        "{sentence:?} stands in {found:?}"
    );
}

fn float(value: &Value) -> f64 {
    match value {
        Value::Float(x) => *x,
        other => panic!("a float, not {other:?}"),
    }
}

fn almost(first: f64, second: f64) {
    let rounded = round(&Value::Float((first - second).abs()), 7);
    assert!(
        first == second || rounded == Some(Value::Float(0.0)),
        "{first} is almost {second}"
    );
}

fn same(found: &Value, expected: &Value) {
    assert!(equal(found, expected), "{found:?} == {expected:?}");
}

fn number(
    value: impl Fn(&str, char, usize, usize) -> f64,
) -> impl Fn(&str, char, usize, usize) -> Value {
    move |set, arm, i, slot| Value::Float(value(set, arm, i, slot))
}

fn list_mut(value: &mut Value) -> &mut Vec<Value> {
    match value {
        Value::Array(items) => items,
        other => panic!("a list, not {other:?}"),
    }
}

fn set<S: ToString>(names: impl IntoIterator<Item = S>) -> BTreeSet<String> {
    names.into_iter().map(|name| name.to_string()).collect()
}

fn listed(names: &[&str]) -> String {
    repr(&Value::Array(names.iter().map(|name| word(name)).collect()))
}

fn warm_idle() -> String {
    format!("{WARM}/{IDLE}")
}

fn key(member: &str) -> String {
    format!("{WARM}/{IDLE}/{member}")
}

fn section(receipt: &Value) -> &Value {
    at(receipt, "comparison")
}

fn ticket(receipt: &Value) -> &Value {
    at(section(receipt), "ticket")
}

fn verdict_of(ticket: &Value, member: &str) -> String {
    string(at(at(ticket, "members"), member))
}

fn rto_of(section: &Value) -> &Value {
    entry(section, "rto", WARM, IDLE)
}

fn scored_default(
    value: &dyn Fn(&str, char, usize, usize) -> Value,
) -> (Comparison, Records, Value) {
    scored_campaign(value, None, &[&warm_idle()])
}

fn block_mut(campaign: &mut Comparison, index: usize) -> &mut Value {
    &mut list_mut(at_mut(&mut campaign.value, "blocks"))[index]
}

fn flip(campaign: &mut Comparison, index: usize) -> (String, &'static str) {
    let seeded = string(at(block(campaign, index), "order"));
    let flipped = match seeded.as_str() {
        "ABBA" => "BAAB",
        "BAAB" => "ABBA",
        other => panic!("a seeded order of ABBA or BAAB, not {other}"),
    };
    object(block_mut(campaign, index)).insert("order", word(flipped));
    (seeded, flipped)
}

fn indexes(campaign: &Comparison, set: &str) -> Vec<usize> {
    items(at(&campaign.value, "blocks"))
        .iter()
        .enumerate()
        .filter(|(_, block)| *at(block, "set") == word(set))
        .map(|(index, _)| index)
        .collect()
}

fn block(campaign: &Comparison, index: usize) -> &Value {
    &items(at(&campaign.value, "blocks"))[index]
}

fn position(block: &Value, index: usize) -> &Value {
    &items(at(block, "positions"))[index]
}

fn position_mut(block: &mut Value, index: usize) -> &mut Value {
    &mut list_mut(at_mut(block, "positions"))[index]
}

fn host_mut(campaign: &mut Comparison, index: usize) -> &mut Object {
    object(&mut list_mut(at_mut(&mut campaign.value, "hosts"))[index])
}

fn tail_of(records: &Records) -> f64 {
    let (_, tail, _) = level(
        records.get(RecordKind::Statistics).document(),
        records.get(RecordKind::Policy).document(),
    )
    .expect("the level reads");
    tail
}

const TAIL_UNBOUNDED: &str = "no judge on this revision bounds the request tail between the \
                              baseline and the candidate, the hit gate bounding hit latency alone";

#[test]
fn every_block_member_passes_yet_the_ticket_waits_on_the_request_tail_and_its_unjudged_controls() {
    let (mut campaign, records, log) = scored_default(&number(noise));
    let receipt = run_report(&mut campaign, &records, &log, None);
    let section = section(&receipt);
    let calibration = at(section, "calibration");
    assert_eq!(
        (
            strings(at(section, "reasons")),
            strings(at(calibration, "reasons"))
        ),
        (Vec::new(), Vec::new())
    );
    let ticket = at(section, "ticket");
    let block_members = block_verdicts(ticket);
    assert!(
        block_members.iter().all(|verdict| **verdict == word(PASS)),
        "{block_members:?}"
    );
    assert_eq!(
        (verdict_of(ticket, H), verdict_of(ticket, TAIL)),
        (PASS.to_string(), UNDECIDED.to_string())
    );
    assert_eq!(
        (at(ticket, "verdict"), at(ticket, "merges")),
        (&word(UNDECIDED), &Value::Bool(false))
    );
    holds(&strings(at(ticket, "reasons")), TAIL_UNBOUNDED);
    holds(&strings(at(ticket, "reasons")), DECLARED);
    let rto = rto_of(section);
    same(
        at(rto, "blocks"),
        &parsed(&format!(
            r#"{{"null": {HORIZON}, "pilot": 3, "held-out": {HORIZON}}}"#
        )),
    );
    almost(float(at(rto, "tolerance")), campaign.pilot_tolerance());
    same(
        at(section, "revision"),
        &parsed(&format!(
            r#"{{"commit": "{COMMIT}", "patch_sha256": "{PATCH}"}}"#
        )),
    );
    same(
        at(section, "baseline"),
        &parsed(&format!(
            r#"{{"commit": "{BASE}", "patch_sha256": "{PATCH}"}}"#
        )),
    );
    let cited = campaign.cite(None);
    for falsy in [
        Value::Null,
        Value::Array(Vec::new()),
        Value::Object(Object::new()),
    ] {
        assert_eq!(campaign.cite(Some(&falsy)), cited, "{falsy:?}");
    }
    host_mut(&mut campaign, 1).insert("jobs", whole(17));
    let receipt = run_report(&mut campaign, &records, &log, None);
    let control = self::section(&receipt);
    holds(
        &strings(at(control, "reasons")),
        &format!("held-out block 0 of {WARM}/{IDLE} ran on h1, which is no admitted host"),
    );
    holds(
        &strings(at(at(control, "calibration"), "reasons")),
        "the calibration's start host h1 is no admitted host",
    );
}

fn block_verdicts(ticket: &Value) -> Vec<&Value> {
    let prefix = format!("{WARM}/{IDLE}/");
    let found: Vec<&Value> = members(at(ticket, "members"))
        .iter()
        .filter(|(key, _)| key.to_string().starts_with(&prefix))
        .map(|(_, verdict)| verdict)
        .collect();
    assert_eq!(found.len(), READ.len() + 2, "{ticket:?}");
    found
}

fn texts(found: &[&str]) -> Value {
    Value::Array(found.iter().map(|reason| word(reason)).collect())
}

fn bound_mut<'a>(bounds: &'a mut Value, member: &str) -> &'a mut Vec<Value> {
    list_mut(at_mut(
        at_mut(at_mut(at_mut(bounds, WARM), IDLE), member),
        "bound",
    ))
}

#[test]
fn the_bound_verdict_passes_only_when_every_member_passes_under_accepted_statistics() {
    let (mut campaign, records, log) = scored_default(&number(noise));
    let receipt = run_report(&mut campaign, &records, &log, None);
    let section = section(&receipt);
    let statistics = records.get(RecordKind::Statistics).document();
    let frame = records.get(RecordKind::Frame).document();
    let mut improved = at(section, "bounds").clone();
    bound_mut(&mut improved, "rto")[1] = Value::Float(-0.01);
    let target = parsed(&format!(
        r#"{{"class": "{WARM}", "field": "rto", "stratum": "recovery"}}"#
    ));
    let (gate, _) = passing_gate();
    let deciding = (deciding(), Vec::new());
    let with_bounds = |bounds: &Value| {
        let mut s = section.clone();
        object(&mut s).insert("bounds", bounds.clone());
        s
    };
    let read = |found: Result<Object, _>| {
        Value::Object(found.unwrap_or_else(|refusal| panic!("the verdict reads: {refusal}")))
    };
    let decided = |validity: &[&str], uncredited: &[&str], stats: &Value, bounds: &Value| {
        let (validity, uncredited) = (texts(validity), texts(uncredited));
        let s = with_bounds(bounds);
        read(bound_verdict_by(
            &s,
            &deciding,
            &validity,
            &uncredited,
            stats,
            frame,
            &target,
        ))
    };
    let passed = decided(&[], &[], statistics, &improved);
    assert_eq!(
        (
            at(&passed, "verdict"),
            at(&passed, "merges"),
            strings(at(&passed, "reasons"))
        ),
        (&word(PASS), &Value::Bool(true), Vec::new())
    );
    let verdict = |found: &Value| string(at(found, "verdict"));
    assert_eq!(
        verdict(&decided(&["a fault"], &[], statistics, &improved)),
        UNDECIDED
    );
    assert_eq!(
        verdict(&decided(&[], &["a declaration"], statistics, &improved)),
        UNDECIDED
    );
    assert_eq!(
        verdict(&decided(
            &[],
            &[],
            statistics,
            &Value::Object(Object::new())
        )),
        UNDECIDED
    );
    let unimproved = decided(&[], &[], statistics, at(section, "bounds"));
    assert_eq!(verdict(&unimproved), UNDECIDED);
    holds(
        &strings(at(&unimproved, "reasons")),
        &format!(
            "the target's rto on {WARM} holds no upper bound below zero, so the candidate shows \
             no measured improvement"
        ),
    );
    let edits: [(&str, BoundsEdit<'_>); 3] = [
        ("an empty stratum", &|b: &mut Value| {
            object(at_mut(b, WARM)).insert(IDLE, Value::Object(Object::new()));
        }),
        ("a missing member", &|b: &mut Value| {
            object(at_mut(at_mut(b, WARM), IDLE))
                .remove("goodput")
                .expect("the stratum bounds goodput");
        }),
        ("a missing level", &|b: &mut Value| {
            object(at_mut(at_mut(b, WARM), IDLE))
                .remove(&format!("{RETAINED}/50"))
                .expect("the stratum bounds the level 50");
        }),
    ];
    for (name, edit) in edits {
        let mut bounds = improved.clone();
        edit(&mut bounds);
        let found = decided(&[], &[], statistics, &bounds);
        assert_eq!(verdict(&found), UNDECIDED, "{name}");
        let incomplete = format!("{WARM}/{IDLE} holds bounds on");
        assert!(
            strings(at(&found, "reasons"))
                .iter()
                .any(|r| r.starts_with(&incomplete)),
            "{name}: {found:?}"
        );
    }
    let mut provisional = statistics.clone();
    object(at_mut(&mut provisional, "power")).insert("status", word("provisional"));
    let found = decided(&[], &[], &provisional, &improved);
    assert_eq!(verdict(&found), UNDECIDED);
    holds(
        &strings(at(&found, "reasons")),
        "alpha or power is provisional, so a passing bound is discovery, not powered confirmation",
    );
    let failing = parsed(&format!(
        r#"{{"verdict": "fail", "gate": {{"main": "{BASE}"}}}}"#
    ));
    let public = |h: &Value| {
        let s = with_bounds(&improved);
        let none = texts(&[]);
        verdict(&read(bound_verdict(
            &s, h, &none, &none, statistics, frame, &target,
        )))
    };
    assert_eq!(public(&failing), REGRESSION);
    assert_eq!(public(&gate), UNDECIDED);
}

#[test]
fn a_held_out_regression_past_the_tolerance_is_an_unacceptable_regression() {
    let (mut campaign, records, log) = scored_default(&number(regressing));
    let receipt = run_report(&mut campaign, &records, &log, None);
    let found = ticket(&receipt);
    assert_eq!(
        (at(found, "verdict"), at(found, "merges")),
        (&word(REGRESSION), &Value::Bool(false))
    );
    assert_eq!(verdict_of(found, &key("rto")), REGRESSION);
    assert_eq!(verdict_of(found, &key("goodput")), PASS);
    assert_eq!(at(&receipt, "verdict"), &word("fail"));
    let [low, _] = items(at(rto_of(section(&receipt)), "bound")) else {
        panic!("the bound is a pair");
    };
    let low = float(low);
    assert!(low > 1.4_f64.ln(), "{low}");
    let receipt = run_report(&mut campaign, &records, &log, Some(manifest()));
    assert_withheld(
        &receipt,
        "Inconclusive: platform row unsupported, so no block bound decides",
    );
    object(at_mut(&mut campaign.value, "header")).insert("device_model", Value::Null);
    let receipt = run_report(&mut campaign, &records, &log, None);
    assert_withheld(
        &receipt,
        "header device_model is undeclared for hardware evidence, so no block bound decides",
    );
}

#[test]
fn a_hit_gate_regression_alone_is_an_unacceptable_regression_under_underived_controls() {
    let (mut campaign, records, log) = scored_default(&number(noise));
    let failing = || {
        let result = parsed(&format!(
            r#"{{"verdict": "fail", "reasons": [], "gate": {{"main": "{BASE}"}}}}"#
        ));
        (result, Object::new())
    };
    let seams = Seams::default().holding(&records).pair(failing());
    let receipt = campaign
        .report(&log, &supported(), seams)
        .unwrap_or_else(|refusal| panic!("the campaign reports: {refusal}"));
    let found = ticket(&receipt);
    assert_eq!(verdict_of(found, H), REGRESSION);
    assert_eq!(
        (at(found, "verdict"), at(found, "merges")),
        (&word(REGRESSION), &Value::Bool(false))
    );
    assert_eq!(at(&receipt, "verdict"), &word("fail"));
    let block_members = block_verdicts(found);
    assert!(
        block_members.iter().all(|verdict| **verdict == word(PASS)),
        "{block_members:?}"
    );
    assert_eq!(verdict_of(found, TAIL), UNDECIDED);
    let patched = "a".repeat(64);
    object(at_mut(&mut campaign.value, "revision")).insert("patch_sha256", word(&patched));
    let campaign_id = campaign_id_of(
        &records,
        &patched,
        Some(at(&campaign.value, "baseline")),
        Some(words_of(&TARGET).each_ref()),
    );
    object(&mut campaign.value).insert("campaign", Value::String(campaign_id.clone()));
    object(at_mut(at_mut(&mut campaign.value, "safety"), "tag"))
        .insert("value", Value::String(campaign_id));
    let seams = Seams::default().holding(&records).pair(failing());
    let receipt = campaign
        .report(&log, &supported(), seams)
        .unwrap_or_else(|refusal| panic!("the campaign reports: {refusal}"));
    let found = ticket(&receipt);
    assert_eq!(
        (verdict_of(found, H), string(at(found, "verdict"))),
        (UNDECIDED.to_string(), UNDECIDED.to_string())
    );
    holds(
        &strings(at(found, "reasons")),
        "the candidate is patched and the hit gate builds only an unmodified tree, so H takes \
         no bound verdict",
    );
}

#[test]
fn a_contrast_of_a_revision_with_itself_withholds_the_regression() {
    let one_build = "the baseline is the campaign's own revision, so both arms run one build and \
                     no bound is a revision effect";
    let (records, log) = scored(None, &[&warm_idle()]);
    let mut campaign = Comparison::with(&records, "revision", COMMIT, PATCH, Some(&TARGET));
    campaign.full(&number(regressing), WARM);
    campaign.cite(None);
    let receipt = run_report(&mut campaign, &records, &log, None);
    assert_eq!(strings(at(section(&receipt), "reasons")), [one_build]);
    assert_withheld(&receipt, one_build);
    assert_eq!(at(&receipt, "verdict"), &word("inconclusive"));
    let mut patched =
        Comparison::with(&records, "revision", COMMIT, &"a".repeat(64), Some(&TARGET));
    patched.full(&number(regressing), WARM);
    patched.cite(None);
    let receipt = run_report(&mut patched, &records, &log, None);
    let found = section(&receipt);
    assert_eq!(
        (
            strings(at(found, "reasons")),
            string(at(at(found, "ticket"), "verdict"))
        ),
        (Vec::<String>::new(), REGRESSION.to_string())
    );
}

#[test]
fn the_committed_owner_inputs_leave_every_bound_unscored() {
    let (records, log) = committed();
    let mut campaign = Comparison::new(records);
    campaign.full(&number(regressing), WARM);
    let receipt = run_report(&mut campaign, records, log, None);
    let found = section(&receipt);
    let rto = strings(at(rto_of(found), "reasons"));
    holds(
        &rto,
        "the statistics version declares no horizon block count",
    );
    holds(
        &rto,
        "the statistics version declares no comparison strata, so the per-tail level has no \
         fixed family",
    );
    holds(
        &rto,
        "the policy declares no smallest effect for rto, so its bound is unscored",
    );
    assert_eq!(at(rto_of(found), "tolerance"), &Value::Null);
    holds(
        &strings(at(entry(found, F, WARM, IDLE), "reasons")),
        "the policy declares no F percentile, so fill_latency's measured value is undefined",
    );
    holds(
        &strings(at(
            entry(found, "sustained_fill_readiness", WARM, IDLE),
            "reasons",
        )),
        "the policy declares no readiness fill_band, so sustained fill readiness is undefined",
    );
    let verdicts = members(at(at(found, "ticket"), "members"));
    let others: Vec<&Value> = verdicts
        .iter()
        .filter(|(key, _)| *key != H)
        .map(|(_, verdict)| verdict)
        .collect();
    assert!(!others.is_empty());
    assert!(
        others.iter().all(|verdict| **verdict == word(UNDECIDED)),
        "{others:?}"
    );
    assert_eq!(verdicts.get(H), Some(&word(PASS)));
    assert_eq!(verdicts.get(TAIL), Some(&word(UNDECIDED)));
    let block_members = block_verdicts(at(found, "ticket"));
    assert!(
        block_members
            .iter()
            .all(|verdict| **verdict == word(UNDECIDED)),
        "{block_members:?}"
    );
    assert_eq!(at(at(found, "ticket"), "verdict"), &word(UNDECIDED));
    holds(
        &strings(at(found, "reasons")),
        "the policy names no campaign authority, so no budget or host-hour limit approves the \
         campaign",
    );
    holds(
        &strings(at(at(found, "calibration"), "reasons")),
        RESERVATION,
    );
    holds(
        &strings(at(&receipt, "reasons")),
        "control calibration-drift is unreached: the statistics version declares no drift band",
    );
    assert_eq!(at(&receipt, "verdict"), &word("inconclusive"));
    let effect = |p: &mut Value| {
        let rto = at_mut(at_mut(p, "outcomes"), "rto");
        object(rto).insert("smallest_effect", Value::Float(10.0));
    };
    let (records, log) = build(None, None, Some(&effect), true);
    let mut campaign = Comparison::new(&records);
    campaign.full(&number(regressing), WARM);
    let receipt = run_report(&mut campaign, &records, &log, None);
    let rto = rto_of(section(&receipt));
    let tolerance = float(at(rto, "tolerance"));
    assert!(tolerance.is_finite() && tolerance > 0.0, "{rto:?}");
    holds(
        &strings(at(rto, "reasons")),
        "the statistics version declares no horizon block count",
    );
}

#[test]
fn blocks_take_the_seeded_order_and_a_reordered_incomplete_or_repeated_block_is_missing() {
    let (mut campaign, records, log) = scored_default(&number(noise));
    let held = indexes(&campaign, "held-out");
    let pilot = indexes(&campaign, "pilot");
    let (seeded, flipped) = flip(&mut campaign, held[0]);
    list_mut(at_mut(block_mut(&mut campaign, held[1]), "positions"))
        .pop()
        .expect("the block holds a position");
    let run = at(position(block(&campaign, held[3]), 0), "run").clone();
    object(position_mut(block_mut(&mut campaign, held[2]), 0)).insert("run", run);
    object(block_mut(&mut campaign, held[4])).insert("hosts", texts(&["h9"]));
    let evidence = at_mut(
        position_mut(block_mut(&mut campaign, held[5]), 1),
        "evidence",
    );
    object(evidence).insert("sha256", word(&"0".repeat(64)));
    let outcomes = at_mut(
        position_mut(block_mut(&mut campaign, held[6]), 0),
        "outcomes",
    );
    object(outcomes).insert(H, whole(700));
    let shared = at(position(block(&campaign, pilot[0]), 0), "evidence").clone();
    object(position_mut(block_mut(&mut campaign, held[7]), 0)).insert("evidence", shared);
    let receipt = run_report(&mut campaign, &records, &log, None);
    let found = section(&receipt);
    let reasons = strings(at(found, "reasons"));
    let name = format!("of {WARM}/{IDLE}");
    let mut faults = vec![
        format!("held-out block 0 {name} runs {flipped}, not its seeded order {seeded}"),
        format!(
            "held-out block 1 {name} is incomplete: its positions are not one run per slot of its \
             order"
        ),
    ];
    let repeated = string(at(position(block(&campaign, held[2]), 0), "run"));
    for i in [2, 3] {
        faults.push(format!(
            "held-out block {i} {name} carries run {repeated}, which another position also \
             names; a stopped run is missing, never retried"
        ));
    }
    faults.push(format!(
        "held-out block 4 {name} ran on h9, which is no admitted host"
    ));
    let altered = format!("held-out block 5 {name} run");
    let digest_fault = reasons
        .iter()
        .find(|r| r.starts_with(&altered) && r.contains("is not the file its SHA-256 names"))
        .unwrap_or_else(|| panic!("a digest fault of block 5 stands in {reasons:?}"))
        .clone();
    let held_run = string(at(position(block(&campaign, held[7]), 0), "run"));
    let pilot_run = string(at(position(block(&campaign, pilot[0]), 0), "run"));
    for block in [
        format!("held-out block 7 {name} run {held_run}"),
        format!("pilot block 0 {name} run {pilot_run}"),
    ] {
        faults.push(format!(
            "{block} names evidence another position also names"
        ));
    }
    faults.push(format!(
        "block positions name {}, which no block contrast reads",
        listed(&["hit_latency"])
    ));
    for fault in &faults {
        holds(&reasons, fault);
    }
    let rto = rto_of(found);
    assert_eq!(
        (
            at(at(rto, "blocks"), "held-out"),
            at(at(rto, "blocks"), "pilot")
        ),
        (&whole(u64::from(HORIZON - 7)), &whole(2))
    );
    holds(
        &strings(at(rto, "reasons")),
        &format!(
            "{} of the fixed horizon's {HORIZON} held-out blocks hold a usable value",
            HORIZON - 7
        ),
    );
    assert_eq!(at(at(found, "ticket"), "verdict"), &word(UNDECIDED));
    let validity = strings(at(at(found, "ticket"), "reasons"));
    for fault in faults.iter().chain([&digest_fault]) {
        holds(&validity, fault);
    }
    let (mut campaign, records, log) = scored_default(&number(regressing));
    let receipt = run_report(&mut campaign, &records, &log, None);
    assert_eq!(at(ticket(&receipt), "verdict"), &word(REGRESSION));
    let stray = indexes(&campaign, "held-out")[6];
    let outcomes = at_mut(position_mut(block_mut(&mut campaign, stray), 0), "outcomes");
    object(outcomes).insert(H, whole(700));
    let receipt = run_report(&mut campaign, &records, &log, None);
    assert_withheld(
        &receipt,
        &format!(
            "block positions name {}, which no block contrast reads",
            listed(&["hit_latency"])
        ),
    );
}

#[test]
fn a_declared_host_that_fails_admission_leaves_its_blocks_missing() {
    let (mut campaign, records, log) = scored_default(&number(noise));
    host_mut(&mut campaign, 1).insert("jobs", whole(17));
    let receipt = run_report(&mut campaign, &records, &log, None);
    let found = section(&receipt);
    holds(
        &strings(at(found, "reasons")),
        &format!("held-out block 0 of {WARM}/{IDLE} ran on h1, which is no admitted host"),
    );
    holds(
        &strings(at(at(found, "calibration"), "reasons")),
        "the calibration's start host h1 is no admitted host",
    );
    assert_eq!(at(at(rto_of(found), "blocks"), "held-out"), &whole(0));
    holds(
        &strings(at(at(found, "ticket"), "reasons")),
        &format!("held-out block 0 of {WARM}/{IDLE} ran on h1, which is no admitted host"),
    );
}

fn set_hosts(campaign: &mut Comparison, hosts: impl Fn(&str) -> Option<[&'static str; 2]>) {
    for index in 0..items(at(&campaign.value, "blocks")).len() {
        let block = block_mut(campaign, index);
        if let Some(pair) = hosts(&string(at(block, "set"))) {
            object(block).insert("hosts", texts(&pair));
        }
    }
}

#[test]
fn blocks_of_one_class_and_posture_on_two_host_sets_decide_nothing() {
    let (mut campaign, records, log) = scored_default(&number(regressing));
    let h2 = campaign.host("h2", false, None, &[]);
    list_mut(at_mut(&mut campaign.value, "hosts")).push(h2);
    list_mut(at_mut(at_mut(&mut campaign.value, "safety"), "standing")).push(word("i-h2"));
    set_hosts(&mut campaign, |set| {
        (set == "held-out").then_some(["h2", "h1"])
    });
    let receipt = run_report(&mut campaign, &records, &log, None);
    holds(
        &strings(at(rto_of(section(&receipt)), "reasons")),
        &format!("{WARM}/{IDLE}'s blocks run on 2 host sets, so its bounds would pool host strata"),
    );
    assert_eq!(at(ticket(&receipt), "verdict"), &word(UNDECIDED));
    set_hosts(&mut campaign, |set| {
        Some(if set == "pilot" {
            ["h2", "h1"]
        } else {
            ["h1", "h2"]
        })
    });
    let receipt = run_report(&mut campaign, &records, &log, None);
    assert_eq!(at(ticket(&receipt), "verdict"), &word(REGRESSION));
}

#[test]
fn each_posture_takes_its_own_seeded_blocks_and_bounds() {
    let scan = format!("{WARM}/scan");
    let (records, log) = scored(None, &[&warm_idle(), &scan]);
    let mut campaign = Comparison::new(&records);
    campaign.full(&number(noise), WARM);
    for (kind, n) in [("null", HORIZON), ("pilot", 3), ("held-out", HORIZON)] {
        campaign.blocks(kind, n, &number(regressing), WARM, "scan");
    }
    let receipt = run_report(&mut campaign, &records, &log, None);
    let found = section(&receipt);
    assert_eq!(strings(at(found, "reasons")), Vec::<String>::new());
    let mut postures: Vec<String> = members(at(at(found, "bounds"), WARM))
        .iter()
        .map(|(posture, _)| posture.to_string())
        .collect();
    postures.sort();
    assert_eq!(postures, ["idle", "scan"]);
    assert_eq!(
        verdict_of(at(found, "ticket"), &format!("{scan}/rto")),
        REGRESSION
    );
    assert_eq!(verdict_of(at(found, "ticket"), &key("rto")), PASS);
    let tail = tail_of(&records);
    assert_eq!(at(rto_of(found), "floor"), &whole(fewest(tail / 2.0)));
    let first = indexes(&campaign, "held-out")
        .into_iter()
        .find(|&index| *at(block(&campaign, index), "posture") == word("scan"))
        .expect("a held-out block of scan");
    let (seeded, flipped) = flip(&mut campaign, first);
    let receipt = run_report(&mut campaign, &records, &log, None);
    let reordered =
        format!("held-out block 0 of {scan} runs {flipped}, not its seeded order {seeded}");
    holds(&strings(at(section(&receipt), "reasons")), &reordered);
    holds(&strings(at(ticket(&receipt), "reasons")), &reordered);
}

#[test]
fn the_fixed_horizon_admits_no_extension_and_the_pilot_floor_can_exceed_it() {
    let (records, log) = scored(None, &[&warm_idle()]);
    let mut campaign = Comparison::new(&records);
    campaign.full(&number(noise), WARM);
    campaign.blocks("held-out", 1, &number(noise), "same-host-restart", IDLE);
    let receipt = run_report(&mut campaign, &records, &log, None);
    holds(
        &strings(at(
            entry(section(&receipt), "rto", "same-host-restart", IDLE),
            "reasons",
        )),
        &format!(
            "same-host-restart/{IDLE} holds 1 held-out blocks, not the fixed horizon's {HORIZON}"
        ),
    );
    let mut campaign = Comparison::with(&records, "revision", BASE, PATCH, Some(&TARGET));
    campaign.full(&number(regressing), WARM);
    campaign.blocks("held-out", 1, &number(regressing), WARM, IDLE);
    campaign.cite(None);
    let receipt = run_report(&mut campaign, &records, &log, None);
    let found = section(&receipt);
    holds(
        &strings(at(rto_of(found), "reasons")),
        &format!(
            "{WARM}/{IDLE} holds {} held-out blocks, not the fixed horizon's {HORIZON}",
            HORIZON + 1
        ),
    );
    assert_eq!(verdict_of(at(found, "ticket"), &key("rto")), UNDECIDED);
    let spread = |kind: &str, arm: char, i: usize, slot: usize| {
        let widened = if kind == "pilot" && arm == 'B' {
            0.3 * (slot + i) as f64
        } else {
            0.0
        };
        noise(kind, arm, i, slot) * (1.0 + widened)
    };
    let (mut campaign, records, log) = scored_default(&number(spread));
    let receipt = run_report(&mut campaign, &records, &log, None);
    let found = section(&receipt);
    let rto = rto_of(found);
    let mut pilot = Vec::new();
    for index in indexes(&campaign, "pilot") {
        let block = &items(at(&campaign.value, "blocks"))[index];
        let ((low, _), _, _) = block_contrast(block, &Text::from("rto"), None, &word("lower"))
            .expect("the pilot contrast reads")
            .expect("the pilot block holds an rto contrast");
        pilot.push(low);
    }
    let tolerance = campaign.pilot_tolerance();
    let tail = tail_of(&records);
    let s = stdev(&pilot).expect("the pilot's deviation reads");
    let floor = brute_floor(tail, 0.9, s, tolerance);
    assert!(floor.unwrap_or(0) > u64::from(HORIZON), "{floor:?}");
    let floor = floor.expect("a floor past the horizon");
    assert_eq!(at(rto, "floor"), &whole(floor));
    almost(float(at(rto, "tolerance")), tolerance);
    holds(
        &strings(at(rto, "reasons")),
        &format!("the fixed horizon of {HORIZON} blocks is under the pilot floor of {floor}"),
    );
    assert_eq!(verdict_of(at(found, "ticket"), &key("rto")), UNDECIDED);
}

#[test]
fn the_tolerance_follows_the_member_direction_and_refuses_no_finite_value() {
    let of = |effect: f64, center: f64, direction: &str| {
        tolerance_of(&Value::Float(effect), center, &word(direction)).expect("the tolerance reads")
    };
    almost(
        of(10.0, 100.0, "higher").expect("a tolerance"),
        0.1053605156578263,
    );
    almost(of(10.0, 100.0, "lower").expect("a tolerance"), 1.1_f64.ln());
    for (effect, center, direction) in [
        (100.0, 100.0, "higher"),
        (150.0, 100.0, "higher"),
        (1e-320, 1e308, "lower"),
        (10.0, 5e-324, "lower"),
    ] {
        assert_eq!(of(effect, center, direction), None, "{effect} {center}");
    }
    let subnormal = of(1e-320, 1.0, "lower").expect("a tolerance at center 1");
    assert!(subnormal.is_finite() && subnormal > 0.0, "{subnormal}");
    let tiny = |p: &mut Value| {
        let rto = at_mut(at_mut(p, "outcomes"), "rto");
        object(rto).insert("smallest_effect", Value::Float(1e-300));
    };
    let (mut campaign, records, log) =
        scored_campaign(&number(noise), Some(&tiny), &[&warm_idle()]);
    let receipt = run_report(&mut campaign, &records, &log, None);
    let rto = rto_of(section(&receipt));
    assert!(float(at(rto, "tolerance")) > 0.0);
    assert_eq!(at(rto, "floor"), &Value::Null);
    holds(
        &strings(at(rto, "reasons")),
        &format!("no horizon up to {MAX_CELLS} blocks reaches the power"),
    );
    let large = |p: &mut Value| {
        let goodput = at_mut(at_mut(p, "outcomes"), "goodput");
        object(goodput).insert("smallest_effect", Value::Float(500.0));
    };
    let (mut campaign, records, log) =
        scored_campaign(&number(noise), Some(&large), &[&warm_idle()]);
    let receipt = run_report(&mut campaign, &records, &log, None);
    let goodput = entry(section(&receipt), "goodput", WARM, IDLE);
    assert_eq!(at(goodput, "tolerance"), &Value::Null);
    let (mut campaign, records, log) = scored_default(&number(noise));
    let control = run_report(&mut campaign, &records, &log, None);
    let sized = at(entry(section(&control), "goodput", WARM, IDLE), "tolerance");
    assert!(float(sized).is_finite() && float(sized) > 0.0, "{sized:?}");
    let floor = at(rto_of(section(&control)), "floor");
    assert_eq!(floor, &whole(fewest(tail_of(&records))));
    assert!(
        strings(at(goodput, "reasons"))
            .iter()
            .any(|r| r.starts_with("the smallest effect 500.0 makes no finite positive tolerance")),
        "{goodput:?}"
    );
}

#[test]
fn the_split_level_sets_each_level_its_own_floor_and_the_strata_share_the_family() {
    let (mut campaign, records, log) = scored_default(&number(noise));
    let receipt = run_report(&mut campaign, &records, &log, None);
    let found = section(&receipt);
    let tail = tail_of(&records);
    assert_eq!(at(rto_of(found), "floor"), &whole(9));
    for level in [50, 90, 99] {
        let member = format!("{RETAINED}/{level}");
        assert_eq!(
            at(entry(found, &member, WARM, IDLE), "floor"),
            &whole(11),
            "{member}"
        );
    }
    assert_eq!(fewest(tail), 9);
    campaign.blocks("pilot", 3, &number(noise), "same-host-restart", IDLE);
    let receipt = run_report(&mut campaign, &records, &log, None);
    let found = section(&receipt);
    assert_eq!(at(rto_of(found), "floor"), &whole(9));
    let restart = format!("same-host-restart/{IDLE}");
    holds(
        &strings(at(rto_of(found), "reasons")),
        &format!(
            "the campaign's strata {} are not the declared comparison strata {}",
            listed(&[&restart, &warm_idle()]),
            listed(&[&warm_idle()])
        ),
    );
    assert_eq!(at(at(found, "ticket"), "verdict"), &word(UNDECIDED));
    let scan = format!("{WARM}/scan");
    let (mut campaign, records, log) =
        scored_campaign(&number(regressing), None, &[&warm_idle(), &scan]);
    let receipt = run_report(&mut campaign, &records, &log, None);
    let found = section(&receipt);
    assert_eq!(at(rto_of(found), "floor"), &whole(fewest(tail / 2.0)));
    holds(
        &strings(at(rto_of(found), "reasons")),
        &format!(
            "the campaign's strata {} are not the declared comparison strata {}",
            listed(&[&warm_idle()]),
            listed(&[&warm_idle(), &scan])
        ),
    );
    assert_eq!(verdict_of(at(found, "ticket"), &key("rto")), UNDECIDED);
    assert_eq!(at(at(found, "ticket"), "verdict"), &word(UNDECIDED));
}

fn censored(value: f64) -> Value {
    let mut censored = Object::new();
    censored.insert("censored", Value::Float(value));
    Value::Object(censored)
}

fn upper_only(section: &Value, verdict: &str) {
    let bound = items(at(rto_of(section), "bound"));
    assert!(
        matches!(bound, [Value::Null, Value::Float(high)] if high.is_finite()),
        "{bound:?}"
    );
    assert_eq!(verdict_of(at(section, "ticket"), &key("rto")), verdict);
}

#[test]
fn censored_values_keep_their_side_through_the_verdict_and_the_pilot() {
    let timeouts = |kind: &str, arm: char, i: usize, slot: usize| {
        let value = regressing(kind, arm, i, slot);
        if kind == "held-out" && arm == 'B' && i < 6 {
            censored(value)
        } else {
            Value::Float(value)
        }
    };
    let (mut campaign, records, log) = scored_default(&timeouts);
    let receipt = run_report(&mut campaign, &records, &log, None);
    let found = section(&receipt);
    assert_eq!(items(at(rto_of(found), "bound"))[1], Value::Null);
    assert_eq!(verdict_of(at(found, "ticket"), &key("rto")), REGRESSION);
    let slow_baseline = |kind: &str, arm: char, i: usize, slot: usize| {
        let value = noise(kind, arm, i, slot);
        if kind == "held-out" && arm == 'A' {
            censored(value)
        } else {
            Value::Float(value)
        }
    };
    let (mut campaign, records, log) = scored_default(&slow_baseline);
    let receipt = run_report(&mut campaign, &records, &log, None);
    let found = section(&receipt);
    assert_eq!(items(at(rto_of(found), "bound"))[0], Value::Null);
    assert_ne!(verdict_of(at(found, "ticket"), &key("rto")), REGRESSION);
    upper_only(found, PASS);
    let censored_pilot = |kind: &str, arm: char, i: usize, slot: usize| {
        let value = noise(kind, arm, i, slot);
        if kind == "pilot" && arm == 'A' && slot == 0 {
            censored(value * 60.0)
        } else {
            Value::Float(value)
        }
    };
    let (mut campaign, records, log) = scored_default(&censored_pilot);
    let receipt = run_report(&mut campaign, &records, &log, None);
    let rto = rto_of(section(&receipt));
    assert_eq!(
        (at(rto, "tolerance"), at(rto, "floor")),
        (&Value::Null, &Value::Null)
    );
    holds(
        &strings(at(rto, "reasons")),
        "a censored pilot value leaves the tolerance and the floor unsized",
    );
    let censored_at = |kind: &str, arm: char, i: usize, slot: usize| {
        let value = noise(kind, arm, i, slot);
        if kind == "pilot" && arm == 'A' && slot == 0 {
            censored(value)
        } else {
            Value::Float(value)
        }
    };
    let (mut campaign, records, log) = scored_default(&censored_at);
    let receipt = run_report(&mut campaign, &records, &log, None);
    let rto = rto_of(section(&receipt));
    assert_eq!(
        (at(rto, "tolerance"), at(rto, "floor")),
        (&Value::Null, &Value::Null)
    );
    let (mut campaign, records, log) = scored_default(&number(noise));
    let receipt = run_report(&mut campaign, &records, &log, None);
    let rto = rto_of(section(&receipt));
    assert!(
        matches!(items(at(rto, "bound"))[0], Value::Float(_)),
        "{rto:?}"
    );
    assert!(matches!(at(rto, "tolerance"), Value::Float(_)), "{rto:?}");
    assert!(matches!(at(rto, "floor"), Value::Integer(_)), "{rto:?}");
    let slow_candidate_baseline = |kind: &str, arm: char, i: usize, slot: usize| {
        let value = regressing(kind, arm, i, slot);
        if kind == "held-out" && arm == 'A' {
            censored(value)
        } else {
            Value::Float(value)
        }
    };
    let (mut campaign, records, log) = scored_default(&slow_candidate_baseline);
    let receipt = run_report(&mut campaign, &records, &log, None);
    let found = section(&receipt);
    assert_eq!(items(at(rto_of(found), "bound"))[0], Value::Null);
    assert_ne!(verdict_of(at(found, "ticket"), &key("rto")), REGRESSION);
    upper_only(found, UNDECIDED);
    let (mut campaign, records, log) = scored_default(&number(regressing));
    let receipt = run_report(&mut campaign, &records, &log, None);
    let found = section(&receipt);
    let bound = items(at(rto_of(found), "bound"));
    assert!(
        matches!(bound, [Value::Float(_), Value::Float(_)]),
        "{bound:?}"
    );
    assert_eq!(verdict_of(at(found, "ticket"), &key("rto")), REGRESSION);
}

fn control_aa(receipt: &Value) -> String {
    let found: Vec<String> = strings(at(receipt, "reasons"))
        .into_iter()
        .filter(|reason| reason.starts_with("control aa"))
        .collect();
    let [reason] = &found[..] else {
        panic!("one reason names control aa, not {found:?}");
    };
    reason.clone()
}

fn prefix(names: &[&str]) -> String {
    let mut written = listed(names);
    written.pop();
    written
}

#[test]
fn the_aa_control_is_derived_from_the_null_blocks() {
    let (mut campaign, records, log) = scored_default(&number(noise));
    let receipt = run_report(&mut campaign, &records, &log, None);
    holds(
        &strings(at(at(&receipt, "ranking"), "withheld")),
        AA_DERIVED,
    );
    let biased = |kind: &str, arm: char, i: usize, slot: usize| {
        let bias = if kind == "null" && arm == 'B' {
            1.2
        } else {
            1.0
        };
        regressing(kind, arm, i, slot) * bias
    };
    let (mut campaign, records, log) = scored_default(&number(biased));
    let receipt = run_report(&mut campaign, &records, &log, None);
    let derived = "control aa derived 'not-null', not its declared 'null'";
    holds(&strings(at(&receipt, "reasons")), derived);
    holds(&strings(at(at(&receipt, "ranking"), "withheld")), derived);
    assert_withheld(&receipt, derived);
    let (records, log) = scored(None, &[&warm_idle()]);
    let mut campaign = Comparison::new(&records);
    campaign.blocks("null", 3, &number(noise), WARM, IDLE);
    let receipt = run_report(&mut campaign, &records, &log, None);
    let reason = control_aa(&receipt);
    let unreached = format!(
        "control aa is unreached: the A/A bounds on {}",
        prefix(&[&key("first_safe_hit")])
    );
    assert!(reason.starts_with(&unreached), "{reason}");
}

#[test]
fn an_entry_with_held_out_contrasts_and_no_aa_contrast_leaves_the_aa_control_unreached() {
    let (mut campaign, records, log) = scored_default(&number(noise));
    campaign.blocks(
        "held-out",
        HORIZON,
        &number(noise),
        "same-host-restart",
        IDLE,
    );
    campaign.blocks("pilot", 3, &number(noise), "same-host-restart", IDLE);
    let receipt = run_report(&mut campaign, &records, &log, None);
    let reason = control_aa(&receipt);
    let unreached = format!(
        "control aa is unreached: the entries {}",
        prefix(&["same-host-restart/idle/"])
    );
    let unreached = unreached.strip_suffix('\'').expect("the entry is quoted");
    assert!(reason.starts_with(unreached), "{reason}");
    let (mut campaign, records, log) = scored_default(&number(noise));
    for index in indexes(&campaign, "null") {
        let positions = items(at(block(&campaign, index), "positions")).len();
        for slot in 0..positions {
            let outcomes = object(at_mut(
                position_mut(block_mut(&mut campaign, index), slot),
                "outcomes",
            ));
            outcomes.remove("rto").expect("the null position holds rto");
            object(outcomes.get_mut(RETAINED).expect("the levels of retained"))
                .remove("50")
                .expect("the null position holds the level 50");
        }
    }
    let receipt = run_report(&mut campaign, &records, &log, None);
    let reason = control_aa(&receipt);
    for member in ["rto".to_string(), format!("{RETAINED}/50")] {
        let quoted = repr(&word(&key(&member)));
        assert!(reason.contains(&quoted), "{quoted} stands in {reason}");
    }
}

fn phase_mut<'a>(campaign: &'a mut Comparison, phase: &str) -> &'a mut Object {
    object(at_mut(at_mut(&mut campaign.value, "calibration"), phase))
}

fn values_mut<'a>(campaign: &'a mut Comparison, phase: &str) -> &'a mut Object {
    object(
        phase_mut(campaign, phase)
            .get_mut("values")
            .expect("the phase holds values"),
    )
}

fn term_mut<'a>(campaign: &'a mut Comparison, phase: &str, term: &str) -> &'a mut Object {
    object(
        values_mut(campaign, phase)
            .get_mut(term)
            .expect("the phase holds the term"),
    )
}

fn term_names(campaign: &Comparison, phase: &str) -> Vec<String> {
    let values = at(at(at(&campaign.value, "calibration"), phase), "values");
    members(values)
        .iter()
        .map(|(term, _)| term.to_string())
        .collect()
}

fn settle(campaign: &mut Comparison) {
    for term in term_names(&*campaign, "start") {
        term_mut(campaign, "start", &term).insert("uncertainty", Value::Float(0.0));
    }
    for term in term_names(&*campaign, "end") {
        let end = term_mut(campaign, "end", &term);
        end.insert("value", Value::Float(110.0));
        end.insert("uncertainty", Value::Float(0.0));
    }
}

fn fault(campaign: &mut Comparison) {
    values_mut(campaign, "end")
        .remove("worker_slots")
        .expect("the end holds worker_slots");
    let scored = at(position(block(campaign, 0), 0), "evidence").clone();
    phase_mut(campaign, "start").insert("evidence", scored);
}

fn calibration_reasons(receipt: &Value) -> Vec<String> {
    strings(at(at(section(receipt), "calibration"), "reasons"))
}

#[test]
fn the_calibration_drift_control_and_its_independence_from_scored_runs() {
    let (mut campaign, records, log) = scored_default(&number(regressing));
    let receipt = run_report(&mut campaign, &records, &log, None);
    let calibration = at(section(&receipt), "calibration");
    let mut terms: Vec<String> = members(at(calibration, "terms"))
        .iter()
        .map(|(term, _)| term.to_string())
        .collect();
    let mut declared: Vec<String> =
        members(at(records.get(RecordKind::Frame).document(), "calibration"))
            .iter()
            .map(|(term, _)| term.to_string())
            .collect();
    terms.sort();
    declared.sort();
    assert_eq!(terms, declared);
    let iops = at(at(calibration, "terms"), "volume_iops");
    almost(float(at(iops, "drift")), 0.01);
    let [low, high] = items(at(iops, "range")) else {
        panic!("the range is a pair");
    };
    assert_eq!(float(low), 0.0);
    almost(float(high), 3.0 / 99.0);
    holds(
        &strings(at(at(&receipt, "ranking"), "withheld")),
        DRIFT_DERIVED,
    );
    term_mut(&mut campaign, "end", "volume_iops").insert("value", Value::Float(150.0));
    let receipt = run_report(&mut campaign, &records, &log, None);
    assert_withheld(
        &receipt,
        "control calibration-drift derived 'drifted', not its declared 'stable'",
    );
    let iops = term_mut(&mut campaign, "end", "volume_iops");
    iops.insert("value", Value::Float(101.0));
    iops.insert("uncertainty", Value::Float(10.0));
    let receipt = run_report(&mut campaign, &records, &log, None);
    assert_withheld(
        &receipt,
        &format!(
            "control calibration-drift is unreached: the uncertainty of calibration terms {} \
             spans the drift band",
            listed(&["volume_iops"])
        ),
    );
    settle(&mut campaign);
    let receipt = run_report(&mut campaign, &records, &log, None);
    holds(&strings(at(&receipt, "reasons")), DRIFT_DERIVED);
    fault(&mut campaign);
    let receipt = run_report(&mut campaign, &records, &log, None);
    let reasons = calibration_reasons(&receipt);
    assert_eq!(
        reasons,
        [
            "the calibration's start evidence is a scored position's, so it is not measured apart \
             from scored elapsed time",
            "calibration term worker_slots lacks a positive start or end value with a \
             non-negative uncertainty",
        ]
    );
    let control = format!(
        "control calibration-drift is unreached: {}",
        reasons.join("; ")
    );
    assert_withheld(&receipt, &control);
    let ticket_reasons = strings(at(ticket(&receipt), "reasons"));
    assert_eq!(
        ticket_reasons.iter().filter(|r| **r == reasons[1]).count(),
        0
    );
    let alone = |found: &[String], sentence: &str| found.iter().filter(|r| *r == sentence).count();
    assert_eq!(alone(&ticket_reasons, &reasons[0]), 0);
    let unreserved = |p: &mut Value| {
        object(p).insert("foreground_reservation", Value::Null);
    };
    let (mut campaign, records, log) =
        scored_campaign(&number(regressing), Some(&unreserved), &[&warm_idle()]);
    settle(&mut campaign);
    fault(&mut campaign);
    let receipt = run_report(&mut campaign, &records, &log, None);
    assert_eq!(
        calibration_reasons(&receipt),
        [reasons[0].as_str(), reasons[1].as_str(), RESERVATION]
    );
    let ticket_reasons = strings(at(ticket(&receipt), "reasons"));
    assert_eq!(
        (
            alone(&ticket_reasons, RESERVATION),
            alone(&ticket_reasons, &reasons[0]),
            alone(&ticket_reasons, &reasons[1])
        ),
        (1, 0, 0)
    );
}

#[test]
fn the_calibration_runs_on_one_admitted_trusted_host_from_two_files() {
    let (mut campaign, records, log) = scored_default(&number(regressing));
    let start = at(at(at(&campaign.value, "calibration"), "start"), "evidence").clone();
    let end = phase_mut(&mut campaign, "end");
    end.insert("evidence", start);
    end.insert("host", word("ref"));
    let receipt = run_report(&mut campaign, &records, &log, None);
    assert_eq!(
        calibration_reasons(&receipt),
        [
            "the calibration's start and end ran on different hosts, so their drift compares \
             nothing",
            "the calibration's start and end name one evidence file, so they are one measurement",
        ]
    );
    phase_mut(&mut campaign, "end").insert("host", word("h9"));
    let receipt = run_report(&mut campaign, &records, &log, None);
    holds(
        &calibration_reasons(&receipt),
        "the calibration's end host h9 is no admitted host",
    );
    phase_mut(&mut campaign, "end").insert("host", word("h1"));
    let written = campaign.file("calibration-end", b"end");
    phase_mut(&mut campaign, "end").insert("evidence", written);
    host_mut(&mut campaign, 1).insert("clock", word("untrusted"));
    let receipt = run_report(&mut campaign, &records, &log, None);
    holds(
        &calibration_reasons(&receipt),
        "the calibration's start host h1 has an untrusted clock, so its rates are not measured",
    );
    let huge = parsed(&format!("1{}", "0".repeat(400)));
    assert!(matches!(huge, Value::Integer(_)), "{huge:?}");
    term_mut(&mut campaign, "start", "volume_iops").insert("value", huge);
    let receipt = run_report(&mut campaign, &records, &log, None);
    holds(
        &calibration_reasons(&receipt),
        "calibration term volume_iops lacks a positive start or end value with a non-negative \
         uncertainty",
    );
    let terms = members(at(at(section(&receipt), "calibration"), "terms"));
    assert!(terms.get("worker_slots").is_some(), "{terms:?}");
    object(&mut campaign.value)
        .remove("calibration")
        .expect("the campaign holds a calibration");
    let receipt = run_report(&mut campaign, &records, &log, None);
    same(
        at(section(&receipt), "calibration"),
        &parsed(r#"{"terms": {}, "reasons": ["the campaign holds no calibration"]}"#),
    );
}

fn held_out<'a>(section: &'a Value, member: &str) -> &'a Value {
    at(at(entry(section, member, WARM, IDLE), "blocks"), "held-out")
}

#[test]
fn an_untrusted_clock_degrades_the_clocked_members_of_its_blocks() {
    let per_second = |p: &mut Value| {
        let held = object(at_mut(at_mut(p, "outcomes"), "held_capacity"));
        held.insert("unit", word("units/s"));
        held.insert("normalization", word("per second of the recovery window"));
    };
    let (records, log) = scored(Some(&per_second), &[&warm_idle()]);
    let mut campaign = Comparison::new(&records);
    host_mut(&mut campaign, 1).insert("clock", word("untrusted"));
    campaign.full(&number(noise), WARM);
    let receipt = run_report(&mut campaign, &records, &log, None);
    let found = section(&receipt);
    assert_eq!(held_out(found, "rto"), &whole(0));
    assert_eq!(held_out(found, "held_capacity"), &whole(0));
    assert_eq!(held_out(found, "origin_demand"), &whole(u64::from(HORIZON)));
    host_mut(&mut campaign, 1).insert("clock", word("trusted"));
    let receipt = run_report(&mut campaign, &records, &log, None);
    let found = section(&receipt);
    assert_eq!(held_out(found, "rto"), &whole(u64::from(HORIZON)));
    assert_eq!(held_out(found, "held_capacity"), &whole(u64::from(HORIZON)));
}

#[test]
fn a_class_contrast_keeps_the_cold_control_as_arm_a_and_takes_no_bound_verdict() {
    let (records, log) = scored(None, &[&warm_idle()]);
    let mut campaign = Comparison::with(&records, "class", BASE, PATCH, None);
    campaign.full(&number(regressing), WARM);
    campaign.blocks("held-out", 1, &number(noise), COLD, IDLE);
    let receipt = run_report(&mut campaign, &records, &log, None);
    let found = section(&receipt);
    assert!(members(found).get("ticket").is_none(), "{found:?}");
    assert_eq!(at(found, "contrast"), &word("class"));
    holds(
        &strings(at(found, "reasons")),
        &format!(
            "held-out block 0 of {COLD}/{IDLE} runs the cold control as arm B, which a class \
             contrast keeps for a treatment"
        ),
    );
    assert!(float(&items(at(rto_of(found), "bound"))[0]) > 0.0);
    let mut revision = Comparison::new(&records);
    revision.full(&number(regressing), WARM);
    revision.blocks("held-out", 1, &number(noise), COLD, IDLE);
    let receipt = run_report(&mut revision, &records, &log, None);
    assert!(members(section(&receipt)).get("ticket").is_some());
}

fn position_members(campaign: &Comparison) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for block in items(at(&campaign.value, "blocks")) {
        for position in items(at(block, "positions")) {
            names.extend(set(members(at(position, "outcomes"))
                .iter()
                .map(|(k, _)| k)));
        }
    }
    names
}

#[test]
fn the_cold_class_bounds_no_warm_only_member() {
    let (records, log) = scored(None, &[&format!("{COLD}/{IDLE}")]);
    let mut campaign = Comparison::new(&records);
    campaign.full(&number(noise), COLD);
    let warm_only = set(WARM_ONLY);
    assert!(position_members(&campaign).is_disjoint(&warm_only));
    let mut warm = Comparison::new(&records);
    warm.blocks("held-out", 1, &number(noise), WARM, IDLE);
    assert!(!position_members(&warm).is_disjoint(&warm_only));
    let receipt = run_report(&mut campaign, &records, &log, None);
    let found = section(&receipt);
    let cold = set([
        "first_safe_hit",
        "sustained_fill_readiness",
        "rto",
        "origin_demand",
        "goodput",
        "peak_ram",
        F,
    ]);
    let bounded = set(members(at(at(at(found, "bounds"), COLD), IDLE))
        .iter()
        .map(|(member, _)| member));
    assert_eq!(bounded, cold);
    for member in &cold {
        assert_eq!(
            verdict_of(at(found, "ticket"), &format!("{COLD}/{IDLE}/{member}")),
            PASS
        );
    }
    assert_eq!(strings(at(found, "reasons")), Vec::<String>::new());
    let frame = records.get(RecordKind::Frame).document();
    let warm = member_keys(frame, &word(WARM), &word("revision")).expect("the keys read");
    let expected = set([
        format!("{RETAINED}/50"),
        format!("{RETAINED}/90"),
        format!("{RETAINED}/99"),
        "held_capacity".to_string(),
    ]);
    assert_eq!(&set(&warm) - &cold, expected);
    let class = member_keys(frame, &word(WARM), &word("class")).expect("the keys read");
    assert_eq!(set(&class), cold);
    let policy = records.get(RecordKind::Policy).document();
    assert_eq!(
        outcome(policy, COLD, "held_capacity").expect("the outcome reads"),
        "inconclusive"
    );
    let outcomes = at_mut(position_mut(block_mut(&mut campaign, 0), 0), "outcomes");
    object(outcomes).insert("held_capacity", Value::Float(100.0));
    let receipt = run_report(&mut campaign, &records, &log, None);
    let stray = format!(
        "block positions name {}, which no block contrast reads",
        listed(&["held_capacity"])
    );
    assert_eq!(strings(at(section(&receipt), "reasons")), [stray.as_str()]);
    holds(&strings(at(ticket(&receipt), "reasons")), &stray);
}
