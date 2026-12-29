//! Each row of `judge_recorded.json` holds a function, the world it runs in (the recorded record and
//! context, or the lifted pair, with the row's edits), its inputs and the outcome the recorded
//! command read from the script. A `judge` row holds each stand-in judge's result by path, as a
//! place in `results`, and gives the receipt's two digests, or the sentence the script `refused`
//! with, or the class of the exception it `raised`, which the library gives as a fault. `stated`
//! marks a row whose outcome the library states otherwise: `set` for the sentence that lists the
//! allowed keys, `unassigned` for a code point that Unicode 13.0 leaves unassigned, and `order` for
//! the order of the comparison calls.

use std::sync::LazyLock;

use super::*;
use crate::acceptance::class_support::world;
use crate::acceptance::context_support::{apply, edited, keeping_digest, names_context};
use crate::heap::limited;
use crate::hit_gate::test_support::{UNFIT_LIMIT, padded};
use crate::json::{self, Object, Value};
use crate::measurement_frame::edits_support::string as text;
use crate::measurement_frame::test_support::{items, members as object};
use crate::python::hexdigest;
use crate::text::Text;

static VALUES: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("judge_recorded.json"))
        .expect("the recorded rows are JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded rows are an object, not {other:?}"),
    }
});

fn listed(key: &str) -> &'static [Value] {
    items(
        VALUES
            .get(key)
            .unwrap_or_else(|| panic!("the document holds {key}")),
    )
}

fn rows() -> impl Iterator<Item = &'static Object> {
    listed("rows").iter().map(object)
}

fn held<'r>(row: &'r Object, key: &str) -> &'r Value {
    row.get(key)
        .unwrap_or_else(|| panic!("the row {} holds {key}", name(row)))
}

fn word(value: &Value) -> &str {
    text(value).to_str().expect("a recorded word is UTF-8")
}

fn name(row: &Object) -> &str {
    word(row.get("name").expect("each row is named"))
}

fn row(wanted: &str) -> &'static Object {
    rows()
        .find(|row| name(row) == wanted)
        .unwrap_or_else(|| panic!("no row is named {wanted}"))
}

fn function(row: &Object) -> &str {
    word(held(row, "function"))
}

fn stated(row: &Object) -> Option<&str> {
    row.get("stated").map(word)
}

fn recorded_digest() -> Text {
    let head = object(VALUES.get("recorded").expect("the document names itself"));
    text(head.get("judge_sha256").expect("the judge's digest")).clone()
}

/// `stand_in` decodes the stand-in result at place `at` of the document's `results`: a value, a
/// refusal, a fault, or the edits that give a value from the one at an earlier place.
fn stand_in(at: &Value) -> Result<Value, Refusal> {
    stand_in_among(listed("results"), at)
}

fn stand_in_among(results: &[Value], at: &Value) -> Result<Value, Refusal> {
    let Value::Integer(at) = at else {
        panic!("a result is named by its place, not {at:?}");
    };
    let at: usize = at.to_string().parse().expect("a place is an index");
    let result = results.get(at).map(object);
    let result = result.unwrap_or_else(|| panic!("no result stands at the place {at}"));
    if let Some(of) = result.get("of") {
        let Value::Integer(base) = of else {
            panic!("the result at {at} names its base by a place, not {of:?}");
        };
        let base: usize = base.to_string().parse().expect("a place is an index");
        let whole = match results[..at].get(base) {
            Some(Value::Object(whole)) if whole.len() == 1 => whole.get("result"),
            _ => None,
        };
        let edits = result.get("edits").filter(|_| result.len() == 2);
        let (Some(whole), Some(edits)) = (whole, edits) else {
            panic!(
                "the result at {at} edits a whole value at an earlier place, not the one at {base}"
            );
        };
        let mut value = whole.clone();
        for edit in items(edits) {
            apply(&mut value, items(edit));
        }
        return Ok(value);
    }
    assert_eq!(
        result.len(),
        1,
        "the result at {at} is one of a value, a refusal and a fault"
    );
    match (
        result.get("result"),
        result.get("refusal"),
        result.get("fault"),
    ) {
        (Some(value), None, None) => Ok(value.clone()),
        (None, Some(sentence), None) => Err(Refusal::refused(text(sentence).clone())),
        (None, None, Some(sentence)) => Err(Refusal::fault(text(sentence).clone())),
        _ => panic!("the result at {at} is one of a value, a refusal and a fault"),
    }
}

struct Fake {
    results: Vec<(Text, Result<Value, Refusal>)>,
    calls: Vec<Text>,
    log: Vec<String>,
}

impl Fake {
    fn of(row: &Object) -> Self {
        let results = object(held(row, "results"))
            .iter()
            .map(|(path, at)| (path.clone(), stand_in(at)))
            .collect();
        Self {
            results,
            calls: Vec::new(),
            log: Vec::new(),
        }
    }

    fn get(&mut self, call: String, path: &Text) -> Result<Value, Refusal> {
        self.log.push(call);
        self.calls.push(path.clone());
        self.results
            .iter()
            .find(|(held, _)| held == path)
            .unwrap_or_else(|| panic!("no result stands under the path {path:?}"))
            .1
            .clone()
    }
}

impl Judges for Fake {
    fn lane(
        &mut self,
        job: &Text,
        module: Option<&Text>,
        evidence: &Text,
        revision: &Text,
    ) -> Result<Value, Refusal> {
        let call = format!("lane {job:?} {module:?} {evidence:?} {revision:?}");
        self.get(call, evidence)
    }

    fn package(&mut self, path: &Text) -> Result<Value, Refusal> {
        self.get(format!("package {path:?}"), path)
    }

    fn comparison(&mut self, path: &Text) -> Result<Value, Refusal> {
        self.get(format!("comparison {path:?}"), path)
    }

    fn sizing(&mut self, path: &Text) -> Result<Value, Refusal> {
        self.get(format!("sizing {path:?}"), path)
    }
}

fn world_of(row: &Object) -> (Value, Context) {
    let edits = items(held(row, "edits"));
    match word(held(row, "world")) {
        "recorded" => edited(edits),
        "lifted" => {
            let lifted = world(edits);
            (Value::Object(lifted.record), lifted.ctx)
        }
        other => panic!("the row {} names the world {other}", name(row)),
    }
}

fn ones() -> Text {
    Text::from("1".repeat(64))
}

fn twos() -> Text {
    Text::from("2".repeat(64))
}

/// A row with a `seam` runs with its `gates` in place of the record's check and its `verdicts`,
/// one for each class in turn, in place of the class judgment. The second member holds the paths
/// the judges receive, in call order.
fn judged(row: &Object) -> (Result<Object, Refusal>, Vec<Text>) {
    let (result, fake) = replayed(row);
    (result, fake.calls)
}

fn replayed(row: &Object) -> (Result<Object, Refusal>, Fake) {
    let (record, ctx) = world_of(row);
    let mut fake = Fake::of(row);
    let inputs = held(row, "inputs");
    let result = match row.get("seam") {
        None => judge(
            &record,
            inputs,
            &ctx,
            &mut fake,
            &ones(),
            &twos(),
            &recorded_digest(),
        ),
        Some(seam) => {
            let gates: Vec<Text> = items(held(object(seam), "gates"))
                .iter()
                .map(|gate| text(gate).clone())
                .collect();
            let mut verdicts = items(held(object(seam), "verdicts")).iter();
            receipt(
                &record,
                inputs,
                &ctx,
                &mut fake,
                &ones(),
                &twos(),
                &recorded_digest(),
                |_, _| Ok((gates, Vec::new())),
                |_, _, _, _, _, _, _, _| {
                    let mut class = Object::new();
                    class.insert(
                        "verdict",
                        verdicts.next().expect("a verdict for each class").clone(),
                    );
                    Ok(class)
                },
            )
        }
    };
    (result, fake)
}

fn lanes_of(value: &Value) -> Vec<LaneEntry> {
    items(value)
        .iter()
        .map(|lane| {
            let lane = object(lane);
            LaneEntry {
                job: text(lane.get("job").expect("a lane's job")).clone(),
                module: match lane.get("module").expect("a lane's module") {
                    Value::Null => None,
                    module => Some(text(module).clone()),
                },
                entry: lane.get("entry").expect("a lane's entry").clone(),
            }
        })
        .collect()
}

fn evidence_of(row: &Object) -> Evidence {
    let given = object(held(row, "evidence"));
    let part = |key: &str| object(given.get(key).expect("the evidence's part")).clone();
    Evidence {
        lanes: lanes_of(given.get("lanes").expect("the evidence's lanes")),
        packages: part("packages"),
        comparisons: part("comparisons"),
        sizing: given.get("sizing").cloned(),
    }
}

fn identical(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Float(left), Value::Float(right)) => {
            left.to_bits() == right.to_bits() || (left.is_nan() && right.is_nan())
        }
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len() && left.iter().zip(right).all(|(l, r)| identical(l, r))
        }
        (Value::Object(left), Value::Object(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right.iter())
                    .all(|((lk, lv), (rk, rv))| lk == rk && identical(lv, rv))
        }
        _ => left == right,
    }
}

#[derive(Debug, PartialEq)]
enum Outcome {
    Receipt { digest: String, line: String },
    Identities(Object),
    Passed,
    Refused(Text),
    Fault,
}

fn failed(refusal: &Refusal) -> Outcome {
    match refusal.kind() {
        Kind::Refused => Outcome::Refused(refusal.sentence().clone()),
        Kind::Fault => Outcome::Fault,
    }
}

fn digests(receipt: &Object) -> Outcome {
    let receipt = Value::Object(receipt.clone());
    Outcome::Receipt {
        digest: canonical(&receipt),
        line: hexdigest(json::line(&receipt).as_bytes()),
    }
}

fn outcome(row: &Object) -> Outcome {
    match function(row) {
        "judge" => match judged(row).0 {
            Ok(receipt) => digests(&receipt),
            Err(refusal) => failed(&refusal),
        },
        "check_inputs" => {
            let (record, _) = world_of(row);
            match check_inputs(held(row, "inputs"), object(&record)) {
                Ok(()) => Outcome::Passed,
                Err(refusal) => failed(&refusal),
            }
        }
        "identities" => match identities(&evidence_of(row)) {
            Ok(ids) => Outcome::Identities(ids),
            Err(refusal) => failed(&refusal),
        },
        other => panic!("no function for the row {other:?}"),
    }
}

