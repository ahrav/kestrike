use std::fs;
use std::sync::LazyLock;

use super::*;
use crate::heap::limited;
use crate::hit_gate::test_support::UNFIT_LIMIT;
use crate::json;
use crate::measurement_frame::bound::texts;
use crate::measurement_frame::test_support::{Opens, counts, items, members, padded_key};
use crate::paths::tests::Scratch;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("recorded_verdict.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

const BASE: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

const COMMIT: &str = "cccccccccccccccccccccccccccccccccccccccc";

const PLACE: &str = "<dir>";

const NESTED: &str = "<nested>";

const NOT_JSON: &str = "the target receipt is not JSON: ";

fn rows(section: &str) -> &'static [Value] {
    items(
        RECORDED
            .get(section)
            .unwrap_or_else(|| panic!("the recorded document holds {section}")),
    )
}

fn member<'a>(row: &'a Object, key: &str) -> &'a Value {
    row.get(key)
        .unwrap_or_else(|| panic!("{} holds {key}", case(row)))
}

fn case(row: &Object) -> String {
    match row.get("case") {
        Some(Value::String(case)) => case.to_string(),
        other => panic!("a row names its case, not {other:?}"),
    }
}

fn named(section: &str, name: &str) -> &'static Object {
    rows(section)
        .iter()
        .map(members)
        .find(|row| case(row) == name)
        .unwrap_or_else(|| panic!("{section} holds a row named {name}"))
}

/// `placed` replaces each `<nested>` in the JSON text of `value` with the key of 100,000 opening and
/// 100,000 closing brackets the recorder held, then each `<dir>` with `place` written as JSON string
/// content, so a quote or a backslash of `place` reaches the decoded value unchanged.
fn placed(value: &Value, place: &str) -> Value {
    let nested = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    let quoted = json::text(&string(place));
    let written = json::text(value)
        .replace(NESTED, &nested)
        .replace(PLACE, &quoted[1..quoted.len() - 1]);
    json::parse(&written).expect("a placed value is JSON")
}

/// `holds` accepts a [`Kind::Fault`] refusal where `expected` has a `raises` member, and an `Ok`
/// value whose JSON text is that of `expected`.
fn holds(found: Result<Value, Refusal>, expected: &Value) -> Result<(), String> {
    match (found, expected) {
        (Err(refusal), Value::Object(raised)) if raised.get("raises").is_some() => {
            if refusal.kind() == Kind::Fault {
                Ok(())
            } else {
                Err(format!("a refusal of another kind: {refusal}"))
            }
        }
        (Err(refusal), _) => Err(format!(
            "a refusal where the script gives a value: {refusal}"
        )),
        (Ok(found), expected) if json::text(&found) == json::text(expected) => Ok(()),
        (Ok(found), expected) => Err(format!(
            "{} where the script gives {}",
            json::text(&found),
            json::text(expected)
        )),
    }
}

/// `target_in` writes the `data` of a `cited` row's file object to its `name` under `place`, where the
/// row holds one, and returns the row's target placed under `place`.
fn target_in(row: &Object, place: &str) -> Value {
    if let Value::Object(file) = placed(member(row, "file"), place) {
        let (Some(Value::String(name)), Some(Value::String(data))) =
            (file.get("name"), file.get("data"))
        else {
            panic!("{} names its file and data", case(row));
        };
        fs::write(format!("{place}/{name}"), data.to_string()).expect("the file is written");
    }
    placed(member(row, "target"), place)
}

/// `citation` returns the recorder's pair, `[citation, null]` or `[null, problem]`, and passes a
/// [`Refusal`] on.
fn citation(found: Result<Result<Object, Text>, Refusal>) -> Result<Value, Refusal> {
    found.map(|citation| match citation {
        Ok(citation) => Value::Array(vec![Value::Object(citation), Value::Null]),
        Err(problem) => Value::Array(vec![Value::Null, Value::String(problem)]),
    })
}

/// `found` calls the library function for `section` on `row`; for a `cited` row it calls
/// [`target_in`] first.
fn found(section: &str, row: &Object, place: &str) -> Result<Value, Refusal> {
    let arg = |at: usize| &items(member(row, "args"))[at];
    match section {
        "authority_gaps" => authority_gaps(arg(0), arg(1), arg(2)).map(|gaps| texts(&gaps)),
        "cited" => citation(cited(&target_in(row, place), false)),
        "reader_verdicts" => reader_verdicts(arg(0), arg(1), arg(2))
            .map(|(readers, reasons)| Value::Array(vec![Value::Object(readers), texts(&reasons)])),
        "improvement" => improvement(arg(0), arg(1)).map(|reasons| texts(&reasons)),
        "bound_verdict" => bound_verdict(
            member(row, "section"),
            member(row, "h"),
            member(row, "validity"),
            member(row, "uncredited"),
            member(row, "statistics"),
            member(row, "frame"),
            member(row, "target"),
        )
        .map(Value::Object),
        "inner" => {
            let Value::Object(readers) = member(row, "readers") else {
                panic!("{} holds its readers as an object", case(row));
            };
            let gaps = items(member(row, "gaps"))
                .iter()
                .map(|gap| match gap {
                    Value::String(gap) => gap.clone(),
                    other => panic!("a gap is a text, not {other:?}"),
                })
                .collect();
            bound_verdict_by(
                member(row, "section"),
                &(readers.clone(), gaps),
                member(row, "validity"),
                member(row, "uncredited"),
                member(row, "statistics"),
                member(row, "frame"),
                member(row, "target"),
            )
            .map(Value::Object)
        }
        other => panic!("the recorded document holds no section {other}"),
    }
}

/// `receipt_path` is the `path` text of `target`'s `receipt`, where `target` holds one.
fn receipt_path(target: &Value) -> Option<&Text> {
    let Value::Object(target) = target else {
        return None;
    };
    let Some(Value::Object(receipt)) = target.get("receipt") else {
        return None;
    };
    match receipt.get("path") {
        Some(Value::String(path)) => Some(path),
        _ => None,
    }
}

