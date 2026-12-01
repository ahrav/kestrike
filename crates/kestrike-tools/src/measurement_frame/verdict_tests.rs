use std::fs;
use std::sync::LazyLock;

use super::*;
use crate::json;
use crate::measurement_frame::bound::texts;
use crate::measurement_frame::test_support::{items, members};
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

const CUTS: [&str; 2] = ["is not JSON: ", "is unreadable: "];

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

/// `placed` replaces each `<dir>` in the JSON text of `value` with `place` and each `<nested>` with
/// the key of 100,000 opening and 100,000 closing brackets the recorder held.
fn placed(value: &Value, place: &str) -> Value {
    let nested = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    let written = json::text(value)
        .replace(PLACE, place)
        .replace(NESTED, &nested);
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

/// `found` runs the library function for `section` on `row`. When a `cited` row supplies a file
/// object, `found` writes its `data` to its `name` under `place` before calling [`cited`].
fn found(section: &str, row: &Object, place: &str) -> Result<Value, Refusal> {
    let arg = |at: usize| &items(member(row, "args"))[at];
    match section {
        "authority_gaps" => authority_gaps(arg(0), arg(1), arg(2)).map(|gaps| texts(&gaps)),
        "cited" => {
            if let Value::Object(file) = placed(member(row, "file"), place) {
                let (Some(Value::String(name)), Some(Value::String(data))) =
                    (file.get("name"), file.get("data"))
                else {
                    panic!("{} names its file and data", case(row));
                };
                fs::write(format!("{place}/{name}"), data.to_string())
                    .expect("the file is written");
            }
            cited(&placed(member(row, "target"), place)).map(|citation| match citation {
                Ok(citation) => Value::Array(vec![Value::Object(citation), Value::Null]),
                Err(problem) => Value::Array(vec![Value::Null, Value::String(problem)]),
            })
        }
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
            ticket(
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

/// For a `cited` result of the form `[null, problem]`, `cut` truncates the problem immediately after
/// the first of [`CUTS`] it holds. The script and the library word the reason behind those words
/// differently: the parser's reason, and the reason an open fails.
fn cut(result: Value) -> Value {
    if let Value::Array(pair) = &result
        && let [Value::Null, Value::String(problem)] = pair.as_slice()
        && let Some((at, words)) = CUTS
            .iter()
            .find_map(|words| Some((problem.to_string().find(words)?, words)))
    {
        let problem = problem.to_string();
        return Value::Array(vec![Value::Null, string(&problem[..at + words.len()])]);
    }
    result
}

#[test]
fn the_library_gives_every_recorded_row_its_recorded_result() {
    let mut wrong = Vec::new();
    let mut count = 0;
    for section in [
        "authority_gaps",
        "cited",
        "reader_verdicts",
        "improvement",
        "bound_verdict",
        "inner",
    ] {
        for row in rows(section).iter().map(members) {
            let (result, expected) = if section == "cited" {
                let scratch = Scratch::new("verdict");
                let place = scratch.0.to_str().expect("the scratch path is UTF-8");
                assert_eq!(
                    Text::from(place).repr(),
                    format!("'{place}'"),
                    "the scratch path {place} is quoted as written; run under a TMPDIR without quotes or escapes"
                );
                (
                    found(section, row, place).map(cut),
                    cut(placed(member(row, "result"), place)),
                )
            } else {
                (found(section, row, ""), member(row, "result").clone())
            };
            if let Err(why) = holds(result, &expected) {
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
    assert_eq!(count, 255, "the recorded document holds every row");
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
    let tail = Text::from(UNBOUNDED_TAIL);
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
        (readers(UNDECIDED), vec![Text::from(MOVED), tail.clone()])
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

/// For a `cited` row, `input` parses `file.data` as JSON for `receipt` and copies `target.cell` and
/// `target.receipt.path`; for any other row it copies every member but `case` and `result`.
fn input(section: &str, row: &Object) -> Value {
    let mut input = Object::new();
    if section == "cited" {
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
    } else {
        for (key, value) in row.iter() {
            if !matches!(key.to_string().as_str(), "case" | "result") {
                input.insert(key.clone(), value.clone());
            }
        }
    }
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
        let scratch = Scratch::new("verdict-alone");
        let place = scratch.0.to_str().expect("the scratch path is UTF-8");
        let found = found(section, row, place);
        if let Err(why) = holds(found, &placed(member(row, "result"), place)) {
            panic!("{}: {why}", case(row));
        }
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

fn faults(found: &Result<Vec<Text>, Refusal>) -> bool {
    found
        .as_ref()
        .is_err_and(|refusal| refusal.kind() == Kind::Fault)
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

fn hosts_of(instance: Value) -> Value {
    let mut host = Object::new();
    host.insert("instance", instance);
    let mut hosts = Object::new();
    hosts.insert("ref", Value::Object(host));
    Value::Object(hosts)
}

/// An instance or a volume of another type than a text faults, since [`safety_gaps`] takes a set of
/// texts; the same campaign with a text in that place gives its gaps.
#[test]
fn an_instance_or_a_volume_that_is_no_text_is_a_fault() {
    let row = named("authority_gaps", WITHIN);
    let args = items(member(row, "args"));
    let (campaign, policy) = (&args[0], &args[1]);
    let one = Value::Integer(Integer::from(1_u64));
    for (instance, fault) in [(string("i-ref"), false), (one.clone(), true)] {
        let found = authority_gaps(campaign, policy, &hosts_of(instance));
        assert_eq!(faults(&found), fault, "{found:?}");
    }
    for (volume, fault) in [(string("vol-h1"), false), (one, true)] {
        let mut edited = members(campaign).clone();
        let mut block = Object::new();
        block.insert("volumes", Value::Array(vec![volume]));
        edited.insert("blocks", Value::Array(vec![Value::Object(block)]));
        let found = authority_gaps(&Value::Object(edited), policy, &hosts_of(string("i-ref")));
        assert_eq!(faults(&found), fault, "{found:?}");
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
        let found = cited(&Value::Object(target)).expect("the citation is judged");
        match found {
            Ok(_) => assert!(resolves, "the UTF-16 receipt resolves"),
            Err(problem) => {
                assert!(!resolves, "the UTF-8 receipt gives {problem}");
                assert!(
                    problem
                        .to_string()
                        .starts_with("the target receipt is not JSON: "),
                    "{problem}"
                );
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