fn recorded_outcome(row: &Object) -> Outcome {
    let kinds = ["digest", "result", "refused", "raised", "passed"];
    let present = kinds.iter().filter(|kind| row.get(kind).is_some()).count();
    assert_eq!(present, 1, "the row {} holds one outcome", name(row));
    if let Some(digest) = row.get("digest") {
        return Outcome::Receipt {
            digest: word(digest).to_owned(),
            line: word(held(row, "line_sha256")).to_owned(),
        };
    }
    if let Some(result) = row.get("result") {
        return Outcome::Identities(object(result).clone());
    }
    if let Some(sentence) = row.get("refused") {
        return Outcome::Refused(text(sentence).clone());
    }
    if row.get("raised").is_some() {
        return Outcome::Fault;
    }
    assert_eq!(row.get("passed"), Some(&Value::Bool(true)), "{}", name(row));
    Outcome::Passed
}

fn agrees(found: &Outcome, recorded: &Outcome) -> bool {
    match (found, recorded) {
        (Outcome::Identities(found), Outcome::Identities(recorded)) => identical(
            &Value::Object(found.clone()),
            &Value::Object(recorded.clone()),
        ),
        _ => found == recorded,
    }
}

#[test]
fn each_row_gives_the_recorded_receipt_identities_sentence_or_fault() {
    let mut wrong = Vec::new();
    let mut count = 0;
    for row in rows() {
        count += 1;
        if matches!(stated(row), Some("set" | "unassigned")) {
            continue;
        }
        let found = outcome(row);
        if !agrees(&found, &recorded_outcome(row)) {
            wrong.push(format!("{}: {found:?}", name(row)));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert_eq!(count, 296, "the count of recorded rows");
    let mut names: Vec<&str> = rows().map(name).collect();
    names.sort_unstable();
    assert!(names.windows(2).all(|pair| pair[0] != pair[1]));
    let marked: Vec<(&str, &str)> = rows()
        .filter_map(|row| stated(row).map(|mark| (name(row), mark)))
        .filter(|(_, mark)| *mark != "order")
        .collect();
    assert_eq!(
        marked,
        [
            ("the_inputs_file_is_refused_off_its_shape/2", "set"),
            ("check_inputs/no-object", "set"),
            ("check_inputs/null", "set"),
            ("check_inputs/no-revision", "set"),
            ("check_inputs/extra-key", "set"),
            ("check_inputs/order/keys-then-revision", "set"),
            ("check_inputs/record/package-unassigned", "unassigned"),
        ]
    );
}

#[test]
fn each_judge_row_calls_the_judges_with_the_recorded_paths_in_order() {
    for row in rows().filter(|row| function(row) == "judge") {
        let (_, calls) = judged(row);
        let recorded: Vec<&Text> = items(held(row, "calls")).iter().map(text).collect();
        assert_eq!(calls.iter().collect::<Vec<_>>(), recorded, "{}", name(row));
    }
}

#[test]
fn each_whole_receipt_is_the_recorded_one_member_by_member_in_order() {
    let mut whole = Vec::new();
    for row in rows() {
        let Some(recorded) = row.get("receipt") else {
            continue;
        };
        let receipt = judged(row).0.expect("a row with a receipt is judged");
        assert!(
            identical(&Value::Object(receipt), recorded),
            "{}",
            name(row)
        );
        whole.push((row.get("case").map(word), word(held(row, "verdict"))));
    }
    for verdict in ["pass", "fail", "inconclusive"] {
        assert!(whole.iter().any(|(_, held)| *held == verdict), "{verdict}");
    }
    let mut cases: Vec<&str> = rows().filter_map(|row| row.get("case").map(word)).collect();
    cases.dedup();
    assert_eq!(cases.len(), 15);
    for case in cases {
        let judged_rows: Vec<&Object> = rows()
            .filter(|row| row.get("case").map(word) == Some(case))
            .filter(|row| row.get("digest").is_some())
            .collect();
        let held_whole = judged_rows.iter().any(|row| {
            row.get("receipt").is_some()
                || row.get("receipt_of").is_some_and(|of| {
                    let of = self::row(word(of));
                    of.get("receipt").is_some()
                        && of.get("line_sha256") == row.get("line_sha256")
                        && of.get("digest") == row.get("digest")
                })
        });
        assert_eq!(held_whole, !judged_rows.is_empty(), "{case}");
    }
}

fn differs(row: &Object, control: &Object, key: &str) -> usize {
    usize::from(match (row.get(key), control.get(key)) {
        (Some(one), Some(other)) => !identical(one, other),
        (None, None) => false,
        _ => true,
    })
}

#[test]
fn each_row_differs_from_its_control_in_one_part_and_in_outcome_unless_alike() {
    let mut wrong = Vec::new();
    let mut controlled = 0;
    for row in rows() {
        let Some(control) = row.get("control") else {
            continue;
        };
        controlled += 1;
        let control = self::row(word(control));
        assert_eq!(function(row), function(control), "{}", name(row));
        let world = differs(row, control, "world").max(differs(row, control, "edits"));
        let results = match (row.get("results"), control.get("results")) {
            (Some(one), Some(other)) => {
                let decode = |held: &Value| -> Vec<(Text, Result<Value, Refusal>)> {
                    object(held)
                        .iter()
                        .map(|(path, at)| (path.clone(), stand_in(at)))
                        .collect()
                };
                let (one, other) = (decode(one), decode(other));
                let alike = one.len() == other.len()
                    && one
                        .iter()
                        .zip(&other)
                        .all(|((left, mine), (right, theirs))| {
                            left == right
                                && match (mine, theirs) {
                                    (Ok(mine), Ok(theirs)) => identical(mine, theirs),
                                    (mine, theirs) => mine == theirs,
                                }
                        });
                usize::from(!alike)
            }
            _ => 0,
        };
        let parts = world
            + results.max(differs(row, control, "inputs"))
            + differs(row, control, "evidence")
            + differs(row, control, "seam");
        let alike = matches!(row.get("alike"), Some(Value::Bool(true)));
        let recorded_alike = agrees(&recorded_outcome(row), &recorded_outcome(control));
        let library_alike = agrees(&outcome(row), &outcome(control));
        let stated = matches!(stated(row), Some("set" | "unassigned"));
        if parts != 1 || recorded_alike != alike || (!stated && library_alike != alike) {
            wrong.push(format!(
                "{} against {}: {parts} parts differ, alike {library_alike}, recorded alike \
                 {recorded_alike}",
                name(row),
                name(control)
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(controlled > 150, "{controlled} rows name a control");
}

const REV: &str = "cccccccccccccccccccccccccccccccccccccccc";
const CYCLES: &str = "warm-cycle-histories-judge-four-verdicts-and-conserve-at-the-boundary";
const SEEDS: &str = "warm-cycle-histories-pass-on-seeds-1-to-16-as-unpowered-discovery";
const COVERAGE_RECORD: &str = "store-coverage-fixture";

fn j(literal: &str) -> Value {
    json::parse_unique(literal).unwrap_or_else(|_| panic!("{literal} is JSON"))
}

fn s(word: &str) -> Value {
    Value::String(Text::from(word))
}

fn read<'v>(value: &'v Value, path: &[&str]) -> &'v Value {
    path.iter().fold(value, |value, step| match value {
        Value::Object(object) => object
            .get(step)
            .unwrap_or_else(|| panic!("{step} of {path:?} is absent")),
        Value::Array(items) => &items[step.parse::<usize>().expect("an index into an array")],
        other => panic!("{step} of {path:?} steps into {other:?}"),
    })
}

fn column<'v>(receipt: &'v Value, class: &str, name: &str) -> &'v Value {
    read(receipt, &["classes", class, "columns", name])
}

fn kind<'v>(receipt: &'v Value, class: &str, name: &str, kind: &str) -> &'v Value {
    read(column(receipt, class, name), &["structural", "kinds", kind])
}

fn verdict(value: &Value) -> &str {
    word(read(value, &["verdict"]))
}

fn reasons<'v>(value: &'v Value, path: &[&str]) -> Vec<&'v str> {
    items(read(value, path)).iter().map(word).collect()
}

fn keys(value: &Value) -> Vec<&str> {
    object(value)
        .iter()
        .map(|(key, _)| key.to_str().expect("a key is UTF-8"))
        .collect()
}

fn sorted(mut names: Vec<&str>) -> Vec<&str> {
    names.sort_unstable();
    names
}

fn alike(found: &Value, expected: &Value) {
    assert!(
        crate::python::equal(found, expected),
        "{found:?} is not {expected:?}"
    );
}

fn carried(case: &str, calls: usize) -> Vec<(&'static Object, Result<Value, Refusal>, Fake)> {
    let held: Vec<&Object> = rows()
        .filter(|row| row.get("case").map(word) == Some(case))
        .collect();
    assert_eq!(held.len(), calls, "the calls of {case}");
    held.into_iter()
        .map(|row| {
            assert_eq!(function(row), "judge", "{}", name(row));
            let (result, fake) = replayed(row);
            let found = match &result {
                Ok(receipt) => digests(receipt),
                Err(refusal) => failed(refusal),
            };
            if stated(row).is_none() {
                assert_eq!(found, recorded_outcome(row), "{}", name(row));
            }
            (row, result.map(Value::Object), fake)
        })
        .collect()
}

fn receipts(case: &str, calls: usize) -> Vec<Value> {
    carried(case, calls)
        .into_iter()
        .map(|(row, result, _)| {
            result.unwrap_or_else(|refusal| panic!("{}: {refusal:?}", name(row)))
        })
        .collect()
}

#[test]
fn without_evidence_every_class_is_inconclusive_and_every_cited_kind_unrun() {
    let receipt = &receipts(
        "without_evidence_every_class_is_inconclusive_and_every_cited_kind_unrun",
        1,
    )[0];
    assert_eq!(verdict(receipt), "inconclusive");
    assert_eq!(read(receipt, &["accepted"]), &Value::Bool(false));
    for (class, judged) in object(read(receipt, &["classes"])).iter() {
        assert_eq!(verdict(judged), "inconclusive", "{class:?}");
        for (name, entry) in object(read(judged, &["columns"])).iter() {
            let cold = *class == "actual-volume-loss" && *name == "retention";
            let expected = if cold { "not claimed" } else { "unrun" };
            assert_eq!(
                verdict(read(entry, &["structural"])),
                expected,
                "{class:?} {name:?}"
            );
        }
    }
    let safety = column(receipt, "host-loss", "safety");
    assert_eq!(verdict(read(safety, &["quantitative"])), "none");
    let store = kind(receipt, "host-loss", "safety", "store");
    assert_eq!(verdict(store), "unrun");
    assert!(word(read(store, &["reason"])).contains("store qualification"));
    assert_eq!(verdict(read(receipt, &["reopen"])), "closed");
}

fn result_under(row: &Object, path: &str) -> Value {
    stand_in(
        object(held(row, "results"))
            .get(path)
            .unwrap_or_else(|| panic!("a result stands under {path}")),
    )
    .expect("the stand-in returns a value")
}