/// `expected` is the recorded `cited` result of `row` placed under `place`. In a placed problem, the
/// placed receipt path between apostrophes becomes [`Text::repr`] of that path.
fn expected(row: &Object, place: &str) -> Value {
    let expected = placed(member(row, "result"), place);
    let target = placed(member(row, "target"), place);
    if let (Value::Array(pair), Some(path)) = (&expected, receipt_path(&target))
        && let [Value::Null, Value::String(problem)] = pair.as_slice()
    {
        let moved = problem
            .to_string()
            .replace(&format!("'{path}'"), &path.repr());
        return Value::Array(vec![Value::Null, string(&moved)]);
    }
    expected
}

/// `cut` normalizes a matching problem prefix when `expected` is `[null, problem]` and `problem`
/// starts with [`NOT_JSON`] or, for `Some(path)`, with
/// `format!("target receipt {} is unreadable: ", path.repr())`. If `found` is `Ok([null, problem])`
/// with the same prefix, `cut` returns `(Ok([null, prefix]), [null, prefix])`, because the parser
/// or the read supplies the suffix. Otherwise, `cut` returns `(found, expected)` unchanged.
fn cut(
    found: Result<Value, Refusal>,
    expected: Value,
    path: Option<&Text>,
) -> (Result<Value, Refusal>, Value) {
    let Value::Array(pair) = &expected else {
        return (found, expected);
    };
    let [Value::Null, Value::String(problem)] = pair.as_slice() else {
        return (found, expected);
    };
    let problem = problem.to_string();
    let mut leads = vec![NOT_JSON.to_owned()];
    if let Some(path) = path {
        leads.push(format!("target receipt {} is unreadable: ", path.repr()));
    }
    let Some(prefix) = leads.into_iter().find(|lead| problem.starts_with(lead)) else {
        return (found, expected);
    };
    let kept = Value::Array(vec![Value::Null, string(&prefix)]);
    match found {
        Ok(Value::Array(pair))
            if matches!(pair.as_slice(), [Value::Null, Value::String(problem)]
                if problem.to_string().starts_with(&prefix)) =>
        {
            (Ok(kept.clone()), kept)
        }
        other => (other, expected),
    }
}

/// `replay` runs the library on one recorded row of `section` and compares its result with the
/// recorded one, each `cited` row in a scratch directory of its own under `parent`.
fn replay(section: &str, row: &Object, parent: &std::path::Path) -> Result<(), String> {
    if section != "cited" {
        return holds(found(section, row, ""), member(row, "result"));
    }
    let scratch = Scratch::under(parent, "verdict");
    let place = scratch.0.to_str().expect("the scratch path is UTF-8");
    let path = receipt_path(&placed(member(row, "target"), place)).cloned();
    let (result, expected) = cut(
        found(section, row, place),
        expected(row, place),
        path.as_ref(),
    );
    holds(result, &expected)
}

const SECTIONS: [&str; 6] = [
    "authority_gaps",
    "cited",
    "reader_verdicts",
    "improvement",
    "bound_verdict",
    "inner",
];

fn temporary() -> std::path::PathBuf {
    std::env::temp_dir()
        .canonicalize()
        .expect("the temporary directory resolves")
}