#[test]
fn the_receipt_binds_every_verdict_to_its_hashes() {
    let case = "the_receipt_binds_every_verdict_to_its_hashes";
    let (row, receipt, _) = carried(case, 1).remove(0);
    let receipt = &receipt.expect("the full inputs are judged");
    let (record, ctx) = world_of(row);
    for (key, digest) in [
        ("manifest_sha256", &ctx.manifest_sha256),
        ("catalog_sha256", &ctx.catalog_sha256),
        ("quint_sha256", &ctx.quint_sha256),
    ] {
        assert_eq!(word(read(receipt, &[key])), digest, "{key}");
    }
    assert_eq!(read(receipt, &["record_sha256"]), &Value::String(ones()));
    assert_eq!(read(receipt, &["inputs_sha256"]), &Value::String(twos()));
    alike(read(receipt, &["records"]), read(&record, &["records"]));
    assert_eq!(
        word(read(
            receipt,
            &["evidence", "packages", "CR-1", "receipt_sha256"]
        )),
        canonical(&result_under(row, "cr"))
    );
    let compared = result_under(row, "cmp");
    assert_eq!(
        word(read(
            receipt,
            &["evidence", "comparisons", "host-loss", "receipt_sha256"]
        )),
        canonical(read(&compared, &["receipt"]))
    );
    let policy = ctx.records.get(RecordKind::Policy).document();
    assert_eq!(
        word(read(
            receipt,
            &["classes", "host-loss", "budgets", "sha256"]
        )),
        canonical(read(policy, &["budgets", "warm-takeover"]))
    );
    alike(
        read(receipt, &["classes", "controller-reset", "budgets"]),
        &j(r#"{"row": null, "sha256": null}"#),
    );
    let cite = read(
        kind(receipt, "host-loss", "retention", "simulation"),
        &["citations", "0"],
    );
    let mut expected = object(&j(
        r#"{"source": "cycles", "origin": "warm-cycle-histories",
        "verdict": "pass", "reasons": [], "identity": {"job": "workspace", "module": null}}"#,
    ))
    .clone();
    expected.insert("item", s(CYCLES));
    let Some(Value::Object(identity)) = expected.get_mut("identity") else {
        panic!("the expected citation holds its identity");
    };
    identity.insert("receipt_sha256", s(&"b".repeat(64)));
    identity.insert("judge_sha256", s(&"d".repeat(64)));
    alike(cite, &Value::Object(expected));
    let lane = read(receipt, &["evidence", "lanes", r#"["workspace", null]"#]);
    assert_eq!(word(read(lane, &["judge_sha256"])), "d".repeat(64));
    let hardware = read(
        kind(receipt, "controller-reset", "safety", "hardware"),
        &["citations", "0", "identity"],
    );
    alike(hardware, read(receipt, &["evidence", "packages", "CR-1"]));
}

#[test]
fn a_catalog_record_credits_only_when_its_lane_judged_it_without_a_refusal() {
    let found = receipts(
        "a_catalog_record_credits_only_when_its_lane_judged_it_without_a_refusal",
        8,
    );
    let expected: [(&str, &[&str]); 7] = [
        ("pass", &[]),
        ("pass", &[]),
        ("inconclusive", &["missing-result: missing-result reason"]),
        (
            "inconclusive",
            &["unbound-revision: unbound-revision reason"],
        ),
        ("inconclusive", &["the lane's credit judged no such record"]),
        ("inconclusive", &["withheld at ['END']"]),
        (
            "inconclusive",
            &["refused: Refusal: verify-receipts credited nothing"],
        ),
    ];
    for (receipt, (wanted, why)) in found.iter().zip(expected) {
        let cite = read(
            kind(receipt, "host-loss", "safety", "simulation"),
            &["citations", "0"],
        );
        assert_eq!(
            (verdict(cite), reasons(cite, &["reasons"])),
            (wanted, why.to_vec())
        );
    }
    let receipt = &found[7];
    let simulation = kind(receipt, "host-loss", "progress", "simulation");
    let seeds = read(simulation, &["citations", "1"]);
    assert_eq!(word(read(seeds, &["item"])), SEEDS);
    assert_eq!(
        (verdict(seeds), reasons(seeds, &["reasons"])),
        ("unrun", vec!["no lane evidence for job long-run"])
    );
    assert_eq!(verdict(simulation), "inconclusive");
    let conservation = kind(receipt, "host-loss", "conservation", "simulation");
    assert_eq!(verdict(conservation), "unrun");
    assert_eq!(
        word(read(conservation, &["reason"])),
        "no simulation citation for this column"
    );
}

fn verdicts_by_kind(structural: &Value) -> Vec<(&str, &str)> {
    let mut found: Vec<(&str, &str)> = object(read(structural, &["kinds"]))
        .iter()
        .map(|(kind, judged)| (kind.to_str().expect("a kind is UTF-8"), verdict(judged)))
        .collect();
    found.sort_unstable();
    found
}

#[test]
fn an_unrun_kind_keeps_a_structural_column_from_passing() {
    let combined: Vec<&str> = [
        vec![s("pass"), s("unrun")],
        vec![s("unrun"), s("unrun")],
        vec![s("pass"), s("pass")],
        vec![],
    ]
    .iter()
    .map(|verdicts| combine(verdicts))
    .collect();
    assert_eq!(combined, ["inconclusive", "unrun", "pass", "inconclusive"]);
    let receipt = &receipts("an_unrun_kind_keeps_a_structural_column_from_passing", 1)[0];
    let safety = read(column(receipt, "host-loss", "safety"), &["structural"]);
    assert_eq!(
        verdicts_by_kind(safety),
        [
            ("hardware", "pass"),
            ("model", "inconclusive"),
            ("simulation", "pass"),
            ("store", "pass")
        ]
    );
    let safety = read(
        column(receipt, "same-host-restart", "safety"),
        &["structural"],
    );
    assert_eq!(
        verdicts_by_kind(safety),
        [
            ("hardware", "pass"),
            ("model", "unrun"),
            ("simulation", "pass"),
            ("store", "pass")
        ]
    );
    assert_eq!(verdict(safety), "inconclusive");
}

fn first_reasons(kind: &Value) -> Vec<&str> {
    reasons(kind, &["citations", "0", "reasons"])
}

#[test]
fn a_package_verdict_passes_only_from_a_credited_package_of_its_class_at_the_revision() {
    let found = receipts(
        "a_package_verdict_passes_only_from_a_credited_package_of_its_class_at_the_revision",
        10,
    );
    let hardware =
        |at: usize, column: &str| kind(&found[at], "controller-reset", column, "hardware");
    let retention = |at: usize| hardware(at, "retention");
    let late = "d".repeat(40);
    assert_eq!(verdict(retention(0)), "pass");
    assert_eq!(verdict(retention(1)), "inconclusive");
    assert!(first_reasons(retention(1)).contains(&"the package is uncredited: no repeat count"));
    assert_eq!(verdict(retention(2)), "fail");
    assert_eq!(first_reasons(retention(2))[0], "fail RetainedSetServed");
    assert_eq!(
        verdict(read(&found[2], &["classes", "controller-reset"])),
        "fail"
    );
    let safety = read(hardware(2, "safety"), &["citations", "0"]);
    assert_eq!(verdict(safety), "inconclusive");
    assert_eq!(
        reasons(safety, &["reasons"])[0],
        "the package is uncredited: no repeat count"
    );
    assert_eq!(
        verdict(read(&found[2], &["classes", "process-kill"])),
        "inconclusive"
    );
    assert_eq!(verdict(retention(3)), "inconclusive");
    assert_eq!(verdict(retention(4)), "inconclusive");
    let ran = format!("the package ran at {late}, not {REV}");
    assert!(first_reasons(retention(4)).contains(&ran.as_str()));
    assert_eq!(verdict(retention(5)), "inconclusive");
    assert_eq!(
        first_reasons(retention(5)),
        ["the campaign is package PK-1 of class process-kill, not CR-1 of controller-reset"]
    );
    assert_eq!(verdict(retention(6)), "inconclusive");
    assert_eq!(
        verdict(kind(&found[7], "process-kill", "safety", "hardware")),
        "inconclusive"
    );
    let conservation = hardware(8, "conservation");
    assert_eq!(verdict(conservation), "unrun");
    assert_eq!(
        word(read(conservation, &["reason"])),
        "no hardware citation for this column"
    );
    assert_eq!(verdict(retention(9)), "inconclusive");
    assert_eq!(
        first_reasons(retention(9)),
        ["refused: Refusal: the campaign names no 40-hex revision"]
    );
}

#[test]
fn a_comparison_row_reads_only_its_own_frame_class_and_credits_only_unfaulted() {
    let found = carried(
        "a_comparison_row_reads_only_its_own_frame_class_and_credits_only_unfaulted",
        17,
    );
    let mut judged = Vec::new();
    for (row, receipt, fake) in found {
        assert_eq!(fake.log, ["comparison 'cmp'"], "{}", name(row));
        judged.push(receipt.expect("each comparison is judged"));
    }
    let kinds = |at: usize, class: &str, column: &str| kind(&judged[at], class, column, "hardware");
    let progress = |at: usize| kinds(at, "host-loss", "progress");
    assert_eq!(verdict(kinds(0, "same-host-restart", "progress")), "pass");
    assert_eq!(verdict(progress(1)), "inconclusive");
    assert_eq!(verdict(progress(2)), "inconclusive");
    assert_eq!(
        first_reasons(progress(2)),
        ["Inconclusive: platform row unsupported"]
    );
    assert_eq!(verdict(progress(3)), "inconclusive");
    let mut at = 4;
    for control in ["always-miss", "leaked-capacity"] {
        for column in ["progress", "retention", "conservation"] {
            let withheld = kinds(at, "host-loss", column);
            assert_eq!(verdict(withheld), "inconclusive", "{control} {column}");
            let reason = format!("control {control} is unrun");
            assert!(first_reasons(withheld).contains(&reason.as_str()));
            at += 1;
        }
    }
    assert_eq!(verdict(progress(10)), "inconclusive");
    assert_eq!(verdict(progress(11)), "fail");
    assert_eq!(verdict(kinds(12, "host-loss", "conservation")), "pass");
    assert_eq!(verdict(progress(13)), "inconclusive");
    assert_eq!(verdict(progress(14)), "inconclusive");
    assert_eq!(verdict(progress(15)), "inconclusive");
    let patch = format!("with patch {}", "7".repeat(64));
    assert!(first_reasons(progress(15))[0].contains(&patch));
    assert_eq!(
        first_reasons(progress(16)),
        [
            "the comparison reads exploratory: the campaign names no policy version, so it counts \
             for nothing"
        ]
    );
}

fn members<'v>(receipt: &'v Value, class: &str, name: &str) -> &'v Value {
    read(column(receipt, class, name), &["quantitative", "members"])
}

#[test]
fn h_is_scored_under_r6_and_the_frozen_policy_and_f_is_declared_apart() {
    let case = "h_is_scored_under_r6_and_the_frozen_policy_and_f_is_declared_apart";
    let (row, receipt, _) = carried(case, 1).remove(0);
    let receipt = &receipt.expect("the comparison is judged");
    let (_, ctx) = world_of(row);
    let policy = ctx.records.get(RecordKind::Policy).document();
    let frame = ctx.records.get(RecordKind::Frame).document();
    let progress = members(receipt, "host-loss", "progress");
    let h = read(progress, &["hit_latency"]);
    alike(
        read(h, &["ceilings"]),
        &j(r#"{"nominal": {"p90_ms": 1.0, "p99_ms": 3.0},
               "large_object": {"p90_ms": 1.0, "p99_ms": 5.0}}"#),
    );
    assert_eq!(word(read(h, &["source"])), "real-path-qualification");
    alike(read(h, &["boundary"]), read(policy, &["h", "boundary"]));
    alike(
        read(h, &["qualification_sha256"]),
        read(frame, &["hit_gate", "qualification_sha256"]),
    );
    let mut gate = Object::new();
    gate.insert("verdict", s("inconclusive"));
    gate.insert("receipt_sha256", s(&"f".repeat(64)));
    alike(read(h, &["hit_gate"]), &Value::Object(gate));
    let mut fill = object(&j(r#"{"budget_ms": null, "verdict": "inconclusive", "percentile": null,
        "reasons": ["fill_latency declares no accepted budget",
                    "the policy declares no F percentile, so fill_latency's measured value is undefined"]}"#))
    .clone();
    fill.insert("boundary", read(policy, &["f", "boundary"]).clone());
    alike(read(progress, &["fill_latency"]), &Value::Object(fill));
    assert_eq!(
        sorted(keys(progress)),
        sorted(vec![
            "first_safe_hit",
            "sustained_fill_readiness",
            "rto",
            "request_tail",
            "goodput",
            "hit_latency",
            "fill_latency"
        ])
    );
    let unscored = members(receipt, "process-kill", "progress");
    assert_eq!(verdict(read(unscored, &["hit_latency"])), "unscored");
    assert_eq!(
        sorted(keys(read(unscored, &["fill_latency"]))),
        ["budget_ms", "reasons", "verdict"]
    );
    let conservation = members(receipt, "same-host-restart", "conservation");
    assert_eq!(verdict(read(conservation, &["peak_ram"])), "unrun");
}

fn rto(receipt: &Value) -> &Value {
    read(members(receipt, "host-loss", "progress"), &["rto"])
}

#[test]
fn a_quantitative_member_reads_its_own_class_and_member_and_passes_only_with_its_inputs() {
    let found = receipts(
        "a_quantitative_member_reads_its_own_class_and_member_and_passes_only_with_its_inputs",
        6,
    );
    let mut passing = Vec::new();
    for class in ["host-loss", "same-host-restart"] {
        for (member, row) in object(members(&found[0], class, "progress")).iter() {
            if verdict(row) == "pass" {
                passing.push((class, member.to_str().expect("a member is UTF-8")));
            }
        }
    }
    assert_eq!(passing, [("host-loss", "rto")]);
    assert_eq!(verdict(rto(&found[1])), "inconclusive");
    assert_eq!(
        reasons(rto(&found[1]), &["reasons"]),
        ["rto declares no accepted budget"]
    );
    for receipt in &found[2..5] {
        assert_eq!(verdict(rto(receipt)), "inconclusive");
    }
    assert_eq!(verdict(rto(&found[5])), "inconclusive");
    assert_eq!(
        reasons(rto(&found[5]), &["reasons"]),
        ["refused: Refusal: no campaign"]
    );
}

#[test]
fn missing_owner_inputs_keep_passing_evidence_inconclusive() {
    let case = "missing_owner_inputs_keep_passing_evidence_inconclusive";
    let (row, receipt, _) = carried(case, 1).remove(0);
    let receipt = &receipt.expect("the full inputs are judged");
    let (_, ctx) = world_of(row);
    let handoff = word(read(
        &ctx.document,
        &["qualification", "preservation", "handoff"],
    ));
    let retention = column(receipt, "host-loss", "retention");
    let structural = read(retention, &["structural"]);
    assert_eq!(verdict(read(structural, &["kinds", "simulation"])), "pass");
    assert_eq!(verdict(read(structural, &["kinds", "hardware"])), "pass");
    assert_eq!(verdict(structural), "inconclusive");
    assert!(reasons(structural, &["reasons"]).contains(&handoff));
    let quantitative = read(retention, &["quantitative"]);
    assert_eq!(verdict(quantitative), "inconclusive");
    let each: Vec<&str> = object(read(quantitative, &["members"]))
        .iter()
        .map(|(_, member)| verdict(member))
        .collect();
    assert_eq!(each, ["inconclusive", "inconclusive"]);
    assert!(
        reasons(
            quantitative,
            &["members", "retained_hit_recovery", "reasons"]
        )
        .contains(&"retained_hit_recovery declares no accepted budget")
    );
    let why = reasons(quantitative, &["reasons"]);
    for reason in [
        "the frame names no frozen population manifest, so the blocks' workload is unfrozen",
        "the envelope declares no n_max, so the blocks' header is unfrozen",
        handoff,
    ] {
        assert!(why.contains(&reason), "{reason}");
    }
    let cold = column(receipt, "actual-volume-loss", "retention");
    assert_eq!(verdict(read(cold, &["structural"])), "not claimed");
    assert_eq!(
        keys(read(cold, &["quantitative", "members"])),
        ["origin_demand"]
    );
    assert!(!reasons(cold, &["quantitative", "reasons"]).contains(&handoff));
    assert_eq!(
        keys(members(receipt, "actual-volume-loss", "conservation")),
        ["peak_ram"]
    );
    assert_eq!(
        verdict(kind(receipt, "controller-reset", "safety", "model")),
        "unrun"
    );
    assert_eq!(verdict(receipt), "inconclusive");
    assert_eq!(read(receipt, &["accepted"]), &Value::Bool(false));
}

fn class_verdict<'v>(receipt: &'v Value, class: &str) -> &'v str {
    verdict(read(receipt, &["classes", class]))
}

#[test]
fn a_warm_class_passes_only_once_every_kind_and_owner_gate_is_lifted() {
    let found = receipts(
        "a_warm_class_passes_only_once_every_kind_and_owner_gate_is_lifted",
        9,
    );
    assert_eq!(class_verdict(&found[0], "host-loss"), "pass");
    assert_eq!(
        class_verdict(&found[0], "same-host-restart"),
        "inconclusive"
    );
    assert_eq!(class_verdict(&found[0], "controller-reset"), "inconclusive");
    assert_eq!(read(&found[0], &["accepted"]), &Value::Bool(false));
    for receipt in &found[1..] {
        assert_eq!(class_verdict(receipt, "host-loss"), "inconclusive");
    }
    let retention = column(&found[1], "host-loss", "retention");
    assert_eq!(verdict(read(retention, &["structural"])), "inconclusive");
    assert_eq!(verdict(read(retention, &["quantitative"])), "inconclusive");
    let progress = column(&found[1], "host-loss", "progress");
    assert_eq!(verdict(read(progress, &["quantitative"])), "pass");
}

#[test]
fn acceptance_needs_every_class_to_pass_and_no_open_gate() {
    let found = receipts("acceptance_needs_every_class_to_pass_and_no_open_gate", 3);
    let accepted: Vec<&Value> = found
        .iter()
        .map(|receipt| read(receipt, &["accepted"]))
        .collect();
    assert_eq!(
        accepted,
        [&Value::Bool(true), &Value::Bool(false), &Value::Bool(false)]
    );
}

#[test]
fn the_reopen_claim_opens_only_on_credited_namespace_and_coverage_records() {
    let found = receipts(
        "the_reopen_claim_opens_only_on_credited_namespace_and_coverage_records",
        3,
    );
    let reopen = |at: usize| read(&found[at], &["reopen"]);
    assert_eq!(verdict(reopen(0)), "open");
    assert!(reasons(reopen(0), &["reasons"]).is_empty());
    assert_eq!(verdict(reopen(1)), "closed");
    let uncredited = format!(
        "coverage record {COVERAGE_RECORD} is uncredited: the lane's credit judged no such record"
    );
    assert_eq!(reasons(reopen(1), &["reasons"]), [uncredited.as_str()]);
    assert_eq!(verdict(reopen(2)), "closed");
    assert_eq!(reasons(reopen(2), &["reasons"]), ["no coverage record"]);
}

#[test]
fn sizing_scenarios_join_their_frame_class_with_no_verdict() {
    let case = "sizing_scenarios_join_their_frame_class_with_no_verdict";
    let (row, receipt, _) = carried(case, 1).remove(0);
    let receipt = &receipt.expect("the sizing input is judged");
    let sizing = |class: &str| read(receipt, &["classes", class, "sizing"]);
    alike(
        sizing("host-loss"),
        &j(
            r#"[{"scenario": "standby-takeover", "label": "conditional scenario",
                "probability": "not identified", "binding": "volume_read", "withheld": null,
                "verdict": "none"}]"#,
        ),
    );
    let scenarios: Vec<&str> = items(sizing("actual-volume-loss"))
        .iter()
        .map(|entry| word(read(entry, &["scenario"])))
        .collect();
    assert_eq!(scenarios, ["actual-volume-loss"]);
    assert!(items(sizing("same-host-restart")).is_empty());
    assert!(items(sizing("controller-reset")).is_empty());
    assert_eq!(
        word(read(receipt, &["evidence", "sizing"])),
        canonical(&result_under(row, "s"))
    );
}

#[test]
fn the_inputs_file_is_refused_off_its_shape() {
    for (row, result, fake) in carried("the_inputs_file_is_refused_off_its_shape", 7) {
        let refusal = result.expect_err("each inputs file is refused");
        assert_eq!(refusal.kind(), Kind::Refused, "{}", name(row));
        assert!(
            refusal.sentence().contains(text(held(row, "contains"))),
            "{}: {:?}",
            name(row),
            refusal.sentence()
        );
        assert!(fake.log.is_empty(), "{}", name(row));
    }
    assert_eq!(calls_of("judge/lane"), ["w"]);
    for late in ["packages", "comparisons", "sizing"] {
        let row = row(&format!("judge/lane-then-{late}-refused"));
        assert_eq!(word(held(row, "control")), "judge/lane");
        let (result, fake) = replayed(row);
        let refusal = result.expect_err("the late member is refused");
        assert_eq!(failed(&refusal), recorded_outcome(row), "{late}");
        assert_eq!(refusal.kind(), Kind::Refused, "{late}");
        assert!(fake.log.is_empty(), "{late}");
    }
}