#[test]
fn the_library_gives_every_recorded_row_its_recorded_result() {
    let mut wrong = Vec::new();
    let mut count = 0;
    let parent = temporary();
    for section in SECTIONS {
        for row in rows(section).iter().map(members) {
            if let Err(why) = replay(section, row, &parent) {
                wrong.push(format!("{section}: {}: {why}", case(row)));
            }
            count += 1;
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {count} rows differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    assert_eq!(count, 322, "the recorded document holds every row");
}

fn revision(commit: &str, patch: &str) -> Value {
    let mut revision = Object::new();
    revision.insert("commit", string(commit));
    revision.insert("patch_sha256", string(patch));
    Value::Object(revision)
}

fn gated(verdict: &str, main: Option<&str>) -> Value {
    let mut h = Object::new();
    h.insert("verdict", string(verdict));
    match main {
        Some(main) => {
            let mut gate = Object::new();
            gate.insert("main", string(main));
            h.insert("gate", Value::Object(gate));
        }
        None => h.insert("reasons", Value::Array(Vec::new())),
    }
    Value::Object(h)
}

fn readers(hit: &str) -> Object {
    let mut readers = Object::new();
    readers.insert(H, string(hit));
    readers.insert(TAIL, string(UNDECIDED));
    readers
}

#[test]
fn h_takes_the_gate_verdict_only_for_an_unpatched_baseline_and_candidate_and_the_tail_takes_none() {
    let (baseline, candidate) = (revision(BASE, NO_PATCH), revision(COMMIT, NO_PATCH));
    let tail = Text::from(
        "no judge on this revision bounds the request tail between the baseline and the candidate, the hit gate bounding hit latency alone",
    );
    let patched = "a".repeat(64);
    for (verdict, expected) in [("pass", PASS), ("fail", REGRESSION)] {
        let h = gated(verdict, Some(BASE));
        assert_eq!(
            reader_verdicts(&h, &baseline, &candidate).expect("the readers are judged"),
            (readers(expected), vec![tail.clone()])
        );
        for role in ["baseline", "candidate"] {
            let (held_baseline, held_candidate) = if role == "baseline" {
                (revision(BASE, &patched), candidate.clone())
            } else {
                (baseline.clone(), revision(COMMIT, &patched))
            };
            assert_eq!(
                reader_verdicts(&h, &held_baseline, &held_candidate)
                    .expect("the readers are judged"),
                (
                    readers(UNDECIDED),
                    vec![
                        text!(
                            "the ",
                            role,
                            " is patched and the hit gate builds only an unmodified tree, so H takes no bound verdict"
                        ),
                        tail.clone()
                    ]
                )
            );
        }
    }
    let moved = reader_verdicts(&gated("pass", Some(&"a".repeat(40))), &baseline, &candidate)
        .expect("the readers are judged");
    assert_eq!(
        moved,
        (
            readers(UNDECIDED),
            vec![
                Text::from(
                    "the hit gate judged another main revision than the baseline, so H takes no bound verdict"
                ),
                tail.clone()
            ]
        )
    );
    let unjudged = reader_verdicts(&gated("inconclusive", None), &baseline, &candidate)
        .expect("the readers are judged");
    assert_eq!(
        unjudged,
        (
            readers(UNDECIDED),
            vec![
                Text::from("the hit gate reads inconclusive, so H holds no decided bound"),
                tail
            ]
        )
    );
}

/// `differences` appends to `out` each path at which `taken` and `edited` differ, starting at `at`
/// and separating keys and indices with `/`.
fn differences(taken: &Value, edited: &Value, at: &str, out: &mut Vec<String>) {
    match (taken, edited) {
        (Value::Object(taken), Value::Object(edited)) => {
            for (key, value) in taken.iter() {
                match edited.get_text(key) {
                    Some(other) => differences(value, other, &format!("{at}/{key}"), out),
                    None => out.push(format!("{at}/{key}")),
                }
            }
            for (key, _) in edited.iter() {
                if taken.get_text(key).is_none() {
                    out.push(format!("{at}/{key}"));
                }
            }
        }
        (Value::Array(taken), Value::Array(edited)) if taken.len() == edited.len() => {
            for (index, (value, other)) in taken.iter().zip(edited).enumerate() {
                differences(value, other, &format!("{at}/{index}"), out);
            }
        }
        _ if json::text(taken) != json::text(edited) => out.push(at.to_owned()),
        _ => {}
    }
}

fn raw(row: &Object) -> Value {
    let mut raw = Object::new();
    for (key, value) in row.iter() {
        if !matches!(key.to_string().as_str(), "case" | "result") {
            raw.insert(key.clone(), value.clone());
        }
    }
    Value::Object(raw)
}

/// For a `cited` row, `input` parses `file.data` as JSON for `receipt` and copies `target.cell` and
/// `target.receipt.path`; for any other row it is [`raw`].
fn input(section: &str, row: &Object) -> Value {
    if section != "cited" {
        return raw(row);
    }
    let mut input = Object::new();
    let file = members(member(row, "file"));
    let Some(Value::String(data)) = file.get("data") else {
        panic!("{} holds its file's data", case(row));
    };
    let target = members(member(row, "target"));
    input.insert(
        "receipt",
        json::parse(&data.to_string()).expect("the receipt is JSON"),
    );
    input.insert("cell", member(target, "cell").clone());
    input.insert(
        "path",
        member(members(member(target, "receipt")), "path").clone(),
    );
    Value::Object(input)
}

/// The rows `taken` and `edited` of `section` differ in their input at `path` alone and in their
/// recorded results, and the library gives each its recorded result.
fn alone(section: &str, taken: &str, edited: &str, path: &str) {
    let (taken, edited) = (named(section, taken), named(section, edited));
    let mut differ = Vec::new();
    differences(
        &input(section, taken),
        &input(section, edited),
        "",
        &mut differ,
    );
    assert_eq!(
        differ,
        [path],
        "{} and {} differ in one input",
        case(taken),
        case(edited)
    );
    assert_ne!(
        json::text(member(taken, "result")),
        json::text(member(edited, "result")),
        "the property at {path} changes the result"
    );
    for row in [taken, edited] {
        replay(section, row, &temporary()).unwrap_or_else(|why| panic!("{}: {why}", case(row)));
    }
}

const CITED: &str = "the cited cell of a judged entry of the receipt's campaign";

#[test]
fn a_receipt_whose_cells_is_a_list_is_no_measurement_frame_receipt() {
    alone(
        "cited",
        CITED,
        "a receipt whose cells is a list",
        "/receipt/cells",
    );
}

#[test]
fn an_entry_whose_verdict_is_unrun_is_no_judged_entry() {
    let cell = member(members(member(named("cited", CITED), "target")), "cell");
    let Value::String(cell) = cell else {
        panic!("the cited cell is a text");
    };
    alone(
        "cited",
        CITED,
        "an entry whose verdict is unrun",
        &format!("/receipt/cells/{cell}/verdict"),
    );
}

const WITHIN: &str = "a manifest within the authority";

#[test]
fn a_budget_of_zero_or_of_a_text_is_outside_the_authority_and_one_equal_to_it_within() {
    alone(
        "authority_gaps",
        WITHIN,
        "a budget of zero",
        "/args/0/safety/budget_usd",
    );
    alone(
        "authority_gaps",
        WITHIN,
        "a budget that is a text",
        "/args/0/safety/budget_usd",
    );
    alone(
        "authority_gaps",
        "a budget of a float above the authority's",
        "a budget equal to the authority's",
        "/args/0/safety/budget_usd",
    );
}

#[test]
fn a_safety_that_is_a_list_records_no_manifest() {
    alone(
        "authority_gaps",
        WITHIN,
        "a safety that is a list",
        "/args/0/safety",
    );
}

#[test]
fn a_stratum_that_names_a_posture_absent_from_the_bounds_covers_no_row() {
    alone(
        "improvement",
        "a stratum that names a posture of the bounds",
        "a stratum that names a posture absent from the bounds",
        "/args/1/stratum",
    );
}

#[test]
fn the_declared_sentence_is_the_scripts() {
    let recorded = members(
        RECORDED
            .get("recorded")
            .expect("the document names its recording"),
    );
    assert_eq!(*member(recorded, "declared"), string(DECLARED));
}

#[test]
fn a_gate_verdict_of_handoff_leaves_h_undecided() {
    let taken = rows("reader_verdicts")
        .iter()
        .map(members)
        .find(|row| case(row).starts_with("h_takes_the_gate_verdict"))
        .expect("the carried case holds rows");
    alone(
        "reader_verdicts",
        &case(taken),
        "a gate verdict of handoff",
        "/args/0/verdict",
    );
}

#[test]
fn no_bounds_and_no_target_withhold_the_pass_with_the_one_sentence_of_no_bound() {
    alone(
        "inner",
        "no target",
        "no bounds and no target",
        "/section/bounds/warm-takeover",
    );
    let reasons = member(
        members(member(named("inner", "no bounds and no target"), "result")),
        "reasons",
    );
    assert_eq!(*reasons, Value::Array(vec![string(NO_BOUND)]));
}

type Edit<'a> = &'a dyn Fn(Value) -> (Value, Value);

/// An instance, a block's volume or a calibration phase's volume that is an integer, a boolean or null
/// faults, since [`safety_gaps`] takes a set of texts; the same campaign with a text in that place
/// gives its gaps.
#[test]
fn an_instance_or_a_volume_that_is_no_text_is_a_fault() {
    let row = named("authority_gaps", WITHIN);
    let args = items(member(row, "args"));
    let (campaign, policy, hosts) = (&args[0], &args[1], &args[2]);
    let volumes = |volume: Value| {
        let mut held = Object::new();
        held.insert("volumes", Value::Array(vec![volume]));
        Value::Object(held)
    };
    let instance = |instance: Value| {
        let mut host = Object::new();
        host.insert("instance", instance);
        let mut edited = members(hosts).clone();
        edited.insert("ref", Value::Object(host));
        (campaign.clone(), Value::Object(edited))
    };
    let block = |volume: Value| {
        let mut edited = members(campaign).clone();
        edited.insert("blocks", Value::Array(vec![volumes(volume)]));
        (Value::Object(edited), hosts.clone())
    };
    let phase = |volume: Value| {
        let mut edited = members(campaign).clone();
        let mut calibration = Object::new();
        calibration.insert("start", volumes(volume));
        edited.insert("calibration", Value::Object(calibration));
        (Value::Object(edited), hosts.clone())
    };
    let places: [(&str, &str, Edit); 3] = [
        ("i-ref", "instance", &instance),
        ("vol-h1", "volume", &block),
        ("vol-cal", "volume", &phase),
    ];
    for (name, word, place) in places {
        let (campaign, hosts) = place(string(name));
        assert_eq!(
            authority_gaps(&campaign, policy, &hosts),
            Ok(Vec::<Text>::new()),
            "{name} as a text"
        );
        for (value, spelled) in [
            (Value::Integer(Integer::from(1_u64)), "1"),
            (Value::Bool(true), "True"),
            (Value::Null, "None"),
        ] {
            let (campaign, hosts) = place(value);
            let refusal = authority_gaps(&campaign, policy, &hosts).expect_err(spelled);
            assert_eq!(
                (refusal.kind(), refusal.sentence().to_string()),
                (Kind::Fault, format!("the {word} {spelled} is no text")),
                "{name} as {spelled}"
            );
        }
    }
}

/// A receipt written in UTF-16 is bytes [`parse`] refuses, so the citation is a problem; its UTF-8
/// bytes give the citation.
#[test]
fn a_receipt_in_utf_16_is_a_problem_and_its_utf_8_bytes_a_citation() {
    let row = named("cited", CITED);
    let data = match member(members(member(row, "file")), "data") {
        Value::String(data) => data.to_string(),
        other => panic!("the file's data is a text, not {other:?}"),
    };
    let cell = member(members(member(row, "target")), "cell").clone();
    let utf16: Vec<u8> = [0xff, 0xfe]
        .into_iter()
        .chain(data.encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    for (bytes, resolves) in [(data.into_bytes(), true), (utf16, false)] {
        let scratch = Scratch::new("verdict-utf16");
        let path = scratch.0.join("cited.json");
        fs::write(&path, &bytes).expect("the receipt is written");
        let mut reference = Object::new();
        reference.insert(
            "path",
            string(path.to_str().expect("the scratch path is UTF-8")),
        );
        reference.insert("sha256", string(&crate::python::hexdigest(&bytes)));
        let mut target = Object::new();
        target.insert("receipt", Value::Object(reference));
        target.insert("cell", cell.clone());
        let found = cited(&Value::Object(target), false).expect("the citation is judged");
        match found {
            Ok(_) => assert!(resolves, "the UTF-16 receipt resolves"),
            Err(problem) => {
                assert!(!resolves, "the UTF-8 receipt gives {problem}");
                let refused = parse(&bytes, &Text::from("the target receipt"))
                    .expect_err("the parser refuses UTF-16 bytes");
                assert_eq!(refused.kind(), Kind::Refused);
                assert!(problem.to_string().starts_with(NOT_JSON), "{problem}");
                assert_eq!(problem, *refused.sentence());
            }
        }
    }
}

/// [`identity_values`] extracts no identity from a cell key containing a lone surrogate, so the
/// library rejects the key while the script cites the cell.
#[test]
fn a_cell_key_with_a_lone_surrogate_is_no_cell_identity_where_the_script_cites_it() {
    let row = named(
        "differences",
        "a key whose host holds an escaped lone surrogate",
    );
    let recorded = items(member(row, "result"));
    assert!(
        matches!(recorded, [Value::Object(_), Value::Null]),
        "the script cites the cell"
    );
    let scratch = Scratch::new("verdict-surrogate");
    let place = scratch.0.to_str().expect("the scratch path is UTF-8");
    let found = found("cited", row, place).expect("the citation is judged");
    let Value::String(cell) = member(members(member(row, "target")), "cell") else {
        panic!("the cited cell is a text");
    };
    assert!(
        cell.to_str().is_none(),
        "the cell key holds a lone surrogate"
    );
    let problem = text!("the target cell ", cell, " is no cell identity");
    assert_eq!(
        found,
        Value::Array(vec![Value::Null, Value::String(problem)])
    );
}

/// The decode of a cited cell's key that finds no room is the marked refusal, which ends the
/// report, and no citation problem, with which the report would go on to a receipt. The cited
/// receipt holds the recorded entry under a key padded past the limit. The preflight reads and
/// parses this fixture's receipt under the same limit, which rules out the receipt's read and its
/// parse, the other failures that `cited` returns as its error here; it rules out no later fault.
/// With room the padded key gives the recorded citation under that key and the digest of the new
/// bytes.
#[test]
fn a_cited_cell_key_that_finds_no_room_is_a_refusal_and_no_citation_problem() {
    let row = named("cited", CITED);
    let field = |holder: &str, key: &str| match member(members(member(row, holder)), key) {
        Value::String(text) => text.to_string(),
        other => panic!("the row's {holder} holds a text under {key}, not {other:?}"),
    };
    let (plain, data) = (field("target", "cell"), field("file", "data"));
    let padded = padded_key(&plain);
    let Ok(Value::Object(mut receipt)) = json::parse(&data) else {
        panic!("the recorded receipt is an object");
    };
    let Some(Value::Object(cells)) = receipt.get_mut("cells") else {
        panic!("the recorded receipt holds its cells");
    };
    let entry = cells.remove(&plain).expect("the cells hold the cited cell");
    cells.insert(padded.as_str(), entry);
    let bytes = json::line(&Value::Object(receipt)).into_bytes();
    let sha256 = crate::python::hexdigest(&bytes);
    let scratch = Scratch::new("verdict-unfit");
    let path = scratch.0.join("cited.json");
    crate::hit_gate::test_support::file(&path, &bytes);
    let mut reference = Object::new();
    reference.insert(
        "path",
        string(path.to_str().expect("the scratch path is UTF-8")),
    );
    reference.insert("sha256", string(&sha256));
    let reference = Value::Object(reference);
    let mut target = Object::new();
    target.insert("receipt", reference.clone());
    target.insert("cell", string(&padded));
    let target = Value::Object(target);
    let [Value::Object(recorded), Value::Null] = items(member(row, "result")) else {
        panic!("the row records a citation");
    };
    let mut citation = recorded.clone();
    citation.insert("receipt_sha256", string(&sha256));
    citation.insert("cell", string(&padded));
    assert!(
        cited(&target, false) == Ok(Ok(citation)),
        "with room the padded key gives the recorded citation under its key and digest"
    );
    let fits = limited(UNFIT_LIMIT, || {
        let read = evidence_problem(&reference, &Text::from("target receipt"));
        matches!(read, Ok(Ok(data)) if parse(&data, &Text::from("the target receipt")).is_ok())
    });
    assert!(fits, "the receipt's read and parse fit under the limit");
    match limited(UNFIT_LIMIT, || cited(&target, false)) {
        Err(refusal) => assert!(
            refusal == Refusal::unfit(),
            "the refusal is the marked fault with no sentence"
        ),
        Ok(Ok(_)) => panic!("a citation where the key's decode finds no room"),
        Ok(Err(_)) => panic!("a citation problem where the key's decode finds no room"),
    }
}

const FAULTS: [(&str, &str, &str); 77] = [
    (
        "authority_gaps",
        "a campaign that is a list",
        "the campaign is no object",
    ),
    (
        "authority_gaps",
        "a policy without its authority",
        "the policy holds no campaign_authority",
    ),
    (
        "authority_gaps",
        "a policy that is a list",
        "the policy is no object",
    ),
    (
        "authority_gaps",
        "hosts that are a list",
        "the admitted hosts is no object",
    ),
    (
        "authority_gaps",
        "a host without its instance",
        "the admitted host holds no instance",
    ),
    (
        "authority_gaps",
        "a host instance that is a list",
        "the instance [1] is no text",
    ),
    (
        "authority_gaps",
        "null blocks",
        "the campaign's blocks is None, which holds no members",
    ),
    (
        "authority_gaps",
        "a block without its volumes",
        "the block holds no volumes",
    ),
    (
        "authority_gaps",
        "blocks of a text",
        "the block is no object",
    ),
    (
        "authority_gaps",
        "a volume that is a list",
        "the volume [1] is no text",
    ),
    (
        "authority_gaps",
        "volumes of a number",
        "the volumes is 1, which holds no members",
    ),
    (
        "authority_gaps",
        "a calibration that is a list",
        "the calibration is no object",
    ),
    (
        "authority_gaps",
        "a phase without its volumes",
        "the calibration phase holds no volumes",
    ),
    (
        "authority_gaps",
        "an authority that is a list",
        "the campaign authority is no object",
    ),
    (
        "authority_gaps",
        "an authority without host hours",
        "the campaign authority holds no host_hours",
    ),
    (
        "authority_gaps",
        "an authority budget that is a text",
        "the values '100' and 50 have no order",
    ),
    (
        "cited",
        "a cell that is an object",
        "the target's cell is a list or an object, which no receipt's cells hold as a key",
    ),
    (
        "cited",
        "a target that is a list",
        "the target is no object",
    ),
    (
        "cited",
        "a target without a receipt",
        "the target holds no receipt",
    ),
    (
        "cited",
        "a cell that is a list",
        "the target's cell is a list or an object, which no receipt's cells hold as a key",
    ),
    (
        "cited",
        "a target without a cell",
        "the target holds no cell",
    ),
    (
        "reader_verdicts",
        "an h that is a list",
        "the hit gate's result is no object",
    ),
    (
        "reader_verdicts",
        "a gate that is null",
        "the hit gate's gate is no object",
    ),
    (
        "reader_verdicts",
        "a baseline without its commit",
        "the baseline holds no commit",
    ),
    (
        "reader_verdicts",
        "a candidate without its patch",
        "the candidate holds no patch_sha256",
    ),
    (
        "reader_verdicts",
        "a decided h without its verdict",
        "the hit gate's result holds no verdict",
    ),
    (
        "reader_verdicts",
        "an undecided h without its verdict",
        "the hit gate's result holds no verdict",
    ),
    (
        "reader_verdicts",
        "a decided verdict that is a list",
        "the hit gate's verdict is a list or an object, which names no bound verdict",
    ),
    (
        "improvement",
        "bounds that are a list",
        "the bounds is no object",
    ),
    (
        "improvement",
        "a target without its class",
        "the target holds no class",
    ),
    (
        "improvement",
        "a target without its stratum",
        "the target holds no stratum",
    ),
    (
        "improvement",
        "a target without its field",
        "the target holds no field",
    ),
    (
        "improvement",
        "a target without its field over no rows",
        "the target holds no field",
    ),
    (
        "improvement",
        "a class that is a list",
        "the target's class is a list or an object, which no bounds hold as a key",
    ),
    (
        "improvement",
        "a class that is an object",
        "the target's class is a list or an object, which no bounds hold as a key",
    ),
    (
        "improvement",
        "postures of a text with the stratum",
        "the class's postures is no object",
    ),
    (
        "improvement",
        "a list of postures with the stratum",
        "the class's postures is no object",
    ),
    (
        "improvement",
        "postures that are a number",
        "the postures 1 hold no members",
    ),
    (
        "improvement",
        "postures that are a list under no phase",
        "the class's postures is no object",
    ),
    (
        "improvement",
        "a posture that is a list",
        "the posture's entries is no object",
    ),
    (
        "improvement",
        "an entry without its bound",
        "the bound entry holds no bound",
    ),
    (
        "improvement",
        "a bound of one value",
        "the bound [1] holds no upper side",
    ),
    (
        "improvement",
        "an upper bound that is a text",
        "the values 'a' and 0 have no order",
    ),
    (
        "improvement",
        "postures that are a number and a target without its field",
        "the postures 1 hold no members",
    ),
    (
        "improvement",
        "a posture that is a list ahead of every key and a target without its field",
        "the posture's entries is no object",
    ),
    (
        "improvement",
        "a posture that is a list behind a keyed posture and a target without its field",
        "the target holds no field",
    ),
    (
        "improvement",
        "postures that are true",
        "the postures True hold no members",
    ),
    (
        "improvement",
        "postures that are null",
        "the postures None hold no members",
    ),
    (
        "bound_verdict",
        "bounds that are a text",
        "the bounds is no object",
    ),
    (
        "bound_verdict",
        "a section without its revision",
        "the section holds no revision",
    ),
    (
        "bound_verdict",
        "a statistic without its status",
        "the statistic holds no status",
    ),
    (
        "bound_verdict",
        "a comparison without its requalification",
        "the frame's comparison holds no requalification",
    ),
    (
        "bound_verdict",
        "a comparison without its frozen record",
        "the frame's comparison holds no frozen",
    ),
    (
        "bound_verdict",
        "validity of zero",
        "the validity reasons is 0, which holds no members",
    ),
    (
        "bound_verdict",
        "uncredited of null",
        "the uncredited reasons is None, which holds no members",
    ),
    (
        "bound_verdict",
        "a section without its bounds",
        "the section holds no bounds",
    ),
    (
        "bound_verdict",
        "a section without its baseline",
        "the section holds no baseline",
    ),
    (
        "bound_verdict",
        "a section without its contrast",
        "the section holds no contrast",
    ),
    (
        "bound_verdict",
        "statistics without power",
        "the statistics holds no power",
    ),
    (
        "bound_verdict",
        "a frame without its comparison",
        "the frame holds no comparison",
    ),
    (
        "bound_verdict",
        "a frame without its fields",
        "the frame holds no fields",
    ),
    (
        "bound_verdict",
        "an entry without its tolerance",
        "the bound entry holds no tolerance",
    ),
    (
        "bound_verdict",
        "bounds of a list",
        "the bounds is no object",
    ),
    ("inner", "bounds that are a text", "the bounds is no object"),
    (
        "inner",
        "a statistic without its status",
        "the statistic holds no status",
    ),
    (
        "inner",
        "a comparison without its requalification",
        "the frame's comparison holds no requalification",
    ),
    (
        "inner",
        "a comparison without its frozen record",
        "the frame's comparison holds no frozen",
    ),
    (
        "inner",
        "a reader verdict that is a list",
        "a member's verdict is a list or an object, which a set of verdicts cannot hold",
    ),
    (
        "inner",
        "validity of zero",
        "the validity reasons is 0, which holds no members",
    ),
    (
        "inner",
        "uncredited of null",
        "the uncredited reasons is None, which holds no members",
    ),
    (
        "inner",
        "a section without its bounds",
        "the section holds no bounds",
    ),
    (
        "inner",
        "a section without its contrast",
        "the section holds no contrast",
    ),
    (
        "inner",
        "statistics without power",
        "the statistics holds no power",
    ),
    (
        "inner",
        "a frame without its comparison",
        "the frame holds no comparison",
    ),
    (
        "inner",
        "a frame without its fields",
        "the frame holds no fields",
    ),
    (
        "inner",
        "an entry without its tolerance",
        "the bound entry holds no tolerance",
    ),
    ("inner", "bounds of a list", "the bounds is no object"),
];

#[test]
fn each_row_the_script_raises_on_gives_its_fault_sentence() {
    let raised: Vec<(&str, String)> = SECTIONS
        .iter()
        .flat_map(|section| {
            rows(section)
                .iter()
                .map(members)
                .filter(|row| matches!(member(row, "result"), Value::Object(result) if result.get("raises").is_some()))
                .map(|row| (*section, case(row)))
        })
        .collect();
    let tabled: Vec<(&str, String)> = FAULTS
        .iter()
        .map(|(section, name, _)| (*section, (*name).to_owned()))
        .collect();
    assert_eq!(
        raised, tabled,
        "the table names every row the script raises on"
    );
    for (section, name, sentence) in FAULTS {
        let scratch = (section == "cited").then(|| Scratch::new("verdict-fault"));
        let place = scratch.as_ref().map_or("", |scratch| {
            scratch.0.to_str().expect("the scratch path is UTF-8")
        });
        let refusal = found(section, named(section, name), place).expect_err(name);
        assert_eq!(
            (refusal.kind(), refusal.sentence().to_string()),
            (Kind::Fault, sentence.to_owned()),
            "{section}: {name}"
        );
    }
}

#[test]
fn cited_opens_the_receipt_once_and_a_null_target_opens_nothing() {
    let scratch = Scratch::new("verdict-opens");
    let place = scratch.0.to_str().expect("the scratch path is UTF-8");
    let target = target_in(named("cited", CITED), place);
    let mut opens = Opens::own(&scratch.0);
    assert!(
        matches!(cited(&target, false), Ok(Ok(_))),
        "the cited row resolves"
    );
    assert_eq!(opens.counted(), counts(&[("cited.json", 1)]));
    for (name, opened) in [
        ("a receipt reference without a SHA-256", counts(&[])),
        (
            "a receipt reference whose SHA-256 names other bytes",
            counts(&[("cited.json", 1)]),
        ),
    ] {
        let row = named("cited", name);
        let found = citation(cited(&placed(member(row, "target"), place), false));
        assert_eq!(found, Ok(expected(row, place)), "{name}");
        assert_eq!(opens.counted(), opened, "{name}");
    }
    assert!(
        matches!(cited(&Value::Null, false), Ok(Err(_))),
        "a null target is a problem"
    );
    assert_eq!(opens.counted(), counts(&[]));
    drop(opens);
    let unparsed = Scratch::new("verdict-opens");
    let place = unparsed.0.to_str().expect("the scratch path is UTF-8");
    let row = named("cited", "a receipt whose bytes are no JSON");
    let target = target_in(row, place);
    let mut opens = Opens::own(&unparsed.0);
    let found = cited(&target, false).expect("the citation is judged");
    assert_eq!(opens.counted(), counts(&[("cited.json", 1)]));
    let (result, kept) = cut(
        citation(Ok(found.clone())),
        expected(row, place),
        receipt_path(&target),
    );
    holds(result, &kept).unwrap_or_else(|why| panic!("{why}"));
    let refused = parse(b"not json", &Text::from("the target receipt"))
        .expect_err("the parser refuses the bytes");
    assert_eq!(found, Err(refused.sentence().clone()));
}

#[test]
fn cited_passes_on_the_fault_of_its_receipts_read() {
    let reference = |path: &str| {
        let mut reference = Object::new();
        reference.insert("path", string(path));
        reference.insert("sha256", string(&"0".repeat(64)));
        Value::Object(reference)
    };
    let target = |path: &str| {
        let mut target = Object::new();
        target.insert("receipt", reference(path));
        target.insert(
            "cell",
            member(members(member(named("cited", CITED), "target")), "cell").clone(),
        );
        Value::Object(target)
    };
    let fault = cited(&target("/proc/self/mem"), false).expect_err("the read faults");
    let called = evidence_problem(&reference("/proc/self/mem"), &Text::from("target receipt"))
        .expect_err("the read faults");
    assert_eq!(
        (fault.kind(), fault.sentence()),
        (Kind::Fault, called.sentence())
    );
    let scratch = Scratch::new("verdict-absent");
    let absent = scratch.0.join("absent.json");
    let absent = absent.to_str().expect("the scratch path is UTF-8");
    let problem = evidence_problem(&reference(absent), &Text::from("target receipt"))
        .expect("the read is judged")
        .expect_err("an absent receipt is a problem");
    assert_eq!(cited(&target(absent), false), Ok(Err(problem)));
}

#[test]
fn a_receipt_reference_whose_sha256_names_other_bytes_is_unresolved() {
    let (taken, edited) = (
        named("cited", CITED),
        named(
            "cited",
            "a receipt reference whose SHA-256 names other bytes",
        ),
    );
    let mut differ = Vec::new();
    differences(&raw(taken), &raw(edited), "", &mut differ);
    assert_eq!(differ, ["/target/receipt/sha256"]);
    assert_ne!(
        json::text(member(taken, "result")),
        json::text(member(edited, "result"))
    );
    for row in [taken, edited] {
        replay("cited", row, &temporary()).unwrap_or_else(|why| panic!("{}: {why}", case(row)));
    }
}

#[test]
fn a_provisional_alpha_beside_accepted_power_withholds_the_pass() {
    alone(
        "inner",
        "every member passing under accepted statistics and an improving target",
        "a provisional alpha beside accepted power",
        "/statistics/familywise_alpha/status",
    );
    alone(
        "inner",
        "statistics without power",
        "a provisional alpha and no power",
        "/statistics/familywise_alpha/status",
    );
}

#[test]
fn a_later_block_or_the_end_phase_binds_its_volume() {
    let two = "two blocks within the manifest";
    for (edited, path) in [
        (
            "a second block's volume outside the manifest",
            "/args/0/blocks/1/volumes/0",
        ),
        (
            "a first block's volume outside the manifest",
            "/args/0/blocks/0/volumes/0",
        ),
    ] {
        alone("authority_gaps", two, edited, path);
    }
    alone(
        "authority_gaps",
        WITHIN,
        "an end phase's volume outside the manifest",
        "/args/0/calibration/end/volumes/0",
    );
    alone(
        "authority_gaps",
        WITHIN,
        "a start phase's volume outside the manifest",
        "/args/0/calibration/start/volumes/0",
    );
}

#[test]
fn the_target_stratum_picks_the_posture_of_two_that_the_rows_come_from() {
    let passing = "two postures under a stratum that names the passing one";
    alone(
        "improvement",
        passing,
        "two postures under a stratum that names the failing one",
        "/args/1/stratum",
    );
    alone(
        "improvement",
        passing,
        "two postures, the second failing, under a stratum of no phase",
        "/args/1/stratum",
    );
}

#[test]
fn a_scratch_path_with_a_quote_or_a_marker_replays_the_cited_rows() {
    let scratch = Scratch::new("verdict-quote");
    for label in [
        "quote\"d",
        "apo'strophe",
        "back\\slash",
        "<nested>",
        "is unreadable: ",
        "is not JSON: ",
    ] {
        let parent = Scratch::under(&scratch.0, label);
        for name in [
            CITED,
            "a receipt reference whose SHA-256 names other bytes",
            "a receipt path that names no file",
        ] {
            replay("cited", named("cited", name), &parent.0)
                .unwrap_or_else(|why| panic!("{label}: {name}: {why}"));
        }
    }
    let parent = Scratch::under(&scratch.0, "is unreadable: ");
    let place = parent.0.to_str().expect("the scratch path is UTF-8");
    let row = named(
        "cited",
        "a receipt reference whose SHA-256 names other bytes",
    );
    let expanded = expected(row, place);
    let Value::String(problem) = &items(&expanded)[1] else {
        panic!("the recorded problem is a text");
    };
    let changed = Value::Array(vec![Value::Null, string(&format!("{problem}!"))]);
    let path = receipt_path(&placed(member(row, "target"), place)).cloned();
    let (result, kept) = cut(Ok(changed), expanded.clone(), path.as_ref());
    assert!(holds(result, &kept).is_err(), "a changed tail differs");
    let marked = |tail: &str| {
        Value::Array(vec![
            Value::Null,
            string(&format!(
                "the target receipt holds no cell {NOT_JSON}{tail}"
            )),
        ])
    };
    let (result, kept) = cut(Ok(marked("b")), marked("a"), None);
    assert!(
        holds(result, &kept).is_err(),
        "a marker inside a cell's problem leaves the problem compared whole"
    );
}

#[test]
fn a_deadline_with_a_lower_case_t_and_z_is_a_gap_where_the_script_dates_it() {
    let (taken, edited) = (
        named("authority_gaps", WITHIN),
        named("differences", "a deadline with a lower-case t and z"),
    );
    let mut differ = Vec::new();
    differences(
        &input("authority_gaps", taken),
        &input("authority_gaps", edited),
        "",
        &mut differ,
    );
    assert_eq!(differ, ["/args/0/safety/deadline"]);
    assert_eq!(*member(edited, "result"), Value::Array(Vec::new()));
    for (row, gaps) in [
        (taken, Vec::new()),
        (edited, vec![string("no budget or UTC deadline")]),
    ] {
        let args = items(member(row, "args"));
        let found = authority_gaps(&args[0], &args[1], &args[2]).expect("the gaps are judged");
        assert_eq!(texts(&found), Value::Array(gaps), "{}", case(row));
    }
}

#[test]
fn a_guarded_create_whose_id_also_stands_is_a_gap() {
    alone(
        "authority_gaps",
        "a guarded create torn down",
        "a guarded create torn down whose id also stands",
        "/args/0/safety/standing",
    );
}

#[test]
fn a_cold_class_behind_a_complete_warm_class_is_held_to_its_own_keys() {
    for section in ["inner", "bound_verdict"] {
        alone(
            section,
            "a complete warm class beside a complete cold class",
            "a complete warm class beside a cold class missing a key",
            "/section/bounds/volume-loss-control/idle/goodput",
        );
    }
}

#[test]
fn a_receipt_whose_campaign_sha256_is_no_digest_is_no_measurement_frame_receipt() {
    for edited in [
        "a receipt whose campaign SHA-256 is no digest",
        "a receipt without its campaign SHA-256",
    ] {
        alone("cited", CITED, edited, "/receipt/campaign_sha256");
    }
}

/// The bounds hold the keys the script gives for a level that is a list holding U+0378, which the
/// script writes as its escape and [`member_keys`] as the code point itself, so the library finds
/// the stratum incomplete and gives [`UNDECIDED`] where the script gives [`REGRESSION`].
#[test]
fn a_level_that_is_a_list_holding_an_unassigned_code_point_leaves_the_stratum_incomplete() {
    let row = named(
        "differences",
        "a level that is a list holding an unassigned code point",
    );
    let recorded = members(member(row, "result"));
    assert_eq!(*member(recorded, "verdict"), string(REGRESSION));
    let found = found("bound_verdict", row, "").expect("the verdict is judged");
    let found = members(&found);
    assert_eq!(*member(found, "verdict"), string(UNDECIDED));
    assert_eq!(*member(found, "merges"), Value::Bool(false));
    assert_eq!(member(found, "members"), member(recorded, "members"));
    let section = members(member(row, "section"));
    let rows = members(member(
        members(member(members(member(section, "bounds")), "warm-takeover")),
        "idle",
    ));
    let mut held: Vec<Text> = rows.iter().map(|(key, _)| key.clone()).collect();
    held.sort();
    let mut keys: Vec<Text> = held
        .iter()
        .map(|key| match key.to_string().as_str() {
            "retained_hit_recovery/['\\u0378']" => Text::from("retained_hit_recovery/['\u{378}']"),
            _ => key.clone(),
        })
        .collect();
    assert_ne!(
        held, keys,
        "the script's spelling of the level stands among the rows"
    );
    keys.sort();
    let mut reasons = vec![string(&format!(
        "warm-takeover/idle holds bounds on {}, not on {}",
        repr(&texts(&held)),
        repr(&texts(&keys))
    ))];
    reasons.extend(items(member(recorded, "reasons")).iter().cloned());
    assert_eq!(*member(found, "reasons"), Value::Array(reasons));
}