#[test]
fn lane_identities_are_keyed_by_job_and_module() {
    let case = "lane_identities_are_keyed_by_job_and_module";
    let (_, receipt, fake) = carried(case, 1).remove(0);
    assert_eq!(
        fake.log,
        [
            format!("lane 'a b' None 'x' '{REV}'"),
            format!("lane 'a' Some('b') 'y' '{REV}'")
        ]
    );
    let receipt = &receipt.expect("the two lanes are judged");
    assert_eq!(
        sorted(keys(read(receipt, &["evidence", "lanes"]))),
        [r#"["a b", null]"#, r#"["a", "b"]"#]
    );
}

#[test]
fn the_carried_cases_make_70_calls_of_judge() {
    let carried = rows().filter(|row| row.get("case").is_some()).count();
    assert_eq!(carried, 70);
}

fn hex(word: &str, len: usize) -> bool {
    word.len() == len && word.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[test]
fn the_document_names_its_recording_the_judge_and_the_context_file() {
    let (first, head) = VALUES.iter().next().expect("the document holds members");
    assert_eq!(*first, "recorded");
    let head = object(head);
    assert!(hex(word(held(head, "commit")), 40));
    assert!(hex(word(held(head, "judge_sha256")), 64));
    for key in ["python", "command"] {
        assert!(!text(held(head, key)).is_empty(), "{key}");
    }
    names_context(&VALUES);
    let mut other = VALUES.clone();
    let Some(Value::Object(recorded)) = other.get_mut("recorded") else {
        panic!("the document names its recording");
    };
    let Some(Value::Object(context)) = recorded.get_mut("context") else {
        panic!("the recording names its context");
    };
    context.insert("commit", s(&"0".repeat(40)));
    let named = std::panic::catch_unwind(|| names_context(&other));
    assert!(named.is_err(), "a document of another context is refused");
    assert!(include_str!("judge_recorded.json").len() < 1_048_576);
}

#[test]
fn the_envelope_and_the_input_keys_are_the_receipts_and_the_sorted_five() {
    assert!(identical(
        &ENVELOPE,
        &j(r#"{"version": 1, "section": "acceptance"}"#)
    ));
    assert_eq!(
        INPUT_KEYS,
        ["comparisons", "lanes", "packages", "revision", "sizing"]
    );
    assert!(INPUT_KEYS.is_sorted());
}

const KEYS_SENTENCE: &str = "malformed inputs file: keys within {'comparisons', 'lanes', 'packages', \
                             'revision', 'sizing'}";

#[test]
fn the_sentence_of_the_keys_lists_the_five_in_code_point_order_where_the_script_lists_a_set() {
    let mut count = 0;
    for row in rows().filter(|row| stated(row) == Some("set")) {
        count += 1;
        assert_eq!(
            outcome(row),
            Outcome::Refused(Text::from(KEYS_SENTENCE)),
            "{}",
            name(row)
        );
        let recorded = word(held(row, "refused"));
        let listed = recorded
            .strip_prefix("malformed inputs file: keys within {")
            .and_then(|rest| rest.strip_suffix('}'))
            .unwrap_or_else(|| panic!("{recorded}"));
        let names: Vec<String> = INPUT_KEYS.iter().map(|key| format!("'{key}'")).collect();
        let mut held: Vec<&str> = listed.split(", ").collect();
        assert_eq!(held.len(), 5, "{recorded}");
        held.sort_unstable();
        assert_eq!(held, names, "{recorded}");
    }
    assert_eq!(count, 6);
}

#[test]
fn an_unassigned_code_point_in_a_package_name_is_written_as_itself() {
    let row = row("check_inputs/record/package-unassigned");
    assert_eq!(stated(row), Some("unassigned"));
    assert_eq!(
        outcome(row),
        Outcome::Refused(Text::from(
            "malformed inputs file: packages name paths of ['CR-\u{378}', 'PK-1'] only"
        ))
    );
    assert_eq!(
        word(held(row, "refused")),
        "malformed inputs file: packages name paths of ['CR-\\u0378', 'PK-1'] only"
    );
    let control = self::row(word(held(row, "control")));
    assert_eq!(stated(control), None);
    assert_eq!(
        outcome(control),
        Outcome::Refused(Text::from(
            "malformed inputs file: packages name paths of ['CR-\u{e9}', 'PK-1'] only"
        ))
    );
}

#[test]
fn each_refusal_of_the_inputs_file_fires_alone_beside_a_control_that_passes() {
    let framed = "['actual-volume-loss', 'host-loss', 'same-host-restart']";
    let comparisons = format!("malformed inputs file: comparisons name paths of {framed} only");
    let rules = [
        ("check_inputs/extra-key", KEYS_SENTENCE),
        (
            "check_inputs/revision-41",
            "malformed inputs file: no 40-hex revision",
        ),
        (
            "check_inputs/lane-without-evidence",
            "malformed inputs file: a lane is not {job, module, evidence}",
        ),
        (
            "check_inputs/two-lanes-one-module",
            "malformed inputs file: two lanes name one job and module",
        ),
        (
            "check_inputs/packages-unknown",
            "malformed inputs file: packages name paths of ['CR-1', 'PK-1'] only",
        ),
        ("check_inputs/comparisons-unknown", comparisons.as_str()),
        (
            "check_inputs/sizing-zero",
            "malformed inputs file: sizing names an inputs file",
        ),
    ];
    for (named, sentence) in rules {
        let row = row(named);
        assert_eq!(
            outcome(row),
            Outcome::Refused(Text::from(sentence)),
            "{named}"
        );
        let control = self::row(word(held(row, "control")));
        assert_eq!(outcome(control), Outcome::Passed, "{named}");
    }
    let earlier = [
        ("keys-then-revision", 0),
        ("revision-then-lanes", 1),
        ("lanes-then-two-lanes", 2),
        ("two-lanes-then-packages", 3),
        ("packages-then-comparisons", 4),
        ("comparisons-then-sizing", 5),
    ];
    for (named, rule) in earlier {
        let row = row(&format!("check_inputs/order/{named}"));
        assert_eq!(
            outcome(row),
            Outcome::Refused(Text::from(rules[rule].1)),
            "{named}"
        );
        let later = self::row(word(held(row, "control")));
        assert_eq!(
            outcome(later),
            Outcome::Refused(Text::from(rules[rule + 1].1)),
            "{named}"
        );
    }
}

#[test]
fn a_record_the_inputs_check_cannot_read_faults_behind_the_first_four_rules() {
    let mut count = 0;
    for row in rows().filter(|row| name(row).ends_with("-behind-revision")) {
        count += 1;
        assert_eq!(
            outcome(row),
            Outcome::Refused(Text::from("malformed inputs file: no 40-hex revision")),
            "{}",
            name(row)
        );
        let control = self::row(word(held(row, "control")));
        assert_eq!(outcome(control), Outcome::Fault, "{}", name(control));
    }
    assert_eq!(count, 6);
    for (named, sentence) in [
        ("lanes", "a lane is not {job, module, evidence}"),
        ("two-lanes", "two lanes name one job and module"),
    ] {
        let row = row(&format!("check_inputs/record/classes-list-behind-{named}"));
        let sentence = format!("malformed inputs file: {sentence}");
        assert_eq!(outcome(row), Outcome::Refused(Text::from(sentence)));
        let control = self::row(word(held(row, "control")));
        assert_eq!(outcome(control), Outcome::Fault, "{named}");
    }
    let unordered = row("check_inputs/record/packages-do-not-order");
    assert!(object(held(unordered, "inputs")).get("packages").is_none());
    assert_eq!(outcome(unordered), Outcome::Fault);
    let listed = row("check_inputs/record/only-package-a-list");
    assert_eq!(outcome(listed), Outcome::Fault);
    assert_eq!(
        outcome(self::row(word(held(listed, "control")))),
        Outcome::Passed
    );
    let unframed = row("check_inputs/record/class-lacks-frame-behind-packages");
    assert_eq!(outcome(unframed), Outcome::Fault);
    let packages = "malformed inputs file: packages name paths of";
    assert_eq!(
        outcome(self::row(word(held(unframed, "control")))),
        Outcome::Refused(Text::from(format!("{packages} ['CR-1', 'PK-1'] only")))
    );
    let third = row("check_inputs/record/a-third-package");
    assert_eq!(
        keys(read(&world_of(third).0, &["classes"])).last(),
        Some(&"actual-volume-loss")
    );
    assert_eq!(
        outcome(third),
        Outcome::Refused(Text::from(format!(
            "{packages} ['AA-1', 'CR-1', 'PK-1'] only"
        )))
    );
}

fn utf8(paths: &[Text]) -> Vec<String> {
    paths
        .iter()
        .map(|path| path.to_str().expect("a path is UTF-8").to_owned())
        .collect()
}

fn run_of(named: &str) -> (Value, Vec<String>) {
    let (result, calls) = judged(row(named));
    let receipt = result.unwrap_or_else(|refusal| panic!("{named}: {refusal:?}"));
    (Value::Object(receipt), utf8(&calls))
}

fn receipt_of(named: &str) -> Value {
    run_of(named).0
}

fn calls_of(named: &str) -> Vec<String> {
    utf8(&judged(row(named)).1)
}

fn log_of(named: &str) -> Vec<String> {
    replayed(row(named)).1.log
}

const OTHER_REV: &str = "dddddddddddddddddddddddddddddddddddddddd";

struct InTurn {
    answers: Vec<Value>,
    log: Vec<String>,
}

impl Judges for InTurn {
    fn lane(
        &mut self,
        job: &Text,
        module: Option<&Text>,
        evidence: &Text,
        revision: &Text,
    ) -> Result<Value, Refusal> {
        self.log
            .push(format!("lane {job:?} {module:?} {evidence:?} {revision:?}"));
        Ok(self.answers.remove(0))
    }

    fn package(&mut self, path: &Text) -> Result<Value, Refusal> {
        panic!("no package is named, yet {path:?} is judged");
    }

    fn comparison(&mut self, path: &Text) -> Result<Value, Refusal> {
        panic!("no comparison is named, yet {path:?} is judged");
    }

    fn sizing(&mut self, path: &Text) -> Result<Value, Refusal> {
        panic!("no sizing file is named, yet {path:?} is judged");
    }
}

#[test]
fn two_lanes_of_one_evidence_path_are_each_judged_and_named_by_their_own_result() {
    let row = row("judge/two-lanes-one-path");
    let (record, ctx) = world_of(row);
    let first = result_under(row, "w");
    let mut second = first.clone();
    let Value::Object(fields) = &mut second else {
        panic!("a lane result is an object");
    };
    fields.insert("receipt_sha256", s("second"));
    let mut judges = InTurn {
        answers: vec![first.clone(), second],
        log: Vec::new(),
    };
    let receipt = judge(
        &record,
        held(row, "inputs"),
        &ctx,
        &mut judges,
        &ones(),
        &twos(),
        &recorded_digest(),
    )
    .expect("the two lanes are judged");
    assert_eq!(judges.log, log_of("judge/two-lanes-one-path"));
    assert!(judges.answers.is_empty());
    let lanes = read(&Value::Object(receipt), &["evidence", "lanes"]).clone();
    assert_eq!(keys(&lanes), [WORKSPACE, r#"["quint", "m"]"#]);
    assert_eq!(
        read(&lanes, &[WORKSPACE, "receipt_sha256"]),
        read(&first, &["receipt_sha256"])
    );
    assert_eq!(
        read(&lanes, &[r#"["quint", "m"]"#, "receipt_sha256"]),
        &s("second")
    );
}

#[test]
fn a_result_that_edits_no_earlier_whole_value_is_refused_by_its_place() {
    let whole = j(r#"{"result": {"a": 1}}"#);
    let of = |base: u64| j(&format!(r#"{{"of": {base}, "edits": []}}"#));
    let read = |results: Vec<Value>, at: u64| {
        std::panic::catch_unwind(move || stand_in_among(&results, &j(&at.to_string())))
    };
    let found = read(vec![whole.clone(), of(0)], 1).expect("an earlier whole value is edited");
    assert_eq!(found, Ok(j(r#"{"a": 1}"#)));
    for (results, at) in [
        (vec![whole.clone(), of(1)], 1),
        (vec![whole.clone(), of(2), whole.clone()], 1),
        (vec![whole.clone(), of(0), of(1)], 2),
        (vec![j(r#"{"refusal": "no"}"#), of(0)], 1),
        (vec![whole.clone(), of(5)], 1),
        (vec![j("3"), of(0)], 1),
        (
            vec![whole.clone(), j(r#"{"result": {}, "of": 0, "edits": []}"#)],
            1,
        ),
        (
            vec![
                whole.clone(),
                j(r#"{"result": {}, "of": 0, "edits": []}"#),
                of(1),
            ],
            2,
        ),
    ] {
        let panic = read(results, at).expect_err("the base is refused");
        let message = panic.downcast_ref::<String>().expect("a formatted panic");
        assert!(
            message.starts_with(&format!("the result at {at} edits a whole value")),
            "{message}"
        );
    }
    let past = read(vec![whole], 3).expect_err("a place past the end is refused");
    assert_eq!(
        past.downcast_ref::<String>().map(String::as_str),
        Some("no result stands at the place 3")
    );
}

#[test]
fn the_judges_after_one_that_errs_or_returns_another_shape_are_still_called() {
    let (control, every) = replayed(row("judge/every-judge"));
    let control = Value::Object(control.expect("every judge's result is a receipt"));
    let every = every.log;
    assert_eq!(every.len(), 7);
    let erred = row("judge/early-errors");
    let (result, fake) = replayed(erred);
    assert_eq!(fake.log, every);
    let receipt = result.expect("a judge's error is written as missing");
    assert_eq!(digests(&receipt), recorded_outcome(erred));
    let evidence = read(&Value::Object(receipt), &["evidence"]).clone();
    assert_eq!(
        word(read(&evidence, &["lanes", WORKSPACE])),
        "refused: Refusal: the lane judge read no receipt"
    );
    assert_eq!(
        word(read(&evidence, &["packages", "CR-1"])),
        "refused: Fault: no campaign"
    );
    for path in [
        ["lanes", r#"["quint", null]"#],
        ["packages", "PK-1"],
        ["comparisons", "host-loss"],
    ] {
        assert!(
            identical(
                read(&evidence, &path),
                read(read(&control, &["evidence"]), &path)
            ),
            "{path:?}"
        );
    }
    assert!(identical(
        read(&evidence, &["sizing"]),
        read(&control, &["evidence", "sizing"])
    ));
    let (result, fake) = replayed(row("judge/early-shape"));
    assert_eq!(result.map_err(|refusal| refusal.kind()), Err(Kind::Fault));
    assert_eq!(fake.log, every);
}

#[test]
fn the_reopen_claim_gives_its_reasons_in_the_order_of_the_requirements_and_of_their_records() {
    let unrun = |key: &str, record: &str| {
        format!("{key} record {record} is uncredited: no lane evidence for job workspace")
    };
    let namespace = unrun("namespace", "store-namespace-fixture");
    let split = receipt_of("judge/reopen-no-lane");
    assert_eq!(verdict(read(&split, &["reopen"])), "closed");
    assert_eq!(
        reasons(&split, &["reopen", "reasons"]),
        [namespace.clone(), unrun("coverage", COVERAGE_RECORD)]
    );
    let control = receipt_of("judge/reopen");
    assert_eq!(verdict(read(&control, &["reopen"])), "open");
    let turned = receipt_of("judge/reopen-order");
    assert_eq!(
        keys(read(&turned, &["reopen", "requires"])),
        ["coverage", "namespace"]
    );
    assert_eq!(
        reasons(&turned, &["reopen", "reasons"]),
        [
            "no coverage record".to_owned(),
            namespace,
            unrun("namespace", COVERAGE_RECORD)
        ]
    );
}

#[test]
fn a_lane_that_the_reopen_claim_alone_reads_faults_judge_where_it_lacks_obligations() {
    let row = row("judge/reopen-apart-lacks-obligations");
    let (result, fake) = replayed(row);
    assert_eq!(result.map_err(|refusal| refusal.kind()), Err(Kind::Fault));
    assert_eq!(fake.log.len(), 1);
    let control = receipt_of(word(held(row, "control")));
    assert_eq!(verdict(read(&control, &["reopen"])), "open");
    assert_eq!(
        keys(read(&control, &["evidence", "lanes"])),
        [r#"["workspace", "reopen"]"#]
    );
}

#[test]
fn of_two_lanes_of_one_job_and_module_the_last_is_identified_at_the_firsts_place() {
    let twice = row("identities/one-job-and-module-twice");
    let Outcome::Identities(found) = outcome(twice) else {
        panic!("the two lanes are identified");
    };
    let lanes = read(&Value::Object(found), &["lanes"]).clone();
    assert_eq!(keys(&lanes), [r#"["a", null]"#, r#"["b", null]"#]);
    assert_eq!(read(&lanes, &[r#"["a", null]"#, "receipt_sha256"]), &s("c"));
    for shape in ["null", "list"] {
        let replaced = row(&format!("identities/replaced-lane-{shape}"));
        assert!(agrees(&outcome(replaced), &outcome(twice)), "{shape}");
        let standing = row(&format!("identities/standing-lane-{shape}"));
        assert_eq!(outcome(standing), Outcome::Fault, "{shape}");
    }
}

const WORKSPACE: &str = r#"["workspace", null]"#;

#[test]
fn a_judges_refusal_and_fault_read_refused_in_the_identity_the_citation_and_the_reopen_claim() {
    for (named, class) in [
        ("judge/reopen-refusal", "Refusal"),
        ("judge/reopen-fault", "Fault"),
    ] {
        let receipt = receipt_of(named);
        let reason = format!("refused: {class}: the lane judge read no receipt");
        assert_eq!(
            word(read(&receipt, &["evidence", "lanes", WORKSPACE])),
            reason,
            "{named}"
        );
        let cite = read(
            kind(&receipt, "host-loss", "safety", "simulation"),
            &["citations", "0"],
        );
        assert_eq!(verdict(cite), "inconclusive");
        assert_eq!(reasons(cite, &["reasons"]), [reason.as_str()]);
        assert_eq!(read(cite, &["identity"]), &Value::Null);
        let closed: Vec<String> = [
            "namespace record store-namespace",
            "coverage record store-coverage",
        ]
        .iter()
        .map(|record| format!("{record}-fixture is uncredited: {reason}"))
        .collect();
        assert_eq!(reasons(&receipt, &["reopen", "reasons"]), closed);
    }
    let control = receipt_of("judge/reopen");
    assert_eq!(verdict(read(&control, &["reopen"])), "open");
    let two = receipt_of("judge/reopen-two-reasons");
    assert_eq!(
        reasons(&two, &["reopen", "reasons"])[0],
        "namespace record store-namespace-fixture is uncredited: c2: c2 reason; c1: c1 reason"
    );
    for (named, path, reason) in [
        (
            "judge/package-fault",
            ["packages", "CR-1"],
            "refused: Fault: no campaign",
        ),
        (
            "judge/package-refusal",
            ["packages", "CR-1"],
            "refused: Refusal: no campaign",
        ),
        (
            "judge/comparison-fault",
            ["comparisons", "host-loss"],
            "refused: Fault: no campaign",
        ),
        (
            "judge/comparison-refusal",
            ["comparisons", "host-loss"],
            "refused: Refusal: no campaign",
        ),
    ] {
        let receipt = receipt_of(named);
        assert_eq!(
            word(read(read(&receipt, &["evidence"]), &path)),
            reason,
            "{named}"
        );
    }
    for (named, reason) in [
        (
            "judge/sizing-result-fault",
            "refused: Fault: the sizing judge read no worksheet",
        ),
        (
            "judge/sizing-result-refused",
            "refused: Refusal: no sizing inputs",
        ),
    ] {
        let receipt = receipt_of(named);
        assert_eq!(word(read(&receipt, &["evidence", "sizing"])), reason);
    }
}

#[test]
fn a_refusal_or_a_fault_outside_the_judges_leaves_judge_with_no_receipt() {
    let prefix = Text::from("malformed acceptance record: keys are not ");
    for named in ["judge/record-refused", "judge/record-and-inputs-refused"] {
        let (result, calls) = judged(row(named));
        let refusal = result.expect_err("the record is refused");
        assert_eq!(refusal.kind(), Kind::Refused, "{named}");
        assert!(refusal.sentence().starts_with(&prefix), "{named}");
        assert!(calls.is_empty(), "{named}");
    }
    assert_eq!(calls_of("judge/lane"), ["w"]);
    let behind_the_judges = [
        "judge/sizing-result-list",
        "judge/sizing-result-number",
        "judge/sizing-result-text",
        "judge/lane-result-list",
        "judge/lane-result-null",
        "judge/lane-lacks-receipt-digest",
        "judge/lane-lacks-obligations",
        "judge/reopen-missing-null",
        "judge/reopen-lacks-obligations",
        "judge/package-lacks-campaign",
        "judge/package-lacks-verdicts",
        "judge/package-result-text",
        "judge/comparison-lacks-receipt",
        "judge/comparison-receipt-list",
        "judge/comparison-receipt-lacks-campaign",
        "judge/comparison-lacks-revision",
    ];
    for named in behind_the_judges {
        let row = row(named);
        let (result, calls) = judged(row);
        assert_eq!(
            result.map_err(|refusal| refusal.kind()),
            Err(Kind::Fault),
            "{named}"
        );
        assert_eq!(calls.len(), 1, "{named}");
        let control = self::row(word(held(row, "control")));
        assert!(judged(control).0.is_ok(), "{named}");
    }
    for named in ["judge/record-fault", "judge/context-fault"] {
        let (result, calls) = judged(row(named));
        assert_eq!(
            result.map_err(|refusal| refusal.kind()),
            Err(Kind::Fault),
            "{named}"
        );
        assert!(calls.is_empty(), "{named}");
    }
    let every = calls_of("judge/every-judge");
    assert_eq!(every.len(), 7);
    for named in [
        "judge/preservation-lacks-qualified",
        "judge/frame-lacks-population-manifest",
        "judge/statistics-lack-power",
    ] {
        let (result, calls) = judged(row(named));
        assert_eq!(
            result.map_err(|refusal| refusal.kind()),
            Err(Kind::Fault),
            "{named}"
        );
        assert_eq!(utf8(&calls), every, "{named}");
    }
    assert!(judged(row("judge/plain")).0.is_ok());
}

#[test]
fn a_result_that_holds_missing_reads_as_refused_and_is_identified_by_the_truth_of_missing() {
    let lane = |receipt: &Value| -> (Value, Value) {
        let cite = read(
            kind(receipt, "host-loss", "safety", "simulation"),
            &["citations", "0"],
        );
        (
            read(receipt, &["evidence", "lanes", WORKSPACE]).clone(),
            j(&format!(
                "[{}, {}]",
                json::line(read(cite, &["verdict"])),
                json::line(read(cite, &["reasons"]))
            )),
        )
    };
    let (identity, cite) = lane(&receipt_of("judge/lane"));
    assert_eq!(
        keys(&identity),
        [
            "credited",
            "refusals",
            "blocked",
            "receipt_sha256",
            "judge_sha256"
        ]
    );
    assert!(identical(&cite, &j(r#"["pass", []]"#)));
    let (kept, cite) = lane(&receipt_of("judge/lane-holds-missing"));
    assert_eq!(kept, s("kept"));
    assert!(identical(&cite, &j(r#"["inconclusive", ["kept"]]"#)));
    let (null, cite) = lane(&receipt_of("judge/lane-missing-null"));
    assert!(identical(&null, &identity));
    assert!(identical(&cite, &j(r#"["inconclusive", [null]]"#)));
    let (empty, cite) = lane(&receipt_of("judge/lane-missing-empty"));
    assert!(identical(&empty, &identity));
    assert!(identical(&cite, &j(r#"["inconclusive", [""]]"#)));
    for (named, path, cited) in [
        (
            "package",
            ["packages", "CR-1"],
            ("controller-reset", "safety"),
        ),
        (
            "comparison",
            ["comparisons", "host-loss"],
            ("host-loss", "progress"),
        ),
    ] {
        let hardware = |receipt: &Value| -> Vec<Value> {
            let cite = read(
                kind(receipt, cited.0, cited.1, "hardware"),
                &["citations", "0"],
            );
            vec![
                read(read(receipt, &["evidence"]), &path).clone(),
                read(cite, &["verdict"]).clone(),
                read(cite, &["reasons"]).clone(),
            ]
        };
        let plain = hardware(&receipt_of(&format!("judge/{named}")));
        assert_eq!(
            keys(&plain[0]),
            ["campaign_sha256", "receipt_sha256"],
            "{named}"
        );
        let kept = hardware(&receipt_of(&format!("judge/{named}-holds-missing")));
        assert_eq!(kept, [s("kept"), s("inconclusive"), j(r#"["kept"]"#)]);
        let null = hardware(&receipt_of(&format!("judge/{named}-missing-null")));
        assert_eq!(keys(&null[0]), ["campaign_sha256", "receipt_sha256"]);
        assert_eq!(null[1..], [s("inconclusive"), j("[null]")]);
    }
    assert_eq!(outcome(row("judge/reopen-missing-null")), Outcome::Fault);
    assert!(judged(row("judge/reopen-holds-missing")).0.is_ok());
}

#[test]
fn the_judges_are_called_for_lanes_packages_each_comparison_path_once_and_sizing() {
    let lanes =
        ["workspace", "long-run", "quint"].map(|job| format!("lane '{job}' None '{job}' '{REV}'"));
    let rest = [
        "package 'cr'",
        "package 'pk'",
        "comparison 'cmp'",
        "sizing 's'",
    ];
    let mut expected = lanes.to_vec();
    expected.extend(rest.map(str::to_owned));
    assert_eq!(log_of("judge/every-judge"), expected);
    assert_eq!(
        log_of("judge/two-lanes-one-path"),
        [
            format!("lane 'workspace' None 'w' '{OTHER_REV}'"),
            format!("lane 'quint' Some('m') 'w' '{OTHER_REV}'")
        ]
    );
    let paths = ["comparison 'z'", "comparison 'a'"];
    let mut receipts = BTreeMap::new();
    for named in [
        "judge/two-paths-turned",
        "judge/three-classes-two-paths",
        "judge/classes-turned",
        "judge/first-path-refused",
        "judge/two-paths-fault",
    ] {
        assert_eq!(stated(row(named)), Some("order"), "{named}");
        let (result, fake) = replayed(row(named));
        assert_eq!(fake.log, paths, "{named}");
        receipts.insert(named, result.map(Value::Object));
    }
    let mut receipt = |named: &str| {
        receipts
            .remove(named)
            .expect("the row was replayed")
            .unwrap_or_else(|refusal| panic!("{named}: {refusal:?}"))
    };
    let refused = receipt("judge/first-path-refused");
    let compared = read(&refused, &["evidence", "comparisons"]);
    assert_eq!(
        word(read(compared, &["host-loss"])),
        "refused: Refusal: no campaign"
    );
    assert_eq!(
        keys(read(compared, &["same-host-restart"])),
        ["campaign_sha256", "receipt_sha256"]
    );
    let turned = receipt("judge/classes-turned");
    let compared = read(&turned, &["evidence", "comparisons"]);
    assert_eq!(
        keys(compared),
        ["same-host-restart", "host-loss", "actual-volume-loss"]
    );
    assert!(identical(
        read(compared, &["same-host-restart"]),
        read(compared, &["actual-volume-loss"])
    ));
    assert!(!identical(
        read(compared, &["same-host-restart"]),
        read(compared, &["host-loss"])
    ));
    let (turned, calls) = run_of("judge/packages-turned");
    assert_eq!(calls, ["pk", "cr"]);
    assert_eq!(
        keys(read(&turned, &["evidence", "packages"])),
        ["PK-1", "CR-1"]
    );
    let (refused, calls) = run_of("judge/shared-refusal");
    assert_eq!(calls, ["z"]);
    for class in ["host-loss", "same-host-restart"] {
        assert_eq!(
            word(read(&refused, &["evidence", "comparisons", class])),
            "refused: Refusal: no campaign"
        );
    }
    assert_eq!(calls_of("judge/one-path-two-classes"), ["z"]);
    for named in ["judge/two-paths-turned", "judge/three-classes-two-paths"] {
        let receipt = receipt(named);
        assert_eq!(
            verdict(kind(&receipt, "host-loss", "progress", "hardware")),
            "pass",
            "{named}"
        );
        assert_eq!(
            verdict(kind(&receipt, "same-host-restart", "progress", "hardware")),
            "fail",
            "{named}"
        );
        if named != "judge/three-classes-two-paths" {
            continue;
        }
        let comparisons = read(&receipt, &["evidence", "comparisons"]);
        assert_eq!(
            keys(comparisons),
            ["host-loss", "same-host-restart", "actual-volume-loss"]
        );
        assert!(identical(
            read(comparisons, &["host-loss"]),
            read(comparisons, &["actual-volume-loss"])
        ));
        assert!(!identical(
            read(comparisons, &["host-loss"]),
            read(comparisons, &["same-host-restart"])
        ));
    }
    let faulted = receipts
        .remove("judge/two-paths-fault")
        .expect("the row was replayed");
    assert_eq!(faulted.map_err(|refusal| refusal.kind()), Err(Kind::Fault));
}

#[test]
fn sizing_is_judged_where_the_inputs_file_names_it_and_identified_by_its_truth() {
    for named in ["judge/plain", "judge/sizing-null", "judge/empty-members"] {
        let (receipt, calls) = run_of(named);
        assert!(calls.is_empty(), "{named}");
        assert_eq!(read(&receipt, &["evidence", "sizing"]), &Value::Null);
        assert_eq!(
            read(&receipt, &["evidence"]),
            &j(r#"{"lanes": {}, "packages": {}, "comparisons": {}, "sizing": null}"#)
        );
    }
    let (sized, calls) = run_of("judge/sizing");
    assert_eq!(calls, ["s"]);
    let digest = canonical(&result_under(row("judge/sizing"), "s"));
    assert_eq!(word(read(&sized, &["evidence", "sizing"])), digest);
    for (named, expected) in [
        ("empty", j("{}")),
        ("null", Value::Null),
        ("zero", j("0")),
        ("holds-missing", s("kept")),
    ] {
        let named = format!("judge/sizing-result-{named}");
        let (receipt, calls) = run_of(&named);
        assert_eq!(calls, ["s"], "{named}");
        assert!(
            identical(read(&receipt, &["evidence", "sizing"]), &expected),
            "{named}"
        );
    }
    let null = row("judge/sizing-result-missing-null");
    let receipt = receipt_of(name(null));
    assert_eq!(
        word(read(&receipt, &["evidence", "sizing"])),
        canonical(&result_under(null, "s"))
    );
}

#[test]
fn the_receipt_holds_its_members_in_order_and_the_callers_three_digests() {
    let row = row("judge/every-judge");
    let (record, ctx) = world_of(row);
    let mut fake = Fake::of(row);
    let digests = [Text::from("r"), Text::from("i"), Text::from("j")];
    let receipt = judge(
        &record,
        held(row, "inputs"),
        &ctx,
        &mut fake,
        &digests[0],
        &digests[1],
        &digests[2],
    )
    .expect("the full inputs are judged");
    let receipt = Value::Object(receipt);
    assert_eq!(
        keys(&receipt),
        [
            "envelope",
            "record_sha256",
            "inputs_sha256",
            "judge_sha256",
            "manifest_sha256",
            "catalog_sha256",
            "quint_sha256",
            "revision",
            "records",
            "population",
            "statistics",
            "gates",
            "unrun",
            "assumptions",
            "excluded",
            "retention",
            "reopen",
            "evidence",
            "classes",
            "verdict",
            "accepted"
        ]
    );
    for (key, digest) in ["record_sha256", "inputs_sha256", "judge_sha256"]
        .iter()
        .zip(&digests)
    {
        assert_eq!(read(&receipt, &[key]), &Value::String(digest.clone()));
    }
    assert_eq!(word(read(&receipt, &["revision"])), REV);
    assert_eq!(
        keys(read(&receipt, &["evidence"])),
        ["lanes", "packages", "comparisons", "sizing"]
    );
    assert_eq!(
        keys(read(&receipt, &["statistics"])),
        ["familywise_alpha", "power"]
    );
    assert_eq!(
        keys(read(&receipt, &["classes"])),
        keys(read(&record, &["classes"]))
    );
    let reopen = keys(read(&receipt, &["reopen"]));
    assert_eq!(reopen[reopen.len() - 2..], ["verdict", "reasons"]);
}

/// When a lane report has a `null` `judge_sha256`, `judge` opens the reopen claim and writes the
/// `null` into the lane's identity.
#[test]
fn a_lane_report_with_a_null_judge_digest_still_opens_the_reopen_claim() {
    let row = row("judge/reopen");
    let (record, ctx) = world_of(row);
    let mut fake = Fake::of(row);
    for (path, result) in &mut fake.results {
        if path.to_str() == Some("w") {
            let Ok(Value::Object(report)) = result else {
                panic!("the lane's report is an object");
            };
            report.insert("judge_sha256", Value::Null);
        }
    }
    let receipt = judge(
        &record,
        held(row, "inputs"),
        &ctx,
        &mut fake,
        &ones(),
        &twos(),
        &recorded_digest(),
    )
    .expect("the lane's report is judged");
    let receipt = Value::Object(receipt);
    assert_eq!(verdict(read(&receipt, &["reopen"])), "open");
    assert!(reasons(&receipt, &["reopen", "reasons"]).is_empty());
    let digest = ["evidence", "lanes", WORKSPACE, "judge_sha256"];
    assert_eq!(read(&receipt, &digest), &Value::Null);
    let control = receipt_of("judge/reopen");
    assert_eq!(verdict(read(&control, &["reopen"])), "open");
    assert_ne!(read(&control, &digest), &Value::Null);
}

/// When the statistics' `power` is `accepted` with a `null` value, the quantitative part of the
/// progress column of `host-loss` passes with no reason; with the status `provisional` it holds
/// the reason `power None is provisional`.
#[test]
fn an_accepted_power_with_a_null_value_adds_no_quantitative_reason() {
    let row = row("a_warm_class_passes_only_once_every_kind_and_owner_gate_is_lifted/1");
    let progress_under = |status: &str| {
        let (record, mut ctx) = world_of(row);
        ctx.records = keeping_digest(&ctx.records, RecordKind::Statistics, |document| {
            let Value::Object(document) = document else {
                panic!("the statistics are an object");
            };
            let power = format!(r#"{{"value": null, "status": "{status}"}}"#);
            document.insert("power", j(&power));
        });
        let receipt = judge(
            &record,
            held(row, "inputs"),
            &ctx,
            &mut Fake::of(row),
            &ones(),
            &twos(),
            &recorded_digest(),
        )
        .expect("the lifted world is judged");
        let receipt = Value::Object(receipt);
        read(column(&receipt, "host-loss", "progress"), &["quantitative"]).clone()
    };
    let accepted = progress_under("accepted");
    assert_eq!(verdict(&accepted), "pass");
    assert!(reasons(&accepted, &["reasons"]).is_empty());
    let provisional = progress_under("provisional");
    assert_eq!(verdict(&provisional), "inconclusive");
    assert_eq!(
        reasons(&provisional, &["reasons"]),
        ["power None is provisional"]
    );
}

#[path = "judge_calls_tests.rs"]
mod calls;

#[test]
fn a_judges_read_that_finds_no_room_is_written_as_a_fault_and_the_judgment_goes_on() {
    let row = row("judge/package-fault");
    let campaign = padded(r#"{"campaign": "c"}"#, "campaign");
    let what = Text::from("campaign");
    let parsed =
        |limit: usize| limited(limit, || crate::hit_gate::parse(campaign.as_bytes(), &what));
    assert!(
        parsed(usize::MAX).is_ok(),
        "the campaign reads with the limit lifted"
    );
    let unfit = parsed(UNFIT_LIMIT).expect_err("the campaign's value finds no room");
    assert!(unfit.is_unfit());
    let package = |fault: Option<&Refusal>| {
        let (record, ctx) = world_of(row);
        let mut fake = Fake::of(row);
        let faults = fake.results.iter_mut().filter(|held| held.1.is_err());
        let mut replaced = 0;
        for held in faults {
            held.1 = Err(fault
                .cloned()
                .unwrap_or_else(|| held.1.clone().unwrap_err()));
            replaced += 1;
        }
        assert_eq!(replaced, 1, "the row holds one judge's fault");
        let receipt = judge(
            &record,
            held(row, "inputs"),
            &ctx,
            &mut fake,
            &ones(),
            &twos(),
            &recorded_digest(),
        )
        .expect("the judgment goes on");
        let receipt = Value::Object(receipt);
        word(read(&receipt, &["evidence", "packages", "CR-1"])).to_owned()
    };
    assert_eq!(package(Some(&unfit)), "refused: Fault: ");
    let limb = limited(0, || crate::natural::Natural::from_u64(1).map(drop))
        .expect_err("the limb finds no room");
    assert_eq!(
        package(Some(&limb)),
        "refused: Fault: ",
        "a judge's own reservation"
    );
    assert_eq!(package(None), "refused: Fault: no campaign");
}

/// The evidence of a judge that ended in the marked fault is built by requests that can fail.
/// Under a limit of 0, which refuses the first request whatever it asks, and under a limit one
/// byte below each request that is larger than every request ahead of it,
/// `judged` returns the marked fault behind that one refused request: the key, the words, the words
/// again as the kind joins them, and the room of the entry's member. With no limit the evidence
/// is `{"missing": "refused: Fault: "}`.
#[test]
fn the_evidence_of_a_marked_fault_passes_the_mark_on_where_a_request_of_it_finds_no_room() {
    let rows = [
        ("the first request", 1),
        ("the key", 8),
        ("the words", 9),
        ("the words with their kind", 18),
        ("the entry's room", 4 * size_of::<(Text, Value)>()),
    ];
    assert!(rows.windows(2).all(|pair| pair[0].1 < pair[1].1));
    for (name, request) in rows {
        let (evidence, refused) = limited(request - 1, || {
            crate::heap::refusals(|| super::judged(Err(Refusal::unfit())))
        });
        assert!(evidence.is_err_and(|fault| fault.is_unfit()), "{name}");
        assert_eq!(refused, 1, "{name}: refused requests");
    }
    let evidence = super::judged(Err(Refusal::unfit())).expect("the evidence fits");
    assert_eq!(json::line(&evidence), r#"{"missing": "refused: Fault: "}"#);
}

/// `Handing` is a stand-in of the judges whose one comparison hands over a value made ahead of
/// the case's limit, which asks nothing of the allocator.
struct Handing(Option<Value>);

impl Judges for Handing {
    fn lane(&mut self, _: &Text, _: Option<&Text>, _: &Text, _: &Text) -> Result<Value, Refusal> {
        unreachable!("the case names no lane")
    }

    fn package(&mut self, _: &Text) -> Result<Value, Refusal> {
        unreachable!("the case names no package")
    }

    fn comparison(&mut self, _: &Text) -> Result<Value, Refusal> {
        Ok(self.0.take().expect("one comparison is judged once"))
    }

    fn sizing(&mut self, _: &Text) -> Result<Value, Refusal> {
        unreachable!("the case names no sizing file")
    }
}

/// Two classes that name one comparison file share its judgment, and each takes a copy by
/// requests that can fail. The shared value here is a text of 1,000 bytes that no fault made:
/// under a limit of 999 bytes its first copy finds no room, and `evidence` returns the marked
/// fault behind that one refused request. With no limit both classes hold the value.
#[test]
fn a_shared_comparison_whose_copy_finds_no_room_is_the_marked_fault() {
    let (revision, path) = (Text::from("revision"), Text::from("campaign.json"));
    let (first, second) = (Text::from("first"), Text::from("second"));
    let checked = Checked {
        revision: &revision,
        lanes: Vec::new(),
        packages: Vec::new(),
        comparisons: vec![(&first, &path), (&second, &path)],
        sizing: None,
        classes: Vec::new(),
    };
    let shared = Value::String(Text::from("x".repeat(1_000)));
    let mut judges = Handing(Some(shared.clone()));
    let (found, refused) = limited(999, || {
        crate::heap::refusals(|| evidence(&checked, &mut judges))
    });
    assert!(found.is_err_and(|fault| fault.is_unfit()));
    assert_eq!(refused, 1, "refused requests");
    let mut judges = Handing(Some(shared.clone()));
    let found = evidence(&checked, &mut judges).expect("the copies fit");
    assert_eq!(found.comparisons.get("first"), Some(&shared));
    assert_eq!(found.comparisons.get("second"), Some(&shared));
}

/// The roster of the lanes and the copy of each lane's job and module are made by requests that
/// can fail, ahead of the lane's judge. The lane here names a job and a module of 1,000 and 2,000
/// bytes: under a limit of 0 the roster finds no room, under 999 bytes the job's copy, and under
/// 1,999 bytes the module's, and `evidence` returns the marked fault behind that one refused
/// request with no judge called. A roster reserved by a request that cannot fail ends the
/// executable under the first limit.
#[test]
fn a_lane_roster_or_a_lane_s_name_that_finds_no_room_is_the_marked_fault() {
    let (revision, place) = (Text::from("revision"), Text::from("evidence"));
    let (job, module) = (Text::from("j".repeat(1_000)), Text::from("m".repeat(2_000)));
    let checked = Checked {
        revision: &revision,
        lanes: vec![Lane {
            job: &job,
            module: Some(&module),
            evidence: &place,
        }],
        packages: Vec::new(),
        comparisons: Vec::new(),
        sizing: None,
        classes: Vec::new(),
    };
    assert!(size_of::<LaneEntry>() < 1_000);
    for (name, limit) in [("the roster", 0), ("the job", 999), ("the module", 1_999)] {
        let mut judges = Handing(None);
        let (found, refused) = limited(limit, || {
            crate::heap::refusals(|| evidence(&checked, &mut judges))
        });
        assert!(found.is_err_and(|fault| fault.is_unfit()), "{name}");
        assert_eq!(refused, 1, "{name}: refused requests");
    }
}
